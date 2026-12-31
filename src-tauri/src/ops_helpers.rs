//! Helpers partilhados pelas operações de longa duração.

use crate::crypto::{self, VaultKey};
use crate::engine::{self, Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::{self, collect_managed, PathFilter};
use crate::models::*;
use crate::pathutil::long_path;
use crate::process::{self, TemplateCtx};
use crate::progress::ProgressTracker;
use crate::snapshot::{self, CaptureOutcome, CaptureRoot, SnapshotManifest};
use crate::transaction::{self, RollbackMeta};
use crate::wincred;
use std::collections::HashSet;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

pub const SWAP_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("close_client", "A fechar cliente"),
    ("autosave", "A guardar conta atual (auto-save)"),
    ("rollback", "A criar rollback"),
    ("apply", "A aplicar snapshot"),
    ("verify_hash", "A verificar SHA-256"),
    ("relaunch", "A relançar cliente"),
];

pub const CAPTURE_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("close_client", "A fechar cliente"),
    ("capture", "A capturar snapshot"),
    ("verify_hash", "A verificar SHA-256"),
];

pub const JUNCTION_ENABLE_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar pré-condições"),
    ("close_client", "A fechar cliente"),
    ("autosave", "A guardar conta atual (auto-save)"),
    ("backup", "A criar cópia de segurança"),
    ("link", "A ligar pastas ao cofre (Junction)"),
    ("verify_hash", "A verificar links e integridade"),
];

pub const JUNCTION_UNDO_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar pré-condições"),
    ("close_client", "A fechar cliente"),
    ("autosave", "A guardar conta atual (auto-save)"),
    ("restore", "A restaurar pastas originais"),
    ("verify_hash", "A verificar estado restaurado"),
];

pub const ROLLBACK_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("close_client", "A fechar cliente"),
    ("verify_backup", "A verificar backup de rollback"),
    ("apply", "A restaurar estado"),
    ("verify_hash", "A verificar SHA-256"),
    ("config", "A atualizar configuração"),
    ("relaunch", "A relançar cliente"),
];

pub const CLEAN_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("close_client", "A fechar cliente"),
    ("autosave", "A guardar conta atual (auto-save)"),
    ("prepare", "A preparar conta limpa"),
    ("launch", "A lançar cliente"),
];

pub const NEW_CAPTURE_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("close_client", "A fechar cliente"),
    ("prepare", "A preparar dados do novo perfil"),
    ("capture", "A capturar snapshot"),
    ("verify_hash", "A verificar SHA-256"),
    ("activate", "A ativar novo perfil"),
    ("relaunch", "A relançar cliente"),
];

pub const PARALLEL_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("prepare", "A preparar dados isolados"),
    ("launch", "A lançar cliente"),
];

pub const LAUNCH_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("launch", "A lançar cliente"),
];

pub const ISOLATED_TEST_PLAN: &[(&str, &str)] = &[
    ("prepare", "A preparar pasta de teste"),
    ("launch", "A lançar cliente em modo isolado"),
    ("observe", "A observar criação de dados"),
    ("finish", "A terminar teste"),
];

// ---------------------------------------------------------------------------
// Formatação e utilidades
// ---------------------------------------------------------------------------

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut idx = 0usize;
    while value >= 1024.0 && idx < UNITS.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[idx])
    }
}

pub fn parse_filter(target: &TargetConfig) -> AppResult<PathFilter> {
    PathFilter::new(&target.includes, &target.excludes)
}

pub fn rollback_link(url_component: &str) -> String {
    // Usado para nomes de pastas de segurança; mantém apenas caracteres seguros.
    url_component
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

pub fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

// ---------------------------------------------------------------------------
// Registos de falha / rollback
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn fail_simple(
    engine: &Engine,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    err: AppError,
    status: OperationStatus,
    rolled_back: bool,
    rollback_id: Option<String>,
    bytes_moved: u64,
) -> AppError {
    tracker.fail(stage, err.message.clone());
    engine.finish_record(
        base,
        tracker,
        status,
        err.message.clone(),
        Some(err.code.clone()),
        rolled_back,
        rollback_id,
        bytes_moved,
    );
    err
}

pub fn fail_stage(
    engine: &Engine,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    err: AppError,
) -> AppError {
    fail_simple(engine, base, tracker, stage, err, OperationStatus::Error, false, None, 0)
}

/// Regista uma operação que falhou mas cujo estado anterior foi reposto.
#[allow(clippy::too_many_arguments)]
pub fn fail_rolled_back(
    engine: &Engine,
    base: &RecordBase,
    tracker: &mut ProgressTracker,
    stage: usize,
    source_err: &AppError,
    message: String,
    rollback_id: Option<String>,
    bytes_moved: u64,
) -> AppError {
    tracker.fail(stage, message.clone());
    engine.finish_record(
        base,
        tracker,
        OperationStatus::RolledBack,
        message.clone(),
        Some(source_err.code.clone()),
        true,
        rollback_id,
        bytes_moved,
    );
    AppError::new(source_err.code.clone(), message)
}

// ---------------------------------------------------------------------------
// Origem/destino por modo
// ---------------------------------------------------------------------------

pub fn isolated_data_state(vault: &Path, profile_id: &str) -> StatePath {
    StatePath {
        id: "data".to_string(),
        label: "data".to_string(),
        path: snapshot::isolated_data_dir(vault, profile_id).to_string_lossy().to_string(),
        kind: PathKind::Dir,
    }
}

pub fn junction_live_sources(vault: &Path, target: &TargetConfig, profile_id: &str) -> Vec<StatePath> {
    let single = target.state_paths.len() == 1;
    target
        .state_paths
        .iter()
        .map(|sp| StatePath {
            id: sp.id.clone(),
            label: sp.label.clone(),
            path: snapshot::junction_live_dir(vault, profile_id, &sp.id, single)
                .to_string_lossy()
                .to_string(),
            kind: PathKind::Dir,
        })
        .collect()
}

/// Fontes de estado "vivo" de um perfil, com ids de raiz coerentes com o manifesto.
pub fn live_sources_for_mode(
    vault: &Path,
    target: &TargetConfig,
    profile_id: &str,
    mode: &SwapMode,
) -> Vec<StatePath> {
    match mode {
        SwapMode::SnapshotSwap => target.state_paths.clone(),
        SwapMode::Isolated => vec![isolated_data_state(vault, profile_id)],
        SwapMode::Junction => junction_live_sources(vault, target, profile_id),
    }
}

pub fn original_capture_roots(target: &TargetConfig) -> Vec<CaptureRoot> {
    target
        .state_paths
        .iter()
        .map(|sp| CaptureRoot {
            root_id: sp.id.clone(),
            label: sp.label.clone(),
            kind: sp.kind.clone(),
            source_path: PathBuf::from(&sp.path),
            manifest_source_path: sp.path.clone(),
        })
        .collect()
}

/// Raízes a capturar para um perfil. Em Isolated/Junction `live_profile_id` indica
/// o perfil cujos dados vivos são lidos (pode diferir do perfil de destino da captura).
pub fn build_capture_roots(
    vault: &Path,
    target: &TargetConfig,
    live_profile_id: &str,
    mode: &SwapMode,
) -> Vec<CaptureRoot> {
    match mode {
        SwapMode::SnapshotSwap => original_capture_roots(target),
        SwapMode::Isolated => {
            let first = target.state_paths.first();
            let fallback_label = first
                .map(|s| {
                    if s.label.trim().is_empty() {
                        "data".to_string()
                    } else {
                        s.label.clone()
                    }
                })
                .unwrap_or_else(|| "data".to_string());
            vec![CaptureRoot {
                root_id: "data".to_string(),
                label: fallback_label,
                kind: PathKind::Dir,
                source_path: snapshot::isolated_data_dir(vault, live_profile_id),
                manifest_source_path: first
                    .map(|s| s.path.clone())
                    .unwrap_or_else(|| "data".to_string()),
            }]
        }
        SwapMode::Junction => {
            let single = target.state_paths.len() == 1;
            target
                .state_paths
                .iter()
                .map(|sp| CaptureRoot {
                    root_id: sp.id.clone(),
                    label: sp.label.clone(),
                    kind: PathKind::Dir,
                    source_path: snapshot::junction_live_dir(vault, live_profile_id, &sp.id, single),
                    manifest_source_path: sp.path.clone(),
                })
                .collect()
        }
    }
}

pub fn sources_to_pairs(sources: &[StatePath]) -> Vec<(String, StatePath)> {
    sources.iter().map(|s| (s.id.clone(), s.clone())).collect()
}

pub fn signature_of_sources(sources: &[StatePath], filter: &PathFilter) -> AppResult<String> {
    filter::signature_for_sources(&sources_to_pairs(sources), filter)
}

pub fn state_has_managed_files(sources: &[StatePath], filter: &PathFilter) -> AppResult<u64> {
    let mut total = 0u64;
    for s in sources {
        total += collect_managed(s, filter)?.len() as u64;
    }
    Ok(total)
}

// ---------------------------------------------------------------------------
// Captura e persistência de snapshot
// ---------------------------------------------------------------------------

pub fn credentials_for_capture(
    vault: &Path,
    target: &TargetConfig,
    store_profile_id: &str,
    rebuild: bool,
) -> AppResult<(Option<Vec<u8>>, u32)> {
    if rebuild {
        if target.credentials.is_empty() {
            Ok((None, 0))
        } else {
            let (bytes, count) = wincred::build_credential_snapshot(&target.credentials)?;
            Ok((Some(bytes), count))
        }
    } else {
        let existing = snapshot::read_credentials_snapshot(vault, store_profile_id)?;
        let count = wincred::credential_snapshot_present_count(existing.as_deref());
        Ok((existing, count))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn do_capture(
    vault: &Path,
    store_profile_id: &str,
    target: &TargetConfig,
    roots: Vec<CaptureRoot>,
    filter: &PathFilter,
    key: Option<&VaultKey>,
    rebuild_credentials: bool,
) -> AppResult<CaptureOutcome> {
    let (cred_bytes, cred_count) =
        credentials_for_capture(vault, target, store_profile_id, rebuild_credentials)?;
    snapshot::capture_snapshot(
        vault,
        store_profile_id,
        &target.id,
        roots,
        filter,
        key,
        cred_bytes.as_deref(),
        cred_count,
    )
}

/// Captura os dados vivos do próprio perfil (modo define onde vivem).
#[allow(clippy::too_many_arguments)]
pub fn capture_profile_live(
    vault: &Path,
    target: &TargetConfig,
    profile_id: &str,
    filter: &PathFilter,
    key: Option<&VaultKey>,
    rebuild_credentials: bool,
) -> AppResult<CaptureOutcome> {
    let roots = build_capture_roots(vault, target, profile_id, &target.mode);
    do_capture(vault, profile_id, target, roots, filter, key, rebuild_credentials)
}

pub fn store_profile_snapshot(
    engine: &Engine,
    target_id: &str,
    profile_id: &str,
    info: &SnapshotInfo,
    clear_awaiting: bool,
) -> AppResult<()> {
    let info = info.clone();
    engine.mutate_config(|cfg| {
        let target = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id)
            .ok_or_else(|| AppError::not_found("Target"))?;
        let profile = target
            .profile_mut(profile_id)
            .ok_or_else(|| AppError::not_found("Perfil"))?;
        profile.snapshot = Some(info.clone());
        profile.updated_at = engine::now_iso();
        if clear_awaiting {
            profile.awaiting_auth = false;
        }
        Ok(())
    })
}

/// Recria `SnapshotInfo` a partir do manifesto, preservando a contagem de credenciais.
pub fn info_from_manifest(manifest: &SnapshotManifest, previous: Option<&SnapshotInfo>) -> SnapshotInfo {
    SnapshotInfo {
        captured_at: manifest.captured_at.clone(),
        file_count: manifest.file_count,
        total_bytes: manifest.total_bytes,
        source_signature: manifest.source_signature.clone(),
        manifest_sha256: previous.map(|p| p.manifest_sha256.clone()).unwrap_or_default(),
        encrypted: manifest.encrypted,
        credential_count: previous.map(|p| p.credential_count).unwrap_or(0),
    }
}

/// Reescreve a assinatura de origem no manifesto e devolve (assinatura, sha do manifesto).
pub fn rewrite_manifest_signature(
    vault: &Path,
    profile_id: &str,
    manifest: &mut SnapshotManifest,
    signature: String,
) -> AppResult<(String, String)> {
    let sha = transaction::update_manifest_signature(vault, profile_id, manifest, signature.clone())?;
    Ok((signature, sha))
}

/// Recalcula a assinatura das fontes indicadas, atualiza o manifesto e devolve os valores.
pub fn refresh_manifest_signature_from_sources(
    vault: &Path,
    profile_id: &str,
    manifest: &mut SnapshotManifest,
    sources: &[StatePath],
    filter: &PathFilter,
) -> AppResult<(String, String)> {
    let sig = signature_of_sources(sources, filter)?;
    rewrite_manifest_signature(vault, profile_id, manifest, sig)
}

pub fn update_snapshot_info_signature(
    engine: &Engine,
    target_id: &str,
    profile_id: &str,
    sig: &str,
    manifest_sha: &str,
) -> AppResult<()> {
    engine.mutate_config(|cfg| {
        if let Some(t) = cfg.targets.iter_mut().find(|t| t.id == target_id) {
            if let Some(p) = t.profile_mut(profile_id) {
                if let Some(s) = &mut p.snapshot {
                    s.source_signature = sig.to_string();
                    s.manifest_sha256 = manifest_sha.to_string();
                }
                p.updated_at = engine::now_iso();
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Limpeza de ficheiros geridos / aplicação em pastas vivas
// ---------------------------------------------------------------------------

pub fn cleanup_empty_dirs(dir_root: &Path, filter: &PathFilter) {
    let walk_root = long_path(dir_root);
    if !walk_root.is_dir() {
        return;
    }
    let dirs: Vec<PathBuf> = walkdir::WalkDir::new(&walk_root)
        .follow_links(false)
        .contents_first(true)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.depth() > 0 && e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect();
    for d in dirs {
        let rel = filter::rel_from_root(&walk_root, &d);
        if filter.matches_excludes(&rel) {
            continue;
        }
        if let Ok(mut rd) = fs::read_dir(&d) {
            if rd.next().is_none() {
                let _ = fs::remove_dir(&d);
            }
        }
    }
}

/// Remove todos os ficheiros geridos das raízes indicadas. Devolve (ficheiros, bytes).
pub fn remove_managed_files(sources: &[StatePath], filter: &PathFilter) -> AppResult<(u64, u64)> {
    let mut files = 0u64;
    let mut bytes = 0u64;
    for sp in sources {
        let managed = collect_managed(sp, filter)?;
        for f in managed {
            match fs::remove_file(long_path(&f.abs)) {
                Ok(()) => {
                    files += 1;
                    bytes = bytes.saturating_add(f.size);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(AppError::io(
                        format!("Não foi possível remover '{}'", f.abs.display()),
                        e,
                    ))
                }
            }
        }
    }
    for sp in sources {
        if sp.kind == PathKind::Dir {
            cleanup_empty_dirs(Path::new(&sp.path), filter);
        }
    }
    Ok((files, bytes))
}

pub fn apply_empty_state(target: &TargetConfig, filter: &PathFilter) -> AppResult<(u64, u64)> {
    remove_managed_files(&target.state_paths, filter)
}

/// Aplica um snapshot (ou o estado vazio, se `manifest` for `None`) a uma pasta viva.
/// Os ficheiros são preparados em temporários irmãos, validados por SHA-256 e só depois
/// consolidados; ficheiros geridos antigos que não pertencem ao snapshot são removidos.
/// `root_id` identifica a raiz do manifesto a materializar (em Isolated é sempre "data").
#[allow(clippy::too_many_arguments)]
pub fn apply_manifest_to_live_dir(
    vault: &Path,
    profile_id: &str,
    manifest: Option<&SnapshotManifest>,
    key: Option<&VaultKey>,
    live_dir: &Path,
    root_id: &str,
    filter: &PathFilter,
) -> AppResult<(u64, u64)> {
    let live_dir = long_path(live_dir);
    fs::create_dir_all(&live_dir)?;
    let live_state = StatePath {
        id: root_id.to_string(),
        label: String::new(),
        path: live_dir.to_string_lossy().to_string(),
        kind: PathKind::Dir,
    };
    let old_files = collect_managed(&live_state, filter)?;

    let mut temps: Vec<(tempfile::NamedTempFile, PathBuf)> = Vec::new();
    let mut desired: HashSet<String> = HashSet::new();
    let mut bytes = 0u64;

    if let Some(m) = manifest {
        snapshot::validate_manifest(m)?;
        let root = m
            .roots
            .iter()
            .find(|r| r.root_id == root_id)
            .ok_or_else(|| {
                AppError::new(
                    "invalid_manifest",
                    format!("O snapshot do perfil não contém a raiz '{}'.", root_id),
                )
            })?;
        if root.kind != PathKind::Dir {
            return Err(AppError::new(
                "invalid_manifest",
                format!("A raiz '{}' do snapshot não é uma pasta.", root_id),
            ));
        }
        let base = long_path(
            &snapshot::snapshot_dir(vault, profile_id)
                .join("roots")
                .join(root_id),
        );
        for entry in &root.entries {
            let rel = filter::safe_rel_path(&entry.rel_path).ok_or_else(|| {
                AppError::new("invalid_manifest", "Caminho inválido no manifesto do snapshot.")
            })?;
            let src = base.join(&rel);
            if !src.is_file() {
                return Err(AppError::new(
                    "snapshot_corrupt",
                    format!("Ficheiro em falta no snapshot: '{}'.", entry.rel_path),
                ));
            }
            let dest = live_dir.join(&rel);
            let parent = dest
                .parent()
                .ok_or_else(|| AppError::invalid(format!("Destino inválido: {}", dest.display())))?;
            fs::create_dir_all(parent)?;
            let tmp = tempfile::NamedTempFile::new_in(parent)?;
            // O destino já está no formato estendido porque `live_dir` foi normalizado.
            let (size, sha) = {
                let mut writer = BufWriter::new(tmp.as_file());
                let res = crypto::read_snapshot_file_to_writer(&src, &mut writer, key)?;
                writer.flush()?;
                res
            };
            if size != entry.size || sha != entry.sha256 {
                return Err(AppError::new(
                    "snapshot_corrupt",
                    format!("Integridade SHA-256 violada em '{}'.", entry.rel_path),
                ));
            }
            tmp.as_file().sync_all()?;
            desired.insert(entry.rel_path.clone());
            temps.push((tmp, dest));
            bytes = bytes.saturating_add(size);
        }
    }

    for old in &old_files {
        if !desired.contains(&old.rel) {
            match fs::remove_file(long_path(&old.abs)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(AppError::io(
                        format!("Não foi possível remover '{}'", old.abs.display()),
                        e,
                    ))
                }
            }
        }
    }

    let mut count = 0u64;
    for (tmp, dest) in temps {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        tmp.persist(&dest).map_err(|e| {
            AppError::io(
                format!("Não foi possível consolidar '{}'", dest.display()),
                e.error,
            )
        })?;
        count += 1;
    }
    cleanup_empty_dirs(&live_dir, filter);
    Ok((count, bytes))
}

// ---------------------------------------------------------------------------
// Lançamento de processos
// ---------------------------------------------------------------------------

/// Lança o cliente. `isolated` só pode ser verdadeiro com um perfil.
pub fn spawn_for_profile(
    vault: &Path,
    target: &TargetConfig,
    profile: Option<&Profile>,
    isolated: bool,
) -> AppResult<u32> {
    let exe_str = target.executable_path.trim();
    if exe_str.is_empty() {
        return Err(AppError::new(
            "executable_missing",
            "O executável do WorkBuddy não está configurado. Defina-o nas Definições.",
        ));
    }
    let exe = Path::new(exe_str);
    if !exe.is_file() {
        return Err(AppError::new(
            "executable_missing",
            format!("Executável não encontrado: {}", exe.display()),
        ));
    }
    let (args, env) = if let Some(p) = profile {
        let (args, env, _dir) = engine::build_launch_spec(vault, target, p, isolated)?;
        (args, env)
    } else {
        let ctx = TemplateCtx {
            profile_dir: String::new(),
            vault: vault.to_string_lossy().to_string(),
            profile_id: String::new(),
            profile_alias: String::new(),
            target_name: target.name.clone(),
        };
        let args = target
            .launch_args
            .iter()
            .map(|a| process::expand_template(a, &ctx))
            .collect::<Vec<_>>();
        let env = target
            .env
            .iter()
            .map(|e| (e.key.clone(), process::expand_template(&e.value, &ctx)))
            .collect::<Vec<_>>();
        (args, env)
    };
    let cwd = exe.parent().filter(|p| p.is_dir());
    process::spawn_detached(exe, &args, &env, cwd)
}

pub fn remove_profile_dir_best_effort(vault: &Path, profile_id: &str) {
    let _ = snapshot::remove_profile_storage(vault, profile_id);
}

#[allow(clippy::too_many_arguments)]
pub fn revert_snapshot_state(
    engine: &Engine,
    vault: &Path,
    target: &TargetConfig,
    filter: &PathFilter,
    key: Option<&VaultKey>,
    rollback: &RollbackMeta,
    prev_active: Option<String>,
) -> AppResult<()> {
    let staged = transaction::stage_restore_rollback(vault, rollback, target, filter, key)?;
    staged.commit()?;
    transaction::verify_state_against_roots(&rollback.roots, target, filter)?;
    if !target.credentials.is_empty() {
        if rollback.has_credentials {
            let bytes = transaction::rollback_credentials_bytes(vault, &rollback.id)?
                .ok_or_else(|| {
                    AppError::new(
                        "rollback_corrupt",
                        "Backup de credenciais do rollback em falta.",
                    )
                })?;
            wincred::apply_credential_snapshot(&target.credentials, Some(&bytes))?;
        }
    }
    let target_id = target.id.clone();
    engine.mutate_config(|cfg| {
        if let Some(t) = cfg.targets.iter_mut().find(|t| t.id == target_id) {
            let exists = prev_active
                .as_deref()
                .map(|id| t.profile(id).is_some())
                .unwrap_or(false);
            t.active_profile_id = if exists { prev_active.clone() } else { None };
        }
        Ok(())
    })?;
    let mut meta = rollback.clone();
    meta.restored_at = Some(engine::now_iso());
    transaction::write_rollback_meta(vault, &meta)?;
    Ok(())
}

/// Repõe um snapshot/manifesto imediatamente após falha na fase de preparação de um perfil novo.
pub fn cleanup_new_profile_storage(vault: &Path, profile_id: &str) {
    remove_profile_dir_best_effort(vault, profile_id);
}

pub fn ensure_isolated_shape(manifest: &SnapshotManifest) -> AppResult<()> {
    let ok = manifest.roots.len() == 1
        && manifest.roots[0].root_id == "data"
        && manifest.roots[0].kind == PathKind::Dir;
    if !ok {
        return Err(AppError::new(
            "snapshot_incompatible",
            "O snapshot deste perfil foi capturado noutro modo de troca. Recapture a conta no modo Isolado para a poder lançar.",
        ));
    }
    Ok(())
}

pub fn isolated_test_ctx(profile_dir: &Path, vault: &Path) -> TemplateCtx {
    TemplateCtx {
        profile_dir: profile_dir.to_string_lossy().to_string(),
        vault: vault.to_string_lossy().to_string(),
        profile_id: "teste".to_string(),
        profile_alias: "teste".to_string(),
        target_name: "teste".to_string(),
    }
}

/// Conta ficheiros e bytes de uma pasta (para o teste do modo isolado).
pub fn dir_file_stats(path: &Path) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    for e in walkdir::WalkDir::new(path).follow_links(false).into_iter().flatten() {
        if e.file_type().is_file() {
            files += 1;
            if let Ok(m) = e.metadata() {
                bytes = bytes.saturating_add(m.len());
            }
        }
    }
    (files, bytes)
}

// ---------------------------------------------------------------------------
// Novos perfis
// ---------------------------------------------------------------------------

pub fn build_new_profile(input: &CreateProfileInput, order: u32) -> AppResult<Profile> {
    if input.alias.trim().is_empty() {
        return Err(AppError::invalid("O alias do perfil não pode estar vazio."));
    }
    let color = if input.color.trim().starts_with('#') {
        input.color.trim().to_string()
    } else {
        "#ffb454".to_string()
    };
    let now = crate::engine::now_iso();
    Ok(Profile {
        id: uuid::Uuid::new_v4().to_string(),
        alias: input.alias.trim().to_string(),
        identifier: input.identifier.trim().to_string(),
        tag: input.tag.trim().to_string(),
        color,
        notes: input.notes.clone(),
        favorite: false,
        order,
        extra_args: input
            .extra_args
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        env: input
            .env
            .iter()
            .filter(|e| !e.key.trim().is_empty())
            .map(|e| EnvVar { key: e.key.trim().to_string(), value: e.value.clone() })
            .collect(),
        created_at: now.clone(),
        updated_at: now,
        last_used_at: None,
        awaiting_auth: true,
        snapshot: None,
    })
}

pub fn register_new_profile(
    engine: &Engine,
    target_id: &str,
    profile: &Profile,
    make_active: bool,
) -> AppResult<()> {
    let target_id_owned = target_id.to_string();
    let mut p = profile.clone();
    engine.mutate_config(move |cfg| {
        let t = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id_owned)
            .ok_or_else(|| AppError::not_found("Target"))?;
        if t.profile(&p.id).is_some() {
            return Err(AppError::new("profile_exists", "Já existe um perfil com este identificador."));
        }
        p.order = t.profiles.iter().map(|x| x.order + 1).max().unwrap_or(0);
        t.profiles.push(p.clone());
        if make_active {
            t.active_profile_id = Some(p.id.clone());
        }
        Ok(())
    })
}
