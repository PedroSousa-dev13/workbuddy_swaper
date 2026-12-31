import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppSnapshot,
  AutoSetupProposal,
  CreateProfileInput,
  CredentialBindingInput,
  CredentialSummary,
  DeleteProfileResult,
  DetectionReport,
  FilterStats,
  IsolatedTestInput,
  IsolatedTestReport,
  JunctionPreflightReport,
  OperationRecord,
  Profile,
  ProfileUpdateInput,
  ProgressSnapshot,
  RuntimeStatus,
  SettingsUpdateInput,
  StateCandidate,
  TargetConfig,
  TargetUpdateInput,
  UpdateSettingsResult,
  WizardCompleteInput,
} from "./types";

export const api = {
  getState: () => invoke<AppSnapshot>("get_state"),
  getRuntime: () => invoke<RuntimeStatus>("get_runtime"),

  completeWizard: (input: WizardCompleteInput, forceKill: boolean) =>
    invoke<AppSnapshot>("complete_wizard", { input, forceKill }),

  testIsolated: (input: IsolatedTestInput) => invoke<IsolatedTestReport>("test_isolated", { input }),

  swapNow: (profileId: string, forceKill: boolean, relaunch: boolean) =>
    invoke<OperationRecord>("swap_now", { profileId, forceKill, relaunch }),

  launchProfile: (profileId: string) => invoke<OperationRecord>("launch_profile", { profileId }),

  launchParallel: (profileId: string) => invoke<OperationRecord>("launch_parallel", { profileId }),

  captureProfile: (profileId: string, forceKill: boolean) =>
    invoke<OperationRecord>("capture_profile", { profileId, forceKill }),

  newCleanProfile: (input: CreateProfileInput, forceKill: boolean) =>
    invoke<OperationRecord>("new_clean_profile", { input, forceKill }),

  newCaptureProfile: (input: CreateProfileInput, forceKill: boolean) =>
    invoke<OperationRecord>("new_capture_profile", { input, forceKill }),

  closeClient: (forceKill: boolean) => invoke<OperationRecord>("close_client", { forceKill }),

  restartClient: (forceKill: boolean) => invoke<OperationRecord>("restart_client", { forceKill }),

  junctionPreflight: () => invoke<JunctionPreflightReport>("junction_preflight"),

  enableJunction: (forceKill: boolean) => invoke<OperationRecord>("enable_junction", { forceKill }),

  undoJunction: (forceKill: boolean) => invoke<OperationRecord>("undo_junction", { forceKill }),

  restoreRollback: (rollbackId: string | null, forceKill: boolean, relaunch: boolean) =>
    invoke<OperationRecord>("restore_rollback", { rollbackId, forceKill, relaunch }),

  updateProfile: (profileId: string, input: ProfileUpdateInput) =>
    invoke<Profile>("update_profile", { profileId, input }),

  toggleFavorite: (profileId: string) => invoke<Profile>("toggle_favorite", { profileId }),

  reorderProfiles: (ids: string[]) => invoke<Profile[]>("reorder_profiles", { ids }),

  deleteProfile: (profileId: string, deleteBackup: boolean) =>
    invoke<DeleteProfileResult>("delete_profile", { profileId, deleteBackup }),

  updateTarget: (input: TargetUpdateInput) => invoke<TargetConfig>("update_target", { input }),

  updateSettings: (input: SettingsUpdateInput) =>
    invoke<UpdateSettingsResult>("update_settings", { input }),

  setActiveTarget: (targetId: string) => invoke<AppSnapshot>("set_active_target", { targetId }),

  setCredentialBindings: (targetId: string, bindings: CredentialBindingInput[]) =>
    invoke<TargetConfig>("set_credential_bindings", { targetId, bindings }),

  listCredentials: (filter: string) => invoke<CredentialSummary[]>("list_credentials", { filter }),

  filterStats: (targetId: string | null) => invoke<FilterStats>("filter_stats", { targetId }),

  detectInstallation: (terms: string[]) =>
    invoke<DetectionReport>("detect_installation", { terms }),

  detectStateFolders: (terms: string[]) => invoke<StateCandidate[]>("detect_state_folders", { terms }),

  detectAutoSetup: (terms: string[]) => invoke<AutoSetupProposal>("detect_auto_setup", { terms }),

  unlockVault: (passphrase: string) => invoke<AppSnapshot>("unlock_vault", { passphrase }),

  lockVault: () => invoke<AppSnapshot>("lock_vault"),

  enableEncryption: (passphrase: string) => invoke<AppSnapshot>("enable_encryption", { passphrase }),

  disableEncryption: () => invoke<AppSnapshot>("disable_encryption"),

  changeVaultPath: (path: string) => invoke<AppSnapshot>("change_vault_path", { path }),

  showQuickWindow: () => invoke<void>("show_quick_window"),
  hideQuickWindow: () => invoke<void>("hide_quick_window"),
  showMainWindow: () => invoke<void>("show_main_window"),
  hideMainWindow: () => invoke<void>("hide_main_window"),
  quitApp: () => invoke<void>("quit_app"),
};

export function onProgress(cb: (snapshot: ProgressSnapshot) => void): Promise<UnlistenFn> {
  return listen<ProgressSnapshot>("swap-progress", (event) => cb(event.payload));
}

export function onStateChanged(cb: () => void): Promise<UnlistenFn> {
  return listen<null>("state-changed", () => cb());
}

export function onQuickOpen(cb: () => void): Promise<UnlistenFn> {
  return listen<null>("quick-open", () => cb());
}

export async function pickExecutable(): Promise<string | null> {
  const isWindows = navigator.userAgent.toLowerCase().includes("windows");
  const result = await open({
    title: "Selecionar o executável do WorkBuddy",
    multiple: false,
    directory: false,
    filters: isWindows ? [{ name: "Executáveis", extensions: ["exe"] }] : undefined,
  });
  return typeof result === "string" ? result : null;
}

export async function pickFolder(title: string): Promise<string | null> {
  const result = await open({
    title,
    multiple: false,
    directory: true,
  });
  return typeof result === "string" ? result : null;
}

export async function pickFile(title: string): Promise<string | null> {
  const result = await open({
    title,
    multiple: false,
    directory: false,
  });
  return typeof result === "string" ? result : null;
}
