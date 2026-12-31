import { useEffect } from "react";
import { AlertTriangle, LogOut, RefreshCw, ShieldCheck } from "lucide-react";
import { api } from "./api";
import { useApp } from "./store";
import { Sidebar } from "./components/Sidebar";
import { StatusHeader } from "./components/StatusHeader";
import { Dashboard } from "./components/Dashboard";
import { HistoryPanel } from "./components/HistoryPanel";
import { CredentialsPanel } from "./components/CredentialsPanel";
import { SettingsPanel } from "./components/SettingsPanel";
import { AutoOnboarding } from "./components/AutoOnboarding";
import { UnlockGate } from "./components/UnlockGate";
import { KillPromptModal, PipelineOverlay } from "./components/PipelineOverlay";
import { Toasts } from "./components/Toasts";
import { Spinner } from "./components/ui";

const RUNTIME_POLL_MS = 2000;

export function App() {
  const snapshot = useApp((s) => s.snapshot);
  const loading = useApp((s) => s.loading);
  const loadError = useApp((s) => s.loadError);
  const view = useApp((s) => s.view);
  const setView = useApp((s) => s.setView);
  const init = useApp((s) => s.init);
  const refresh = useApp((s) => s.refresh);
  const refreshRuntime = useApp((s) => s.refreshRuntime);

  useEffect(() => {
    void init();
    // O uptime e o estado dos processos são atualizados por polling leve (get_runtime),
    // sem recalcular divergências nem reler snapshots.
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") {
        void refreshRuntime();
      }
    }, RUNTIME_POLL_MS);
    const onVisible = () => {
      if (document.visibilityState === "visible") void refreshRuntime();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [init, refreshRuntime]);

  // -------------------------------------------------------------------------
  // Estados de arranque
  // -------------------------------------------------------------------------

  if (!snapshot) {
    return (
      <div className="flex h-screen w-screen items-center justify-center px-4">
        <div className="w-full max-w-md animate-fade-up rounded-2xl border border-ink-700 bg-ink-850 px-6 py-7 text-center shadow-panel">
          {loading && !loadError ? (
            <>
              <div className="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl border border-signal-amber/40 bg-signal-amber/10 text-signal-amber shadow-glow">
                <ShieldCheck className="h-7 w-7" />
              </div>
              <h1 className="mt-4 text-lg font-bold tracking-tight text-slate-100">WorkBuddy Harness</h1>
              <p className="mt-1 flex items-center justify-center gap-2 text-xs text-slate-400">
                <Spinner className="h-3.5 w-3.5" />
                A abrir o cofre local…
              </p>
            </>
          ) : (
            <>
              <div className="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl border border-signal-red/40 bg-signal-red/10 text-signal-red">
                <AlertTriangle className="h-7 w-7" />
              </div>
              <h1 className="mt-4 text-lg font-bold tracking-tight text-slate-100">
                Não foi possível arrancar
              </h1>
              <p className="mt-1.5 break-words text-sm leading-relaxed text-slate-400">
                {loadError ?? "Ocorreu um erro desconhecido ao ler o estado da aplicação."}
              </p>
              <div className="mt-5 flex items-center justify-center gap-2">
                <button type="button" className="btn-primary" onClick={() => void refresh()}>
                  <RefreshCw className="h-4 w-4" />
                  Tentar novamente
                </button>
                <button type="button" className="btn-ghost" onClick={() => void api.quitApp()}>
                  <LogOut className="h-4 w-4" />
                  Sair
                </button>
              </div>
            </>
          )}
        </div>
        <Toasts />
      </div>
    );
  }

  // Cofre encriptado e bloqueado nesta sessão: pedir a frase-passe antes de tudo.
  if (snapshot.vaultLocked) {
    return (
      <>
        <UnlockGate />
        <Toasts />
      </>
    );
  }

  // Configuração inicial automática (com revisão/ajuste e assistente manual de reserva).
  if (!snapshot.config.onboardingComplete) {
    return (
      <>
        <AutoOnboarding />
        <PipelineOverlay />
        <KillPromptModal />
        <Toasts />
      </>
    );
  }

  return (
    <div className="flex h-screen w-screen overflow-hidden">
      <Sidebar snapshot={snapshot} view={view} onView={setView} />

      <main className="flex min-w-0 flex-1 flex-col gap-4 overflow-hidden p-5">
        <StatusHeader snapshot={snapshot} />

        <div className="min-h-0 flex-1 overflow-y-auto pr-1">
          {view === "dashboard" ? <Dashboard snapshot={snapshot} /> : null}
          {view === "history" ? <HistoryPanel snapshot={snapshot} /> : null}
          {view === "credentials" ? <CredentialsPanel snapshot={snapshot} /> : null}
          {view === "settings" ? <SettingsPanel snapshot={snapshot} /> : null}
        </div>
      </main>

      <PipelineOverlay />
      <KillPromptModal />
      <Toasts />
    </div>
  );
}

export default App;
