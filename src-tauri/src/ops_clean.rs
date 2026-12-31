//! Nova conta limpa / login: guarda a conta ativa, limpa o estado gerido (ou cria
//! pasta isolada vazia / reposiciona Junctions), ativa o novo perfil e lança o cliente.

use crate::crypto::VaultKey;
use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::PathFilter;
use crate::junction;
use crate::models::*;
use crate::ops_helpers::*;
use crate::process;
use crate::progress::ProgressTracker;
use crate::snapshot;
use crate::transaction::{self, RollbackMeta};
use crate::wincred;
use std::fs;
use std::path::{Path, PathBuf};

struct CleanState {
    rollback_meta: Option<RollbackMeta>,
    data_dir_created: bool,
    links_changed: bool,
    prior_links: Vec<Option<PathBuf>>,
    cred_backup: Option<Vec<u8>>,
    spawned_pid: Option<u32>,
}

impl CleanState {
    fn new() -> Self {
        Self {
            rollback_meta: None,
            data_dir_created: false,
            links_changed: false,
            prior_links: Vec::new(),
            cred_backup: None,
            spawned_pid: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn cleanup_clean_failure(
    engine: &Engine,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    err: AppError,
    target: &TargetConfig,
    vault: &Path,
    filter: &PathFilter,
    key: Option<&VaultKey>,
    prev_active_id: Option<String>,
    new_profile_id: &str,
    state: &mut CleanState,
    bytes_moved: u64,
) -> AppError {
    if let Some(pid) = state.spawned_pid {
        let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
    }
    match target.mode {
        SwapMode::SnapshotSwap => {
            if let Some(meta) = state.rollback_meta.clone() {
                let revert = revert_snapshot_state(engine, vault, target, filter, key, &meta, prev_active_id);
                let _ = remove_profile_dir_best_effort(vault, new_profile_id);
                match revert {
                    Ok(()) => {
                        let message = format!(
                            "{} O estado anterior foi restaurado automaticamente (rollback {}).",
                            err.message, meta.id
                        );
                        fail_rolled_back(engine, base, tracker, stage, &err, message, Some(meta.id.clone()), bytes_moved)
                    }
                    Err(revert_err) => {
                        let message = format!(
                            "{} Falhou também o restauro automático: {}. O backup permanece em '{}' para restauro manual.",
                            err.message, revert_err.message, meta.id
                        );
                        tracker.fail(stage, message.clone());
                        engine.finish_record(
                            base,
                            tracker,
                            OperationStatus::Error,
                            message.clone(),
                            Some(err.code.clone()),
                            false,
                            Some(meta.id.clone()),
                            bytes_moved,
                        );
                        AppError::new(err.code, message)
                    }
                }
            } else {
                fail_stage(engine, base, tracker, stage, err)
            }
        }
        SwapMode::Isolated => {
            if state.data_dir_created {
                remove_profile_dir_best_effort(vault, new_profile_id);
                let message = format!("{} O novo perfil foi descartado e a pasta isolada removida.", err.message);
                fail_rolled_back(engine, base, tracker, stage, &err, message, None, bytes_moved)
            } else {
                fail_stage(engine, base, tracker, stage, err)
            }
        }
        SwapMode::Junction => {
            if state.links_changed || state.cred_backup.is_some() {
                let mut errs = Vec::new();
                if state.links_changed {
                    errs.extend(restore_link_targets(target, &state.prior_links));
                }
                if let Some(backup) = &state.cred_backup {
                    if !target.credentials.is_empty() {
                        if let Err(e) =
                            wincred::apply_credential_snapshot(&target.credentials, Some(backup.as_slice()))
                        {
                            errs.push(format!("credenciais: {}", e.message));
                        }
                    }
                }
                if errs.is_empty() {
                    let _ = remove_profile_dir_best_effort(vault, new_profile_id);
                    let message = format!(
                        "{} As ligações e credenciais anteriores foram repostas e o novo perfil foi descartado.",
                        err.message
                    );
                    fail_rolled_back(engine, base, tracker, stage, &err, message, None, bytes_moved)
                } else {
                    let message = format!(
                        "{} Falhou também a reposição em memória: {}. Reative o modo Junction se necessário.",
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
            } else {
                fail_stage(engine, base, tracker, stage, err)
            }
        }
    }
}

fn restore_link_targets(target: &TargetConfig, prior: &[Option<PathBuf>]) -> Vec<String> {
    // Reutiliza a mesma lógica de reversão do módulo Junction.
    crate::ops_junction::restore_links_public(target, prior)
}

pub fn new_profile_clean(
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

    let op_id = uuid::Uuid::new_v4().to_string();
    let title = format!("Nova conta (limpa): {}", new_profile.alias);
    let prev_active = target.active_profile().cloned();
    let base = RecordBase::new(&op_id, "new_clean", &title, &target, prev_active.as_ref(), Some(&new_profile));
    let _guard = engine.begin_op("new_clean", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "new_clean", &title, CLEAN_PLAN, emit);
    tracker.initial();
    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    let mut state = CleanState::new();
    let mut bytes_moved = 0u64;
    let prev_active_id = prev_active.as_ref().map(|p| p.id.clone());

    // Fase 0 — A verificar processo
    tracker.start(0, Some("A verificar pré-condições para criar a nova conta…".to_string()));
    let verify_res: AppResult<(Option<VaultKey>, Vec<process::MatchedProcess>)> = (|| {
        let key = engine.unlocked_key()?;
        match target.mode {
            SwapMode::Isolated => {
                process::isolated_templates_valid(&target.isolated).map_err(AppError::invalid)?;
            }
            SwapMode::Junction => {
                if !target.junction.active {
                    return Err(AppError::new(
                        "junction_not_active",
                        "O modo Junction está selecionado mas não está ativado. Ative-o antes de criar uma nova conta limpa.",
                    ));
                }
                let active = prev_active
                    .as_ref()
                    .ok_or_else(|| AppError::new("no_active_profile", "Não existe conta ativa no modo Junction."))?;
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
            }
            SwapMode::SnapshotSwap => {}
        }
        let exe = target.executable_path.trim();
        if exe.is_empty() || !Path::new(exe).is_file() {
            return Err(AppError::new(
                "executable_missing",
                "O executável do WorkBuddy não está configurado ou não existe. Defina-o nas Definições antes de criar uma conta.",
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
        tracker.done(0, Some("Pré-condições verificadas; cliente fechado.".to_string()));
    } else {
        tracker.done(
            0,
            Some(format!("Pré-condições verificadas; {} processo(s) do cliente em execução.", matched.len())),
        );
    }

    // Fase 1 — A fechar cliente
    let fail = |engine: &Engine,
                base: &RecordBase,
                tracker: &mut ProgressTracker,
                stage: usize,
                err: AppError,
                state: &mut CleanState,
                bytes_moved: u64| {
        cleanup_clean_failure(
            engine,
            base,
            tracker,
            stage,
            err,
            &target,
            &vault,
            &filter,
            key.as_ref(),
            prev_active_id.clone(),
            &new_profile.id,
            state,
            bytes_moved,
        )
    };

    if matched.is_empty() {
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(&target, force_kill) {
            Ok(out) => {
                if target.mode != SwapMode::Isolated {
                    if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
                        return Err(fail(engine, &base, &mut tracker, 1, e, &mut state, bytes_moved));
                    }
                }
                let detail = if out.forced {
                    format!("Cliente fechado à força ({} processo(s)).", out.pids.len())
                } else {
                    format!("Cliente fechado ({} processo(s)).", out.pids.len())
                };
                tracker.done(1, Some(detail));
            }
            Err(e) => return Err(fail(engine, &base, &mut tracker, 1, e, &mut state, bytes_moved)),
        }
    }

    // Fase 2 — A guardar conta atual (auto-save)
    if let Some(active) = &prev_active {
        if active.awaiting_auth {
            tracker.skip(
                2,
                Some(format!(
                    "A conta ativa '{}' está por autenticar e não é guardada automaticamente.",
                    active.alias
                )),
            );
        } else {
            tracker.start(2, Some(format!("A guardar a conta ativa '{}'…", active.alias)));
            match capture_profile_live(&vault, &target, &active.id, &filter, key.as_ref(), true) {
                Ok(outcome) => {
                    if let Err(e) = store_profile_snapshot(engine, &target.id, &active.id, &outcome.info, false) {
                        return Err(fail(engine, &base, &mut tracker, 2, e, &mut state, bytes_moved));
                    }
                    bytes_moved = bytes_moved.saturating_add(outcome.bytes_copied);
                    tracker.done(
                        2,
                        Some(format!(
                            "'{}' guardada: {} ficheiro(s), {}.",
                            active.alias,
                            outcome.info.file_count,
                            format_bytes(outcome.info.total_bytes)
                        )),
                    );
                }
                Err(e) => return Err(fail(engine, &base, &mut tracker, 2, e, &mut state, bytes_moved)),
            }
        }
    } else {
        tracker.skip(2, Some("Não existe conta ativa para guardar.".to_string()));
    }

    // Fase 3 — A preparar conta limpa
    tracker.start(3, Some("A preparar o estado limpo para a nova conta…".to_string()));
    let prep_res: AppResult<String> = (|| match target.mode {
        SwapMode::SnapshotSwap => {
            let cred_backup: Option<Vec<u8>> = if target.credentials.is_empty() {
                None
            } else {
                let (bytes, _) = wincred::build_credential_snapshot(&target.credentials)?;
                Some(bytes)
            };
            let meta = transaction::create_rollback(
                &vault,
                &op_id,
                &target,
                &filter,
                prev_active_id.clone(),
                prev_active.as_ref().map(|p| p.alias.clone()),
                Some(new_profile.id.clone()),
                Some(new_profile.alias.clone()),
                key.as_ref(),
                cred_backup.as_deref(),
            )?;
            bytes_moved = bytes_moved.saturating_add(meta.bytes);
            state.rollback_meta = Some(meta.clone());
            let (removed_files, removed_bytes) = apply_empty_state(&target, &filter)?;
            bytes_moved = bytes_moved.saturating_add(removed_bytes);
            let mut detail = format!(
                "Rollback {} criado; {} ficheiro(s) ({}) removidos do estado gerido.",
                meta.id,
                removed_files,
                format_bytes(removed_bytes)
            );
            if !target.credentials.is_empty() {
                wincred::apply_credential_snapshot(&target.credentials, None)?;
                detail.push_str(" Credenciais associadas removidas do Cofre do Windows.");
            }
            Ok(detail)
        }
        SwapMode::Isolated => {
            let _ = snapshot::remove_profile_storage(&vault, &new_profile.id);
            let data_dir = snapshot::isolated_data_dir(&vault, &new_profile.id);
            fs::create_dir_all(&data_dir)?;
            state.data_dir_created = true;
            Ok(format!(
                "Pasta de dados isolada vazia criada em '{}'.",
                data_dir.display()
            ))
        }
        SwapMode::Junction => {
            let active = prev_active
                .as_ref()
                .ok_or_else(|| AppError::new("no_active_profile", "Não existe conta ativa no modo Junction."))?;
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
            let _ = active;
            state.prior_links = prior.clone();
            state.links_changed = true;
            repoint_links_public(&vault, &target, &new_profile.id, &prior)?;
            let mut detail = "Ligações reposicionadas para pastas vazias do novo perfil.".to_string();
            if !target.credentials.is_empty() {
                let (backup, _) = wincred::build_credential_snapshot(&target.credentials)?;
                state.cred_backup = Some(backup);
                wincred::apply_credential_snapshot(&target.credentials, None)?;
                detail.push_str(" Credenciais associadas removidas do Cofre do Windows.");
            }
            Ok(detail)
        }
    })();
    match prep_res {
        Ok(detail) => tracker.done(3, Some(detail)),
        Err(e) => return Err(fail(engine, &base, &mut tracker, 3, e, &mut state, bytes_moved)),
    }

    // Fase 4 — A lançar cliente para autenticação da nova conta
    tracker.start(4, Some("A lançar o cliente WorkBuddy para autenticação da nova conta…".to_string()));
    let pid = match spawn_for_profile(&vault, &target, Some(&new_profile), target.mode == SwapMode::Isolated) {
        Ok(pid) => pid,
        Err(e) => return Err(fail(engine, &base, &mut tracker, 4, e, &mut state, bytes_moved)),
    };
    state.spawned_pid = Some(pid);
    new_profile.awaiting_auth = true;
    if let Err(e) = register_new_profile(engine, &target.id, &new_profile, true) {
        return Err(fail(engine, &base, &mut tracker, 4, e, &mut state, bytes_moved));
    }
    tracker.done(
        4,
        Some(format!(
            "Cliente lançado (PID {pid}). Autentique-se com a nova conta e use 'Capturar' para guardar o snapshot."
        )),
    );

    let rollback_id = state.rollback_meta.as_ref().map(|m| m.id.clone());
    if let Some(meta) = &state.rollback_meta {
        transaction::prune_rollbacks(&vault, cfg0.settings.max_rollbacks, &meta.id);
    }
    let message = if let Some(meta) = &state.rollback_meta {
        format!(
            "Nova conta '{}' criada em estado limpo e ativada (rollback {}). Cliente lançado (PID {}).",
            new_profile.alias, meta.id, pid
        )
    } else {
        format!(
            "Nova conta '{}' criada e ativada em estado limpo. Cliente lançado (PID {}).",
            new_profile.alias, pid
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
        rollback_id,
        bytes_moved,
    );
    Ok(record)
}

fn repoint_links_public(
    vault: &Path,
    target: &TargetConfig,
    next_profile_id: &str,
    prior: &[Option<PathBuf>],
) -> AppResult<()> {
    crate::ops_junction::repoint_links_public(vault, target, next_profile_id, prior)
}
