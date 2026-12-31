use crate::crypto::{self, VaultKey};
use crate::detect;
use crate::error::{AppError, AppResult};
use crate::filter::{self, PathFilter};
use crate::junction;
use crate::models::*;
use crate::process::{self, TemplateCtx};
use crate::progress::ProgressTracker;
use crate::snapshot;
use crate::transaction::{self, RollbackMeta};
use crate::wincred;
use chrono::{SecondsFormat, Utc};
use parking_lot::{Mutex, MutexGuard, RwLock};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use zeroize::Zeroizing;

pub fn app_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("WBH_DATA_DIR") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    let base = dirs::data_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share")
    });
    base.join("pt.workbuddy.harness")
}

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[derive(Clone)]
pub struct RecordBase {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub started_instant: Instant,
    pub started_at: String,
    pub target_id: Option<String>,
    pub target_name: Option<String>,
    pub from_profile_id: Option<String>,
    pub from_alias: Option<String>,
    pub to_profile_id: Option<String>,
    pub to_alias: Option<String>,
}

impl RecordBase {
    pub fn new(
        id: &str,
        kind: &str,
        title: &str,
        target: &TargetConfig,
        from: Option<&Profile>,
        to: Option<&Profile>,
    ) -> Self {
        Self {
            id: id.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            started_instant: Instant::now(),
            started_at: now_iso(),
            target_id: Some(target.id.clone()),
            target_name: Some(target.name.clone()),
            from_profile_id: from.map(|p| p.id.clone()),
            from_alias: from.map(|p| p.alias.clone()),
            to_profile_id: to.map(|p| p.id.clone()),
            to_alias: to.map(|p| p.alias.clone()),
        }
    }

    pub fn no_target(id: &str, kind: &str, title: &str) -> Self {
        Self {
            id: id.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            started_instant: Instant::now(),
            started_at: now_iso(),
            target_id: None,
            target_name: None,
            from_profile_id: None,
            from_alias: None,
            to_profile_id: None,
            to_alias: None,
        }
    }
}

pub struct OpGuard<'a> {
    engine: &'a Engine,
    _lock: MutexGuard<'a, ()>,
}

impl<'a> Drop for OpGuard<'a> {
    fn drop(&mut self) {
        *self.engine.busy.lock() = None;
    }
}

struct SecretState {
    key: Option<VaultKey>,
}

pub struct Engine {
    pub config_path: PathBuf,
    pub history_path: PathBuf,
    pub default_vault_path: PathBuf,
    pub config: RwLock<AppConfig>,
    pub history: RwLock<Vec<OperationRecord>>,
    secrets: Mutex<SecretState>,
    busy: Mutex<Option<BusyInfo>>,
    op_lock: Mutex<()>,
}

impl Engine {
    pub fn open() -> AppResult<Arc<Self>> {
        let data_dir = app_data_dir();
        fs::create_dir_all(&data_dir)?;
        let config_path = data_dir.join("config.json");
        let history_path = data_dir.join("history.json");
        let default_vault = data_dir.join("vault");
        Self::open_at(config_path, history_path, default_vault)
    }

    pub fn open_at(
        config_path: PathBuf,
        history_path: PathBuf,
        default_vault_path: PathBuf,
    ) -> AppResult<Arc<Self>> {
        let (mut cfg, existed) = if config_path.is_file() {
            let raw = fs::read_to_string(&config_path)
                .map_err(|e| AppError::io("Não foi possível ler a configuração", e))?;
            let cfg: AppConfig = serde_json::from_str(&raw).map_err(|e| {
                AppError::new("corrupt_config", format!("Configuração inválida: {e}"))
            })?;
            (cfg, true)
        } else {
            (AppConfig::new(default_vault_path.to_string_lossy().to_string()), false)
        };
        if cfg.vault_path.trim().is_empty() {
            cfg.vault_path = default_vault_path.to_string_lossy().to_string();
        }
        fs::create_dir_all(&cfg.vault_path)?;

        let marker_present = crypto::is_encryption_initialized(Path::new(&cfg.vault_path));
        let flag_changed = cfg.settings.encryption_enabled != marker_present;
        cfg.settings.encryption_enabled = marker_present;

        let history: Vec<OperationRecord> = if history_path.is_file() {
            let raw = fs::read_to_string(&history_path).unwrap_or_default();
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            Vec::new()
        };

        let engine = Arc::new(Self {
            config_path,
            history_path,
            default_vault_path,
            config: RwLock::new(cfg.clone()),
            history: RwLock::new(history),
            secrets: Mutex::new(SecretState { key: None }),
            busy: Mutex::new(None),
            op_lock: Mutex::new(()),
        });

        if !existed || flag_changed {
            engine.persist_config(&cfg)?;
        }
        Ok(engine)
    }

    pub fn config_snapshot(&self) -> AppConfig {
        self.config.read().clone()
    }

    pub fn persist_config(&self, cfg: &AppConfig) -> AppResult<()> {
        let bytes = serde_json::to_vec_pretty(cfg)?;
        crypto::write_atomic(&self.config_path, &bytes)
    }

    pub fn mutate_config<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&mut AppConfig) -> AppResult<R>,
    {
        let mut guard = self.config.write();
        let mut next = guard.clone();
        let result = f(&mut next)?;
        self.persist_config(&next)?;
        *guard = next;
        Ok(result)
    }

    pub fn history_snapshot(&self) -> Vec<OperationRecord> {
        self.history.read().clone()
    }

    pub fn append_history(&self, record: OperationRecord) {
        let limit = self.config.read().settings.history_limit.max(20) as usize;
        let mut hist = self.history.write();
        hist.insert(0, record);
        hist.truncate(limit);
        if let Ok(bytes) = serde_json::to_vec_pretty(&*hist) {
            let _ = crypto::write_atomic(&self.history_path, &bytes);
        }
    }

    // -----------------------------------------------------------------------
    // Operações: lock de operação e registo
    // -----------------------------------------------------------------------

    pub fn begin_op(&self, kind: &str, label: &str, op_id: &str) -> AppResult<OpGuard<'_>> {
        let lock = self.op_lock.try_lock().ok_or_else(AppError::busy)?;
        *self.busy.lock() = Some(BusyInfo {
            kind: kind.to_string(),
            label: label.to_string(),
            operation_id: op_id.to_string(),
        });
        Ok(OpGuard { engine: self, _lock: lock })
    }

    pub fn set_busy_label(&self, label: &str) {
        if let Some(b) = self.busy.lock().as_mut() {
            b.label = label.to_string();
        }
    }

    pub fn busy_info(&self) -> Option<BusyInfo> {
        self.busy.lock().clone()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finish_record(
        &self,
        base: &RecordBase,
        tracker: &ProgressTracker,
        status: OperationStatus,
        message: String,
        error_code: Option<String>,
        rolled_back: bool,
        rollback_id: Option<String>,
        bytes_moved: u64,
    ) -> OperationRecord {
        let record = OperationRecord {
            id: base.id.clone(),
            kind: base.kind.clone(),
            title: base.title.clone(),
            status,
            started_at: base.started_at.clone(),
            finished_at: now_iso(),
            duration_ms: base.started_instant.elapsed().as_millis() as u64,
            target_id: base.target_id.clone(),
            target_name: base.target_name.clone(),
            from_profile_id: base.from_profile_id.clone(),
            from_alias: base.from_alias.clone(),
            to_profile_id: base.to_profile_id.clone(),
            to_alias: base.to_alias.clone(),
            bytes_moved,
            rollback_id,
            message,
            error_code,
            rolled_back,
            stages: tracker.snapshot.stages.clone(),
        };
        self.append_history(record.clone());
        record
    }

    #[allow(clippy::too_many_arguments)]
    pub fn log_simple(
        &self,
        kind: &str,
        title: &str,
        status: OperationStatus,
        message: String,
        target: Option<&TargetConfig>,
        from: Option<&Profile>,
        to: Option<&Profile>,
        bytes_moved: u64,
        error_code: Option<String>,
    ) -> OperationRecord {
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_iso();
        let record = OperationRecord {
            id,
            kind: kind.to_string(),
            title: title.to_string(),
            status,
            started_at: now.clone(),
            finished_at: now,
            duration_ms: 0,
            target_id: target.map(|t| t.id.clone()),
            target_name: target.map(|t| t.name.clone()),
            from_profile_id: from.map(|p| p.id.clone()),
            from_alias: from.map(|p| p.alias.clone()),
            to_profile_id: to.map(|p| p.id.clone()),
            to_alias: to.map(|p| p.alias.clone()),
            bytes_moved,
            rollback_id: None,
            message,
            error_code,
            rolled_back: false,
            stages: Vec::new(),
        };
        self.append_history(record.clone());
        record
    }

    // -----------------------------------------------------------------------
    // Cofre / encriptação
    // -----------------------------------------------------------------------

    pub fn vault_path(&self) -> PathBuf {
        PathBuf::from(self.config.read().vault_path.clone())
    }

    pub fn vault_locked(&self) -> bool {
        let vault = self.vault_path();
        crypto::is_encryption_initialized(&vault) && self.secrets.lock().key.is_none()
    }

    pub fn encryption_enabled(&self) -> bool {
        crypto::is_encryption_initialized(&self.vault_path())
    }

    pub fn unlocked_key(&self) -> AppResult<Option<VaultKey>> {
        let vault = self.vault_path();
        if !crypto::is_encryption_initialized(&vault) {
            return Ok(None);
        }
        let guard = self.secrets.lock();
        match &guard.key {
            Some(k) => Ok(Some(Zeroizing::new(**k))),
            None => Err(AppError::vault_locked()),
        }
    }

    pub fn unlock_vault(&self, passphrase: &str) -> AppResult<()> {
        let vault = self.vault_path();
        let key = crypto::unlock(&vault, passphrase)?;
        self.secrets.lock().key = Some(key);
        Ok(())
    }

    pub fn lock_vault(&self) -> AppResult<()> {
        self.secrets.lock().key = None;
        Ok(())
    }

    fn collect_vault_data_files(vault: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for sub in ["profiles", "rollbacks"] {
            let base = vault.join(sub);
            if !base.is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&base) else { continue };
            for entry in entries.flatten() {
                let dir = entry.path();
                let roots = if sub == "profiles" {
                    dir.join("snapshot").join("roots")
                } else {
                    dir.join("backup").join("roots")
                };
                if !roots.is_dir() {
                    continue;
                }
                for e in walkdir::WalkDir::new(&roots)
                    .follow_links(false)
                    .into_iter()
                    .filter_map(|x| x.ok())
                {
                    if e.file_type().is_file() {
                        files.push(e.into_path());
                    }
                }
            }
        }
        files.sort();
        files
    }

    fn reencrypt_all_files(&self, vault: &Path, key: &VaultKey, encrypt: bool) -> AppResult<()> {
        let files = Self::collect_vault_data_files(vault);
        let mut changed: Vec<PathBuf> = Vec::new();
        for path in files {
            let is_enc = crypto::is_encrypted_file(&path).unwrap_or(false);
            if encrypt == is_enc {
                continue;
            }
            let parent = path.parent().unwrap_or(vault);
            let tmp = tempfile::NamedTempFile::new_in(parent)?;
            let result: AppResult<()> = (|| {
                let src = fs::File::open(&path)?;
                let mut reader = std::io::BufReader::new(src);
                let mut writer = std::io::BufWriter::new(tmp.as_file());
                if encrypt {
                    crypto::encrypt_reader_to_writer(&mut reader, &mut writer, key)?;
                } else {
                    crypto::decrypt_reader_to_writer(&mut reader, &mut writer, key, &path)?;
                }
                use std::io::Write;
                writer.flush()?;
                Ok(())
            })();
            if let Err(e) = result {
                // Reverter ficheiros já transformados.
                for done in changed.iter().rev() {
                    let _ = self.transform_single_file(done, key, !encrypt);
                }
                return Err(e);
            }
            tmp.as_file().sync_all()?;
            tmp.persist(&path)
                .map_err(|e| AppError::io("Falha ao substituir ficheiro do cofre", e.error))?;
            changed.push(path);
        }
        Ok(())
    }

    fn transform_single_file(&self, path: &Path, key: &VaultKey, encrypt: bool) -> AppResult<()> {
        let is_enc = crypto::is_encrypted_file(path).unwrap_or(false);
        if encrypt == is_enc {
            return Ok(());
        }
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let tmp = tempfile::NamedTempFile::new_in(parent)?;
        {
            let src = fs::File::open(path)?;
            let mut reader = std::io::BufReader::new(src);
            let mut writer = std::io::BufWriter::new(tmp.as_file());
            if encrypt {
                crypto::encrypt_reader_to_writer(&mut reader, &mut writer, key)?;
            } else {
                crypto::decrypt_reader_to_writer(&mut reader, &mut writer, key, path)?;
            }
            use std::io::Write;
            writer.flush()?;
        }
        tmp.as_file().sync_all()?;
        tmp.persist(path)
            .map_err(|e| AppError::io("Falha ao substituir ficheiro do cofre", e.error))?;
        Ok(())
    }

    fn set_snapshot_flags_encrypted(&self, vault: &Path, encrypted: bool) -> AppResult<()> {
        let cfg = self.config_snapshot();
        for target in &cfg.targets {
            for profile in &target.profiles {
                if let Some(mut manifest) = snapshot::read_manifest(vault, &profile.id)? {
                    if manifest.encrypted != encrypted {
                        manifest.encrypted = encrypted;
                        let _ = snapshot::write_manifest(vault, &profile.id, &manifest)?;
                    }
                }
            }
        }
        for meta in transaction::list_rollback_metas(vault) {
            if meta.encrypted != encrypted {
                let mut m: RollbackMeta = meta;
                m.encrypted = encrypted;
                let _ = transaction::write_rollback_meta(vault, &m);
            }
        }
        Ok(())
    }

    pub fn enable_encryption(&self, passphrase: &str) -> AppResult<()> {
        let vault = self.vault_path();
        if crypto::is_encryption_initialized(&vault) {
            return Err(AppError::new(
                "already_encrypted",
                "O cofre já tem encriptação ativa.",
            ));
        }
        let (key, marker) = crypto::create_key_and_marker(passphrase)?;
        crypto::write_marker(&vault, &marker)?;
        let transform = self.reencrypt_all_files(&vault, &key, true);
        if let Err(e) = transform {
            crypto::remove_marker(&vault)?;
            return Err(e);
        }
        let flags = self.set_snapshot_flags_encrypted(&vault, true);
        if let Err(e) = flags {
            let _ = self.reencrypt_all_files(&vault, &key, false);
            let _ = crypto::remove_marker(&vault);
            return Err(e);
        }
        self.secrets.lock().key = Some(key);
        self.mutate_config(|cfg| {
            cfg.settings.encryption_enabled = true;
            for target in &mut cfg.targets {
                for p in &mut target.profiles {
                    if let Some(s) = &mut p.snapshot {
                        s.encrypted = true;
                    }
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn disable_encryption(&self) -> AppResult<()> {
        let vault = self.vault_path();
        if !crypto::is_encryption_initialized(&vault) {
            return Err(AppError::new("not_encrypted", "O cofre não tem encriptação ativa."));
        }
        let key = self.unlocked_key()?.ok_or_else(AppError::vault_locked)?;
        self.reencrypt_all_files(&vault, &key, false)?;
        self.set_snapshot_flags_encrypted(&vault, false)?;
        crypto::remove_marker(&vault)?;
        self.secrets.lock().key = None;
        self.mutate_config(|cfg| {
            cfg.settings.encryption_enabled = false;
            for target in &mut cfg.targets {
                for p in &mut target.profiles {
                    if let Some(s) = &mut p.snapshot {
                        s.encrypted = false;
                    }
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn change_vault_path(&self, new_path: &str) -> AppResult<AppConfig> {
        let _guard = self.begin_op("vault", "A alterar localização do cofre", &uuid::Uuid::new_v4().to_string())?;
        let trimmed = new_path.trim();
        if trimmed.is_empty() {
            return Err(AppError::invalid("Indique a nova localização do cofre."));
        }
        let new_p = PathBuf::from(trimmed);
        let new_p = if new_p.is_absolute() {
            new_p
        } else {
            std::env::current_dir()?.join(new_p)
        };
        let old_p = self.vault_path();
        if new_p == old_p {
            return Err(AppError::invalid("A nova localização é igual à atual."));
        }
        if new_p.exists() {
            let is_empty = new_p.is_dir()
                && fs::read_dir(&new_p).map(|mut rd| rd.next().is_none()).unwrap_or(false);
            if !is_empty {
                return Err(AppError::invalid(
                    "A nova localização do cofre tem de não existir ou ser uma pasta vazia.",
                ));
            }
        }
        fs::create_dir_all(&new_p)?;
        // Copiar o conteúdo do cofre atual para o novo local.
        for entry in fs::read_dir(&old_p)? {
            let entry = entry?;
            let src = entry.path();
            let dest = new_p.join(entry.file_name());
            let meta = fs::symlink_metadata(&src)?;
            if meta.is_dir() {
                junction::copy_dir_recursive(&src, &dest)?;
            } else if meta.is_file() {
                fs::copy(&src, &dest).map_err(|e| {
                    AppError::io(format!("Falha ao copiar '{}' para o novo cofre", src.display()), e)
                })?;
            }
        }
        let new_path_str = new_p.to_string_lossy().to_string();
        let cfg = self.mutate_config(|cfg| {
            cfg.vault_path = new_path_str.clone();
            cfg.settings.encryption_enabled = crypto::is_encryption_initialized(&new_p);
            Ok(cfg.clone())
        })?;
        self.secrets.lock().key = None;
        Ok(cfg)
    }

    // -----------------------------------------------------------------------
    // Configurações, target e perfis
    // -----------------------------------------------------------------------

    pub fn update_settings(&self, input: SettingsUpdateInput) -> AppResult<GlobalSettings> {
        if input.global_shortcut_enabled && input.global_shortcut.trim().is_empty() {
            return Err(AppError::invalid("O atalho global não pode estar vazio quando está ativo."));
        }
        if input.max_rollbacks == 0 || input.max_rollbacks > 100 {
            return Err(AppError::invalid("A retenção de rollbacks deve estar entre 1 e 100."));
        }
        if input.history_limit < 20 || input.history_limit > 5000 {
            return Err(AppError::invalid("O limite do histórico deve estar entre 20 e 5000."));
        }
        let settings = self.mutate_config(|cfg| {
            cfg.settings.global_shortcut = input.global_shortcut.trim().to_string();
            cfg.settings.global_shortcut_enabled = input.global_shortcut_enabled;
            cfg.settings.tray_enabled = input.tray_enabled;
            cfg.settings.minimize_to_tray = input.minimize_to_tray;
            cfg.settings.relaunch_after_rollback = input.relaunch_after_rollback;
            cfg.settings.max_rollbacks = input.max_rollbacks;
            cfg.settings.history_limit = input.history_limit;
            Ok(cfg.settings.clone())
        })?;
        let limit = settings.history_limit as usize;
        {
            let mut h = self.history.write();
            if h.len() > limit {
                h.truncate(limit);
            }
        }
        Ok(settings)
    }

    pub fn update_target(&self, input: TargetUpdateInput) -> AppResult<AppConfig> {
        // Validação de padrões antes de alterar.
        let _ = PathFilter::new(&input.includes, &input.excludes)?;
        if !input.executable_path.trim().is_empty() {
            // Caminho pode não existir ainda (edição antes de instalar), mas não pode ser vazio.
        }
        if input.name.trim().is_empty() {
            return Err(AppError::invalid("O nome do target não pode estar vazio."));
        }
        if input.state_paths.is_empty() {
            return Err(AppError::invalid("Configure pelo menos uma pasta/ficheiro de estado."));
        }
        if input.mode == SwapMode::Isolated {
            if input.state_paths.len() != 1 || input.state_paths[0].kind != crate::models::PathKind::Dir {
                return Err(AppError::invalid(
                    "O modo Isolado exige exatamente uma pasta de estado (tipo pasta).",
                ));
            }
            process::isolated_templates_valid(&input.isolated).map_err(AppError::invalid)?;
        }
        let close_timeout = input.close_timeout_ms.max(500);
        let lock_timeout = input.lock_timeout_ms.max(300);

        let mut normalized_paths: Vec<StatePath> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        for sp in &input.state_paths {
            let path = sp.path.trim();
            if path.is_empty() {
                return Err(AppError::invalid("Existe uma pasta/ficheiro de estado sem caminho."));
            }
            let mut id = sp.id.trim().to_string();
            if id.is_empty() || seen_ids.contains(&id) {
                id = uuid::Uuid::new_v4().to_string();
            }
            seen_ids.insert(id.clone());
            let key = if cfg!(windows) { path.to_lowercase() } else { path.to_string() };
            if !seen_paths.insert(key) {
                return Err(AppError::invalid(format!("Caminho de estado duplicado: {path}")));
            }
            normalized_paths.push(StatePath {
                id,
                label: sp.label.trim().to_string(),
                path: path.to_string(),
                kind: sp.kind.clone(),
            });
        }

        let cfg = self.mutate_config(|cfg| {
            let target = cfg
                .targets
                .iter_mut()
                .find(|t| t.id == input.id)
                .ok_or_else(|| AppError::not_found("Target"))?;
            if target.junction.active && input.mode != SwapMode::Junction {
                return Err(AppError::new(
                    "junction_active",
                    "Existe uma Junction ativa. Use 'Desfazer Junction e restaurar pasta original' antes de mudar o modo.",
                ));
            }
            if target.junction.active {
                let same_roots = target.state_paths.len() == normalized_paths.len()
                    && target.state_paths.iter().zip(normalized_paths.iter()).all(|(a, b)| {
                        a.id == b.id && a.path == b.path && a.kind == b.kind
                    });
                if !same_roots {
                    return Err(AppError::new(
                        "junction_active",
                        "Não é possível alterar as pastas de estado enquanto uma Junction está ativa. Desfaça a Junction primeiro.",
                    ));
                }
            }
            target.name = input.name.trim().to_string();
            target.executable_path = input.executable_path.trim().to_string();
            target.launch_args = input.launch_args.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            target.state_paths = normalized_paths;
            target.mode = input.mode;
            target.process_names = sanitize_list(&input.process_names);
            target.process_terms = sanitize_list(&input.process_terms);
            target.includes = sanitize_list(&input.includes);
            target.excludes = sanitize_list(&input.excludes);
            target.env = sanitize_env(&input.env);
            target.isolated = IsolatedConfig {
                allow_parallel: input.isolated.allow_parallel,
                args_template: sanitize_list(&input.isolated.args_template),
                env_template: sanitize_env(&input.isolated.env_template),
            };
            target.close_timeout_ms = close_timeout;
            target.lock_timeout_ms = lock_timeout;
            target.auto_kill = input.auto_kill;
            target.relaunch_after_swap = input.relaunch_after_swap;
            Ok(cfg.clone())
        })?;
        Ok(cfg)
    }

    pub fn update_profile(&self, profile_id: &str, input: ProfileUpdateInput) -> AppResult<Profile> {
        if input.alias.trim().is_empty() {
            return Err(AppError::invalid("O alias do perfil não pode estar vazio."));
        }
        let color = if input.color.trim().starts_with('#') {
            input.color.trim().to_string()
        } else {
            "#ffb454".to_string()
        };
        self.mutate_config(|cfg| {
            let target = cfg
                .active_target_mut()
                .ok_or_else(|| AppError::not_found("Target ativo"))?;
            let profile = target
                .profile_mut(profile_id)
                .ok_or_else(|| AppError::not_found("Perfil"))?;
            profile.alias = input.alias.trim().to_string();
            profile.identifier = input.identifier.trim().to_string();
            profile.tag = input.tag.trim().to_string();
            profile.color = color;
            profile.notes = input.notes;
            profile.extra_args = sanitize_list(&input.extra_args);
            profile.env = sanitize_env(&input.env);
            profile.awaiting_auth = input.awaiting_auth;
            profile.updated_at = now_iso();
            Ok(profile.clone())
        })
    }

    pub fn reorder_profiles(&self, ids: &[String]) -> AppResult<Vec<Profile>> {
        self.mutate_config(|cfg| {
            let target = cfg
                .active_target_mut()
                .ok_or_else(|| AppError::not_found("Target ativo"))?;
            let mut ordered: Vec<String> = Vec::new();
            for id in ids {
                if target.profile(id).is_some() && !ordered.contains(id) {
                    ordered.push(id.clone());
                }
            }
            let mut rest: Vec<&Profile> = target.profiles.iter().collect();
            rest.sort_by_key(|p| p.order);
            for p in rest {
                if !ordered.contains(&p.id) {
                    ordered.push(p.id.clone());
                }
            }
            for (idx, id) in ordered.iter().enumerate() {
                if let Some(p) = target.profile_mut(id) {
                    p.order = idx as u32;
                }
            }
            let mut out: Vec<Profile> = target.profiles.clone();
            out.sort_by_key(|p| p.order);
            Ok(out)
        })
    }

    pub fn toggle_favorite(&self, profile_id: &str) -> AppResult<Profile> {
        self.mutate_config(|cfg| {
            let target = cfg
                .active_target_mut()
                .ok_or_else(|| AppError::not_found("Target ativo"))?;
            let profile = target
                .profile_mut(profile_id)
                .ok_or_else(|| AppError::not_found("Perfil"))?;
            profile.favorite = !profile.favorite;
            profile.updated_at = now_iso();
            Ok(profile.clone())
        })
    }

    pub fn delete_profile(&self, profile_id: &str, delete_backup: bool) -> AppResult<DeleteProfileResult> {
        let op_id = uuid::Uuid::new_v4().to_string();
        let _guard = self.begin_op("delete", "A eliminar conta", &op_id)?;
        let cfg = self.config_snapshot();
        let vault = PathBuf::from(&cfg.vault_path);
        let target = cfg
            .active_target()
            .ok_or_else(|| AppError::not_found("Target ativo"))?
            .clone();
        let profile = target
            .profile(profile_id)
            .ok_or_else(|| AppError::not_found("Perfil"))?
            .clone();
        if target.junction.active && target.active_profile_id.as_deref() == Some(profile_id) {
            return Err(AppError::new(
                "junction_active",
                "Não é possível eliminar a conta ligada pela Junction ativa. Desfaça a Junction primeiro.",
            ));
        }
        if target.active_profile_id.as_deref() == Some(profile_id)
            && !process::detect_target_processes(&target).is_empty()
        {
            return Err(AppError::new(
                "client_running",
                "Feche o WorkBuddy antes de eliminar a conta ativa.",
            ));
        }
        let pdir = snapshot::profile_dir(&vault, profile_id);
        let bytes_removed = filter::dir_size(&pdir);
        let mut backup_path: Option<String> = None;
        if pdir.exists() {
            if delete_backup {
                fs::remove_dir_all(&pdir).map_err(|e| {
                    AppError::io(
                        "Não foi possível apagar a pasta do perfil (pode estar em uso)",
                        e,
                    )
                })?;
            } else {
                let safe_alias: String = profile
                    .alias
                    .chars()
                    .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                    .collect();
                let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
                let short = &profile_id[..profile_id.len().min(8)];
                let dest = vault
                    .join("deleted_backups")
                    .join(format!("{safe_alias}-{stamp}-{short}"));
                junction::move_dir(&pdir, &dest)?;
                backup_path = Some(dest.to_string_lossy().to_string());
            }
        }
        self.mutate_config(|cfg| {
            let target = cfg
                .active_target_mut()
                .ok_or_else(|| AppError::not_found("Target ativo"))?;
            target.profiles.retain(|p| p.id != profile_id);
            if target.active_profile_id.as_deref() == Some(profile_id) {
                target.active_profile_id = None;
            }
            let mut order: Vec<(String, u32)> = target
                .profiles
                .iter()
                .map(|p| (p.id.clone(), p.order))
                .collect();
            order.sort_by_key(|(_, o)| *o);
            for (idx, (pid, _)) in order.iter().enumerate() {
                if let Some(pm) = target.profile_mut(pid) {
                    pm.order = idx as u32;
                }
            }
            Ok(())
        })?;
        self.log_simple(
            "delete",
            "Conta eliminada",
            OperationStatus::Success,
            if delete_backup {
                format!("Conta '{}' eliminada e backup apagado.", profile.alias)
            } else {
                format!(
                    "Conta '{}' eliminada; cópia mantida em {}.",
                    profile.alias,
                    backup_path.clone().unwrap_or_else(|| "(sem dados)".to_string())
                )
            },
            Some(&target),
            Some(&profile),
            None,
            bytes_removed,
            None,
        );
        Ok(DeleteProfileResult {
            moved_to_backup: backup_path.is_some(),
            backup_path,
            bytes_removed,
        })
    }

    pub fn set_credential_bindings(
        &self,
        target_id: &str,
        bindings: Vec<CredentialBindingInput>,
    ) -> AppResult<TargetConfig> {
        let mut out: Vec<CredentialBinding> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for b in bindings {
            let target = b.target.trim().to_string();
            if target.is_empty() || !seen.insert(target.to_lowercase()) {
                continue;
            }
            out.push(CredentialBinding {
                target,
                label: b.label.trim().to_string(),
            });
        }
        self.mutate_config(|cfg| {
            let target = cfg
                .targets
                .iter_mut()
                .find(|t| t.id == target_id)
                .ok_or_else(|| AppError::not_found("Target"))?;
            target.credentials = out;
            Ok(target.clone())
        })
    }

    pub fn list_os_credentials(&self, filter: &str) -> AppResult<Vec<CredentialSummary>> {
        wincred::list_os_credentials(filter)
    }

    pub fn filter_stats(&self, target_id: Option<&str>) -> AppResult<FilterStats> {
        let cfg = self.config_snapshot();
        let target = match target_id {
            Some(id) => cfg.target(id).ok_or_else(|| AppError::not_found("Target"))?,
            None => cfg.active_target().ok_or_else(|| AppError::not_found("Target ativo"))?,
        };
        filter::filter_stats(&target.state_paths, &target.includes, &target.excludes)
    }

    // -----------------------------------------------------------------------
    // Deteção
    // -----------------------------------------------------------------------

    pub fn detect_installation(&self, terms: &[String]) -> DetectionReport {
        detect::detect_installation(terms)
    }

    pub fn detect_state_folders(&self, terms: &[String]) -> Vec<StateCandidate> {
        detect::detect_state_folders(terms)
    }

    /// Sonda de configuração automática: nunca sugere a pasta de dados do harness
    /// nem o cofre como estado do cliente.
    pub fn detect_auto_setup(&self, terms: &[String]) -> AutoSetupProposal {
        let cfg = self.config_snapshot();
        let mut excluded = detect::default_excluded_roots();
        excluded.push(app_data_dir());
        let vault = PathBuf::from(&cfg.vault_path);
        if !vault.as_os_str().is_empty() {
            excluded.push(vault);
        }
        detect::auto_setup_probe(terms, &excluded)
    }

    // -----------------------------------------------------------------------
    // Vista / estado em tempo real
    // -----------------------------------------------------------------------

    pub fn build_runtime_status(&self) -> RuntimeStatus {
        let cfg = self.config_snapshot();
        let vault = PathBuf::from(&cfg.vault_path);
        let target = cfg.active_target().cloned();
        let busy = self.busy_info();
        let matched = target
            .as_ref()
            .map(process::detect_target_processes)
            .unwrap_or_default();
        let processes: Vec<ProcessDetail> = matched.iter().map(|m| m.detail.clone()).collect();
        let total_uptime_secs = processes.iter().map(|p| p.uptime_secs).max();
        let process_state = if let Some(b) = &busy {
            if b.kind == "close" || b.kind == "delete" {
                ProcessState::Closing
            } else {
                ProcessState::Swapping
            }
        } else if processes.is_empty() {
            ProcessState::Stopped
        } else {
            ProcessState::Running
        };
        let mut running_profile_ids: Vec<String> = Vec::new();
        if let Some(t) = &target {
            if !processes.is_empty() {
                match t.mode {
                    SwapMode::Isolated => {
                        let mut mapped_any = false;
                        for p in &t.profiles {
                            let data_dir = snapshot::isolated_data_dir(&vault, &p.id);
                            if !process::profile_running_pids(&matched, &data_dir).is_empty() {
                                running_profile_ids.push(p.id.clone());
                                mapped_any = true;
                            }
                        }
                        if !mapped_any {
                            if let Some(active) = &t.active_profile_id {
                                running_profile_ids.push(active.clone());
                            }
                        }
                    }
                    _ => {
                        if let Some(active) = &t.active_profile_id {
                            running_profile_ids.push(active.clone());
                        }
                    }
                }
            }
        }
        let encryption_enabled = crypto::is_encryption_initialized(&vault);
        let vault_locked = encryption_enabled && self.secrets.lock().key.is_none();
        RuntimeStatus {
            target_id: target.as_ref().map(|t| t.id.clone()),
            target_name: target.as_ref().map(|t| t.name.clone()),
            mode: target.as_ref().map(|t| t.mode.clone()),
            active_profile_id: target.as_ref().and_then(|t| t.active_profile_id.clone()),
            process_state,
            busy,
            processes,
            total_uptime_secs,
            vault_size_bytes: filter::dir_size(&vault),
            vault_locked,
            encryption_enabled,
            running_profile_ids,
            junction_active: target.as_ref().map(|t| t.junction.active).unwrap_or(false),
        }
    }

    pub fn compute_divergence(
        &self,
        cfg: &AppConfig,
        target: &TargetConfig,
        profile: &Profile,
        filter: &PathFilter,
    ) -> bool {
        let Some(snap) = &profile.snapshot else {
            return false;
        };
        let vault = PathBuf::from(&cfg.vault_path);
        match target.mode {
            SwapMode::SnapshotSwap => {
                if target.active_profile_id.as_deref() != Some(profile.id.as_str()) {
                    return false;
                }
                match filter::signature_for_sources(
                    &target
                        .state_paths
                        .iter()
                        .map(|sp| (sp.id.clone(), sp.clone()))
                        .collect::<Vec<_>>(),
                    filter,
                ) {
                    Ok(sig) => sig != snap.source_signature,
                    Err(_) => false,
                }
            }
            SwapMode::Isolated => {
                let data = snapshot::isolated_data_dir(&vault, &profile.id);
                if !data.is_dir() {
                    return false;
                }
                let sp = StatePath {
                    id: "data".to_string(),
                    label: "data".to_string(),
                    path: data.to_string_lossy().to_string(),
                    kind: PathKind::Dir,
                };
                match filter::signature_for_sources(&[("data".to_string(), sp)], filter) {
                    Ok(sig) => sig != snap.source_signature,
                    Err(_) => false,
                }
            }
            SwapMode::Junction => {
                let single = target.state_paths.len() == 1;
                let mut sources: Vec<(String, StatePath)> = Vec::new();
                for sp in &target.state_paths {
                    let live = snapshot::junction_live_dir(&vault, &profile.id, &sp.id, single);
                    if live.is_dir() {
                        sources.push((
                            sp.id.clone(),
                            StatePath {
                                id: sp.id.clone(),
                                label: sp.label.clone(),
                                path: live.to_string_lossy().to_string(),
                                kind: PathKind::Dir,
                            },
                        ));
                    }
                }
                if sources.is_empty() {
                    return false;
                }
                match filter::signature_for_sources(&sources, filter) {
                    Ok(sig) => sig != snap.source_signature,
                    Err(_) => false,
                }
            }
        }
    }

    pub fn profiles_views(&self, cfg: &AppConfig, runtime: &RuntimeStatus) -> Vec<ProfileView> {
        let Some(target) = cfg.active_target() else {
            return Vec::new();
        };
        let vault = PathBuf::from(&cfg.vault_path);
        let filter = PathFilter::new(&target.includes, &target.excludes).unwrap_or_else(|_| {
            PathFilter::new(&[], &[]).expect("filtro vazio é sempre válido")
        });
        let mut profiles: Vec<&Profile> = target.profiles.iter().collect();
        profiles.sort_by_key(|p| p.order);
        profiles
            .into_iter()
            .map(|p| {
                let is_active = target.active_profile_id.as_deref() == Some(p.id.as_str());
                let is_running = runtime.running_profile_ids.iter().any(|id| id == &p.id);
                let divergent = if runtime.busy.is_some() {
                    false
                } else {
                    self.compute_divergence(cfg, target, p, &filter)
                };
                let live_bytes = match target.mode {
                    SwapMode::Isolated => filter::dir_size(&snapshot::isolated_data_dir(&vault, &p.id)),
                    SwapMode::Junction => {
                        let single = target.state_paths.len() == 1;
                        target
                            .state_paths
                            .iter()
                            .map(|sp| {
                                filter::dir_size(&snapshot::junction_live_dir(
                                    &vault,
                                    &p.id,
                                    &sp.id,
                                    single,
                                ))
                            })
                            .sum()
                    }
                    SwapMode::SnapshotSwap => {
                        if is_active {
                            target
                                .state_paths
                                .iter()
                                .map(|sp| {
                                    filter::collect_managed(sp, &filter)
                                        .map(|v| v.iter().map(|f| f.size).sum::<u64>())
                                        .unwrap_or(0)
                                })
                                .sum()
                        } else {
                            0
                        }
                    }
                };
                let snapshot_bytes = p.snapshot.as_ref().map(|s| s.total_bytes).unwrap_or(0);
                let (state, status_label) = if p.awaiting_auth {
                    let label = if p.snapshot.is_none() && live_bytes == 0 {
                        "Vazio / Por autenticar"
                    } else {
                        "Por autenticar"
                    };
                    (ProfileRuntimeState::AwaitingAuth, label.to_string())
                } else if p.snapshot.is_none() && live_bytes == 0 {
                    (ProfileRuntimeState::Empty, "Vazio".to_string())
                } else if is_active {
                    (ProfileRuntimeState::Active, "Ativo".to_string())
                } else if is_running {
                    (ProfileRuntimeState::Running, "Em execução".to_string())
                } else {
                    (ProfileRuntimeState::Ready, "Pronto".to_string())
                };
                ProfileView {
                    profile: p.clone(),
                    snapshot_bytes,
                    live_bytes,
                    divergent,
                    is_active,
                    is_running,
                    state,
                    status_label,
                }
            })
            .collect()
    }

    pub fn snapshot(&self) -> AppResult<AppSnapshot> {
        let cfg = self.config_snapshot();
        let runtime = self.build_runtime_status();
        let profiles = self.profiles_views(&cfg, &runtime);
        let history = self.history_snapshot();
        let last_rollback = transaction::last_rollback_info(Path::new(&cfg.vault_path), &cfg);
        let platform = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else {
            "linux"
        };
        Ok(AppSnapshot {
            config: cfg,
            runtime,
            profiles,
            history,
            last_rollback,
            platform: platform.to_string(),
            vault_locked: self.vault_locked(),
        })
    }

    // -----------------------------------------------------------------------
    // Helpers internos usados por ops.rs
    // -----------------------------------------------------------------------

    pub(crate) fn profile_from_target(target: &TargetConfig, profile_id: &str) -> AppResult<Profile> {
        target
            .profile(profile_id)
            .cloned()
            .ok_or_else(|| AppError::not_found("Perfil"))
    }
}

fn sanitize_list(items: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in items {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        let key = if cfg!(windows) { s.to_lowercase() } else { s.to_string() };
        if seen.insert(key) {
            out.push(s.to_string());
        }
    }
    out
}

fn sanitize_env(items: &[EnvVar]) -> Vec<EnvVar> {
    items
        .iter()
        .filter_map(|e| {
            let key = e.key.trim();
            if key.is_empty() {
                None
            } else {
                Some(EnvVar {
                    key: key.to_string(),
                    value: e.value.clone(),
                })
            }
        })
        .collect()
}

/// Contexto de template para lançamento isolado (também usado em ops).
pub(crate) fn template_ctx(
    vault: &Path,
    target: &TargetConfig,
    profile: &Profile,
    profile_dir: &Path,
) -> TemplateCtx {
    TemplateCtx {
        profile_dir: profile_dir.to_string_lossy().to_string(),
        vault: vault.to_string_lossy().to_string(),
        profile_id: profile.id.clone(),
        profile_alias: profile.alias.clone(),
        target_name: target.name.clone(),
    }
}

/// Expande templates e devolve (args, env) para lançar um perfil.
pub(crate) fn build_launch_spec(
    vault: &Path,
    target: &TargetConfig,
    profile: &Profile,
    isolated: bool,
) -> AppResult<(Vec<String>, Vec<(String, String)>, PathBuf)> {
    let profile_dir = if isolated || target.mode == SwapMode::Isolated {
        snapshot::isolated_data_dir(vault, &profile.id)
    } else {
        snapshot::isolated_data_dir(vault, &profile.id)
    };
    let ctx = template_ctx(vault, target, profile, &profile_dir);
    let mut args: Vec<String> = Vec::new();
    for a in &target.launch_args {
        args.push(process::expand_template(a, &ctx));
    }
    if isolated {
        process::isolated_templates_valid(&target.isolated).map_err(AppError::invalid)?;
        for a in &target.isolated.args_template {
            args.push(process::expand_template(a, &ctx));
        }
    }
    for a in &profile.extra_args {
        args.push(process::expand_template(a, &ctx));
    }
    let mut env: Vec<(String, String)> = Vec::new();
    for e in &target.env {
        env.push((e.key.clone(), process::expand_template(&e.value, &ctx)));
    }
    if isolated {
        for e in &target.isolated.env_template {
            env.push((e.key.clone(), process::expand_template(&e.value, &ctx)));
        }
    }
    for e in &profile.env {
        env.push((e.key.clone(), process::expand_template(&e.value, &ctx)));
    }
    Ok((args, env, profile_dir))
}
