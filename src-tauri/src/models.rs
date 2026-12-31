use serde::{Deserialize, Serialize};

pub const CONFIG_VERSION: u32 = 1;
pub const DEFAULT_GLOBAL_SHORTCUT: &str = "CommandOrControl+Shift+Space";

pub const DEFAULT_EXCLUDES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GrShaderCache",
    "ShaderCache",
    "CacheStorage",
    "ScriptCache",
    "logs",
    "log",
    "Crashpad",
    "crash",
    "*.log",
    "*.tmp",
    "*.dmp",
    "*.cache",
];

pub const PROFILE_COLORS: &[&str] = &[
    "#ffb454", "#5ad1e6", "#3ddc97", "#b39cff", "#ff7a8a", "#f4d35e", "#7dd3fc", "#fb923c",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SwapMode {
    Isolated,
    SnapshotSwap,
    Junction,
}

impl SwapMode {
    pub fn label_pt(&self) -> &'static str {
        match self {
            SwapMode::Isolated => "Isolado",
            SwapMode::SnapshotSwap => "Swap Atómico",
            SwapMode::Junction => "Junction",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PathKind {
    Dir,
    File,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnvVar {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StatePath {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub path: String,
    pub kind: PathKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IsolatedConfig {
    #[serde(default)]
    pub allow_parallel: bool,
    #[serde(default)]
    pub args_template: Vec<String>,
    #[serde(default)]
    pub env_template: Vec<EnvVar>,
}

impl Default for IsolatedConfig {
    fn default() -> Self {
        Self {
            allow_parallel: false,
            args_template: Vec::new(),
            env_template: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CredentialBinding {
    pub target: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JunctionRootBackup {
    pub root_id: String,
    pub original_path: String,
    pub backup_path: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct JunctionState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub original_backups: Vec<JunctionRootBackup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotInfo {
    pub captured_at: String,
    pub file_count: u64,
    pub total_bytes: u64,
    pub source_signature: String,
    pub manifest_sha256: String,
    pub encrypted: bool,
    #[serde(default)]
    pub credential_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub alias: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub extra_args: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub last_used_at: Option<String>,
    #[serde(default)]
    pub awaiting_auth: bool,
    #[serde(default)]
    pub snapshot: Option<SnapshotInfo>,
}

fn default_color() -> String {
    "#ffb454".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub executable_path: String,
    #[serde(default)]
    pub launch_args: Vec<String>,
    #[serde(default)]
    pub state_paths: Vec<StatePath>,
    pub mode: SwapMode,
    #[serde(default)]
    pub process_names: Vec<String>,
    #[serde(default)]
    pub process_terms: Vec<String>,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default = "default_excludes")]
    pub excludes: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub isolated: IsolatedConfig,
    #[serde(default = "default_close_timeout")]
    pub close_timeout_ms: u64,
    #[serde(default = "default_lock_timeout")]
    pub lock_timeout_ms: u64,
    #[serde(default)]
    pub auto_kill: bool,
    #[serde(default = "default_true")]
    pub relaunch_after_swap: bool,
    #[serde(default)]
    pub credentials: Vec<CredentialBinding>,
    #[serde(default)]
    pub junction: JunctionState,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub active_profile_id: Option<String>,
}

fn default_excludes() -> Vec<String> {
    DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect()
}

fn default_close_timeout() -> u64 {
    8000
}

fn default_lock_timeout() -> u64 {
    6000
}

fn default_true() -> bool {
    true
}

impl TargetConfig {
    pub fn new_empty(name: impl Into<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            executable_path: String::new(),
            launch_args: Vec::new(),
            state_paths: Vec::new(),
            mode: SwapMode::SnapshotSwap,
            process_names: Vec::new(),
            process_terms: Vec::new(),
            includes: Vec::new(),
            excludes: default_excludes(),
            env: Vec::new(),
            isolated: IsolatedConfig::default(),
            close_timeout_ms: default_close_timeout(),
            lock_timeout_ms: default_lock_timeout(),
            auto_kill: false,
            relaunch_after_swap: true,
            credentials: Vec::new(),
            junction: JunctionState::default(),
            profiles: Vec::new(),
            active_profile_id: None,
        }
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn profile_mut(&mut self, id: &str) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    pub fn active_profile(&self) -> Option<&Profile> {
        self.active_profile_id
            .as_deref()
            .and_then(|id| self.profile(id))
    }

    pub fn sorted_profiles(&self) -> Vec<&Profile> {
        let mut list: Vec<&Profile> = self.profiles.iter().collect();
        list.sort_by_key(|p| p.order);
        list
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSettings {
    #[serde(default = "default_shortcut")]
    pub global_shortcut: String,
    #[serde(default = "default_true")]
    pub global_shortcut_enabled: bool,
    #[serde(default = "default_true")]
    pub tray_enabled: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_true")]
    pub relaunch_after_rollback: bool,
    #[serde(default = "default_max_rollbacks")]
    pub max_rollbacks: u32,
    #[serde(default = "default_history_limit")]
    pub history_limit: u32,
    #[serde(default)]
    pub encryption_enabled: bool,
}

fn default_shortcut() -> String {
    DEFAULT_GLOBAL_SHORTCUT.to_string()
}
fn default_max_rollbacks() -> u32 {
    5
}
fn default_history_limit() -> u32 {
    300
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            global_shortcut: default_shortcut(),
            global_shortcut_enabled: true,
            tray_enabled: true,
            minimize_to_tray: true,
            relaunch_after_rollback: true,
            max_rollbacks: default_max_rollbacks(),
            history_limit: default_history_limit(),
            encryption_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_config_version")]
    pub version: u32,
    #[serde(default)]
    pub onboarding_complete: bool,
    pub vault_path: String,
    #[serde(default)]
    pub active_target_id: Option<String>,
    #[serde(default)]
    pub targets: Vec<TargetConfig>,
    #[serde(default)]
    pub settings: GlobalSettings,
}

fn default_config_version() -> u32 {
    CONFIG_VERSION
}

impl AppConfig {
    pub fn new(vault_path: String) -> Self {
        Self {
            version: CONFIG_VERSION,
            onboarding_complete: false,
            vault_path,
            active_target_id: None,
            targets: Vec::new(),
            settings: GlobalSettings::default(),
        }
    }

    pub fn active_target(&self) -> Option<&TargetConfig> {
        self.active_target_id
            .as_deref()
            .and_then(|id| self.targets.iter().find(|t| t.id == id))
    }

    pub fn active_target_mut(&mut self) -> Option<&mut TargetConfig> {
        let id = self.active_target_id.clone()?;
        self.targets.iter_mut().find(|t| t.id == id)
    }

    pub fn target(&self, id: &str) -> Option<&TargetConfig> {
        self.targets.iter().find(|t| t.id == id)
    }

    pub fn target_mut(&mut self, id: &str) -> Option<&mut TargetConfig> {
        self.targets.iter_mut().find(|t| t.id == id)
    }
}

// ---------------------------------------------------------------------------
// DTOs de entrada
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WizardCompleteInput {
    pub target_name: String,
    pub executable_path: String,
    #[serde(default)]
    pub launch_args: Vec<String>,
    pub state_paths: Vec<StatePath>,
    pub mode: SwapMode,
    #[serde(default)]
    pub process_names: Vec<String>,
    #[serde(default)]
    pub process_terms: Vec<String>,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default = "default_excludes")]
    pub excludes: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub isolated: IsolatedConfig,
    #[serde(default = "default_close_timeout")]
    pub close_timeout_ms: u64,
    #[serde(default = "default_lock_timeout")]
    pub lock_timeout_ms: u64,
    #[serde(default)]
    pub auto_kill: bool,
    #[serde(default = "default_true")]
    pub relaunch_after_swap: bool,
    #[serde(default = "default_true")]
    pub capture_current_state: bool,
    pub profile_alias: String,
    #[serde(default)]
    pub profile_identifier: String,
    #[serde(default)]
    pub profile_tag: String,
    #[serde(default = "default_color")]
    pub profile_color: String,
    #[serde(default)]
    pub profile_notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProfileInput {
    pub alias: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub extra_args: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileUpdateInput {
    pub alias: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub tag: String,
    pub color: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub extra_args: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub awaiting_auth: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetUpdateInput {
    pub id: String,
    pub name: String,
    pub executable_path: String,
    #[serde(default)]
    pub launch_args: Vec<String>,
    pub state_paths: Vec<StatePath>,
    pub mode: SwapMode,
    #[serde(default)]
    pub process_names: Vec<String>,
    #[serde(default)]
    pub process_terms: Vec<String>,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub excludes: Vec<String>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub isolated: IsolatedConfig,
    pub close_timeout_ms: u64,
    pub lock_timeout_ms: u64,
    pub auto_kill: bool,
    pub relaunch_after_swap: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdateInput {
    pub global_shortcut: String,
    pub global_shortcut_enabled: bool,
    pub tray_enabled: bool,
    pub minimize_to_tray: bool,
    pub relaunch_after_rollback: bool,
    pub max_rollbacks: u32,
    pub history_limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsolatedTestInput {
    pub executable_path: String,
    #[serde(default)]
    pub base_args: Vec<String>,
    #[serde(default)]
    pub args_template: Vec<String>,
    #[serde(default)]
    pub env_template: Vec<EnvVar>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub process_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialBindingInput {
    pub target: String,
    #[serde(default)]
    pub label: String,
}

// ---------------------------------------------------------------------------
// DTOs de saída
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StageStatus {
    Pending,
    Running,
    Done,
    Error,
    Warning,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressStage {
    pub id: String,
    pub label: String,
    pub status: StageStatus,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProgressStatus {
    Running,
    Done,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressSnapshot {
    pub operation_id: String,
    pub kind: String,
    pub title: String,
    pub stages: Vec<ProgressStage>,
    pub status: ProgressStatus,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OperationStatus {
    Success,
    Error,
    RolledBack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationRecord {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: OperationStatus,
    pub started_at: String,
    pub finished_at: String,
    pub duration_ms: u64,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub target_name: Option<String>,
    #[serde(default)]
    pub from_profile_id: Option<String>,
    #[serde(default)]
    pub from_alias: Option<String>,
    #[serde(default)]
    pub to_profile_id: Option<String>,
    #[serde(default)]
    pub to_alias: Option<String>,
    pub bytes_moved: u64,
    #[serde(default)]
    pub rollback_id: Option<String>,
    pub message: String,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub rolled_back: bool,
    pub stages: Vec<ProgressStage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRollbackInfo {
    pub id: String,
    #[serde(default)]
    pub operation_id: Option<String>,
    pub target_id: String,
    pub target_name: String,
    #[serde(default)]
    pub from_alias: Option<String>,
    #[serde(default)]
    pub to_alias: Option<String>,
    pub created_at: String,
    pub bytes: u64,
    pub file_count: u64,
    pub restorable: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProfileResult {
    pub moved_to_backup: bool,
    pub backup_path: Option<String>,
    pub bytes_removed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutableCandidate {
    pub path: String,
    pub name: String,
    pub source: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub modified_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessCandidate {
    pub pid: u32,
    pub name: String,
    #[serde(default)]
    pub exe_path: Option<String>,
    pub cmd: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionReport {
    pub executables: Vec<ExecutableCandidate>,
    pub processes: Vec<ProcessCandidate>,
    pub scanned_roots: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateCandidate {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub modified_ms: Option<i64>,
    pub source_root: String,
    #[serde(default)]
    pub simulated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSetupProposal {
    pub terms: Vec<String>,
    pub target_name: String,
    pub executable_path: String,
    pub executable_candidates: Vec<ExecutableCandidate>,
    pub state_paths: Vec<StatePath>,
    pub state_candidates: Vec<StateCandidate>,
    pub mode: SwapMode,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub process_names: Vec<String>,
    pub process_terms: Vec<String>,
    pub isolated: IsolatedConfig,
    pub launch_args: Vec<String>,
    pub profile_alias: String,
    pub profile_color: String,
    pub capture_current_state: bool,
    pub capture_available: bool,
    pub capture_file_count: u64,
    pub capture_bytes: u64,
    pub running_processes: Vec<ProcessCandidate>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    pub complete_ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsolatedTestReport {
    pub success: bool,
    pub message: String,
    pub elapsed_ms: u64,
    #[serde(default)]
    pub pid: Option<u32>,
    pub stayed_alive: bool,
    pub files_created: u64,
    pub bytes_created: u64,
    #[serde(default)]
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootFilterStats {
    pub root_id: String,
    pub label: String,
    pub path: String,
    pub total_bytes: u64,
    pub included_bytes: u64,
    pub files_total: u64,
    pub files_included: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterStats {
    pub total_bytes: u64,
    pub included_bytes: u64,
    pub excluded_bytes: u64,
    pub excluded_by_rules_bytes: u64,
    pub files_total: u64,
    pub files_included: u64,
    pub roots: Vec<RootFilterStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialSummary {
    pub target: String,
    pub username: String,
    pub persist: String,
    #[serde(default)]
    pub last_written_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessDetail {
    pub pid: u32,
    pub name: String,
    #[serde(default)]
    pub exe_path: Option<String>,
    pub uptime_secs: u64,
    pub is_child: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessState {
    Running,
    Stopped,
    Closing,
    Swapping,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BusyInfo {
    pub kind: String,
    pub label: String,
    pub operation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub target_name: Option<String>,
    #[serde(default)]
    pub mode: Option<SwapMode>,
    #[serde(default)]
    pub active_profile_id: Option<String>,
    pub process_state: ProcessState,
    #[serde(default)]
    pub busy: Option<BusyInfo>,
    pub processes: Vec<ProcessDetail>,
    #[serde(default)]
    pub total_uptime_secs: Option<u64>,
    pub vault_size_bytes: u64,
    pub vault_locked: bool,
    pub encryption_enabled: bool,
    #[serde(default)]
    pub running_profile_ids: Vec<String>,
    #[serde(default)]
    pub junction_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProfileRuntimeState {
    Active,
    Running,
    Ready,
    AwaitingAuth,
    Empty,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    pub profile: Profile,
    pub snapshot_bytes: u64,
    pub live_bytes: u64,
    pub divergent: bool,
    pub is_active: bool,
    pub is_running: bool,
    pub state: ProfileRuntimeState,
    pub status_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub config: AppConfig,
    pub runtime: RuntimeStatus,
    pub profiles: Vec<ProfileView>,
    pub history: Vec<OperationRecord>,
    #[serde(default)]
    pub last_rollback: Option<LastRollbackInfo>,
    pub platform: String,
    pub vault_locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsResult {
    pub config: AppConfig,
    #[serde(default)]
    pub shortcut_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JunctionPreflightReport {
    pub ok: bool,
    pub platform_supported: bool,
    pub checks: Vec<JunctionCheck>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JunctionCheck {
    pub label: String,
    pub ok: bool,
    pub detail: String,
}
