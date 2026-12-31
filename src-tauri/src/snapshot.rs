use crate::crypto::{
    read_snapshot_file_to_writer, sha256_hex, write_atomic, write_snapshot_from_reader, VaultKey,
};
use crate::error::{AppError, AppResult};
use crate::filter::{
    collect_managed, safe_rel_path, signature_from_roots, ManagedFile, PathFilter,
};
use crate::models::{PathKind, SnapshotInfo, StatePath};
use crate::pathutil::long_path;
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

pub const SNAPSHOT_DIR: &str = "snapshot";
pub const MANIFEST_FILE: &str = "manifest.json";
pub const CREDENTIALS_FILE: &str = "credentials.snapshot.json";
pub const DATA_DIR: &str = "data";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManifestEntry {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManifestRoot {
    pub root_id: String,
    pub label: String,
    pub kind: PathKind,
    pub source_path: String,
    pub entries: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotManifest {
    pub version: u32,
    pub profile_id: String,
    pub target_id: String,
    pub captured_at: String,
    pub encrypted: bool,
    pub roots: Vec<ManifestRoot>,
    pub total_bytes: u64,
    pub file_count: u64,
    pub source_signature: String,
}

#[derive(Debug, Clone)]
pub struct CaptureRoot {
    pub root_id: String,
    pub label: String,
    pub kind: PathKind,
    pub source_path: PathBuf,
    pub manifest_source_path: String,
}

#[derive(Debug, Clone)]
pub struct CaptureOutcome {
    pub info: SnapshotInfo,
    pub manifest: SnapshotManifest,
    pub manifest_sha256: String,
    pub bytes_copied: u64,
}

pub fn profile_dir(vault: &Path, profile_id: &str) -> PathBuf {
    vault.join("profiles").join(profile_id)
}

pub fn snapshot_dir(vault: &Path, profile_id: &str) -> PathBuf {
    profile_dir(vault, profile_id).join(SNAPSHOT_DIR)
}

pub fn manifest_path(vault: &Path, profile_id: &str) -> PathBuf {
    profile_dir(vault, profile_id).join(MANIFEST_FILE)
}

pub fn credentials_snapshot_path(vault: &Path, profile_id: &str) -> PathBuf {
    profile_dir(vault, profile_id).join(CREDENTIALS_FILE)
}

pub fn isolated_data_dir(vault: &Path, profile_id: &str) -> PathBuf {
    profile_dir(vault, profile_id).join(DATA_DIR)
}

/// Diretório de dados vivo de um perfil no modo Junction.
/// Com uma única raiz de estado usa `<perfil>/data`; com várias usa `<perfil>/data/<root_id>`.
pub fn junction_live_dir(vault: &Path, profile_id: &str, root_id: &str, single_root: bool) -> PathBuf {
    let base = isolated_data_dir(vault, profile_id);
    if single_root {
        base
    } else {
        base.join(root_id)
    }
}

pub fn read_manifest(vault: &Path, profile_id: &str) -> AppResult<Option<SnapshotManifest>> {
    let path = long_path(&manifest_path(vault, profile_id));
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| AppError::io("Não foi possível ler o manifesto do snapshot", e))?;
    let manifest: SnapshotManifest = serde_json::from_str(&raw).map_err(|e| {
        AppError::new(
            "corrupt_manifest",
            format!("Manifesto do snapshot inválido para o perfil {profile_id}: {e}"),
        )
    })?;
    Ok(Some(manifest))
}

pub fn write_manifest(vault: &Path, profile_id: &str, manifest: &SnapshotManifest) -> AppResult<String> {
    let bytes = serde_json::to_vec_pretty(manifest)?;
    write_atomic(&manifest_path(vault, profile_id), &bytes)?;
    Ok(sha256_hex(&bytes))
}

pub fn check_component(value: &str) -> AppResult<()> {
    if value.is_empty()
        || value.contains('/')
        || value.contains('\\')
        || value.contains("..")
        || value.contains(':')
    {
        return Err(AppError::new(
            "invalid_manifest",
            format!("Identificador inválido em manifesto: '{value}'"),
        ));
    }
    Ok(())
}

pub fn validate_manifest(manifest: &SnapshotManifest) -> AppResult<()> {
    for root in &manifest.roots {
        check_component(&root.root_id)?;
        for entry in &root.entries {
            if safe_rel_path(&entry.rel_path).is_none() {
                return Err(AppError::new(
                    "invalid_manifest",
                    format!("Caminho relativo inválido no manifesto: '{}'", entry.rel_path),
                ));
            }
        }
    }
    Ok(())
}

fn remove_dir_if_exists(path: &Path) {
    let path = long_path(path);
    if path.exists() {
        let _ = fs::remove_dir_all(&path);
    }
}

fn copy_source_root_to_snapshot(
    root: &CaptureRoot,
    filter: &PathFilter,
    dest_root: &Path,
    key: Option<&VaultKey>,
) -> AppResult<(ManifestRoot, Vec<ManagedFile>)> {
    check_component(&root.root_id)?;
    let state = StatePath {
        id: root.root_id.clone(),
        label: root.label.clone(),
        path: root.source_path.to_string_lossy().to_string(),
        kind: root.kind.clone(),
    };
    let files = collect_managed(&state, filter)?;
    let mut entries = Vec::with_capacity(files.len());
    for f in &files {
        let rel_path = safe_rel_path(&f.rel).ok_or_else(|| {
            AppError::new("invalid_manifest", format!("Caminho inválido: {}", f.rel))
        })?;
        let src = File::open(&f.abs)
            .map_err(|e| AppError::io(format!("Não foi possível abrir '{}'", f.abs.display()), e))?;
        let dest = dest_root.join(&rel_path);
        let (size, sha) = write_snapshot_from_reader(BufReader::new(src), &dest, key)?;
        entries.push(ManifestEntry {
            rel_path: f.rel.clone(),
            sha256: sha,
            size,
        });
    }
    entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok((
        ManifestRoot {
            root_id: root.root_id.clone(),
            label: root.label.clone(),
            kind: root.kind.clone(),
            source_path: root.manifest_source_path.clone(),
            entries,
        },
        files,
    ))
}

/// Captura atómica de um snapshot. Os ficheiros são cifrados em fluxo se `key` existir.
/// `cred_bytes`: conteúdo do snapshot de credenciais já protegido (DPAPI) ou `None` para remover.
pub fn capture_snapshot(
    vault: &Path,
    profile_id: &str,
    target_id: &str,
    roots: Vec<CaptureRoot>,
    filter: &PathFilter,
    key: Option<&VaultKey>,
    cred_bytes: Option<&[u8]>,
    credential_count: u32,
) -> AppResult<CaptureOutcome> {
    let pdir = long_path(&profile_dir(vault, profile_id));
    fs::create_dir_all(&pdir)?;
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let tmp_snap = pdir.join(format!("snapshot.tmp-{nonce}"));
    let tmp_creds = pdir.join(format!("credentials.tmp-{nonce}.json"));
    let current_snap = pdir.join(SNAPSHOT_DIR);
    let old_snap = pdir.join(format!("snapshot.old-{nonce}"));
    let manifest_file = pdir.join(MANIFEST_FILE);
    let creds_file = pdir.join(CREDENTIALS_FILE);

    let old_manifest = fs::read(&manifest_file).ok();
    let old_creds = fs::read(&creds_file).ok();

    let result = (|| -> AppResult<CaptureOutcome> {
        fs::create_dir_all(tmp_snap.join("roots"))?;
        let mut manifest_roots = Vec::with_capacity(roots.len());
        let mut sig_inputs: Vec<(String, Vec<ManagedFile>)> = Vec::with_capacity(roots.len());
        let mut total_bytes = 0u64;
        let mut file_count = 0u64;

        for root in &roots {
            let dest_root = tmp_snap.join("roots").join(&root.root_id);
            let (mroot, files) = copy_source_root_to_snapshot(root, filter, &dest_root, key)?;
            for e in &mroot.entries {
                total_bytes = total_bytes.saturating_add(e.size);
                file_count += 1;
            }
            manifest_roots.push(mroot);
            sig_inputs.push((root.root_id.clone(), files));
        }

        let source_signature = signature_from_roots(&sig_inputs);
        let captured_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        manifest_roots.sort_by(|a, b| a.root_id.cmp(&b.root_id));
        let manifest = SnapshotManifest {
            version: 1,
            profile_id: profile_id.to_string(),
            target_id: target_id.to_string(),
            captured_at: captured_at.clone(),
            encrypted: key.is_some(),
            roots: manifest_roots,
            total_bytes,
            file_count,
            source_signature: source_signature.clone(),
        };
        validate_manifest(&manifest)?;
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
        let manifest_sha = sha256_hex(&manifest_bytes);

        if let Some(bytes) = cred_bytes {
            fs::write(&tmp_creds, bytes)?;
        }

        let mut moved_old = false;
        if current_snap.exists() {
            fs::rename(&current_snap, &old_snap)?;
            moved_old = true;
        }
        if let Err(e) = fs::rename(&tmp_snap, &current_snap) {
            if moved_old {
                let _ = fs::rename(&old_snap, &current_snap);
            }
            return Err(AppError::io("Não foi possível ativar o novo snapshot", e));
        }

        let finalize: AppResult<()> = (|| {
            write_atomic(&manifest_file, &manifest_bytes)?;
            match cred_bytes {
                Some(_) => {
                    let bytes = fs::read(&tmp_creds)?;
                    write_atomic(&creds_file, &bytes)?;
                }
                None => {
                    if creds_file.exists() {
                        fs::remove_file(&creds_file)?;
                    }
                }
            }
            Ok(())
        })();

        if let Err(e) = finalize {
            // Reverter para o snapshot/manifesto anteriores.
            remove_dir_if_exists(&current_snap);
            if moved_old {
                let _ = fs::rename(&old_snap, &current_snap);
            }
            match &old_manifest {
                Some(bytes) => {
                    let _ = write_atomic(&manifest_file, bytes);
                }
                None => {
                    let _ = fs::remove_file(&manifest_file);
                }
            }
            match &old_creds {
                Some(bytes) => {
                    let _ = write_atomic(&creds_file, bytes);
                }
                None => {
                    let _ = fs::remove_file(&creds_file);
                }
            }
            return Err(e);
        }

        if moved_old {
            remove_dir_if_exists(&old_snap);
        }
        let _ = fs::remove_file(&tmp_creds);

        Ok(CaptureOutcome {
            info: SnapshotInfo {
                captured_at,
                file_count,
                total_bytes,
                source_signature,
                manifest_sha256: manifest_sha.clone(),
                encrypted: key.is_some(),
                credential_count,
            },
            manifest,
            manifest_sha256: manifest_sha,
            bytes_copied: total_bytes,
        })
    })();

    if result.is_err() {
        remove_dir_if_exists(&tmp_snap);
        let _ = fs::remove_file(&tmp_creds);
    }
    result
}

/// Verifica a integridade SHA-256 de todos os ficheiros do snapshot contra o manifesto.
pub fn verify_snapshot(
    vault: &Path,
    profile_id: &str,
    manifest: &SnapshotManifest,
    key: Option<&VaultKey>,
) -> AppResult<(u64, u64)> {
    validate_manifest(manifest)?;
    let snap = long_path(&snapshot_dir(vault, profile_id));
    let mut files = 0u64;
    let mut bytes = 0u64;
    for root in &manifest.roots {
        for entry in &root.entries {
            let rel = safe_rel_path(&entry.rel_path).ok_or_else(|| {
                AppError::new("invalid_manifest", "Caminho inválido no manifesto.")
            })?;
            let src = snap.join("roots").join(&root.root_id).join(&rel);
            if !src.is_file() {
                return Err(AppError::new(
                    "snapshot_corrupt",
                    format!(
                        "Ficheiro em falta no snapshot do perfil ({} / {}).",
                        root.root_id, entry.rel_path
                    ),
                ));
            }
            let mut sink = std::io::sink();
            let (size, sha) = read_snapshot_file_to_writer(&src, &mut sink, key)?;
            if size != entry.size || sha != entry.sha256 {
                return Err(AppError::new(
                    "snapshot_corrupt",
                    format!(
                        "Integridade SHA-256 violada em '{}' (raiz {}).",
                        entry.rel_path, root.root_id
                    ),
                ));
            }
            files += 1;
            bytes = bytes.saturating_add(size);
        }
    }
    Ok((files, bytes))
}

/// Materializa um snapshot (ou apenas raízes selecionadas) em texto simples para uma pasta de dados viva.
pub fn materialize_manifest_to_dir(
    vault: &Path,
    profile_id: &str,
    manifest: &SnapshotManifest,
    key: Option<&VaultKey>,
    dest_dir: &Path,
    only_root_ids: Option<&[String]>,
) -> AppResult<u64> {
    validate_manifest(manifest)?;
    let snap = long_path(&snapshot_dir(vault, profile_id));
    let dest_dir = long_path(dest_dir);
    fs::create_dir_all(&dest_dir)?;
    let mut total = 0u64;
    for root in &manifest.roots {
        if let Some(ids) = only_root_ids {
            if !ids.iter().any(|id| id == &root.root_id) {
                continue;
            }
        }
        for entry in &root.entries {
            let rel = safe_rel_path(&entry.rel_path).ok_or_else(|| {
                AppError::new("invalid_manifest", "Caminho inválido no manifesto.")
            })?;
            let src = snap.join("roots").join(&root.root_id).join(&rel);
            let dest = dest_dir.join(&rel);
            let (size, sha) = crate::crypto::materialize_snapshot_file(&src, &dest, key)?;
            if size != entry.size || sha != entry.sha256 {
                let _ = fs::remove_file(&dest);
                return Err(AppError::new(
                    "snapshot_corrupt",
                    format!(
                        "Integridade SHA-256 violada ao materializar '{}' (raiz {}).",
                        entry.rel_path, root.root_id
                    ),
                ));
            }
            total = total.saturating_add(size);
        }
    }
    Ok(total)
}

/// Lê um ficheiro do snapshot e devolve os seus bytes em texto simples (para ficheiros pequenos).
pub fn read_snapshot_bytes(
    vault: &Path,
    profile_id: &str,
    root_id: &str,
    rel_path: &str,
    key: Option<&VaultKey>,
) -> AppResult<Vec<u8>> {
    let rel = safe_rel_path(rel_path)
        .ok_or_else(|| AppError::new("invalid_manifest", "Caminho inválido no manifesto."))?;
    let src = long_path(
        &snapshot_dir(vault, profile_id)
            .join("roots")
            .join(root_id)
            .join(rel),
    );
    let mut buf = Vec::new();
    read_snapshot_file_to_writer(&src, &mut buf, key)?;
    Ok(buf)
}

/// Cria/atualiza um ficheiro de snapshot a partir de bytes em memória.
pub fn write_snapshot_bytes(
    dest: &Path,
    bytes: &[u8],
    key: Option<&VaultKey>,
) -> AppResult<(u64, String)> {
    write_snapshot_from_reader(bytes, dest, key)
}

/// Substitui a assinatura de origem no manifesto (após aplicar um snapshot ao disco).
pub fn set_manifest_source_signature(
    vault: &Path,
    profile_id: &str,
    manifest: &mut SnapshotManifest,
    signature: String,
) -> AppResult<String> {
    manifest.source_signature = signature;
    write_manifest(vault, profile_id, manifest)
}

/// Remove a pasta de snapshot de um perfil (usado apenas em operações internas de limpeza).
pub fn remove_profile_storage(vault: &Path, profile_id: &str) -> AppResult<()> {
    let dir = long_path(&profile_dir(vault, profile_id));
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// Escreve bytes de credenciais protegidas no ficheiro de snapshot de credenciais.
pub fn write_credentials_snapshot(vault: &Path, profile_id: &str, bytes: &[u8]) -> AppResult<()> {
    write_atomic(&credentials_snapshot_path(vault, profile_id), bytes)
}

/// Lê bytes do snapshot de credenciais (protegidos por DPAPI).
pub fn read_credentials_snapshot(vault: &Path, profile_id: &str) -> AppResult<Option<Vec<u8>>> {
    let path = long_path(&credentials_snapshot_path(vault, profile_id));
    if !path.is_file() {
        return Ok(None);
    }
    Ok(Some(fs::read(path)?))
}

/// Escreve um ficheiro de texto simples a partir de um snapshot no destino, garantindo SHA-256.
pub fn materialize_entry_checked(
    vault: &Path,
    profile_id: &str,
    root_id: &str,
    entry: &ManifestEntry,
    dest: &Path,
    key: Option<&VaultKey>,
) -> AppResult<()> {
    let rel = safe_rel_path(&entry.rel_path)
        .ok_or_else(|| AppError::new("invalid_manifest", "Caminho inválido no manifesto."))?;
    let src = long_path(
        &snapshot_dir(vault, profile_id)
            .join("roots")
            .join(root_id)
            .join(rel),
    );
    let (size, sha) = crate::crypto::materialize_snapshot_file(&src, dest, key)?;
    if size != entry.size || sha != entry.sha256 {
        let _ = fs::remove_file(long_path(dest));
        return Err(AppError::new(
            "snapshot_corrupt",
            format!("Integridade SHA-256 violada em '{}'.", entry.rel_path),
        ));
    }
    Ok(())
}

/// Escreve bytes em texto simples para um ficheiro de snapshot (cifrado se `key` existir).
pub fn write_plain_bytes_to_snapshot(
    bytes: &[u8],
    dest: &Path,
    key: Option<&VaultKey>,
) -> AppResult<(u64, String)> {
    write_snapshot_from_reader(bytes, dest, key)
}
