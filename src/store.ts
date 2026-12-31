import { create } from "zustand";
import { api, onProgress, onStateChanged } from "./api";
import { normalizeError } from "./lib/format";
import type {
  AppErrorShape,
  AppSnapshot,
  MainView,
  ProgressSnapshot,
  RuntimeStatus,
  Toast,
  ToastKind,
} from "./types";

export interface KillPrompt {
  title: string;
  message: string;
  details: string | null;
  onForce: () => void;
}

export type PipelineRunner<T> = (forceKill: boolean) => Promise<T>;

interface AppStore {
  snapshot: AppSnapshot | null;
  runtime: RuntimeStatus | null;
  loading: boolean;
  loadError: string | null;
  view: MainView;
  progress: ProgressSnapshot | null;
  progressOpen: boolean;
  progressTitle: string;
  killPrompt: KillPrompt | null;
  toasts: Toast[];
  initialized: boolean;

  init: () => Promise<void>;
  refresh: () => Promise<void>;
  refreshRuntime: () => Promise<void>;
  applySnapshot: (snapshot: AppSnapshot) => void;
  setView: (view: MainView) => void;
  toast: (kind: ToastKind, message: string, details?: string | null) => void;
  dismissToast: (id: string) => void;
  handleProgress: (progress: ProgressSnapshot) => void;
  closeProgress: () => void;
  clearKillPrompt: () => void;
  startPipeline: <T>(
    title: string,
    run: PipelineRunner<T>,
    onSuccess?: (result: T) => void | Promise<void>,
    forceKill?: boolean,
  ) => Promise<T | null>;
  runSimple: <T>(
    fn: () => Promise<T>,
    opts?: { successMessage?: string; errorPrefix?: string },
  ) => Promise<T | null>;
}

let refreshInFlight = false;
let refreshQueued = false;
let autoCloseTimer: number | null = null;
let toastSeq = 0;

function notifyError(get: () => AppStore, err: unknown, prefix?: string) {
  const e = normalizeError(err);
  const message = prefix ? `${prefix}: ${e.message}` : e.message;
  get().toast("error", message, e.details);
  if (e.code === "vault_locked") {
    void get().refresh();
  }
  return e;
}

export const useApp = create<AppStore>((set, get) => ({
  snapshot: null,
  runtime: null,
  loading: true,
  loadError: null,
  view: "dashboard",
  progress: null,
  progressOpen: false,
  progressTitle: "",
  killPrompt: null,
  toasts: [],
  initialized: false,

  init: async () => {
    if (get().initialized) return;
    set({ initialized: true });
    void onProgress((p) => get().handleProgress(p));
    void onStateChanged(() => {
      void get().refresh();
    });
    await get().refresh();
  },

  applySnapshot: (snapshot) => {
    set({ snapshot, runtime: snapshot.runtime, loading: false, loadError: null });
  },

  refresh: async () => {
    if (refreshInFlight) {
      refreshQueued = true;
      return;
    }
    refreshInFlight = true;
    try {
      const snapshot = await api.getState();
      set({ snapshot, runtime: snapshot.runtime, loading: false, loadError: null });
    } catch (err) {
      const e = normalizeError(err);
      set((s) => ({ loading: false, loadError: s.snapshot ? null : e.message }));
      if (get().snapshot) {
        get().toast("error", `Não foi possível atualizar o estado: ${e.message}`);
      }
    } finally {
      refreshInFlight = false;
      if (refreshQueued) {
        refreshQueued = false;
        void get().refresh();
      }
    }
  },

  refreshRuntime: async () => {
    if (!get().snapshot) return;
    try {
      const runtime = await api.getRuntime();
      set((s) => ({
        runtime,
        snapshot: s.snapshot ? { ...s.snapshot, runtime } : s.snapshot,
      }));
    } catch {
      // Falha transitória de polling: ignorar silenciosamente.
    }
  },

  setView: (view) => set({ view }),

  toast: (kind, message, details) => {
    const id = `t-${Date.now()}-${++toastSeq}`;
    set((s) => ({ toasts: [...s.toasts.slice(-5), { id, kind, message, details: details ?? null }] }));
    window.setTimeout(() => {
      set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
    }, kind === "error" ? 9000 : 5000);
  },

  dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  handleProgress: (progress) => {
    if (autoCloseTimer !== null) {
      window.clearTimeout(autoCloseTimer);
      autoCloseTimer = null;
    }
    set({ progress, progressOpen: true });
  },

  closeProgress: () => {
    if (autoCloseTimer !== null) {
      window.clearTimeout(autoCloseTimer);
      autoCloseTimer = null;
    }
    set({ progressOpen: false, progress: null, progressTitle: "" });
  },

  clearKillPrompt: () => set({ killPrompt: null }),

  startPipeline: async (title, run, onSuccess, forceKill = false) => {
    if (autoCloseTimer !== null) {
      window.clearTimeout(autoCloseTimer);
      autoCloseTimer = null;
    }
    set({ progressOpen: true, progress: null, progressTitle: title, killPrompt: null });
    try {
      const result = await run(forceKill);
      set((s) => ({
        progressOpen: true,
        progress: s.progress
          ? { ...s.progress, status: "done", message: s.progress.message ?? "Operação concluída." }
          : {
              operationId: "local",
              kind: "",
              title,
              stages: [],
              status: "done",
              message: "Operação concluída.",
            },
      }));
      autoCloseTimer = window.setTimeout(() => {
        autoCloseTimer = null;
        if (get().progress?.status === "done") {
          set({ progressOpen: false, progress: null, progressTitle: "" });
        }
      }, 1500);
      await get().refresh();
      if (onSuccess) await onSuccess(result);
      return result;
    } catch (err) {
      const e = normalizeError(err);
      if (e.code === "kill_confirmation_required") {
        set({
          progressOpen: false,
          progress: null,
          progressTitle: "",
          killPrompt: {
            title,
            message: e.message,
            details: e.details ?? null,
            onForce: () => {
              set({ killPrompt: null });
              void get().startPipeline(title, run, onSuccess, true);
            },
          },
        });
        return null;
      }
      set((s) => {
        const cur = s.progress;
        const fallback: ProgressSnapshot = {
          operationId: "erro",
          kind: "",
          title,
          stages: [],
          status: "error",
          message: e.message,
        };
        return {
          progressOpen: true,
          progress: cur ? { ...cur, status: "error", message: cur.message || e.message } : fallback,
        };
      });
      if (e.code === "vault_locked") {
        void get().refresh();
      }
      return null;
    }
  },

  runSimple: async (fn, opts) => {
    try {
      const result = await fn();
      if (opts?.successMessage) get().toast("success", opts.successMessage);
      await get().refresh();
      return result;
    } catch (err) {
      notifyError(get, err, opts?.errorPrefix);
      return null;
    }
  },
}));

export function describeError(err: unknown): AppErrorShape {
  return normalizeError(err);
}
