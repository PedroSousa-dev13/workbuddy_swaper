// Tipos espelhados dos DTOs Rust (src-tauri/src/models.rs) — todos em camelCase.

export type SwapMode = "isolated" | "snapshot_swap" | "junction";
export type PathKind = "dir" | "file";

export interface EnvVar {
  key: string;
  value: string;
}

export interface StatePath {
  id: string;
  label: string;
  path: string;
  kind: PathKind;
}

export interface IsolatedConfig {
  allowParallel: boolean;
  argsTemplate: string[];
  envTemplate: EnvVar[];
}

export interface CredentialBinding {
  target: string;
  label: string;
}

export interface JunctionRootBackup {
  rootId: string;
  originalPath: string;
  backupPath: string | null;
  createdAt: string;
}

export interface JunctionState {
  active: boolean;
  startedAt: string | null;
  originalBackups: JunctionRootBackup[];
}

export interface SnapshotInfo {
  capturedAt: string;
  fileCount: number;
  totalBytes: number;
  sourceSignature: string;
  manifestSha256: string;
  encrypted: boolean;
  credentialCount: number;
}

export interface Profile {
  id: string;
  alias: string;
  identifier: string;
  tag: string;
  color: string;
  notes: string;
  favorite: boolean;
  order: number;
  extraArgs: string[];
  env: EnvVar[];
  createdAt: string;
  updatedAt: string;
  lastUsedAt: string | null;
  awaitingAuth: boolean;
  snapshot: SnapshotInfo | null;
}

export interface TargetConfig {
  id: string;
  name: string;
  executablePath: string;
  launchArgs: string[];
  statePaths: StatePath[];
  mode: SwapMode;
  processNames: string[];
  processTerms: string[];
  includes: string[];
  excludes: string[];
  env: EnvVar[];
  isolated: IsolatedConfig;
  closeTimeoutMs: number;
  lockTimeoutMs: number;
  autoKill: boolean;
  relaunchAfterSwap: boolean;
  credentials: CredentialBinding[];
  junction: JunctionState;
  profiles: Profile[];
  activeProfileId: string | null;
}

export interface GlobalSettings {
  globalShortcut: string;
  globalShortcutEnabled: boolean;
  trayEnabled: boolean;
  minimizeToTray: boolean;
  relaunchAfterRollback: boolean;
  maxRollbacks: number;
  historyLimit: number;
  encryptionEnabled: boolean;
}

export interface AppConfig {
  version: number;
  onboardingComplete: boolean;
  vaultPath: string;
  activeTargetId: string | null;
  targets: TargetConfig[];
  settings: GlobalSettings;
}

// ---------------------------------------------------------------------------
// DTOs de entrada
// ---------------------------------------------------------------------------

export interface WizardCompleteInput {
  targetName: string;
  executablePath: string;
  launchArgs: string[];
  statePaths: StatePath[];
  mode: SwapMode;
  processNames: string[];
  processTerms: string[];
  includes: string[];
  excludes: string[];
  env: EnvVar[];
  isolated: IsolatedConfig;
  closeTimeoutMs: number;
  lockTimeoutMs: number;
  autoKill: boolean;
  relaunchAfterSwap: boolean;
  captureCurrentState: boolean;
  profileAlias: string;
  profileIdentifier: string;
  profileTag: string;
  profileColor: string;
  profileNotes: string;
}

export interface CreateProfileInput {
  alias: string;
  identifier: string;
  tag: string;
  color: string;
  notes: string;
  extraArgs: string[];
  env: EnvVar[];
}

export interface ProfileUpdateInput extends CreateProfileInput {
  awaitingAuth: boolean;
}

export interface TargetUpdateInput {
  id: string;
  name: string;
  executablePath: string;
  launchArgs: string[];
  statePaths: StatePath[];
  mode: SwapMode;
  processNames: string[];
  processTerms: string[];
  includes: string[];
  excludes: string[];
  env: EnvVar[];
  isolated: IsolatedConfig;
  closeTimeoutMs: number;
  lockTimeoutMs: number;
  autoKill: boolean;
  relaunchAfterSwap: boolean;
}

export interface SettingsUpdateInput {
  globalShortcut: string;
  globalShortcutEnabled: boolean;
  trayEnabled: boolean;
  minimizeToTray: boolean;
  relaunchAfterRollback: boolean;
  maxRollbacks: number;
  historyLimit: number;
}

export interface IsolatedTestInput {
  executablePath: string;
  baseArgs: string[];
  argsTemplate: string[];
  envTemplate: EnvVar[];
  env: EnvVar[];
  processNames: string[];
}

export interface CredentialBindingInput {
  target: string;
  label: string;
}

// ---------------------------------------------------------------------------
// DTOs de saída
// ---------------------------------------------------------------------------

export type StageStatus = "pending" | "running" | "done" | "error" | "warning" | "skipped";
export type ProgressStatus = "running" | "done" | "error";
export type OperationStatus = "success" | "error" | "rolledBack";
export type ProcessState = "running" | "stopped" | "closing" | "swapping";
export type ProfileRuntimeState = "active" | "running" | "ready" | "awaiting_auth" | "empty";

export interface ProgressStage {
  id: string;
  label: string;
  status: StageStatus;
  detail?: string | null;
}

export interface ProgressSnapshot {
  operationId: string;
  kind: string;
  title: string;
  stages: ProgressStage[];
  status: ProgressStatus;
  message?: string | null;
}

export interface OperationRecord {
  id: string;
  kind: string;
  title: string;
  status: OperationStatus;
  startedAt: string;
  finishedAt: string;
  durationMs: number;
  targetId: string | null;
  targetName: string | null;
  fromProfileId: string | null;
  fromAlias: string | null;
  toProfileId: string | null;
  toAlias: string | null;
  bytesMoved: number;
  rollbackId: string | null;
  message: string;
  errorCode: string | null;
  rolledBack: boolean;
  stages: ProgressStage[];
}

export interface LastRollbackInfo {
  id: string;
  operationId: string | null;
  targetId: string;
  targetName: string;
  fromAlias: string | null;
  toAlias: string | null;
  createdAt: string;
  bytes: number;
  fileCount: number;
  restorable: boolean;
  reason: string | null;
}

export interface DeleteProfileResult {
  movedToBackup: boolean;
  backupPath: string | null;
  bytesRemoved: number;
}

export interface ExecutableCandidate {
  path: string;
  name: string;
  source: string;
  sizeBytes: number;
  modifiedMs: number | null;
}

export interface ProcessCandidate {
  pid: number;
  name: string;
  exePath: string | null;
  cmd: string;
}

export interface DetectionReport {
  executables: ExecutableCandidate[];
  processes: ProcessCandidate[];
  scannedRoots: string[];
  notes: string[];
}

export interface StateCandidate {
  path: string;
  name: string;
  sizeBytes: number;
  modifiedMs: number | null;
  sourceRoot: string;
  simulated: boolean;
}

export interface AutoSetupProposal {
  terms: string[];
  targetName: string;
  executablePath: string;
  executableCandidates: ExecutableCandidate[];
  statePaths: StatePath[];
  stateCandidates: StateCandidate[];
  mode: SwapMode;
  includes: string[];
  excludes: string[];
  processNames: string[];
  processTerms: string[];
  isolated: IsolatedConfig;
  launchArgs: string[];
  profileAlias: string;
  profileColor: string;
  captureCurrentState: boolean;
  captureAvailable: boolean;
  captureFileCount: number;
  captureBytes: number;
  runningProcesses: ProcessCandidate[];
  warnings: string[];
  notes: string[];
  completeReady: boolean;
}

export interface IsolatedTestReport {
  success: boolean;
  message: string;
  elapsedMs: number;
  pid: number | null;
  stayedAlive: boolean;
  filesCreated: number;
  bytesCreated: number;
  exitCode: number | null;
}

export interface RootFilterStats {
  rootId: string;
  label: string;
  path: string;
  totalBytes: number;
  includedBytes: number;
  filesTotal: number;
  filesIncluded: number;
}

export interface FilterStats {
  totalBytes: number;
  includedBytes: number;
  excludedBytes: number;
  excludedByRulesBytes: number;
  filesTotal: number;
  filesIncluded: number;
  roots: RootFilterStats[];
}

export interface CredentialSummary {
  target: string;
  username: string;
  persist: string;
  lastWrittenMs: number | null;
}

export interface ProcessDetail {
  pid: number;
  name: string;
  exePath: string | null;
  uptimeSecs: number;
  isChild: boolean;
}

export interface BusyInfo {
  kind: string;
  label: string;
  operationId: string;
}

export interface RuntimeStatus {
  targetId: string | null;
  targetName: string | null;
  mode: SwapMode | null;
  activeProfileId: string | null;
  processState: ProcessState;
  busy: BusyInfo | null;
  processes: ProcessDetail[];
  totalUptimeSecs: number | null;
  vaultSizeBytes: number;
  vaultLocked: boolean;
  encryptionEnabled: boolean;
  runningProfileIds: string[];
  junctionActive: boolean;
}

export interface ProfileView {
  profile: Profile;
  snapshotBytes: number;
  liveBytes: number;
  divergent: boolean;
  isActive: boolean;
  isRunning: boolean;
  state: ProfileRuntimeState;
  statusLabel: string;
}

export interface AppSnapshot {
  config: AppConfig;
  runtime: RuntimeStatus;
  profiles: ProfileView[];
  history: OperationRecord[];
  lastRollback: LastRollbackInfo | null;
  platform: string;
  vaultLocked: boolean;
}

export interface UpdateSettingsResult {
  config: AppConfig;
  shortcutError: string | null;
}

export interface JunctionCheck {
  label: string;
  ok: boolean;
  detail: string;
}

export interface JunctionPreflightReport {
  ok: boolean;
  platformSupported: boolean;
  checks: JunctionCheck[];
}

// ---------------------------------------------------------------------------
// Tipos internos da UI
// ---------------------------------------------------------------------------

export interface AppErrorShape {
  code: string;
  message: string;
  details?: string | null;
}

export type ToastKind = "success" | "error" | "info" | "warning";

export interface Toast {
  id: string;
  kind: ToastKind;
  message: string;
  details?: string | null;
}

export type MainView = "dashboard" | "history" | "credentials" | "settings";

export const PROFILE_COLORS: string[] = [
  "#ffb454",
  "#5ad1e6",
  "#3ddc97",
  "#b39cff",
  "#ff7a8a",
  "#f4d35e",
  "#7dd3fc",
  "#fb923c",
];

export const DEFAULT_EXCLUDES: string[] = [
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

export const DEFAULT_SHORTCUT = "CommandOrControl+Shift+Space";

export const DEFAULT_PROCESS_TERMS: string[] = ["workbuddy", "tencent"];

export function swapModeLabel(mode: SwapMode): string {
  switch (mode) {
    case "isolated":
      return "Isolado";
    case "snapshot_swap":
      return "Swap Atómico";
    case "junction":
      return "Junction";
  }
}
