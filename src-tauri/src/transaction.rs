use crate::crypto::{read_snapshot_file_to_writer, sha256_hex, write_atomic, write_snapshot_from_reader, VaultKey};
use crate::error::{AppError, AppResult};
use crate::filter::{collect_managed, safe_rel_path, signature_from_roots, ManagedFile, PathFilter};
use crate::models::{LastRollbackInfo, PathKind, SwapMode, TargetConfig};
use crate::pathutil::long_path;
use crate::snapshot::{
    check_component, read_manifest, ManifestEntry, ManifestRoot, SnapshotManifest,
};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackMeta {
    pub id: String,
    pub operation_id: String,
    pub target_id: String,
    pub target_name: String,
    #[serde(default)]
    pub from_profile_id: Option<String>,
    #[serde(default)]
    pub from_alias: Option<String>,
    #[serde(default)]
    pub to_profile_id: Option<String>,
    #[serde(default)]
    pub to_alias: Option<String>,
    pub created_at: String,
    pub encrypted: bool,
    pub roots: Vec<ManifestRoot>,
    pub file_count: u64,
    pub bytes: u64,
    pub has_credentials: bool,
    #[serde(default)]
    pub restored_at: Option<String>,
}

pub fn rollback_dir(vault: &Path, id: &str) -> PathBuf {
    vault.join("rollbacks").join(id)
}

pub fn rollback_meta_path(vault: &Path, id: &str) -> PathBuf {
    rollback_dir(vault, id).join("meta.json")
}

pub fn rollback_backup_roots(vault: &Path, id: &str) -> PathBuf {
    rollback_dir(vault, id).join("backup").join("roots")
}

pub fn rollback_credentials_path(vault: &Path, id: &str) -> PathBuf {
    rollback_dir(vault, id).join("backup").join("credentials.snapshot.json")
}

pub fn write_rollback_meta(vault: &Path, meta: &RollbackMeta) -> AppResult<()> {
    let bytes = serde_json::to_vec_pretty(meta)?;
    write_atomic(&rollback_meta_path(vault, &meta.id), &bytes)
}

pub fn read_rollback_meta(vault: &Path, id: &str) -> AppResult<RollbackMeta> {
    let path = long_path(&rollback_meta_path(vault, id));
    if !path.is_file() {
        return Err(AppError::not_found(format!("Rollback '{id}'")));
    }
    let raw = fs::read_to_string(&path)?;
    let meta: RollbackMeta = serde_json::from_str(&raw).map_err(|e| {
        AppError::new("corrupt_rollback", format!("Metadados de rollback inválidos: {e}"))
    })?;
    Ok(meta)
}

pub fn list_rollback_metas(vault: &Path) -> Vec<RollbackMeta> {
    let dir = long_path(&vault.join("rollbacks"));
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path().join("meta.json");
        if !path.is_file() {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(meta) = serde_json::from_str::<RollbackMeta>(&raw) {
                out.push(meta);
            }
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    out
}

/// Cria um backup de rollback completo do estado incluído atual do target.
/// `cred_backup_bytes` já deve vir protegido por DPAPI (ou None se não há bindings).
pub fn create_rollback(
    vault: &Path,
    operation_id: &str,
    target: &TargetConfig,
    filter: &PathFilter,
    from_profile_id: Option<String>,
    from_alias: Option<String>,
    to_profile_id: Option<String>,
    to_alias: Option<String>,
    key: Option<&VaultKey>,
    cred_backup_bytes: Option<&[u8]>,
) -> AppResult<RollbackMeta> {
    let dir = long_path(&rollback_dir(vault, operation_id));
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    let backup_roots = long_path(&rollback_backup_roots(vault, operation_id));
    fs::create_dir_all(&backup_roots)?;

    let mut manifest_roots = Vec::new();
    let mut total_files = 0u64;
    let mut total_bytes = 0u64;

    for root in &target.state_paths {
        check_component(&root.id)?;
        let files = collect_managed(root, filter)?;
        let mut entries = Vec::with_capacity(files.len());
        for f in &files {
            let rel = safe_rel_path(&f.rel)
                .ok_or_else(|| AppError::new("invalid_path", format!("Caminho inválido: {}", f.rel)))?;
            let src = File::open(&f.abs).map_err(|e| {
                AppError::io(
                    format!("Não foi possível ler '{}' para o backup de rollback", f.abs.display()),
                    e,
                )
            })?;
            let dest = backup_roots.join(&root.id).join(&rel);
            let (size, sha) = write_snapshot_from_reader(BufReader::new(src), &dest, key)?;
            entries.push(ManifestEntry {
                rel_path: f.rel.clone(),
                sha256: sha,
                size,
            });
            total_files += 1;
            total_bytes = total_bytes.saturating_add(size);
        }
        entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        manifest_roots.push(ManifestRoot {
            root_id: root.id.clone(),
            label: root.label.clone(),
            kind: root.kind.clone(),
            source_path: root.path.clone(),
            entries,
        });
    }
    manifest_roots.sort_by(|a, b| a.root_id.cmp(&b.root_id));

    let has_credentials = cred_backup_bytes.is_some();
    if let Some(bytes) = cred_backup_bytes {
        write_atomic(&rollback_credentials_path(vault, operation_id), bytes)?;
    }

    let meta = RollbackMeta {
        id: operation_id.to_string(),
        operation_id: operation_id.to_string(),
        target_id: target.id.clone(),
        target_name: target.name.clone(),
        from_profile_id,
        from_alias,
        to_profile_id,
        to_alias,
        created_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        encrypted: key.is_some(),
        roots: manifest_roots,
        file_count: total_files,
        bytes: total_bytes,
        has_credentials,
        restored_at: None,
    };
    write_rollback_meta(vault, &meta)?;
    Ok(meta)
}

pub fn rollback_credentials_bytes(vault: &Path, id: &str) -> AppResult<Option<Vec<u8>>> {
    let path = long_path(&rollback_credentials_path(vault, id));
    if !path.is_file() {
        return Ok(None);
    }
    Ok(Some(fs::read(&path)?))
}

/// Mantém apenas os `keep` rollbacks mais recentes. O rollback `current_id` nunca é removido.
pub fn prune_rollbacks(vault: &Path, keep: u32, current_id: &str) {
    let keep = keep.max(1) as usize;
    let metas = list_rollback_metas(vault);
    let mut kept = 0usize;
    for meta in metas {
        if meta.id == current_id {
            kept += 1;
            continue;
        }
        if kept < keep {
            kept += 1;
            continue;
        }
        let dir = long_path(&rollback_dir(vault, &meta.id));
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

pub fn roots_match_target(roots: &[ManifestRoot], target: &TargetConfig) -> Result<(), String> {
    if roots.len() != target.state_paths.len() {
        return Err(format!(
            "As pastas de estado configuradas ({}) não coincidem com as do snapshot/rollback ({}).",
            target.state_paths.len(),
            roots.len()
        ));
    }
    for root in roots {
        let Some(sp) = target.state_paths.iter().find(|p| p.id == root.root_id) else {
            return Err(format!(
                "A raiz de estado '{}' já não está configurada no target.",
                root.root_id
            ));
        };
        if sp.kind != root.kind {
            return Err(format!(
                "O tipo da raiz de estado '{}' mudou desde a captura.",
                root.root_id
            ));
        }
    }
    Ok(())
}

pub fn last_rollback_info(vault: &Path, config: &crate::models::AppConfig) -> Option<LastRollbackInfo> {
    let metas = list_rollback_metas(vault);
    if metas.is_empty() {
        return None;
    }
    // Preferir o rollback mais recente ainda não restaurado; se todos já foram
    // restaurados, mostrar o mais recente com a razão.
    let meta = metas
        .iter()
        .find(|m| m.restored_at.is_none())
        .cloned()
        .unwrap_or_else(|| metas[0].clone());
    let mut restorable = true;
    let mut reason: Option<String> = None;
    if let Some(ts) = &meta.restored_at {
        restorable = false;
        reason = Some(format!("Este rollback já foi restaurado em {ts}."));
    } else if let Some(target) = config.target(&meta.target_id) {
        if target.mode != SwapMode::SnapshotSwap {
            restorable = false;
            reason = Some(
                "O target não está em modo Swap Atómico. Mude para Swap Atómico (e desfaça Junction, se ativa) antes de restaurar."
                    .to_string(),
            );
        } else if let Err(msg) = roots_match_target(&meta.roots, target) {
            restorable = false;
            reason = Some(msg);
        }
    } else {
        restorable = false;
        reason = Some("O target deste rollback já não existe na configuração.".to_string());
    }
    Some(LastRollbackInfo {
        id: meta.id,
        operation_id: Some(meta.operation_id),
        target_id: meta.target_id,
        target_name: meta.target_name,
        from_alias: meta.from_alias,
        to_alias: meta.to_alias,
        created_at: meta.created_at,
        bytes: meta.bytes,
        file_count: meta.file_count,
        restorable,
        reason,
    })
}

struct StagedTemp {
    tmp: NamedTempFile,
    dest: PathBuf,
}

pub struct StagedApply {
    temps: Vec<StagedTemp>,
    remove_files: Vec<PathBuf>,
    dir_roots: Vec<PathBuf>,
    filter: PathFilter,
    pub files_to_apply: u64,
    pub bytes_to_apply: u64,
}

impl StagedApply {
    /// Executa a substituição: remove ficheiros antigos fora do novo conjunto,
    /// consolida cada ficheiro temporário atomicamente e limpa pastas vazias.
    pub fn commit(mut self) -> AppResult<()> {
        for old in &self.remove_files {
            match fs::remove_file(long_path(old)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(AppError::io(
                        format!("Não foi possível remover o ficheiro antigo '{}'", old.display()),
                        e,
                    ))
                }
            }
        }
        for staged in self.temps.drain(..) {
            let StagedTemp { tmp, dest, .. } = staged;
            let dest_long = long_path(&dest);
            if let Some(parent) = dest_long.parent() {
                fs::create_dir_all(parent)?;
            }
            tmp.persist(&dest_long).map_err(|e| {
                AppError::io(
                    format!("Não foi possível consolidar atomicamente '{}'", dest.display()),
                    e.error,
                )
            })?;
        }
        for dir_root in &self.dir_roots {
            cleanup_empty_dirs(dir_root, &self.filter);
        }
        Ok(())
    }
}

fn cleanup_empty_dirs(dir_root: &Path, filter: &PathFilter) {
    let walk_root = long_path(dir_root);
    if !walk_root.is_dir() {
        return;
    }
    let dirs: Vec<PathBuf> = WalkDir::new(&walk_root)
        .follow_links(false)
        .contents_first(true)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.depth() > 0 && e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect();
    for d in dirs {
        let rel = crate::filter::rel_from_root(&walk_root, &d);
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

fn hash_plain_file(path: &Path) -> AppResult<(u64, String)> {
    use sha2::{Digest, Sha256};
    let mut f = File::open(long_path(path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 128 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

/// Verifica que o estado incluído no disco corresponde exatamente às raízes/entradas esperadas.
pub fn verify_state_against_roots(
    expected: &[ManifestRoot],
    target: &TargetConfig,
    filter: &PathFilter,
) -> AppResult<(u64, u64)> {
    verify_state_against_sources(expected, &target.state_paths, filter)
}

/// Como `verify_state_against_roots`, mas sobre uma lista explícita de raízes de origem
/// (usado para dados vivos isolados/Junction, cujos caminhos diferem das `state_paths`).
pub fn verify_state_against_sources(
    expected: &[ManifestRoot],
    sources: &[crate::models::StatePath],
    filter: &PathFilter,
) -> AppResult<(u64, u64)> {
    let mut expected_map: HashMap<(String, String), (u64, String)> = HashMap::new();
    for root in expected {
        for e in &root.entries {
            expected_map.insert((root.root_id.clone(), e.rel_path.clone()), (e.size, e.sha256.clone()));
        }
    }
    let mut actual_count = 0usize;
    for root in sources {
        let files: Vec<ManagedFile> = collect_managed(root, filter)?;
        for f in files {
            let key = (root.id.clone(), f.rel.clone());
            let Some((exp_size, exp_sha)) = expected_map.get(&key) else {
                return Err(AppError::new(
                    "integrity_mismatch",
                    format!(
                        "Ficheiro inesperado no estado após aplicar: '{}' (raiz {}).",
                        f.rel, root.id
                    ),
                ));
            };
            let (size, sha) = hash_plain_file(&f.abs)?;
            if size != *exp_size || sha != *exp_sha {
                return Err(AppError::new(
                    "integrity_mismatch",
                    format!(
                        "SHA-256 não corresponde no ficheiro '{}' (raiz {}).",
                        f.rel, root.id
                    ),
                ));
            }
            expected_map.remove(&key);
            actual_count += 1;
        }
    }
    if let Some(((root_id, rel), _)) = expected_map.iter().next() {
        return Err(AppError::new(
            "integrity_mismatch",
            format!("Ficheiro esperado em falta após aplicar: '{rel}' (raiz {root_id})."),
        ));
    }
    let mut total_bytes = 0u64;
    for root in expected {
        for e in &root.entries {
            total_bytes = total_bytes.saturating_add(e.size);
        }
    }
    let _ = actual_count;
    Ok((expected.iter().map(|r| r.entries.len() as u64).sum(), total_bytes))
}

fn stage_entries(
    target: &TargetConfig,
    filter: &PathFilter,
    base_root: &Path,
    expected_roots: &[ManifestRoot],
    key: Option<&VaultKey>,
) -> AppResult<StagedApply> {
    // Recolher ficheiros atuais antes de criar temporários dentro das raízes.
    let mut old_files: Vec<(String, String, PathBuf)> = Vec::new();
    for sp in &target.state_paths {
        for f in collect_managed(sp, filter)? {
            old_files.push((sp.id.clone(), f.rel, f.abs));
        }
    }

    let mut temps: Vec<StagedTemp> = Vec::new();
    let mut files_to_apply = 0u64;
    let mut bytes_to_apply = 0u64;
    let mut desired_keys: HashSet<(String, String)> = HashSet::new();

    for mroot in expected_roots {
        let sp = target
            .state_paths
            .iter()
            .find(|p| p.id == mroot.root_id)
            .ok_or_else(|| {
                AppError::new(
                    "state_paths_changed",
                    format!("A raiz de estado '{}' do snapshot já não está configurada.", mroot.root_id),
                )
            })?;
        if sp.kind != mroot.kind {
            return Err(AppError::new(
                "state_paths_changed",
                format!("O tipo da raiz de estado '{}' mudou desde a captura.", mroot.root_id),
            ));
        }
        if mroot.kind == PathKind::File && mroot.entries.len() > 1 {
            return Err(AppError::new(
                "invalid_manifest",
                format!("Snapshot inválido: raiz de ficheiro '{}' com múltiplas entradas.", mroot.root_id),
            ));
        }
        let root_base = Path::new(&sp.path);
        for entry in &mroot.entries {
            let rel = safe_rel_path(&entry.rel_path).ok_or_else(|| {
                AppError::new("invalid_manifest", format!("Caminho inválido: '{}'", entry.rel_path))
            })?;
            let src = long_path(&base_root.join(&mroot.root_id).join(&rel));
            if !src.is_file() {
                return Err(AppError::new(
                    "snapshot_corrupt",
                    format!("Ficheiro em falta no snapshot: '{}' (raiz {}).", entry.rel_path, mroot.root_id),
                ));
            }
            let dest = match mroot.kind {
                PathKind::File => root_base.to_path_buf(),
                PathKind::Dir => root_base.join(&rel),
            };
            let parent = dest.parent().ok_or_else(|| {
                AppError::invalid(format!("Destino inválido: {}", dest.display()))
            })?;
            let parent_long = long_path(parent);
            fs::create_dir_all(&parent_long)?;
            let tmp = NamedTempFile::new_in(&parent_long)?;
            let (size, sha) = {
                let mut writer = BufWriter::new(tmp.as_file());
                let result = read_snapshot_file_to_writer(&src, &mut writer, key)?;
                writer.flush()?;
                result
            };
            if size != entry.size || sha != entry.sha256 {
                return Err(AppError::new(
                    "snapshot_corrupt",
                    format!(
                        "Integridade SHA-256 violada em '{}' (raiz {}).",
                        entry.rel_path, mroot.root_id
                    ),
                ));
            }
            tmp.as_file().sync_all()?;
            desired_keys.insert((mroot.root_id.clone(), entry.rel_path.clone()));
            temps.push(StagedTemp { tmp, dest });
            files_to_apply += 1;
            bytes_to_apply = bytes_to_apply.saturating_add(size);
        }
    }

    let mut remove_files = Vec::new();
    for (root_id, rel, abs) in old_files {
        if !desired_keys.contains(&(root_id, rel)) {
            remove_files.push(abs);
        }
    }
    let dir_roots = target
        .state_paths
        .iter()
        .filter(|p| p.kind == PathKind::Dir)
        .map(|p| PathBuf::from(&p.path))
        .collect();

    Ok(StagedApply {
        temps,
        remove_files,
        dir_roots,
        filter: filter.clone(),
        files_to_apply,
        bytes_to_apply,
    })
}

/// Prepara (sem alterar o estado atual) a aplicação de um snapshot ao disco do target.
/// Valida a correspondência de raízes e verifica SHA-256 durante a cópia para temporários.
pub fn stage_apply_snapshot(
    vault: &Path,
    profile_id: &str,
    manifest: &SnapshotManifest,
    target: &TargetConfig,
    filter: &PathFilter,
    key: Option<&VaultKey>,
) -> AppResult<StagedApply> {
    crate::snapshot::validate_manifest(manifest)?;
    roots_match_target(&manifest.roots, target).map_err(|msg| {
        AppError::new(
            "state_paths_changed",
            format!(
                "{msg} Recapture os perfis ou reponha as pastas de estado originais antes de trocar."
            ),
        )
    })?;
    let base = long_path(
        &vault
            .join("profiles")
            .join(profile_id)
            .join("snapshot")
            .join("roots"),
    );
    stage_entries(target, filter, &base, &manifest.roots, key)
}

/// Prepara a restauração de um rollback para o disco do target.
pub fn stage_restore_rollback(
    vault: &Path,
    meta: &RollbackMeta,
    target: &TargetConfig,
    filter: &PathFilter,
    key: Option<&VaultKey>,
) -> AppResult<StagedApply> {
    roots_match_target(&meta.roots, target).map_err(|msg| {
        AppError::new(
            "state_paths_changed",
            format!("{msg} Não é possível restaurar este rollback com a configuração atual."),
        )
    })?;
    let base = long_path(&rollback_backup_roots(vault, &meta.id));
    stage_entries(target, filter, &base, &meta.roots, key)
}

/// Verifica a integridade dos ficheiros de backup de um rollback (SHA-256 contra os metadados).
pub fn verify_rollback_backup(
    vault: &Path,
    meta: &RollbackMeta,
    key: Option<&VaultKey>,
) -> AppResult<(u64, u64)> {
    let base = rollback_backup_roots(vault, &meta.id);
    let mut files = 0u64;
    let mut bytes = 0u64;
    for root in &meta.roots {
        check_component(&root.root_id)?;
        for entry in &root.entries {
            let rel = safe_rel_path(&entry.rel_path).ok_or_else(|| {
                AppError::new("invalid_manifest", "Caminho inválido nos metadados de rollback.")
            })?;
            let src = long_path(&base.join(&root.root_id).join(&rel));
            if !src.is_file() {
                return Err(AppError::new(
                    "rollback_corrupt",
                    format!("Backup de rollback incompleto: falta '{}'.", entry.rel_path),
                ));
            }
            let mut sink = std::io::sink();
            let (size, sha) = read_snapshot_file_to_writer(&src, &mut sink, key)?;
            if size != entry.size || sha != entry.sha256 {
                return Err(AppError::new(
                    "rollback_corrupt",
                    format!("Backup de rollback corrompido em '{}'.", entry.rel_path),
                ));
            }
            files += 1;
            bytes = bytes.saturating_add(size);
        }
    }
    Ok((files, bytes))
}

/// Recalcula a assinatura de metadados do estado atual do target.
pub fn current_state_signature(target: &TargetConfig, filter: &PathFilter) -> AppResult<String> {
    let mut inputs: Vec<(String, Vec<ManagedFile>)> = Vec::new();
    for sp in &target.state_paths {
        inputs.push((sp.id.clone(), collect_managed(sp, filter)?));
    }
    Ok(signature_from_roots(&inputs))
}

/// Lê o manifesto de um perfil, se existir.
pub fn manifest_opt(vault: &Path, profile_id: &str) -> AppResult<Option<SnapshotManifest>> {
    read_manifest(vault, profile_id)
}

/// Atualiza a assinatura de origem no manifesto e devolve o novo SHA-256 do manifesto.
pub fn update_manifest_signature(
    vault: &Path,
    profile_id: &str,
    manifest: &mut SnapshotManifest,
    signature: String,
) -> AppResult<String> {
    manifest.source_signature = signature;
    let bytes = serde_json::to_vec_pretty(manifest)?;
    write_atomic(&crate::snapshot::manifest_path(vault, profile_id), &bytes)?;
    Ok(sha256_hex(&bytes))
}
