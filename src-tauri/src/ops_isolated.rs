//! Troca/lançamento de contas em modo Isolado.

use crate::crypto::VaultKey;
use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::{collect_managed, PathFilter};
use crate::models::*;
use crate::ops_helpers::*;
use crate::process;
use crate::progress::ProgressTracker;
use crate::snapshot::{self, SnapshotManifest};
use crate::wincred;
use std::fs;
use std::path::{Path, PathBuf};

fn restore_isolated_creds(target: &TargetConfig, backup: &Option<Vec<u8>>) {
    if target.credentials.is_empty() {
        return;
    }
    if let Some(bytes) = backup {
        let _ = wincred::apply_credential_snapshot(&target.credentials, Some(bytes.as_slice()));
    }
}

struct IsoVerifyCtx {
    key: Option<VaultKey>,
    manifest: Option<SnapshotManifest>,
    matched: Vec<process::MatchedProcess>,
}

pub fn swap_isolated_impl(
    engine: &Engine,
    target: TargetConfig,
    profile: Profile,
    force_kill: bool,
    relaunch: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = format!("Trocar para {}", profile.alias);
    let base = RecordBase::new(&op_id, "swap", &title, &target, target.active_profile(), Some(&profile));
    let _guard = engine.begin_op("swap", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "swap", &title, SWAP_PLAN, emit);
    tracker.initial();

    let cfg = engine.config_snapshot();
    let vault = PathBuf::from(&cfg.vault_path);
    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };

    // Fase 0 — A verificar processo
    tracker.start(0, Some("A verificar pré-condições do modo Isolado…".to_string()));
    let ctx_res: AppResult<IsoVerifyCtx> = (|| {
        let key = engine.unlocked_key()?;
        process::isolated_templates_valid(&target.isolated).map_err(AppError::invalid)?;
        let manifest = snapshot::read_manifest(&vault, &profile.id)?;
        match &manifest {
            Some(m) => {
                snapshot::validate_manifest(m)?;
                ensure_isolated_shape(m)?;
                if profile.snapshot.is_none() {
                    return Err(AppError::new(
                        "corrupt_snapshot",
                        "Existe um snapshot no cofre sem metadados na configuração. Recapture a conta.",
                    ));
                }
            }
            None => {
                if profile.snapshot.is_some() {
                    return Err(AppError::new(
                        "corrupt_snapshot",
                        "O manifesto do snapshot deste perfil está em falta no cofre. Recapture a conta.",
                    ));
                }
            }
        }
        let matched = process::detect_target_processes(&target);
        Ok(IsoVerifyCtx { key, manifest, matched })
    })();
    let IsoVerifyCtx { key, mut manifest, matched } = match ctx_res {
        Ok(c) => c,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    if matched.is_empty() {
        tracker.done(0, Some("Cliente fechado; nenhuma instância em execução.".to_string()));
    } else {
        tracker.done(0, Some(format!("{} processo(s) do cliente em execução.", matched.len())));
    }

    // Fase 1 — A fechar cliente
    if matched.is_empty() {
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(&target, force_kill) {
            Ok(out) => {
                let detail = if out.forced {
                    format!("Cliente fechado à força ({} processo(s)).", out.pids.len())
                } else {
                    format!("Cliente fechado ({} processo(s)).", out.pids.len())
                };
                tracker.done(1, Some(detail));
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
        }
    }

    // Fase 2 — A guardar conta atual (auto-save)
    let active = target.active_profile().cloned();
    let same_as_active = active.as_ref().map(|a| a.id == profile.id).unwrap_or(false);
    let mut bytes_moved = 0u64;
    if let Some(active_profile) = &active {
        if active_profile.awaiting_auth {
            tracker.skip(
                2,
                Some(format!(
                    "A conta ativa '{}' está por autenticar e não é guardada automaticamente.",
                    active_profile.alias
                )),
            );
        } else {
            let data_state = isolated_data_state(&vault, &active_profile.id);
            let has_data = Path::new(&data_state.path).is_dir()
                && collect_managed(&data_state, &filter)
                    .map(|v| !v.is_empty())
                    .unwrap_or(false);
            if !has_data {
                tracker.skip(2, Some("A conta ativa não tem dados vivos para guardar.".to_string()));
            } else {
                tracker.start(2, Some(format!("A guardar a conta ativa '{}'…", active_profile.alias)));
                match capture_profile_live(&vault, &target, &active_profile.id, &filter, key.as_ref(), true) {
                    Ok(outcome) => {
                        if let Err(e) = store_profile_snapshot(engine, &target.id, &active_profile.id, &outcome.info, false) {
                            return Err(fail_stage(engine, &base, &mut tracker, 2, e));
                        }
                        bytes_moved = bytes_moved.saturating_add(outcome.bytes_copied);
                        tracker.done(
                            2,
                            Some(format!(
                                "'{}' guardada: {} ficheiro(s), {}.",
                                active_profile.alias,
                                outcome.info.file_count,
                                format_bytes(outcome.info.total_bytes)
                            )),
                        );
                    }
                    Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
                }
            }
        }
    } else {
        tracker.skip(2, Some("Não existe conta ativa para guardar.".to_string()));
    }

    let data_state = isolated_data_state(&vault, &profile.id);
    let data_dir = PathBuf::from(&data_state.path);
    let mut cred_backup: Option<Vec<u8>> = None;
    let mut creds_touched = false;

    if same_as_active {
        tracker.skip(3, Some("Conta já ativa; não é necessário criar rollback.".to_string()));
        tracker.skip(4, Some("Conta já ativa; nada a aplicar.".to_string()));
        tracker.skip(5, Some("Conta já ativa; o estado já corresponde ao snapshot.".to_string()));
    } else {
        // Fase 3 — rollback não se aplica ao modo Isolado
        tracker.skip(
            3,
            Some(
                "Modo Isolado: cada conta tem a sua própria pasta de dados; não é criada cópia de rollback."
                    .to_string(),
            ),
        );

        // Fase 4 — A aplicar snapshot (materializar ou manter dados vivos) + credenciais
        tracker.start(4, Some("A preparar a pasta de dados isolada do perfil…".to_string()));
        let apply_res: AppResult<String> = (|| {
            let existing = if data_dir.is_dir() {
                collect_managed(&data_state, &filter)?.len() as u64
            } else {
                0
            };
            let mut detail;
            if let Some(m) = manifest.as_mut() {
                if existing == 0 {
                    let (files, bytes) = apply_manifest_to_live_dir(
                        &vault,
                        &profile.id,
                        Some(m),
                        key.as_ref(),
                        &data_dir,
                        "data",
                        &filter,
                    )?;
                    bytes_moved = bytes_moved.saturating_add(bytes);
                    let (sig, sha) = refresh_manifest_signature_from_sources(
                        &vault,
                        &profile.id,
                        m,
                        &[data_state.clone()],
                        &filter,
                    )?;
                    let mut info = info_from_manifest(m, profile.snapshot.as_ref());
                    info.source_signature = sig;
                    info.manifest_sha256 = sha;
                    store_profile_snapshot(engine, &target.id, &profile.id, &info, false)?;
                    detail = format!(
                        "Snapshot materializado na pasta isolada ({} ficheiro(s), {}).",
                        files,
                        format_bytes(bytes)
                    );
                } else {
                    let outcome = capture_profile_live(&vault, &target, &profile.id, &filter, key.as_ref(), false)?;
                    bytes_moved = bytes_moved.saturating_add(outcome.bytes_copied);
                    store_profile_snapshot(engine, &target.id, &profile.id, &outcome.info, false)?;
                    detail = format!(
                        "Dados vivos do perfil mantidos e snapshot sincronizado ({} ficheiro(s), {}).",
                        outcome.info.file_count,
                        format_bytes(outcome.info.total_bytes)
                    );
                    manifest = Some(outcome.manifest.clone());
                }
            } else {
                fs::create_dir_all(&data_dir)?;
                if existing > 0 {
                    detail = format!(
                        "Dados vivos do perfil mantidos ({} ficheiro(s)); conta ainda sem snapshot.",
                        existing
                    );
                } else {
                    detail = "Pasta isolada vazia pronta para autenticação.".to_string();
                }
            }
            if !target.credentials.is_empty() {
                let (backup, _) = wincred::build_credential_snapshot(&target.credentials)?;
                let target_creds = snapshot::read_credentials_snapshot(&vault, &profile.id)?;
                if let Err(e) = wincred::apply_credential_snapshot(&target.credentials, target_creds.as_deref()) {
                    let _ = wincred::apply_credential_snapshot(&target.credentials, Some(backup.as_slice()));
                    return Err(e);
                }
                cred_backup = Some(backup);
                creds_touched = true;
                detail.push_str(" Credenciais do sistema sincronizadas.");
            }
            Ok(detail)
        })();
        match apply_res {
            Ok(detail) => tracker.done(4, Some(detail)),
            Err(e) => {
                restore_isolated_creds(&target, &cred_backup);
                return Err(fail_stage(engine, &base, &mut tracker, 4, e));
            }
        }

        // Fase 5 — A verificar SHA-256
        if let Some(m) = &manifest {
            tracker.start(5, Some("A verificar a integridade SHA-256 dos dados isolados…".to_string()));
            let verify_res = transaction_like_verify(&m.roots, &data_state, &filter);
            match verify_res {
                Ok((files, bytes)) => tracker.done(
                    5,
                    Some(format!(
                        "Integridade confirmada: {} ficheiro(s), {}.",
                        files,
                        format_bytes(bytes)
                    )),
                ),
                Err(e) => {
                    restore_isolated_creds(&target, &cred_backup);
                    return Err(fail_stage(engine, &base, &mut tracker, 5, e));
                }
            }
        } else {
            tracker.skip(5, Some("Sem snapshot definido; nada a verificar.".to_string()));
        }
    }

    // Fase 6 — A relançar cliente
    tracker.start(6, Some("A lançar o cliente em modo isolado…".to_string()));
    let should_launch = relaunch && target.relaunch_after_swap;
    let mut skip_reason: Option<String> = None;
    let mut spawned_pid: Option<u32> = None;
    if !should_launch {
        skip_reason = Some("Relançamento desativado para esta operação.".to_string());
    } else {
        match spawn_for_profile(&vault, &target, Some(&profile), true) {
            Ok(pid) => spawned_pid = Some(pid),
            Err(e) => {
                if creds_touched {
                    restore_isolated_creds(&target, &cred_backup);
                }
                return Err(fail_stage(engine, &base, &mut tracker, 6, e));
            }
        }
    }

    // Finalizar configuração: a conta ativa é registada mesmo quando o
    // relançamento está desativado (a troca de dados já foi aplicada e verificada).
    let target_id = target.id.clone();
    let profile_id = profile.id.clone();
    let fin = engine.mutate_config(move |cfg| {
        let t = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id)
            .ok_or_else(|| AppError::not_found("Target"))?;
        let p = t
            .profile_mut(&profile_id)
            .ok_or_else(|| AppError::not_found("Perfil"))?;
        p.last_used_at = Some(crate::engine::now_iso());
        p.updated_at = crate::engine::now_iso();
        t.active_profile_id = Some(profile_id.clone());
        Ok(())
    });
    if let Err(e) = fin {
        if let Some(pid) = spawned_pid {
            let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
        }
        if creds_touched {
            restore_isolated_creds(&target, &cred_backup);
        }
        return Err(fail_stage(engine, &base, &mut tracker, 6, e));
    }
    match skip_reason {
        Some(reason) => tracker.skip(6, Some(reason)),
        None => tracker.done(
            6,
            Some(format!(
                "Cliente lançado em modo isolado (PID {}).",
                spawned_pid.unwrap_or_default()
            )),
        ),
    }

    let message = if same_as_active {
        if should_launch {
            format!(
                "Conta '{}' já estava ativa em modo isolado; snapshot atualizado e cliente relançado.",
                profile.alias
            )
        } else {
            format!(
                "Conta '{}' já estava ativa em modo isolado; snapshot atualizado.",
                profile.alias
            )
        }
    } else {
        format!("Conta '{}' ativada em modo isolado.", profile.alias)
    };
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(&base, &tracker, OperationStatus::Success, message, None, false, None, bytes_moved);
    Ok(record)
}

fn transaction_like_verify(
    roots: &[crate::snapshot::ManifestRoot],
    source: &StatePath,
    filter: &PathFilter,
) -> AppResult<(u64, u64)> {
    crate::transaction::verify_state_against_sources(roots, std::slice::from_ref(source), filter)
}

// ---------------------------------------------------------------------------
// Lançamento em paralelo (Isolado + allow_parallel)
// ---------------------------------------------------------------------------

pub fn launch_parallel(
    engine: &Engine,
    profile_id: &str,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    launch_isolated(engine, profile_id, true, emit)
}

/// Lançamento em modo Isolado. `parallel = true` corresponde a "Lançar em
/// paralelo" (não altera a conta ativa, exceto se ainda não existir nenhuma);
/// `parallel = false` corresponde ao lançamento normal de um perfil ("Lançar"),
/// que passa a ser a conta ativa.
fn launch_isolated(
    engine: &Engine,
    profile_id: &str,
    parallel: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg0 = engine.config_snapshot();
    let target0 = cfg0
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    if target0.mode != SwapMode::Isolated {
        return Err(AppError::invalid(if parallel {
            "O lançamento em paralelo só está disponível no modo Isolado."
        } else {
            "O lançamento direto de perfis só está disponível no modo Isolado."
        }));
    }
    if parallel && !target0.isolated.allow_parallel {
        return Err(AppError::invalid(
            "O lançamento em paralelo não está ativado nas Definições do modo Isolado.",
        ));
    }
    let profile = Engine::profile_from_target(&target0, profile_id)?;

    let op_id = uuid::Uuid::new_v4().to_string();
    let kind = if parallel { "launch_parallel" } else { "launch" };
    let title = if parallel {
        format!("Lançar em paralelo: {}", profile.alias)
    } else {
        format!("Lançar {}", profile.alias)
    };
    // Se ainda não existe conta ativa, o primeiro lançamento passa a ser o ativo.
    let make_active = !parallel || target0.active_profile_id.is_none();
    let base = RecordBase::new(&op_id, kind, &title, &target0, target0.active_profile(), Some(&profile));
    let _guard = engine.begin_op(kind, &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, kind, &title, PARALLEL_PLAN, emit);
    tracker.initial();

    let vault = PathBuf::from(&cfg0.vault_path);
    let target = target0;
    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };

    // Fase 0 — verificar
    tracker.start(0, Some("A verificar o perfil e o executável…".to_string()));
    let ctx_res: AppResult<(Option<VaultKey>, Option<SnapshotManifest>)> = (|| {
        let key = engine.unlocked_key()?;
        process::isolated_templates_valid(&target.isolated).map_err(AppError::invalid)?;
        let exe = target.executable_path.trim();
        if exe.is_empty() || !Path::new(exe).is_file() {
            return Err(AppError::new(
                "executable_missing",
                "O executável do WorkBuddy não está configurado ou não existe. Defina-o nas Definições.",
            ));
        }
        let manifest = snapshot::read_manifest(&vault, &profile.id)?;
        match &manifest {
            Some(m) => {
                snapshot::validate_manifest(m)?;
                ensure_isolated_shape(m)?;
                if profile.snapshot.is_none() {
                    return Err(AppError::new("corrupt_snapshot", "Snapshot sem metadados na configuração. Recapture a conta."));
                }
            }
            None => {
                if profile.snapshot.is_some() {
                    return Err(AppError::new("corrupt_snapshot", "Manifesto do snapshot em falta. Recapture a conta."));
                }
            }
        }
        let data = snapshot::isolated_data_dir(&vault, &profile.id);
        let matched = process::detect_target_processes(&target);
        let running = process::profile_running_pids(&matched, &data);
        if !running.is_empty() {
            return Err(AppError::new(
                "already_running",
                format!(
                    "A conta '{}' já está em execução em modo isolado (PID {}).",
                    profile.alias,
                    running.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")
                ),
            ));
        }
        Ok((key, manifest))
    })();
    let (key, mut manifest) = match ctx_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    tracker.done(0, Some("Perfil pronto para lançamento em paralelo.".to_string()));

    // Fase 1 — preparar dados isolados
    tracker.start(1, Some("A preparar a pasta de dados isolada…".to_string()));
    let data_state = isolated_data_state(&vault, &profile.id);
    let data_dir = PathBuf::from(&data_state.path);
    let prepare_res: AppResult<String> = (|| {
        fs::create_dir_all(&data_dir)?;
        let existing = collect_managed(&data_state, &filter)?.len() as u64;
        if let Some(m) = manifest.as_mut() {
            if existing == 0 {
                let (files, bytes) = apply_manifest_to_live_dir(
                    &vault,
                    &profile.id,
                    Some(m),
                    key.as_ref(),
                    &data_dir,
                    "data",
                    &filter,
                )?;
                let (sig, sha) = refresh_manifest_signature_from_sources(
                    &vault,
                    &profile.id,
                    m,
                    &[data_state.clone()],
                    &filter,
                )?;
                let mut info = info_from_manifest(m, profile.snapshot.as_ref());
                info.source_signature = sig;
                info.manifest_sha256 = sha;
                store_profile_snapshot(engine, &target.id, &profile.id, &info, false)?;
                Ok(format!(
                    "Snapshot materializado na pasta isolada ({} ficheiro(s), {}).",
                    files,
                    format_bytes(bytes)
                ))
            } else {
                Ok(format!(
                    "Dados vivos existentes do perfil mantidos ({} ficheiro(s)).",
                    existing
                ))
            }
        } else if existing > 0 {
            Ok(format!(
                "Dados vivos existentes do perfil mantidos ({} ficheiro(s)); conta ainda sem snapshot.",
                existing
            ))
        } else {
            Ok("Pasta isolada vazia pronta para autenticação.".to_string())
        }
    })();
    match prepare_res {
        Ok(detail) => tracker.done(1, Some(detail)),
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
    }

    // Fase 2 — lançar
    tracker.start(2, Some("A lançar o cliente em modo isolado…".to_string()));
    let pid = match spawn_for_profile(&vault, &target, Some(&profile), true) {
        Ok(pid) => pid,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
    };
    let target_id = target.id.clone();
    let profile_id_owned = profile.id.clone();
    let fin = engine.mutate_config(move |cfg| {
        let t = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id)
            .ok_or_else(|| AppError::not_found("Target"))?;
        let p = t
            .profile_mut(&profile_id_owned)
            .ok_or_else(|| AppError::not_found("Perfil"))?;
        p.last_used_at = Some(crate::engine::now_iso());
        p.updated_at = crate::engine::now_iso();
        if make_active {
            t.active_profile_id = Some(profile_id_owned.clone());
        }
        Ok(())
    });
    if let Err(e) = fin {
        let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
        return Err(fail_stage(engine, &base, &mut tracker, 2, e));
    }
    tracker.done(2, Some(format!("Cliente lançado em modo isolado (PID {pid}).")));

    let message = if parallel {
        format!(
            "'{}' lançado em paralelo em modo isolado (PID {}).",
            profile.alias, pid
        )
    } else {
        format!(
            "Conta '{}' lançada em modo isolado (PID {}).",
            profile.alias, pid
        )
    };
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(&base, &tracker, OperationStatus::Success, message, None, false, None, 0);
    Ok(record)
}

// ---------------------------------------------------------------------------
// Lançar cliente da conta ativa (sem trocar estado)
// ---------------------------------------------------------------------------

pub fn launch_profile(
    engine: &Engine,
    profile_id: &str,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let target = cfg
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let profile = Engine::profile_from_target(&target, profile_id)?;
    if target.mode == SwapMode::Isolated {
        return launch_isolated(engine, profile_id, false, emit);
    }
    let vault = PathBuf::from(&cfg.vault_path);
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = format!("Lançar {}", profile.alias);
    let base = RecordBase::new(&op_id, "launch", &title, &target, target.active_profile(), Some(&profile));
    let _guard = engine.begin_op("launch", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "launch", &title, LAUNCH_PLAN, emit);
    tracker.initial();

    tracker.start(0, Some("A verificar o estado do cliente…".to_string()));
    let verify_res: AppResult<()> = (|| {
        if target.mode == SwapMode::Junction && !target.junction.active {
            return Err(AppError::new(
                "junction_not_active",
                "O modo Junction está selecionado mas não está ativado. Ative-o nas Definições ou mude para outro modo.",
            ));
        }
        if target.active_profile_id.as_deref() != Some(profile.id.as_str()) {
            return Err(AppError::new(
                "profile_not_active",
                "Só a conta ativa pode ser lançada diretamente. Use 'Trocar agora' para mudar de conta.",
            ));
        }
        let exe = target.executable_path.trim();
        if exe.is_empty() || !Path::new(exe).is_file() {
            return Err(AppError::new(
                "executable_missing",
                "O executável do WorkBuddy não está configurado ou não existe. Defina-o nas Definições.",
            ));
        }
        let matched = process::detect_target_processes(&target);
        if !matched.is_empty() {
            return Err(AppError::new(
                "already_running",
                format!("O cliente já está em execução ({} processo(s)).", matched.len()),
            ));
        }
        Ok(())
    })();
    if let Err(e) = verify_res {
        return Err(fail_stage(engine, &base, &mut tracker, 0, e));
    }
    tracker.done(0, Some("Cliente fechado; pronto a lançar.".to_string()));

    tracker.start(1, Some("A lançar o cliente…".to_string()));
    let pid = match spawn_for_profile(&vault, &target, Some(&profile), false) {
        Ok(pid) => pid,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
    };
    let target_id = target.id.clone();
    let pid_profile = profile.id.clone();
    let fin = engine.mutate_config(move |cfg| {
        if let Some(t) = cfg.targets.iter_mut().find(|t| t.id == target_id) {
            if let Some(p) = t.profile_mut(&pid_profile) {
                p.last_used_at = Some(crate::engine::now_iso());
                p.updated_at = crate::engine::now_iso();
            }
        }
        Ok(())
    });
    if let Err(e) = fin {
        let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
        return Err(fail_stage(engine, &base, &mut tracker, 1, e));
    }
    tracker.done(1, Some(format!("Cliente lançado (PID {pid}).")));

    let message = format!("Cliente lançado para a conta '{}' (PID {}).", profile.alias, pid);
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(&base, &tracker, OperationStatus::Success, message, None, false, None, 0);
    Ok(record)
}
