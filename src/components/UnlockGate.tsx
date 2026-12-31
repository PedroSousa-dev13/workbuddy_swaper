import { useState } from "react";
import {
  AlertTriangle,
  Eye,
  EyeOff,
  KeyRound,
  Loader2,
  Lock,
  LogOut,
  ShieldCheck,
  Unlock,
} from "lucide-react";
import { api } from "../api";
import { cls, normalizeError } from "../lib/format";
import { useApp } from "../store";

/**
 * Ecrã de bloqueio do cofre encriptado. Aparece sempre que o cofre tem
 * encriptação ativa e a chave ainda não foi derivada nesta sessão.
 */
export function UnlockGate() {
  const applySnapshot = useApp((s) => s.applySnapshot);
  const snapshot = useApp((s) => s.snapshot);

  const [passphrase, setPassphrase] = useState("");
  const [show, setShow] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<{ message: string; details: string | null } | null>(null);

  const canSubmit = passphrase.length > 0 && !submitting;

  const submit = async () => {
    if (!canSubmit) return;
    setSubmitting(true);
    setError(null);
    try {
      const next = await api.unlockVault(passphrase);
      setPassphrase("");
      applySnapshot(next);
    } catch (err) {
      const e = normalizeError(err);
      setError({ message: e.message, details: e.details ?? null });
    } finally {
      setSubmitting(false);
    }
  };

  const quit = async () => {
    try {
      await api.quitApp();
    } catch (err) {
      setError({ message: normalizeError(err).message, details: null });
    }
  };

  return (
    <div className="flex h-screen w-screen items-center justify-center overflow-y-auto px-4 py-8">
      <div className="w-full max-w-md animate-fade-up overflow-hidden rounded-2xl border border-signal-amber/30 bg-ink-850 shadow-panel">
        <div className="border-b border-ink-700/70 bg-gradient-to-r from-ink-900 via-ink-850 to-ink-900 px-6 py-5">
          <div className="flex items-center gap-3">
            <div className="relative flex h-12 w-12 items-center justify-center rounded-xl border border-signal-amber/40 bg-signal-amber/10 text-signal-amber shadow-glow">
              <ShieldCheck className="h-6 w-6" />
              <span className="absolute -bottom-1 -right-1 flex h-5 w-5 items-center justify-center rounded-full border border-ink-700 bg-ink-900 text-signal-amber">
                <Lock className="h-3 w-3" />
              </span>
            </div>
            <div className="min-w-0">
              <h1 className="text-lg font-bold tracking-tight text-slate-100">Cofre bloqueado</h1>
              <p className="text-xs text-slate-400">
                WorkBuddy Harness · encriptação AES-256-GCM ativa
              </p>
            </div>
          </div>
        </div>

        <div className="px-6 py-5">
          <p className="text-sm leading-relaxed text-slate-300">
            Introduza a frase-passe do cofre para derivar a chave de sessão e aceder aos snapshots das contas.
            A chave é derivada localmente com Argon2id e mantém-se apenas em memória.
          </p>

          <form
            className="mt-4"
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            <label className="label" htmlFor="unlock-pass">
              Frase-passe do cofre
            </label>
            <div className="relative">
              <KeyRound className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-500" />
              <input
                id="unlock-pass"
                type={show ? "text" : "password"}
                className="input !pl-9 !pr-10"
                value={passphrase}
                onChange={(e) => setPassphrase(e.target.value)}
                placeholder="Introduza a frase-passe"
                autoFocus
                autoComplete="current-password"
                disabled={submitting}
              />
              <button
                type="button"
                className="absolute right-2 top-1/2 -translate-y-1/2 rounded-md p-1.5 text-slate-500 transition hover:bg-ink-700 hover:text-slate-200"
                onClick={() => setShow((v) => !v)}
                aria-label={show ? "Ocultar frase-passe" : "Mostrar frase-passe"}
                title={show ? "Ocultar" : "Mostrar"}
                tabIndex={-1}
              >
                {show ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
              </button>
            </div>

            {error ? (
              <div className="mt-3 flex gap-2.5 rounded-xl border border-signal-red/35 bg-signal-red/[0.08] px-3.5 py-3 text-xs leading-relaxed text-red-100">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-signal-red" />
                <div className="min-w-0">
                  <p className="font-semibold">{error.message}</p>
                  {error.details ? (
                    <p className="mt-1 break-words font-mono text-[10px] text-red-200/80">{error.details}</p>
                  ) : null}
                </div>
              </div>
            ) : null}

            <button
              type="submit"
              className={cls("btn-primary mt-4 w-full")}
              disabled={!canSubmit}
            >
              {submitting ? (
                <Loader2 className="h-4 w-4 animate-spin" />
              ) : (
                <Unlock className="h-4 w-4" />
              )}
              {submitting ? "A derivar chave…" : "Desbloquear cofre"}
            </button>
          </form>

          <div className="mt-4 rounded-xl border border-ink-700/70 bg-ink-900/50 px-3.5 py-3 text-[11px] leading-relaxed text-slate-400">
            <span className="font-semibold text-slate-300">Sem a frase-passe não é possível recuperar os snapshots.</span>{" "}
            A frase-passe nunca é guardada em disco nem enviada para a rede; se a perdeu, os dados encriptados do
            cofre ficam inacessíveis.
          </div>

          <div className="mt-4 flex items-center justify-between gap-3">
            <button type="button" className="btn-ghost btn-xs shrink-0 whitespace-nowrap" onClick={() => void quit()}>
              <LogOut className="h-3.5 w-3.5" />
              Sair da aplicação
            </button>
            {snapshot ? (
              <span
                className="min-w-0 truncate text-right font-mono text-[10px] text-slate-600"
                title={snapshot.config.vaultPath}
              >
                {snapshot.config.vaultPath}
              </span>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );
}
