//! Modo Junction: ativação, troca de conta por reposicionamento de links e desativação.

use crate::crypto::VaultKey;
use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::collect_managed;
use crate::models::*;
use crate::ops_helpers::*;
use crate::process;
use crate::progress::ProgressTracker;
use crate::snapshot::{self, SnapshotManifest};
use crate::junction;
use crate::transaction;
use crate::wincred;
use chrono::Utc;
use std::fs;
use std::path::{Path, PathBuf};

fn single_root(target: &TargetConfig) -> bool {
    target.state_paths.len() == 1
}

fn dir_has_entries(path: &Path) -> bool {
    path.is_dir()
        && fs::read_dir(path)
            .map(|mut rd| rd.next().is_some())
            .unwrap_or(false)
}

/// Repõe todas as ligações para os destinos anteriores (`prior[idx]`).
/// Devolve a lista de erros encontrados (vazia se tudo correu bem).
fn restore_link_targets(target: &TargetConfig, prior: &[Option<PathBuf>]) -> Vec<String> {
    let mut errors = Vec::new();
    for (idx, sp) in target.state_paths.iter().enumerate() {
        let original = Path::new(&sp.path);
        let prior_target = prior.get(idx).and_then(|p| p.clone());
        if junction::is_link(original) {
            if let Err(e) = junction::delete_link(original) {
                errors.push(format!("{}: {}", sp.path, e.message));
                continue;
            }
        } else if original.exists() {
            // Se o destino anterior é uma pasta real, não foi criada por nós; não tocar.
            if prior_target.as_ref().map(|p| p == original).unwrap_or(false) {
                continue;
            }
            errors.push(format!("'{}' existe e não é uma ligação.", sp.path));
            continue;
        }
        if let Some(prev_target) = prior_target {
            if let Err(e) = junction::create_link(&prev_target, original) {
                errors.push(format!("{}: {}", sp.path, e.message));
            }
        }
    }
    errors
}

/// Reposiciona todos os links para o perfil `next_profile_id`, guardando em `prior`
/// os destinos anteriores para permitir reversão em memória.
fn repoint_links(
    vault: &Path,
    target: &TargetConfig,
    next_profile_id: &str,
    prior: &[Option<PathBuf>],
) -> AppResult<()> {
    let single = single_root(target);
    for (idx, sp) in target.state_paths.iter().enumerate() {
        let original = Path::new(&sp.path);
        let next_live = snapshot::junction_live_dir(vault, next_profile_id, &sp.id, single);
        fs::create_dir_all(&next_live)?;
        let res: AppResult<()> = (|| {
            if junction::is_link(original) {
                junction::delete_link(original)?;
            } else if original.exists() {
                return Err(AppError::new(
                    "junction_inconsistent",
                    format!(
                        "'{}' já não é uma junction; não é possível trocar de conta sem reativar o modo Junction.",
                        sp.path
                    ),
                ));
            }
            junction::create_link(&next_live, original)?;
            Ok(())
        })();
        if let Err(e) = res {
            let _ = idx;
            let revert_errors = restore_link_targets(target, prior);
            let message = if revert_errors.is_empty() {
                format!("{} As ligações anteriores foram repostas.", e.message)
            } else {
                format!(
                    "{} Além disso, falhou a reposição de algumas ligações: {}",
                    e.message,
                    revert_errors.join(" | ")
                )
            };
            return Err(AppError::new(e.code, message));
        }
    }
    Ok(())
}

/// Desfaz a criação de links durante a ativação do modo Junction.
fn revert_enable_links(
    vault: &Path,
    target: &TargetConfig,
    backups: &[JunctionRootBackup],
    touched_root_ids: &[String],
) -> AppResult<()> {
    let mut errors: Vec<String> = Vec::new();
    for root_id in touched_root_ids.iter().rev() {
        let Some(sp) = target.state_paths.iter().find(|s| &s.id == root_id) else {
            continue;
        };
        let original = Path::new(&sp.path);
        if junction::is_link(original) {
            if let Err(e) = junction::delete_link(original) {
                errors.push(e.message);
                continue;
            }
        }
        if original.exists() {
            // A pasta original ainda existe (não chegou a ser substituída); não tocar.
            continue;
        }
        if let Some(b) = backups.iter().find(|b| b.root_id == *root_id) {
            if let Some(bp) = &b.backup_path {
                let backup_path = Path::new(bp);
                if backup_path.is_dir() {
                    if let Err(e) = junction::copy_dir_recursive(backup_path, original) {
                        errors.push(e.message);
                    }
                }
            }
        }
    }
    let _ = vault;
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::new(
            "junction_revert_failed",
            format!("Falha ao repor as pastas originais: {}", errors.join(" ")),
        ))
    }
}

// ---------------------------------------------------------------------------
// Ativar Junction
// ---------------------------------------------------------------------------

struct EnableCtx {
    key: Option<VaultKey>,
    active: Profile,
    matched: Vec<process::MatchedProcess>,
}

pub fn enable_junction(
    engine: &Engine,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let target = cfg
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let vault = PathBuf::from(&cfg.vault_path);
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = "Ativar modo Junction".to_string();
    let base = RecordBase::new(&op_id, "junction_enable", &title, &target, target.active_profile(), None);
    let _guard = engine.begin_op("junction_enable", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "junction_enable", &title, JUNCTION_ENABLE_PLAN, emit);
    tracker.initial();
    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };

    // Fase 0 — pré-condições
    tracker.start(0, Some("A verificar pré-condições do modo Junction…".to_string()));
    let ctx_res: AppResult<EnableCtx> = (|| {
        if target.mode != SwapMode::Junction {
            return Err(AppError::new(
                "wrong_mode",
                "Selecione e guarde o modo 'Junction' nas Definições antes de o ativar.",
            ));
        }
        if target.junction.active {
            return Err(AppError::new("junction_already_active", "O modo Junction já está ativo."));
        }
        let report = junction::preflight(&target, &vault);
        if !report.ok {
            let failed: Vec<String> = report
                .checks
                .iter()
                .filter(|c| !c.ok)
                .map(|c| format!("{}: {}", c.label, c.detail))
                .collect();
            return Err(AppError::new(
                "junction_preflight_failed",
                format!("A pré-verificação do modo Junction falhou. {}", failed.join(" | ")),
            ));
        }
        let active = target
            .active_profile()
            .cloned()
            .ok_or_else(|| AppError::new("no_active_profile", "Não existe conta ativa para ligar ao cofre."))?;
        let key = engine.unlocked_key()?;
        let matched = process::detect_target_processes(&target);
        Ok(EnableCtx { key, active, matched })
    })();
    let EnableCtx { key, active, matched } = match ctx_res {
        Ok(c) => c,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    if matched.is_empty() {
        if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
            return Err(fail_stage(engine, &base, &mut tracker, 0, e));
        }
        tracker.done(0, Some("Pré-condições verificadas; pastas originais acessíveis.".to_string()));
    } else {
        tracker.done(
            0,
            Some(format!("Pré-condições verificadas; {} processo(s) do cliente em execução.", matched.len())),
        );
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
                tracker.done(1, Some(format!("Cliente fechado ({} processo(s)).", out.pids.len())));
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
        }
    }

    // Fase 2 — auto-save da conta ativa
    let mut bytes_moved = 0u64;
    if active.awaiting_auth {
        tracker.skip(
            2,
            Some("A conta ativa está por autenticar; os dados atuais serão movidos para o perfil sem snapshot.".to_string()),
        );
    } else {
        tracker.start(2, Some(format!("A guardar a conta ativa '{}'…", active.alias)));
        let roots = original_capture_roots(&target);
        match do_capture(&vault, &active.id, &target, roots, &filter, key.as_ref(), true) {
            Ok(outcome) => {
                if let Err(e) = store_profile_snapshot(engine, &target.id, &active.id, &outcome.info, false) {
                    return Err(fail_stage(engine, &base, &mut tracker, 2, e));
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
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
        }
    }

    // Fase 3 — cópia de segurança das pastas originais
    tracker.start(3, Some("A copiar as pastas originais para cópia de segurança…".to_string()));
    let stamp = format!("{}-{}", Utc::now().format("%Y%m%d-%H%M%S"), short_id());
    let mut backups: Vec<JunctionRootBackup> = Vec::new();
    let backup_res: AppResult<u64> = (|| {
        let mut total = 0u64;
        for sp in &target.state_paths {
            let original = Path::new(&sp.path);
            if !original.exists() {
                backups.push(JunctionRootBackup {
                    root_id: sp.id.clone(),
                    original_path: sp.path.clone(),
                    backup_path: None,
                    created_at: crate::engine::now_iso(),
                });
                continue;
            }
            if !original.is_dir() {
                return Err(AppError::new(
                    "junction_unsupported_entry",
                    format!("'{}' existe mas não é uma pasta. O modo Junction só suporta pastas.", sp.path),
                ));
            }
            let backup_dir = vault
                .join("junction-backups")
                .join(&target.id)
                .join(&stamp)
                .join(&sp.id);
            let copied = junction::copy_dir_recursive(original, &backup_dir).map_err(|e| {
                AppError::new(
                    e.code.clone(),
                    format!("Cópia de segurança de '{}' falhou: {}", sp.path, e.message),
                )
            })?;
            total = total.saturating_add(copied);
            backups.push(JunctionRootBackup {
                root_id: sp.id.clone(),
                original_path: sp.path.clone(),
                backup_path: Some(backup_dir.to_string_lossy().to_string()),
                created_at: crate::engine::now_iso(),
            });
        }
        Ok(total)
    })();
    let backup_bytes = match backup_res {
        Ok(b) => b,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 3, e)),
    };
    tracker.done(
        3,
        Some(format!(
            "Cópia de segurança criada em junction-backups/{} ({}).",
            stamp,
            format_bytes(backup_bytes)
        )),
    );

    // Fase 4 — materializar dados nas pastas vivas do perfil e criar links
    tracker.start(4, Some("A mover os dados para o cofre e a criar as Junctions…".to_string()));
    let single = single_root(&target);
    let manifest_opt: Option<SnapshotManifest> = if active.awaiting_auth {
        None
    } else {
        match snapshot::read_manifest(&vault, &active.id) {
            Ok(Some(m)) => Some(m),
            Ok(None) => {
                let e = AppError::new("corrupt_snapshot", "O snapshot acabado de guardar não foi encontrado no cofre.");
                return Err(fail_stage(engine, &base, &mut tracker, 4, e));
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 4, e)),
        }
    };

    let mut touched: Vec<String> = Vec::new();
    let link_res: AppResult<()> = (|| {
        for sp in &target.state_paths {
            touched.push(sp.id.clone());
            let original = Path::new(&sp.path);
            let live = snapshot::junction_live_dir(&vault, &active.id, &sp.id, single);
            // Se a pasta viva já tiver dados (ex.: resíduo do modo Isolado), guardar de lado.
            if live.exists() && dir_has_entries(&live) {
                let file_name = live
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "data".to_string());
                let aside = live.with_file_name(format!("{}-pre-junction-{}", file_name, short_id()));
                fs::rename(&live, &aside).map_err(|e| {
                    AppError::io(format!("Não foi possível afastar a pasta de dados existente '{}'", live.display()), e)
                })?;
            }
            fs::create_dir_all(&live)?;
            match &manifest_opt {
                Some(m) => {
                    snapshot::materialize_manifest_to_dir(
                        &vault,
                        &active.id,
                        m,
                        key.as_ref(),
                        &live,
                        Some(std::slice::from_ref(&sp.id)),
                    )?;
                }
                None => {
                    if original.is_dir() {
                        junction::copy_dir_recursive(original, &live)?;
                    }
                }
            }
            if original.exists() {
                fs::remove_dir_all(original).map_err(|e| {
                    AppError::io(
                        format!("Não foi possível remover a pasta original '{}' para criar a Junction", original.display()),
                        e,
                    )
                })?;
            }
            junction::create_link(&live, original)?;
        }
        Ok(())
    })();
    if let Err(e) = link_res {
        let revert = revert_enable_links(&vault, &target, &backups, &touched);
        return Err(finish_junction_failure(
            engine, &base, &mut tracker, 4, e, revert, bytes_moved,
        ));
    }
    tracker.done(
        4,
        Some(format!("{} pasta(s) ligada(s) ao cofre por {}.", target.state_paths.len(), junction::platform_kind())),
    );

    // Fase 5 — verificar links e integridade + ativar estado
    tracker.start(5, Some("A verificar ligações e integridade dos dados…".to_string()));
    let mut manifest_for_sig = manifest_opt.clone();
    let verify_res: AppResult<(Option<String>, Option<String>, String)> = (|| {
        for sp in &target.state_paths {
            let original = Path::new(&sp.path);
            let live = snapshot::junction_live_dir(&vault, &active.id, &sp.id, single);
            if !junction::is_link(original) || !junction::link_points_to(original, &live) {
                return Err(AppError::new(
                    "junction_verify_failed",
                    format!("A ligação de '{}' não aponta para a pasta do cofre.", sp.path),
                ));
            }
        }
        let live_sources = junction_live_sources(&vault, &target, &active.id);
        if let Some(m) = manifest_for_sig.as_mut() {
            let (files, bytes) = transaction::verify_state_against_sources(&m.roots, &live_sources, &filter)?;
            let (sig, sha) = refresh_manifest_signature_from_sources(&vault, &active.id, m, &live_sources, &filter)?;
            let mut info = info_from_manifest(m, Some(&active.snapshot.clone().unwrap_or_else(|| info_from_manifest(m, None))));
            info.source_signature = sig.clone();
            info.manifest_sha256 = sha.clone();
            store_profile_snapshot(engine, &target.id, &active.id, &info, false)?;
            Ok((
                Some(sig),
                Some(sha),
                format!("Ligações verificadas e integridade confirmada: {} ficheiro(s), {}.", files, format_bytes(bytes)),
            ))
        } else {
            Ok((None, None, "Ligações verificadas; conta sem snapshot (por autenticar).".to_string()))
        }
    })();
    let detail = match verify_res {
        Ok((_, _, detail)) => detail,
        Err(e) => {
            let revert = revert_enable_links(&vault, &target, &backups, &touched);
            return Err(finish_junction_failure(
                engine, &base, &mut tracker, 5, e, revert, bytes_moved,
            ));
        }
    };
    let target_id = target.id.clone();
    let backups_for_cfg = backups.clone();
    let activate_res = engine.mutate_config(move |cfg| {
        let t = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id)
            .ok_or_else(|| AppError::not_found("Target"))?;
        t.junction.active = true;
        t.junction.started_at = Some(crate::engine::now_iso());
        t.junction.original_backups = backups_for_cfg;
        Ok(())
    });
    if let Err(e) = activate_res {
        let revert = revert_enable_links(&vault, &target, &backups, &touched);
        return Err(finish_junction_failure(
            engine, &base, &mut tracker, 5, e, revert, bytes_moved,
        ));
    }
    tracker.done(5, Some(detail));

    let message = format!(
        "Modo Junction ativado: {} pasta(s) original(is) substituída(s) por ligações ao cofre. Cópia de segurança em junction-backups/{}.",
        target.state_paths.len(),
        stamp
    );
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(&base, &tracker, OperationStatus::Success, message, None, false, None, bytes_moved);
    Ok(record)
}

fn finish_junction_failure(
    engine: &Engine,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    err: AppError,
    revert: AppResult<()>,
    bytes_moved: u64,
) -> AppError {
    match revert {
        Ok(()) => {
            let message = format!(
                "{} As alterações de ligações foram revertidas e as pastas originais repostas.",
                err.message
            );
            fail_rolled_back(engine, base, tracker, stage, &err, message, None, bytes_moved)
        }
        Err(re) => {
            let message = format!(
                "{} Falhou também a reposição das pastas originais: {}. Verifique as pastas e as cópias em junction-backups.",
                err.message, re.message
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
            AppError::new(err.code.clone(), message)
        }
    }
}

// ---------------------------------------------------------------------------
// Desfazer Junction
// ---------------------------------------------------------------------------

struct UndoCtx {
    key: Option<VaultKey>,
    active: Option<Profile>,
    backups: Vec<JunctionRootBackup>,
    matched: Vec<process::MatchedProcess>,
}

pub fn undo_junction(
    engine: &Engine,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let target = cfg
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let vault = PathBuf::from(&cfg.vault_path);
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = "Desfazer modo Junction".to_string();
    let base = RecordBase::new(&op_id, "junction_undo", &title, &target, target.active_profile(), None);
    let _guard = engine.begin_op("junction_undo", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "junction_undo", &title, JUNCTION_UNDO_PLAN, emit);
    tracker.initial();
    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };

    // Fase 0 — pré-condições
    tracker.start(0, Some("A verificar o estado do modo Junction…".to_string()));
    let ctx_res: AppResult<UndoCtx> = (|| {
        if !target.junction.active {
            return Err(AppError::new(
                "junction_not_active",
                "O modo Junction não está ativado; não há nada a desfazer.",
            ));
        }
        for sp in &target.state_paths {
            if sp.kind != PathKind::Dir {
                return Err(AppError::new(
                    "junction_unsupported_entry",
                    format!("A raiz '{}' não é uma pasta; o modo Junction só suporta pastas.", sp.path),
                ));
            }
        }
        let key = engine.unlocked_key()?;
        let active = target.active_profile().cloned();
        let backups = target.junction.original_backups.clone();
        let matched = process::detect_target_processes(&target);
        Ok(UndoCtx { key, active, backups, matched })
    })();
    let UndoCtx { key, active, backups, matched } = match ctx_res {
        Ok(c) => c,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    if matched.is_empty() {
        if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
            return Err(fail_stage(engine, &base, &mut tracker, 0, e));
        }
        tracker.done(0, Some("Modo Junction ativo; pastas acessíveis.".to_string()));
    } else {
        tracker.done(0, Some(format!("Modo Junction ativo; {} processo(s) do cliente em execução.", matched.len())));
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
                tracker.done(1, Some(format!("Cliente fechado ({} processo(s)).", out.pids.len())));
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
        }
    }

    // Fase 2 — auto-save da conta ativa
    let mut bytes_moved = 0u64;
    let mut active_manifest: Option<SnapshotManifest> = None;
    if let Some(active_profile) = &active {
        if active_profile.awaiting_auth {
            tracker.skip(
                2,
                Some("A conta ativa está por autenticar; os dados vivos serão restaurados sem snapshot.".to_string()),
            );
        } else {
            tracker.start(2, Some(format!("A guardar a conta ativa '{}'…", active_profile.alias)));
            match capture_profile_live(&vault, &target, &active_profile.id, &filter, key.as_ref(), true) {
                Ok(outcome) => {
                    if let Err(e) = store_profile_snapshot(engine, &target.id, &active_profile.id, &outcome.info, false) {
                        return Err(fail_stage(engine, &base, &mut tracker, 2, e));
                    }
                    active_manifest = Some(outcome.manifest.clone());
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
        tracker.skip(2, Some("Sem conta ativa; a restauração usará as cópias de segurança disponíveis.".to_string()));
    }

    // Fase 3 — restaurar pastas originais
    tracker.start(3, Some("A restaurar as pastas originais a partir do cofre…".to_string()));
    let single = single_root(&target);
    let mut done: Vec<(String, Option<PathBuf>)> = Vec::new();
    let mut restored_bytes = 0u64;
    let mut failure: Option<(AppError, bool, String)> = None;

    for sp in &target.state_paths {
        let original = Path::new(&sp.path);
        let live_for_active = active
            .as_ref()
            .map(|a| snapshot::junction_live_dir(&vault, &a.id, &sp.id, single));
        let link_target_before = junction::link_target(original);
        let backup_path = backups
            .iter()
            .find(|b| b.root_id == sp.id)
            .and_then(|b| b.backup_path.clone())
            .map(PathBuf::from);

        let source: Option<PathBuf> = live_for_active
            .as_ref()
            .filter(|p| dir_has_entries(p))
            .cloned()
            .or_else(|| link_target_before.clone().filter(|p| dir_has_entries(p)))
            .or_else(|| backup_path.clone().filter(|p| dir_has_entries(p)));

        let revert_target = live_for_active
            .clone()
            .or(link_target_before.clone())
            .filter(|p| p.is_dir());

        let res: AppResult<u64> = (|| {
            if junction::is_link(original) {
                junction::delete_link(original)?;
            } else if original.exists() {
                return Err(AppError::new(
                    "junction_inconsistent",
                    format!(
                        "A pasta original '{}' já existe e não é uma junction. Verifique manualmente antes de continuar.",
                        sp.path
                    ),
                ));
            }
            match &source {
                Some(src) => junction::copy_dir_recursive(src, original),
                None => {
                    fs::create_dir_all(original)?;
                    Ok(0)
                }
            }
        })();
        match res {
            Ok(bytes) => {
                restored_bytes = restored_bytes.saturating_add(bytes);
                done.push((sp.id.clone(), revert_target));
            }
            Err(e) => {
                // Tentar repor a junction deste root e dos anteriores.
                let mut revert_errors: Vec<String> = Vec::new();
                if let Some(target_live) = &revert_target {
                    if original.exists() && !junction::is_link(original) {
                        let _ = fs::remove_dir_all(original);
                    }
                    if !junction::is_link(original) {
                        if let Err(re) = junction::create_link(target_live, original) {
                            revert_errors.push(re.message);
                        }
                    }
                }
                for (rid, live_opt) in done.iter().rev() {
                    let Some(done_sp) = target.state_paths.iter().find(|s| &s.id == rid) else {
                        continue;
                    };
                    let orig = Path::new(&done_sp.path);
                    if orig.exists() && !junction::is_link(orig) {
                        let _ = fs::remove_dir_all(orig);
                    }
                    if let Some(live) = live_opt {
                        if let Err(re) = junction::create_link(live, orig) {
                            revert_errors.push(re.message);
                        }
                    }
                }
                let revert_ok = revert_errors.is_empty();
                let message = if revert_ok {
                    format!("{} As ligações existentes foram repostas.", e.message)
                } else {
                    format!(
                        "{} Falhou também a reposição de algumas ligações: {}",
                        e.message,
                        revert_errors.join(" ")
                    )
                };
                failure = Some((e, revert_ok, message));
                break;
            }
        }
    }

    if let Some((err, revert_ok, message)) = failure {
        if revert_ok {
            tracker.fail(3, message.clone());
            engine.finish_record(
                &base,
                &tracker,
                OperationStatus::RolledBack,
                message.clone(),
                Some(err.code.clone()),
                true,
                None,
                bytes_moved,
            );
            return Err(AppError::new(err.code, message));
        }
        tracker.fail(3, message.clone());
        engine.finish_record(
            &base,
            &tracker,
            OperationStatus::Error,
            message.clone(),
            Some(err.code.clone()),
            false,
            None,
            bytes_moved,
        );
        return Err(AppError::new(err.code, message));
    }
    tracker.done(
        3,
        Some(format!("Pastas originais restauradas ({}).", format_bytes(restored_bytes))),
    );

    // Fase 4 — verificar e desativar estado Junction
    tracker.start(4, Some("A verificar as pastas restauradas…".to_string()));
    let mut verify_error: Option<AppError> = None;
    for sp in &target.state_paths {
        let original = Path::new(&sp.path);
        if !original.is_dir() || junction::is_link(original) {
            verify_error = Some(AppError::new(
                "junction_verify_failed",
                format!("A pasta '{}' não ficou restaurada como pasta real.", sp.path),
            ));
            break;
        }
    }
    if verify_error.is_none() {
        if let Some(m) = &active_manifest {
            let original_sources: Vec<StatePath> = target
                .state_paths
                .iter()
                .map(|sp| StatePath {
                    id: sp.id.clone(),
                    label: sp.label.clone(),
                    path: sp.path.clone(),
                    kind: PathKind::Dir,
                })
                .collect();
            if let Err(e) = transaction::verify_state_against_sources(&m.roots, &original_sources, &filter) {
                verify_error = Some(e);
            }
        }
    }
    let verify_detail = match &verify_error {
        None => "Pastas restauradas e integridade confirmada.".to_string(),
        Some(e) => e.message.clone(),
    };
    if let Some(m) = active_manifest.as_mut() {
        if verify_error.is_none() {
            // A assinatura do perfil ativo passa a refletir as pastas originais restauradas.
            if let Some(active_profile) = &active {
                let original_sources: Vec<StatePath> = target
                    .state_paths
                    .iter()
                    .map(|sp| StatePath {
                        id: sp.id.clone(),
                        label: sp.label.clone(),
                        path: sp.path.clone(),
                        kind: PathKind::Dir,
                    })
                    .collect();
                if let Ok((sig, sha)) =
                    refresh_manifest_signature_from_sources(&vault, &active_profile.id, m, &original_sources, &filter)
                {
                    let mut info = info_from_manifest(m, active_profile.snapshot.as_ref());
                    info.source_signature = sig;
                    info.manifest_sha256 = sha;
                    let _ = store_profile_snapshot(engine, &target.id, &active_profile.id, &info, false);
                }
            }
        }
    }
    let target_id = target.id.clone();
    let deactivate = engine.mutate_config(move |cfg| {
        if let Some(t) = cfg.targets.iter_mut().find(|t| t.id == target_id) {
            t.junction.active = false;
            t.junction.started_at = None;
            t.junction.original_backups = Vec::new();
        }
        Ok(())
    });
    if let Err(e) = deactivate {
        if let Some(err) = verify_error {
            tracker.fail(4, format!("{} {}", err.message, e.message));
            engine.finish_record(
                &base,
                &tracker,
                OperationStatus::Error,
                format!("{} {}", err.message, e.message),
                Some(err.code.clone()),
                false,
                None,
                bytes_moved,
            );
            return Err(err);
        }
        return Err(fail_stage(engine, &base, &mut tracker, 4, e));
    }
    if let Some(err) = verify_error {
        let message = format!(
            "{} As ligações foram removidas e o estado Junction foi desativado, mas a verificação falhou.",
            err.message
        );
        tracker.fail(4, message.clone());
        engine.finish_record(
            &base,
            &tracker,
            OperationStatus::Error,
            message.clone(),
            Some(err.code.clone()),
            false,
            None,
            bytes_moved,
        );
        return Err(AppError::new(err.code, message));
    }
    tracker.done(4, Some(verify_detail));

    bytes_moved = bytes_moved.saturating_add(restored_bytes);
    let message = format!(
        "Modo Junction desativado e pastas originais restauradas ({}). As cópias de segurança permanecem em junction-backups/{}.",
        format_bytes(restored_bytes),
        target.id
    );
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(&base, &tracker, OperationStatus::Success, message, None, false, None, bytes_moved);
    Ok(record)
}

// ---------------------------------------------------------------------------
// Troca de conta em modo Junction
// ---------------------------------------------------------------------------

struct JunctionSwapVerify {
    key: Option<VaultKey>,
    matched: Vec<process::MatchedProcess>,
    previous_active: Profile,
    prior_links: Vec<Option<PathBuf>>,
}

fn revert_junction_memory(
    target: &TargetConfig,
    prior_links: &[Option<PathBuf>],
    links_changed: bool,
    cred_backup: &Option<Vec<u8>>,
) -> Vec<String> {
    let mut errs = Vec::new();
    if links_changed {
        errs.extend(restore_link_targets(target, prior_links));
    }
    if let Some(backup) = cred_backup {
        if !target.credentials.is_empty() {
            if let Err(e) = wincred::apply_credential_snapshot(&target.credentials, Some(backup.as_slice())) {
                errs.push(format!("credenciais: {}", e.message));
            }
        }
    }
    errs
}

#[allow(clippy::too_many_arguments)]
fn fail_junction_swap(
    engine: &Engine,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    source_err: AppError,
    target: &TargetConfig,
    prior_links: &[Option<PathBuf>],
    links_changed: bool,
    cred_backup: &Option<Vec<u8>>,
    bytes_moved: u64,
    spawned_pid: Option<u32>,
) -> AppError {
    if let Some(pid) = spawned_pid {
        let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
    }
    let errs = revert_junction_memory(target, prior_links, links_changed, cred_backup);
    if errs.is_empty() {
        let message = format!(
            "{} O estado anterior foi reposto em memória (ligações e credenciais).",
            source_err.message
        );
        fail_rolled_back(engine, base, tracker, stage, &source_err, message, None, bytes_moved)
    } else {
        let message = format!(
            "{} Falhou também a reposição em memória: {}. Verifique as ligações e reative o modo Junction se necessário.",
            source_err.message,
            errs.join(" | ")
        );
        tracker.fail(stage, message.clone());
        engine.finish_record(
            base,
            tracker,
            OperationStatus::Error,
            message.clone(),
            Some(source_err.code.clone()),
            false,
            None,
            bytes_moved,
        );
        AppError::new(source_err.code, message)
    }
}

pub fn swap_junction_impl(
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
    let single = single_root(&target);

    // Fase 0 — A verificar processo
    tracker.start(0, Some("A verificar o estado do modo Junction e do cliente…".to_string()));
    let ctx_res: AppResult<JunctionSwapVerify> = (|| {
        if target.mode != SwapMode::Junction {
            return Err(AppError::new("wrong_mode", "O target não está em modo Junction."));
        }
        if !target.junction.active {
            return Err(AppError::new(
                "junction_not_active",
                "O modo Junction está selecionado mas não está ativado. Ative-o nas Definições antes de trocar de conta.",
            ));
        }
        for sp in &target.state_paths {
            if sp.kind != PathKind::Dir {
                return Err(AppError::new(
                    "junction_unsupported_entry",
                    format!("A raiz '{}' não é uma pasta; o modo Junction só suporta pastas.", sp.path),
                ));
            }
        }
        let key = engine.unlocked_key()?;
        let previous_active = target
            .active_profile()
            .cloned()
            .ok_or_else(|| AppError::new("no_active_profile", "Não existe conta ativa no modo Junction. Reative o modo Junction."))?;
        let mut prior_links: Vec<Option<PathBuf>> = Vec::new();
        for sp in &target.state_paths {
            let original = Path::new(&sp.path);
            let expected_live = snapshot::junction_live_dir(&vault, &previous_active.id, &sp.id, single);
            if !junction::is_link(original) || !junction::link_points_to(original, &expected_live) {
                return Err(AppError::new(
                    "junction_inconsistent",
                    format!(
                        "A ligação '{}' não aponta para a pasta do perfil ativo '{}'. Reative o modo Junction nas Definições antes de trocar de conta.",
                        sp.path, previous_active.alias
                    ),
                ));
            }
            prior_links.push(junction::link_target(original));
        }
        let manifest = snapshot::read_manifest(&vault, &profile.id)?;
        match &manifest {
            Some(m) => {
                snapshot::validate_manifest(m)?;
                transaction::roots_match_target(&m.roots, &target).map_err(|msg| {
                    AppError::new(
                        "state_paths_changed",
                        format!("{msg} Recapture a conta em modo Junction antes de trocar."),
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
        Ok(JunctionSwapVerify { key, matched, previous_active, prior_links })
    })();
    let JunctionSwapVerify { key, matched, previous_active, prior_links } = match ctx_res {
        Ok(c) => c,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    if matched.is_empty() {
        tracker.done(0, Some("Modo Junction ativo; cliente fechado.".to_string()));
    } else {
        tracker.done(
            0,
            Some(format!("Modo Junction ativo; {} processo(s) do cliente em execução.", matched.len())),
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

    // Fase 2 — A guardar conta atual (auto-save)
    let mut bytes_moved = 0u64;
    if previous_active.awaiting_auth {
        tracker.skip(
            2,
            Some(format!(
                "A conta ativa '{}' está por autenticar e não é guardada automaticamente.",
                previous_active.alias
            )),
        );
    } else {
        tracker.start(2, Some(format!("A guardar a conta ativa '{}'…", previous_active.alias)));
        match capture_profile_live(&vault, &target, &previous_active.id, &filter, key.as_ref(), true) {
            Ok(outcome) => {
                if let Err(e) = store_profile_snapshot(engine, &target.id, &previous_active.id, &outcome.info, false) {
                    return Err(fail_stage(engine, &base, &mut tracker, 2, e));
                }
                bytes_moved = bytes_moved.saturating_add(outcome.bytes_copied);
                tracker.done(
                    2,
                    Some(format!(
                        "'{}' guardada: {} ficheiro(s), {}.",
                        previous_active.alias,
                        outcome.info.file_count,
                        format_bytes(outcome.info.total_bytes)
                    )),
                );
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
        }
    }

    // O manifesto do perfil de destino pode ter sido recapturado no auto-save (conta já ativa).
    let mut manifest = match snapshot::read_manifest(&vault, &profile.id) {
        Ok(m) => m,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 4, e)),
    };
    if let Some(m) = &manifest {
        let check: AppResult<()> = (|| {
            snapshot::validate_manifest(m)?;
            transaction::roots_match_target(&m.roots, &target).map_err(|msg| {
                AppError::new(
                    "state_paths_changed",
                    format!("{msg} Recapture a conta em modo Junction antes de trocar."),
                )
            })
        })();
        if let Err(e) = check {
            return Err(fail_stage(engine, &base, &mut tracker, 4, e));
        }
    }

    let active = target.active_profile().cloned();
    let same_as_active = active.as_ref().map(|a| a.id == profile.id).unwrap_or(false);
    let mut links_changed = false;
    let mut cred_backup: Option<Vec<u8>> = None;
    let mut pending_snapshot: Option<SnapshotInfo> = None;

    if same_as_active {
        tracker.skip(3, Some("Conta já ativa; não é necessário rollback nem reposicionamento de ligações.".to_string()));
        tracker.skip(4, Some("Conta já ativa; as ligações já apontam para o perfil.".to_string()));
    } else {
        // Fase 3 — Em Junction o rollback é em memória; não há backup em disco.
        tracker.skip(
            3,
            Some("Modo Junction: rollback assegurado em memória (ligações e credenciais); não é criado backup em disco.".to_string()),
        );

        // Fase 4 — A aplicar snapshot (preparar dados vivos + reposicionar ligações + credenciais)
        tracker.start(4, Some("A preparar os dados do perfil e a reposicionar as ligações…".to_string()));
        let prep_res: AppResult<String> = (|| {
            let mut any_existing = false;
            let mut materialized_files = 0u64;
            let mut materialized_bytes = 0u64;
            let mut kept_files = 0u64;
            for sp in &target.state_paths {
                let live = snapshot::junction_live_dir(&vault, &profile.id, &sp.id, single);
                fs::create_dir_all(&live)?;
                if let Some(m) = manifest.as_ref() {
                    let live_state = StatePath {
                        id: sp.id.clone(),
                        label: sp.label.clone(),
                        path: live.to_string_lossy().to_string(),
                        kind: PathKind::Dir,
                    };
                    let existing = collect_managed(&live_state, &filter)?.len() as u64;
                    if existing == 0 {
                        let (files, bytes) = apply_manifest_to_live_dir(
                            &vault,
                            &profile.id,
                            Some(m),
                            key.as_ref(),
                            &live,
                            &sp.id,
                            &filter,
                        )?;
                        materialized_files += files;
                        materialized_bytes = materialized_bytes.saturating_add(bytes);
                    } else {
                        any_existing = true;
                        kept_files += existing;
                    }
                }
            }
            bytes_moved = bytes_moved.saturating_add(materialized_bytes);
            if manifest.is_some() && any_existing {
                // Os dados vivos do perfil são a verdade em Junction: sincronizar o snapshot.
                let outcome = capture_profile_live(&vault, &target, &profile.id, &filter, key.as_ref(), false)?;
                bytes_moved = bytes_moved.saturating_add(outcome.bytes_copied);
                store_profile_snapshot(engine, &target.id, &profile.id, &outcome.info, false)?;
                manifest = Some(outcome.manifest.clone());
            }
            let mut detail = if materialized_files > 0 {
                format!(
                    "Dados do perfil materializados no cofre ({} ficheiro(s), {}).",
                    materialized_files,
                    format_bytes(materialized_bytes)
                )
            } else if kept_files > 0 {
                format!("Dados vivos do perfil mantidos ({} ficheiro(s)).", kept_files)
            } else if manifest.is_some() {
                "Dados do perfil preparados no cofre.".to_string()
            } else {
                "Pasta de dados do perfil vazia (conta por autenticar).".to_string()
            };
            // Credenciais: guardar backup em memória antes de tocar no Cofre do SO.
            if !target.credentials.is_empty() {
                let (backup, _) = wincred::build_credential_snapshot(&target.credentials)?;
                cred_backup = Some(backup);
            }
            // Reposicionar ligações.
            links_changed = true;
            repoint_links(&vault, &target, &profile.id, &prior_links)?;
            // Aplicar credenciais do perfil.
            if let Some(backup) = cred_backup.clone() {
                let target_creds = snapshot::read_credentials_snapshot(&vault, &profile.id)?;
                if let Err(e) = wincred::apply_credential_snapshot(&target.credentials, target_creds.as_deref()) {
                    let revert = revert_junction_memory(&target, &prior_links, true, &Some(backup));
                    let message = if revert.is_empty() {
                        format!("{} As ligações e credenciais anteriores foram repostas.", e.message)
                    } else {
                        format!("{} Falhou também a reposição: {}", e.message, revert.join(" | "))
                    };
                    return Err(AppError::new(e.code, message));
                }
                detail.push_str(" Credenciais do sistema sincronizadas.");
            }
            detail.push_str(" Ligações reposicionadas.");
            Ok(detail)
        })();
        match prep_res {
            Ok(detail) => tracker.done(4, Some(detail)),
            Err(e) => {
                // Se as ligações já tinham sido alteradas, o erro já tentou reverter;
                // garantir que o estado anterior fica reposto e registar em conformidade.
                if links_changed || cred_backup.is_some() {
                    return Err(fail_junction_swap(
                        engine,
                        &base,
                        &mut tracker,
                        4,
                        e,
                        &target,
                        &prior_links,
                        links_changed,
                        &cred_backup,
                        bytes_moved,
                        None,
                    ));
                }
                return Err(fail_stage(engine, &base, &mut tracker, 4, e));
            }
        }
    }

    // Fase 5 — A verificar SHA-256
    if let Some(m) = manifest.as_mut() {
        tracker.start(5, Some("A verificar as ligações e a integridade SHA-256 dos dados…".to_string()));
        let live_sources = junction_live_sources(&vault, &target, &profile.id);
        let previous_info = engine
            .config_snapshot()
            .target(&target.id)
            .and_then(|t| t.profile(&profile.id))
            .and_then(|p| p.snapshot.clone());
        let verify_res: AppResult<(SnapshotInfo, String)> = (|| {
            for sp in &target.state_paths {
                let original = Path::new(&sp.path);
                let live = snapshot::junction_live_dir(&vault, &profile.id, &sp.id, single);
                if !junction::is_link(original) || !junction::link_points_to(original, &live) {
                    return Err(AppError::new(
                        "junction_verify_failed",
                        format!("A ligação de '{}' não aponta para a pasta do cofre do perfil.", sp.path),
                    ));
                }
            }
            let (files, bytes) = transaction::verify_state_against_sources(&m.roots, &live_sources, &filter)?;
            let (sig, sha) = refresh_manifest_signature_from_sources(&vault, &profile.id, m, &live_sources, &filter)?;
            let mut info = info_from_manifest(m, previous_info.as_ref());
            info.source_signature = sig;
            info.manifest_sha256 = sha;
            let detail = format!(
                "Ligações e integridade confirmadas: {} ficheiro(s), {}.",
                files,
                format_bytes(bytes)
            );
            Ok((info, detail))
        })();
        match verify_res {
            Ok((info, detail)) => {
                pending_snapshot = Some(info);
                tracker.done(5, Some(detail));
            }
            Err(e) => {
                if !same_as_active {
                    return Err(fail_junction_swap(
                        engine,
                        &base,
                        &mut tracker,
                        5,
                        e,
                        &target,
                        &prior_links,
                        links_changed,
                        &cred_backup,
                        bytes_moved,
                        None,
                    ));
                }
                return Err(fail_stage(engine, &base, &mut tracker, 5, e));
            }
        }
    } else {
        tracker.skip(
            5,
            Some("Conta sem snapshot (por autenticar); a integridade será verificada após a captura.".to_string()),
        );
    }

    // Fase 6 — A relançar cliente
    tracker.start(6, Some("A relançar o cliente…".to_string()));
    let should_launch = relaunch && target.relaunch_after_swap;
    let mut spawned_pid: Option<u32> = None;
    let mut skip_reason: Option<String> = None;
    if !should_launch {
        skip_reason = Some("Relançamento desativado para esta operação.".to_string());
    } else if target.executable_path.trim().is_empty() {
        skip_reason = Some("Executável não configurado; relançamento ignorado.".to_string());
    } else {
        match spawn_for_profile(&vault, &target, Some(&profile), false) {
            Ok(pid) => spawned_pid = Some(pid),
            Err(e) => {
                if !same_as_active {
                    return Err(fail_junction_swap(
                        engine,
                        &base,
                        &mut tracker,
                        6,
                        e,
                        &target,
                        &prior_links,
                        links_changed,
                        &cred_backup,
                        bytes_moved,
                        None,
                    ));
                }
                return Err(fail_stage(engine, &base, &mut tracker, 6, e));
            }
        }
    }

    // Finalizar configuração: só depois de tudo verificado e lançado.
    let target_id = target.id.clone();
    let profile_id = profile.id.clone();
    let pending_clone = pending_snapshot.clone();
    let finalize_res = engine.mutate_config(move |cfg| {
        let t = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id)
            .ok_or_else(|| AppError::not_found("Target"))?;
        let p = t
            .profile_mut(&profile_id)
            .ok_or_else(|| AppError::not_found("Perfil"))?;
        if let Some(info) = pending_clone.clone() {
            p.snapshot = Some(info);
        }
        p.last_used_at = Some(crate::engine::now_iso());
        p.updated_at = crate::engine::now_iso();
        t.active_profile_id = Some(profile_id.clone());
        Ok(())
    });
    if let Err(e) = finalize_res {
        if !same_as_active {
            return Err(fail_junction_swap(
                engine,
                &base,
                &mut tracker,
                6,
                e,
                &target,
                &prior_links,
                links_changed,
                &cred_backup,
                bytes_moved,
                spawned_pid,
            ));
        }
        return Err(fail_stage(engine, &base, &mut tracker, 6, e));
    }
    if let Some(reason) = skip_reason {
        tracker.skip(6, Some(reason));
    } else {
        tracker.done(6, Some(format!("Cliente relançado (PID {}).", spawned_pid.unwrap_or_default())));
    }

    let message = if same_as_active {
        format!(
            "Conta '{}' já estava ativa em modo Junction; snapshot atualizado e cliente relançado.",
            profile.alias
        )
    } else if manifest.is_some() {
        format!("Conta '{}' ativada com sucesso em modo Junction.", profile.alias)
    } else {
        format!("Conta '{}' ativada em modo Junction (por autenticar; dados vazios).", profile.alias)
    };
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(&base, &tracker, OperationStatus::Success, message, None, false, None, bytes_moved);
    Ok(record)
}

pub fn restore_links_public(target: &TargetConfig, prior: &[Option<PathBuf>]) -> Vec<String> {
    restore_link_targets(target, prior)
}

pub fn repoint_links_public(
    vault: &Path,
    target: &TargetConfig,
    next_profile_id: &str,
    prior: &[Option<PathBuf>],
) -> AppResult<()> {
    repoint_links(vault, target, next_profile_id, prior)
}
