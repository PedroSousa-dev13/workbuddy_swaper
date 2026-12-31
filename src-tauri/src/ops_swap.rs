//! Troca de conta em modo Swap Atómico (7 fases) e restauração de rollback.

use crate::crypto::VaultKey;
use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::PathFilter;
use crate::models::*;
use crate::ops_helpers::*;
use crate::process;
use crate::progress::ProgressTracker;
use crate::snapshot::{self, SnapshotManifest};
use crate::transaction::{self, RollbackMeta};
use crate::wincred;
use std::path::{Path, PathBuf};

/// Ponto de entrada da troca de conta. Encaminha para o pipeline do modo configurado.
pub fn swap_now(
    engine: &Engine,
    profile_id: &str,
    force_kill: bool,
    relaunch: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let target = cfg
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let profile = Engine::profile_from_target(&target, profile_id)?;
    match target.mode {
        SwapMode::SnapshotSwap => swap_snapshot_impl(engine, target, profile, force_kill, relaunch, emit),
        SwapMode::Isolated => crate::ops_isolated::swap_isolated_impl(engine, target, profile, force_kill, relaunch, emit),
        SwapMode::Junction => crate::ops_junction::swap_junction_impl(engine, target, profile, force_kill, relaunch, emit),
    }
}

struct SnapshotVerifyCtx {
    key: Option<VaultKey>,
    manifest: Option<SnapshotManifest>,
    matched: Vec<process::MatchedProcess>,
}

#[allow(clippy::too_many_arguments)]
fn abort_snapshot_swap(
    engine: &Engine,
    vault: &Path,
    target: &TargetConfig,
    filter: &PathFilter,
    key: Option<&VaultKey>,
    rollback: &RollbackMeta,
    prev_active: Option<String>,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    err: AppError,
    spawned_pid: Option<u32>,
    client_was_running: bool,
    bytes_moved: u64,
) -> AppError {
    tracker.fail(stage, err.message.clone());
    if let Some(pid) = spawned_pid {
        let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
    }
    let revert = revert_snapshot_state(engine, vault, target, filter, key, rollback, prev_active);
    match revert {
        Ok(()) => {
            if client_was_running && target.relaunch_after_swap {
                let cfg = engine.config_snapshot();
                let active = cfg.active_target().and_then(|t| t.active_profile().cloned());
                let _ = spawn_for_profile(vault, target, active.as_ref(), false);
            }
            let message = format!(
                "{} O estado anterior foi restaurado automaticamente (rollback {}).",
                err.message, rollback.id
            );
            fail_rolled_back(
                engine,
                base,
                tracker,
                stage,
                &err,
                message,
                Some(rollback.id.clone()),
                bytes_moved,
            )
        }
        Err(revert_err) => {
            let message = format!(
                "{} Falhou também o rollback automático: {}. O backup permanece em '{}' para restauro manual.",
                err.message,
                revert_err.message,
                rollback.id
            );
            tracker.fail(stage, message.clone());
            engine.finish_record(
                base,
                tracker,
                OperationStatus::Error,
                message.clone(),
                Some(err.code.clone()),
                false,
                Some(rollback.id.clone()),
                bytes_moved,
            );
            AppError::new(err.code.clone(), message)
        }
    }
}

fn finalize_snapshot_swap(
    engine: &Engine,
    vault: &Path,
    target: &TargetConfig,
    profile: &Profile,
    manifest: &mut Option<SnapshotManifest>,
    state_sig: Option<String>,
) -> AppResult<()> {
    let mut updated_info = profile.snapshot.clone();
    if let Some(m) = manifest.as_mut() {
        let sig = state_sig.ok_or_else(|| AppError::new("internal_error", "Assinatura do estado em falta."))?;
        let (sig, sha) = rewrite_manifest_signature(vault, &profile.id, m, sig)?;
        let mut info = info_from_manifest(m, updated_info.as_ref());
        info.source_signature = sig;
        info.manifest_sha256 = sha;
        updated_info = Some(info);
    }
    let target_id = target.id.clone();
    let profile_id = profile.id.clone();
    engine.mutate_config(move |cfg| {
        let t = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id)
            .ok_or_else(|| AppError::not_found("Target"))?;
        let p = t
            .profile_mut(&profile_id)
            .ok_or_else(|| AppError::not_found("Perfil"))?;
        p.snapshot = updated_info.clone();
        p.last_used_at = Some(crate::engine::now_iso());
        p.updated_at = crate::engine::now_iso();
        t.active_profile_id = Some(profile_id.clone());
        Ok(())
    })?;
    Ok(())
}

fn swap_snapshot_impl(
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
    tracker.start(0, Some("A verificar o estado do cliente e do cofre…".to_string()));
    let ctx_res: AppResult<SnapshotVerifyCtx> = (|| {
        let key = engine.unlocked_key()?;
        let manifest = snapshot::read_manifest(&vault, &profile.id)?;
        match &manifest {
            Some(m) => {
                snapshot::validate_manifest(m)?;
                transaction::roots_match_target(&m.roots, &target).map_err(|msg| {
                    AppError::new(
                        "state_paths_changed",
                        format!(
                            "{msg} Recapture os perfis ou reponha as pastas de estado originais antes de trocar."
                        ),
                    )
                })?;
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
        Ok(SnapshotVerifyCtx { key, manifest, matched })
    })();
    let SnapshotVerifyCtx { key, mut manifest, matched } = match ctx_res {
        Ok(c) => c,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    let client_was_running = !matched.is_empty();
    if matched.is_empty() {
        if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
            return Err(fail_stage(engine, &base, &mut tracker, 0, e));
        }
        tracker.done(0, Some("Cliente fechado; ficheiros de estado acessíveis.".to_string()));
    } else {
        tracker.done(
            0,
            Some(format!("{} processo(s) do cliente em execução.", matched.len())),
        );
    }

    // Fase 1 — A fechar cliente
    if matched.is_empty() {
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(&target, force_kill) {
            Ok(out) => {
                if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
                    return Err(fail_stage(engine, &base, &mut tracker, 1, e));
                }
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

    let active = target.active_profile().cloned();
    let same_as_active = active
        .as_ref()
        .map(|a| a.id == profile.id)
        .unwrap_or(false);
    let mut bytes_moved = 0u64;

    // Fase 2 — A guardar conta atual (auto-save)
    if let Some(active_profile) = &active {
        if active_profile.awaiting_auth {
            let detail = if same_as_active {
                "A conta ativa está por autenticar; nada a guardar.".to_string()
            } else {
                format!(
                    "A conta ativa '{}' está por autenticar e não é guardada automaticamente.",
                    active_profile.alias
                )
            };
            tracker.skip(2, Some(detail));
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
    } else {
        tracker.skip(2, Some("Não existe conta ativa para guardar.".to_string()));
    }

    let mut state_sig: Option<String> = None;
    let mut rollback_meta_opt: Option<RollbackMeta> = None;
    let mut spawned_pid: Option<u32> = None;
    let mut skip_reason: Option<String> = None;

    if same_as_active {
        tracker.skip(3, Some("Conta já ativa; não é necessário criar rollback.".to_string()));
        tracker.skip(4, Some("Conta já ativa; nada a aplicar.".to_string()));
        tracker.skip(5, Some("Conta já ativa; o estado já corresponde ao snapshot.".to_string()));
    } else {
        // Fase 3 — A criar rollback
        tracker.start(3, Some("A criar cópia de rollback do estado atual…".to_string()));
        let rollback_meta: RollbackMeta = match (|| -> AppResult<RollbackMeta> {
            let cred_backup: Option<Vec<u8>> = if target.credentials.is_empty() {
                None
            } else {
                let (bytes, _) = wincred::build_credential_snapshot(&target.credentials)?;
                Some(bytes)
            };
            transaction::create_rollback(
                &vault,
                &op_id,
                &target,
                &filter,
                active.as_ref().map(|p| p.id.clone()),
                active.as_ref().map(|p| p.alias.clone()),
                Some(profile.id.clone()),
                Some(profile.alias.clone()),
                key.as_ref(),
                cred_backup.as_deref(),
            )
        })() {
            Ok(m) => m,
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 3, e)),
        };
        bytes_moved = bytes_moved.saturating_add(rollback_meta.bytes);
        tracker.done(
            3,
            Some(format!(
                "Rollback {} criado ({} ficheiro(s), {}).",
                rollback_meta.id,
                rollback_meta.file_count,
                format_bytes(rollback_meta.bytes)
            )),
        );
        rollback_meta_opt = Some(rollback_meta);

        // Fase 4 — A aplicar snapshot (+ credenciais do sistema)
        tracker.start(4, Some("A preparar a aplicação do snapshot…".to_string()));
        let apply_res: AppResult<(u64, u64)> = (|| {
            let counts = if let Some(m) = &manifest {
                let staged = transaction::stage_apply_snapshot(&vault, &profile.id, m, &target, &filter, key.as_ref())?;
                let counts = (staged.files_to_apply, staged.bytes_to_apply);
                staged.commit()?;
                counts
            } else {
                apply_empty_state(&target, &filter)?
            };
            if !target.credentials.is_empty() {
                let cred_bytes = snapshot::read_credentials_snapshot(&vault, &profile.id)?;
                wincred::apply_credential_snapshot(&target.credentials, cred_bytes.as_deref())?;
            }
            Ok(counts)
        })();
        match apply_res {
            Ok((files, bytes)) => {
                bytes_moved = bytes_moved.saturating_add(bytes);
                let detail = if manifest.is_some() {
                    let mut d = format!(
                        "Snapshot aplicado ({} ficheiro(s), {}).",
                        files,
                        format_bytes(bytes)
                    );
                    if !target.credentials.is_empty() {
                        d.push_str(" Credenciais do sistema sincronizadas.");
                    }
                    d
                } else {
                    "Estado limpo para autenticação da nova conta.".to_string()
                };
                tracker.done(4, Some(detail));
            }
            Err(e) => {
                return Err(abort_snapshot_swap(
                    engine,
                    &vault,
                    &target,
                    &filter,
                    key.as_ref(),
                    rollback_meta_opt.as_ref().expect("rollback criado"),
                    active.as_ref().map(|p| p.id.clone()),
                    &base,
                    &mut tracker,
                    4,
                    e,
                    None,
                    client_was_running,
                    bytes_moved,
                ));
            }
        }

        // Fase 5 — A verificar SHA-256
        tracker.start(5, Some("A verificar a integridade SHA-256 do estado aplicado…".to_string()));
        let expected_roots = manifest.as_ref().map(|m| m.roots.clone()).unwrap_or_default();
        let verify_res: AppResult<(u64, u64, String)> = (|| {
            let (files, bytes) = transaction::verify_state_against_roots(&expected_roots, &target, &filter)?;
            let sig = transaction::current_state_signature(&target, &filter)?;
            Ok((files, bytes, sig))
        })();
        match verify_res {
            Ok((files, bytes, sig)) => {
                state_sig = Some(sig);
                tracker.done(
                    5,
                    Some(format!(
                        "Integridade confirmada: {} ficheiro(s), {}.",
                        files,
                        format_bytes(bytes)
                    )),
                );
            }
            Err(e) => {
                return Err(abort_snapshot_swap(
                    engine,
                    &vault,
                    &target,
                    &filter,
                    key.as_ref(),
                    rollback_meta_opt.as_ref().expect("rollback criado"),
                    active.as_ref().map(|p| p.id.clone()),
                    &base,
                    &mut tracker,
                    5,
                    e,
                    None,
                    client_was_running,
                    bytes_moved,
                ));
            }
        }
    }

    // Fase 6 — A relançar cliente
    tracker.start(6, Some("A relançar o cliente…".to_string()));
    let should_launch = relaunch && target.relaunch_after_swap;
    if !should_launch {
        skip_reason = Some("Relançamento desativado para esta operação.".to_string());
    } else if target.executable_path.trim().is_empty() {
        skip_reason = Some("Executável não configurado; relançamento ignorado.".to_string());
    }
    if skip_reason.is_none() {
        match spawn_for_profile(&vault, &target, Some(&profile), false) {
            Ok(pid) => spawned_pid = Some(pid),
            Err(e) => {
                if let Some(meta) = &rollback_meta_opt {
                    return Err(abort_snapshot_swap(
                        engine,
                        &vault,
                        &target,
                        &filter,
                        key.as_ref(),
                        meta,
                        active.as_ref().map(|p| p.id.clone()),
                        &base,
                        &mut tracker,
                        6,
                        e,
                        None,
                        client_was_running,
                        bytes_moved,
                    ));
                }
                return Err(fail_stage(engine, &base, &mut tracker, 6, e));
            }
        }
    }
    match finalize_snapshot_swap(engine, &vault, &target, &profile, &mut manifest, state_sig) {
        Ok(()) => {
            if let Some(reason) = skip_reason {
                tracker.skip(6, Some(reason));
            } else {
                tracker.done(
                    6,
                    Some(format!(
                        "Cliente relançado (PID {}).",
                        spawned_pid.unwrap_or_default()
                    )),
                );
            }
        }
        Err(e) => {
            if let Some(meta) = &rollback_meta_opt {
                return Err(abort_snapshot_swap(
                    engine,
                    &vault,
                    &target,
                    &filter,
                    key.as_ref(),
                    meta,
                    active.as_ref().map(|p| p.id.clone()),
                    &base,
                    &mut tracker,
                    6,
                    e,
                    spawned_pid,
                    client_was_running,
                    bytes_moved,
                ));
            }
            return Err(fail_stage(engine, &base, &mut tracker, 6, e));
        }
    }

    let rollback_created = rollback_meta_opt.is_some();
    if rollback_created {
        transaction::prune_rollbacks(&vault, cfg.settings.max_rollbacks, &op_id);
    }

    let message = if same_as_active {
        format!(
            "Conta '{}' já estava ativa; snapshot atualizado e cliente relançado.",
            profile.alias
        )
    } else if manifest.is_some() {
        format!("Conta '{}' ativada com sucesso.", profile.alias)
    } else {
        format!(
            "Conta '{}' preparada para autenticação (estado limpo).",
            profile.alias
        )
    };
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(
        &base,
        &tracker,
        OperationStatus::Success,
        message,
        None,
        false,
        if rollback_created { Some(op_id.clone()) } else { None },
        bytes_moved,
    );
    Ok(record)
}

// ---------------------------------------------------------------------------
// Restaurar rollback
// ---------------------------------------------------------------------------

pub fn restore_rollback(
    engine: &Engine,
    rollback_id: Option<&str>,
    force_kill: bool,
    relaunch: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let vault = PathBuf::from(&cfg.vault_path);
    let meta: RollbackMeta = match rollback_id {
        Some(id) => transaction::read_rollback_meta(&vault, id)?,
        None => {
            let mut metas = transaction::list_rollback_metas(&vault);
            metas.retain(|m| m.restored_at.is_none());
            metas
                .into_iter()
                .next()
                .ok_or_else(|| AppError::not_found("Rollback disponível para restaurar"))?
        }
    };
    let target = cfg
        .target(&meta.target_id)
        .cloned()
        .ok_or_else(|| AppError::new("not_found", "O target deste rollback já não existe na configuração."))?;
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = format!("Restaurar rollback de {}", meta.created_at);
    let from_profile = meta
        .from_profile_id
        .as_deref()
        .and_then(|id| target.profile(id))
        .cloned();
    let base = RecordBase::new(&op_id, "rollback", &title, &target, from_profile.as_ref(), None);
    let _guard = engine.begin_op("rollback", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "rollback", &title, ROLLBACK_PLAN, emit);
    tracker.initial();
    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };

    // Fase 0 — verificação
    tracker.start(0, Some("A validar o rollback e a configuração atual…".to_string()));
    let verify_res: AppResult<(Option<VaultKey>, Vec<process::MatchedProcess>)> = (|| {
        if let Some(ts) = &meta.restored_at {
            return Err(AppError::new(
                "rollback_already_restored",
                format!("Este rollback já foi restaurado em {ts}."),
            ));
        }
        if target.mode != SwapMode::SnapshotSwap {
            return Err(AppError::new(
                "rollback_mode_conflict",
                "O target não está em modo Swap Atómico. Mude para Swap Atómico (e desfaça Junction, se ativa) antes de restaurar.",
            ));
        }
        transaction::roots_match_target(&meta.roots, &target).map_err(|msg| {
            AppError::new(
                "state_paths_changed",
                format!("{msg} Não é possível restaurar este rollback com a configuração atual."),
            )
        })?;
        let key = engine.unlocked_key()?;
        let matched = process::detect_target_processes(&target);
        Ok((key, matched))
    })();
    let (key, matched) = match verify_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    if matched.is_empty() {
        if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
            return Err(fail_stage(engine, &base, &mut tracker, 0, e));
        }
        tracker.done(0, Some("Cliente fechado; ficheiros de estado acessíveis.".to_string()));
    } else {
        tracker.done(0, Some(format!("{} processo(s) do cliente em execução.", matched.len())));
    }

    // Fase 1 — fechar cliente
    if matched.is_empty() {
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(&target, force_kill) {
            Ok(out) => {
                if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
                    return Err(fail_stage(engine, &base, &mut tracker, 1, e));
                }
                tracker.done(
                    1,
                    Some(format!("Cliente fechado ({} processo(s)).", out.pids.len())),
                );
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
        }
    }

    // Fase 2 — verificar backup
    tracker.start(2, Some("A verificar a integridade do backup de rollback…".to_string()));
    let mut bytes_moved = 0u64;
    let cred_restore: Option<Vec<u8>> = match (|| -> AppResult<Option<Vec<u8>>> {
        let (_files, bytes) = transaction::verify_rollback_backup(&vault, &meta, key.as_ref())?;
        bytes_moved = bytes;
        if !target.credentials.is_empty() && meta.has_credentials {
            let creds = transaction::rollback_credentials_bytes(&vault, &meta.id)?.ok_or_else(|| {
                AppError::new("rollback_corrupt", "Backup de credenciais do rollback em falta.")
            })?;
            Ok(Some(creds))
        } else {
            Ok(None)
        }
    })() {
        Ok(c) => c,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
    };
    tracker.done(
        2,
        Some(format!(
            "Backup verificado: {} ficheiro(s), {}.",
            meta.file_count,
            format_bytes(meta.bytes)
        )),
    );

    // Fase 3 — restaurar estado + credenciais
    tracker.start(3, Some("A restaurar o estado anterior a partir do backup…".to_string()));
    let apply_res: AppResult<()> = (|| {
        let staged = transaction::stage_restore_rollback(&vault, &meta, &target, &filter, key.as_ref())?;
        staged.commit()?;
        if let Some(bytes) = &cred_restore {
            wincred::apply_credential_snapshot(&target.credentials, Some(bytes.as_slice()))?;
        }
        Ok(())
    })();
    if let Err(e) = apply_res {
        return Err(fail_stage(engine, &base, &mut tracker, 3, e));
    }
    tracker.done(3, Some("Ficheiros e credenciais do rollback aplicados.".to_string()));

    // Fase 4 — verificar SHA-256
    tracker.start(4, Some("A verificar a integridade do estado restaurado…".to_string()));
    let state_sig_res: AppResult<(u64, u64, String)> = (|| {
        let (files, bytes) = transaction::verify_state_against_roots(&meta.roots, &target, &filter)?;
        let sig = transaction::current_state_signature(&target, &filter)?;
        Ok((files, bytes, sig))
    })();
    let state_sig = match state_sig_res {
        Ok((files, bytes, sig)) => {
            tracker.done(
                4,
                Some(format!(
                    "Integridade confirmada: {} ficheiro(s), {}.",
                    files,
                    format_bytes(bytes)
                )),
            );
            sig
        }
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 4, e)),
    };

    // Fase 5 — configuração e metadados do rollback
    tracker.start(5, Some("A atualizar a conta ativa e o registo do rollback…".to_string()));
    let cfg_res: AppResult<()> = (|| {
        let target_id = target.id.clone();
        let from_id = meta
            .from_profile_id
            .clone()
            .filter(|id| target.profile(id).is_some());
        // Atualizar assinatura do perfil restaurado para evitar divergência falsa.
        if let Some(from_id) = &from_id {
            if let Some(mut m) = snapshot::read_manifest(&vault, from_id)? {
                if transaction::roots_match_target(&m.roots, &target).is_ok() {
                    let (sig, sha) = rewrite_manifest_signature(&vault, from_id, &mut m, state_sig.clone())?;
                    let mut info = info_from_manifest(&m, target.profile(from_id).and_then(|p| p.snapshot.as_ref()));
                    info.source_signature = sig;
                    info.manifest_sha256 = sha;
                    store_profile_snapshot(engine, &target.id, from_id, &info, false)?;
                }
            }
        }
        engine.mutate_config(move |cfg| {
            if let Some(t) = cfg.targets.iter_mut().find(|t| t.id == target_id) {
                t.active_profile_id = from_id.clone();
            }
            Ok(())
        })?;
        let mut updated_meta = meta.clone();
        updated_meta.restored_at = Some(crate::engine::now_iso());
        transaction::write_rollback_meta(&vault, &updated_meta)?;
        Ok(())
    })();
    if let Err(e) = cfg_res {
        return Err(fail_stage(engine, &base, &mut tracker, 5, e));
    }
    tracker.done(5, Some("Conta ativa e registo do rollback atualizados.".to_string()));

    // Fase 6 — relançar
    let should_launch = relaunch && cfg.settings.relaunch_after_rollback;
    // Recarregar o perfil restaurado a partir da configuração atualizada.
    let active_profile = engine
        .config_snapshot()
        .target(&target.id)
        .and_then(|t| t.active_profile().cloned());
    if !should_launch {
        tracker.skip(6, Some("Relançamento desativado nas definições.".to_string()));
    } else if target.executable_path.trim().is_empty() {
        tracker.skip(6, Some("Executável não configurado; relançamento ignorado.".to_string()));
    } else {
        tracker.start(6, Some("A relançar o cliente WorkBuddy…".to_string()));
        match spawn_for_profile(&vault, &target, active_profile.as_ref(), false) {
            Ok(pid) => {
                tracker.done(6, Some(format!("Cliente relançado (PID {pid}).")));
            }
            Err(e) => {
                let message = format!(
                    "O estado foi restaurado com sucesso, mas o relançamento do cliente falhou: {}",
                    e.message
                );
                let err = AppError::new(e.code.clone(), message.clone());
                tracker.fail(6, message.clone());
                engine.finish_record(
                    &base,
                    &tracker,
                    OperationStatus::Error,
                    message,
                    Some(e.code.clone()),
                    false,
                    Some(meta.id.clone()),
                    bytes_moved,
                );
                return Err(err);
            }
        }
    }

    let message = format!(
        "Rollback restaurado com sucesso ({} ficheiro(s), {}).",
        meta.file_count,
        format_bytes(meta.bytes)
    );
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(
        &base,
        &tracker,
        OperationStatus::Success,
        message,
        None,
        false,
        Some(meta.id.clone()),
        bytes_moved,
    );
    Ok(record)
}
