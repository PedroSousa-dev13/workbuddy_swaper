//! Nova conta a partir da sessão atual: captura o estado vivo para um novo perfil,
//! ativa-o e relança o cliente.

use crate::crypto::VaultKey;
use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::{collect_managed, PathFilter};
use crate::junction;
use crate::models::*;
use crate::ops_helpers::*;
use crate::process;
use crate::progress::ProgressTracker;
use crate::snapshot;
use std::path::{Path, PathBuf};

struct NewCaptureState {
    prior_links: Vec<Option<PathBuf>>,
    links_changed: bool,
    config_committed: bool,
    new_storage_created: bool,
    spawned_pid: Option<u32>,
}

impl NewCaptureState {
    fn new() -> Self {
        Self {
            prior_links: Vec::new(),
            links_changed: false,
            config_committed: false,
            new_storage_created: false,
            spawned_pid: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn revert_new_capture(
    engine: &Engine,
    target: &TargetConfig,
    vault: &Path,
    state: &NewCaptureState,
    prev_active_id: Option<String>,
    new_profile_id: &str,
) -> Vec<String> {
    let mut errs: Vec<String> = Vec::new();
    let mut links_ok = true;
    if state.links_changed {
        let link_errs = crate::ops_junction::restore_links_public(target, &state.prior_links);
        if !link_errs.is_empty() {
            links_ok = false;
            errs.extend(link_errs);
        }
    }
    if state.config_committed {
        let target_id = target.id.clone();
        let prev = prev_active_id.clone();
        let new_id = new_profile_id.to_string();
        if let Err(e) = engine.mutate_config(move |cfg| {
            if let Some(t) = cfg.targets.iter_mut().find(|t| t.id == target_id) {
                t.profiles.retain(|p| p.id != new_id);
                t.active_profile_id = prev.clone();
            }
            Ok(())
        }) {
            errs.push(format!("configuração: {}", e.message));
        }
    }
    if links_ok {
        remove_profile_dir_best_effort(vault, new_profile_id);
    }
    errs
}

#[allow(clippy::too_many_arguments)]
fn fail_new_capture(
    engine: &Engine,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    err: AppError,
    target: &TargetConfig,
    vault: &Path,
    state: &mut NewCaptureState,
    prev_active_id: Option<String>,
    new_profile_id: &str,
    bytes_moved: u64,
) -> AppError {
    if let Some(pid) = state.spawned_pid {
        let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
        state.spawned_pid = None;
    }
    let errs = revert_new_capture(engine, target, vault, state, prev_active_id, new_profile_id);
    if errs.is_empty() {
        let message = format!(
            "{} O novo perfil foi descartado e o estado anterior foi reposto.",
            err.message
        );
        fail_rolled_back(engine, base, tracker, stage, &err, message, None, bytes_moved)
    } else {
        let message = format!(
            "{} Falhou também a reposição do estado anterior: {}. Verifique as ligações e a configuração.",
            err.message,
            errs.join(" | ")
        );
        tracker.fail(stage, message.clone());
        engine.finish_record(
            base,
            tracker,
            OperationStatus::Error,
            message.clone(),
            Some(err.code.clone()),
            false,
            None,
            bytes_moved,
        );
        AppError::new(err.code, message)
    }
}

fn count_managed_total(sources: &[StatePath], filter: &PathFilter) -> AppResult<u64> {
    let mut total = 0u64;
    for s in sources {
        if Path::new(&s.path).exists() {
            total += collect_managed(s, filter)?.len() as u64;
        }
    }
    Ok(total)
}

pub fn new_profile_from_current(
    engine: &Engine,
    input: CreateProfileInput,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg0 = engine.config_snapshot();
    let target = cfg0
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let vault = PathBuf::from(&cfg0.vault_path);
    let order = target.profiles.iter().map(|p| p.order + 1).max().unwrap_or(0);
    let mut new_profile = build_new_profile(&input, order)?;
    let prev_active = target.active_profile().cloned();
    let prev_active_id = prev_active.as_ref().map(|p| p.id.clone());
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = format!("Nova conta (capturar atual): {}", new_profile.alias);
    let base = RecordBase::new(&op_id, "new_capture", &title, &target, prev_active.as_ref(), Some(&new_profile));
    let _guard = engine.begin_op("new_capture", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "new_capture", &title, NEW_CAPTURE_PLAN, emit);
    tracker.initial();
    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    let mut state = NewCaptureState::new();
    let mut bytes_moved = 0u64;

    // Fase 0 — A verificar processo
    tracker.start(0, Some("A verificar o estado atual do cliente e do cofre…".to_string()));
    let verify_res: AppResult<(Option<VaultKey>, Vec<process::MatchedProcess>)> = (|| {
        let key = engine.unlocked_key()?;
        if target.relaunch_after_swap {
            let exe = target.executable_path.trim();
            if exe.is_empty() || !Path::new(exe).is_file() {
                return Err(AppError::new(
                    "executable_missing",
                    "O executável do WorkBuddy não está configurado ou não existe. Defina-o nas Definições.",
                ));
            }
        }
        let live_sources: Vec<StatePath> = match &target.mode {
            SwapMode::SnapshotSwap => target.state_paths.clone(),
            SwapMode::Isolated => {
                process::isolated_templates_valid(&target.isolated).map_err(AppError::invalid)?;
                let active = prev_active.as_ref().ok_or_else(|| {
                    AppError::new(
                        "no_active_profile",
                        "Não existe conta ativa em modo Isolado para capturar. Ative uma conta ou use 'Conta limpa'.",
                    )
                })?;
                vec![isolated_data_state(&vault, &active.id)]
            }
            SwapMode::Junction => {
                if !target.junction.active {
                    return Err(AppError::new(
                        "junction_not_active",
                        "O modo Junction está selecionado mas não está ativado. Ative-o antes de capturar a sessão atual.",
                    ));
                }
                let active = prev_active.as_ref().ok_or_else(|| {
                    AppError::new("no_active_profile", "Não existe conta ativa no modo Junction.")
                })?;
                let single = target.state_paths.len() == 1;
                for sp in &target.state_paths {
                    let original = Path::new(&sp.path);
                    let expected = snapshot::junction_live_dir(&vault, &active.id, &sp.id, single);
                    if !junction::is_link(original) || !junction::link_points_to(original, &expected) {
                        return Err(AppError::new(
                            "junction_inconsistent",
                            format!(
                                "A ligação '{}' não aponta para o perfil ativo. Reative o modo Junction antes de continuar.",
                                sp.path
                            ),
                        ));
                    }
                }
                junction_live_sources(&vault, &target, &active.id)
            }
        };
        let managed = count_managed_total(&live_sources, &filter)?;
        if managed == 0 {
            return Err(AppError::new(
                "capture_empty",
                "Não existem dados do WorkBuddy para capturar. Inicie sessão no cliente antes de usar 'Capturar sessão atual' ou escolha 'Conta limpa'.",
            ));
        }
        let matched = process::detect_target_processes(&target);
        if matched.is_empty() && target.mode != SwapMode::Isolated {
            process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms)?;
        }
        Ok((key, matched))
    })();
    let (key, matched) = match verify_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    if matched.is_empty() {
        tracker.done(0, Some("Sessão atual verificada; cliente fechado.".to_string()));
    } else {
        tracker.done(
            0,
            Some(format!("Sessão atual verificada; {} processo(s) do cliente em execução.", matched.len())),
        );
    }

    // Fase 1 — A fechar cliente
    if matched.is_empty() {
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(&target, force_kill) {
            Ok(out) => {
                if target.mode != SwapMode::Isolated {
                    if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
                        return Err(fail_stage(engine, &base, &mut tracker, 1, e));
                    }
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

    // Fase 2 — A preparar dados do novo perfil
    tracker.start(2, Some("A preparar os dados do novo perfil…".to_string()));
    let prepare_res: AppResult<String> = (|| match target.mode {
        SwapMode::SnapshotSwap => Ok(
            "O estado vivo será capturado diretamente para o snapshot do novo perfil.".to_string(),
        ),
        SwapMode::Isolated => {
            let active = prev_active
                .as_ref()
                .ok_or_else(|| AppError::new("no_active_profile", "Não existe conta ativa."))?;
            let source = snapshot::isolated_data_dir(&vault, &active.id);
            let dest = snapshot::isolated_data_dir(&vault, &new_profile.id);
            let _ = snapshot::remove_profile_storage(&vault, &new_profile.id);
            state.new_storage_created = true;
            let copied = junction::copy_dir_recursive(&source, &dest)?;
            bytes_moved = bytes_moved.saturating_add(copied);
            Ok(format!(
                "Dados vivos do perfil ativo copiados para a pasta isolada do novo perfil ({}).",
                format_bytes(copied)
            ))
        }
        SwapMode::Junction => {
            let active = prev_active
                .as_ref()
                .ok_or_else(|| AppError::new("no_active_profile", "Não existe conta ativa."))?;
            let single = target.state_paths.len() == 1;
            let mut prior: Vec<Option<PathBuf>> = Vec::new();
            for sp in &target.state_paths {
                let original = Path::new(&sp.path);
                let t = junction::link_target(original).ok_or_else(|| {
                    AppError::new(
                        "junction_inconsistent",
                        format!("A ligação '{}' não pôde ser lida. Reative o modo Junction.", sp.path),
                    )
                })?;
                prior.push(Some(t));
            }
            state.prior_links = prior;
            let _ = snapshot::remove_profile_storage(&vault, &new_profile.id);
            state.new_storage_created = true;
            let mut copied_total = 0u64;
            for sp in &target.state_paths {
                let src = snapshot::junction_live_dir(&vault, &active.id, &sp.id, single);
                let dst = snapshot::junction_live_dir(&vault, &new_profile.id, &sp.id, single);
                copied_total = copied_total.saturating_add(junction::copy_dir_recursive(&src, &dst)?);
            }
            bytes_moved = bytes_moved.saturating_add(copied_total);
            Ok(format!(
                "Dados vivos das pastas ligadas copiados para o novo perfil ({}).",
                format_bytes(copied_total)
            ))
        }
    })();
    match prepare_res {
        Ok(detail) => tracker.done(2, Some(detail)),
        Err(e) => {
            return Err(fail_new_capture(
                engine,
                &base,
                &mut tracker,
                2,
                e,
                &target,
                &vault,
                &mut state,
                prev_active_id.clone(),
                &new_profile.id,
                bytes_moved,
            ))
        }
    }

    // Fase 3 — A capturar snapshot
    tracker.start(3, Some("A capturar o snapshot do novo perfil…".to_string()));
    let capture_res: AppResult<SnapshotInfo> = (|| {
        let roots = build_capture_roots(&vault, &target, &new_profile.id, &target.mode);
        let outcome = do_capture(&vault, &new_profile.id, &target, roots, &filter, key.as_ref(), true)?;
        bytes_moved = bytes_moved.saturating_add(outcome.bytes_copied);
        let info = outcome.info.clone();
        new_profile.snapshot = Some(info.clone());
        new_profile.awaiting_auth = false;
        new_profile.last_used_at = Some(crate::engine::now_iso());
        new_profile.updated_at = crate::engine::now_iso();
        Ok(info)
    })();
    let info = match capture_res {
        Ok(i) => i,
        Err(e) => {
            return Err(fail_new_capture(
                engine,
                &base,
                &mut tracker,
                3,
                e,
                &target,
                &vault,
                &mut state,
                prev_active_id.clone(),
                &new_profile.id,
                bytes_moved,
            ))
        }
    };
    let cred_note = if target.credentials.is_empty() {
        ""
    } else {
        " Credenciais do sistema incluídas."
    };
    tracker.done(
        3,
        Some(format!(
            "Snapshot capturado: {} ficheiro(s), {}.{}",
            info.file_count,
            format_bytes(info.total_bytes),
            cred_note
        )),
    );

    // Fase 4 — A verificar SHA-256
    tracker.start(4, Some("A verificar a integridade SHA-256 do snapshot capturado…".to_string()));
    let verify_res: AppResult<(u64, u64)> = (|| {
        let manifest = snapshot::read_manifest(&vault, &new_profile.id)?
            .ok_or_else(|| AppError::new("snapshot_corrupt", "Manifesto do snapshot em falta."))?;
        snapshot::verify_snapshot(&vault, &new_profile.id, &manifest, key.as_ref())
    })();
    let (files, bytes) = match verify_res {
        Ok(v) => v,
        Err(e) => {
            return Err(fail_new_capture(
                engine,
                &base,
                &mut tracker,
                4,
                e,
                &target,
                &vault,
                &mut state,
                prev_active_id.clone(),
                &new_profile.id,
                bytes_moved,
            ))
        }
    };
    tracker.done(
        4,
        Some(format!(
            "Integridade confirmada: {} ficheiro(s), {}.",
            files,
            format_bytes(bytes)
        )),
    );

    // Fase 5 — A ativar novo perfil
    tracker.start(5, Some("A ativar o novo perfil…".to_string()));
    if target.mode == SwapMode::Junction {
        state.links_changed = true;
        if let Err(e) = crate::ops_junction::repoint_links_public(&vault, &target, &new_profile.id, &state.prior_links) {
            return Err(fail_new_capture(
                engine,
                &base,
                &mut tracker,
                5,
                e,
                &target,
                &vault,
                &mut state,
                prev_active_id.clone(),
                &new_profile.id,
                bytes_moved,
            ));
        }
    }
    if let Err(e) = register_new_profile(engine, &target.id, &new_profile, true) {
        return Err(fail_new_capture(
            engine,
            &base,
            &mut tracker,
            5,
            e,
            &target,
            &vault,
            &mut state,
            prev_active_id.clone(),
            &new_profile.id,
            bytes_moved,
        ));
    }
    state.config_committed = true;
    let activate_detail = if target.mode == SwapMode::Junction {
        "Ligações reposicionadas para o novo perfil e novo perfil ativado.".to_string()
    } else {
        format!("Novo perfil '{}' ativado.", new_profile.alias)
    };
    tracker.done(5, Some(activate_detail));

    // Fase 6 — A relançar cliente
    let should_launch = target.relaunch_after_swap;
    if !should_launch {
        tracker.skip(6, Some("Relançamento desativado nas definições do alvo.".to_string()));
    } else {
        tracker.start(6, Some("A relançar o cliente WorkBuddy…".to_string()));
        match spawn_for_profile(&vault, &target, Some(&new_profile), target.mode == SwapMode::Isolated) {
            Ok(pid) => {
                state.spawned_pid = Some(pid);
                tracker.done(6, Some(format!("Cliente relançado (PID {pid}).")));
            }
            Err(e) => {
                return Err(fail_new_capture(
                    engine,
                    &base,
                    &mut tracker,
                    6,
                    e,
                    &target,
                    &vault,
                    &mut state,
                    prev_active_id.clone(),
                    &new_profile.id,
                    bytes_moved,
                ))
            }
        }
    }

    let message = format!(
        "Sessão atual capturada no novo perfil '{}' ({} ficheiro(s), {}) e ativada.",
        new_profile.alias,
        info.file_count,
        format_bytes(info.total_bytes)
    );
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(
        &base,
        &tracker,
        OperationStatus::Success,
        message,
        None,
        false,
        None,
        bytes_moved,
    );
    Ok(record)
}
