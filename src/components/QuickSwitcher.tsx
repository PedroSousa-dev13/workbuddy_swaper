import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  CornerDownLeft,
  Database,
  GitBranch,
  Info,
  KeyRound,
  Loader2,
  Lock,
  Search,
  ShieldAlert,
  ShieldCheck,
  UserRound,
  X,
  XCircle,
  Zap,
} from "lucide-react";
import { api, onQuickOpen } from "../api";
import { cls, normalizeError } from "../lib/format";
import { useApp } from "../store";
import { swapModeLabel, type ProfileView } from "../types";

/**
 * Janela flutuante de troca rápida (label "quick", sem decorações, sempre visível
 * por cima). É uma janela Tauri própria, carregada com ?window=quick.
 */
export function QuickSwitcher() {
  const snapshot = useApp((s) => s.snapshot);
  const runtime = useApp((s) => s.runtime);
  const progress = useApp((s) => s.progress);
  const loading = useApp((s) => s.loading);
  const loadError = useApp((s) => s.loadError);
  const init = useApp((s) => s.init);
  const refresh = useApp((s) => s.refresh);
  const closeProgress = useApp((s) => s.closeProgress);

  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ code: string; message: string; details: string | null } | null>(null);
  const [killPending, setKillPending] = useState<{
    profile: ProfileView["profile"];
    message: string;
    details: string | null;
  } | null>(null);
  const [doneMessage, setDoneMessage] = useState<string | null>(null);

  const inputRef = useRef<HTMLInputElement | null>(null);
  const rowRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const hideTimerRef = useRef<number | null>(null);
  const busyRef = useRef(false);
  const killRef = useRef(false);

  useEffect(() => {
    busyRef.current = busy;
  }, [busy]);
  useEffect(() => {
    killRef.current = killPending !== null;
  }, [killPending]);

  useEffect(() => {
    void init();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const focusInput = useCallback(() => {
    window.setTimeout(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    }, 30);
  }, []);

  const clearHideTimer = () => {
    if (hideTimerRef.current !== null) {
      window.clearTimeout(hideTimerRef.current);
      hideTimerRef.current = null;
    }
  };

  // Sempre que a janela é mostrada (atalho global, bandeja ou botão na janela principal).
  useEffect(() => {
    let disposed = false;
    let unlisten: UnlistenFn | null = null;
    void onQuickOpen(() => {
      clearHideTimer();
      setQuery("");
      setSelectedId(null);
      setError(null);
      setKillPending(null);
      setDoneMessage(null);
      focusInput();
      void refresh();
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, [focusInput, refresh]);

  useEffect(() => {
    return () => clearHideTimer();
  }, []);

  // Esconder ao perder o foco (exceto durante uma operação ou confirmação pendente).
  useEffect(() => {
    const onBlur = () => {
      if (!busyRef.current && !killRef.current) {
        void api.hideQuickWindow();
      }
    };
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, []);

  const config = snapshot?.config ?? null;
  const target = config
    ? (config.targets.find((t) => t.id === (runtime?.targetId ?? config.activeTargetId)) ?? null)
    : null;
  const onboardingDone = config?.onboardingComplete === true && config?.targets.length > 0;
  const locked = snapshot?.vaultLocked === true;
  const backendBusy = runtime?.busy ?? null;
  const junctionBlocked = target?.mode === "junction" && !target.junction.active;
  const unavailableReason = !onboardingDone
    ? "Configure o WorkBuddy Harness na janela principal antes de usar a troca rápida."
    : locked
      ? "O cofre está bloqueado. Desbloqueie-o na janela principal para trocar de conta."
      : junctionBlocked
        ? "O modo Junction está inativo. Ative-o nas Definições antes de trocar de conta."
        : null;

  const ready = onboardingDone && !locked && !junctionBlocked;

  const profiles = useMemo(() => snapshot?.profiles ?? [], [snapshot]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return profiles;
    return profiles.filter((pv) => {
      const p = pv.profile;
      return `${p.alias} ${p.identifier} ${p.tag} ${p.notes}`.toLowerCase().includes(q);
    });
  }, [profiles, query]);

  useEffect(() => {
    if (!ready) return;
    if (filtered.length === 0) {
      if (selectedId !== null) setSelectedId(null);
      return;
    }
    if (selectedId === null || !filtered.some((pv) => pv.profile.id === selectedId)) {
      setSelectedId(filtered[0].profile.id);
    }
  }, [filtered, ready, selectedId]);

  useEffect(() => {
    if (!selectedId) return;
    rowRefs.current.get(selectedId)?.scrollIntoView({ block: "nearest" });
  }, [selectedId]);

  const close = useCallback(() => {
    if (busyRef.current) return;
    void api.hideQuickWindow();
  }, []);

  const canSwap = (pv: ProfileView): boolean => {
    if (!ready || busy || backendBusy !== null) return false;
    if (pv.isActive && !pv.profile.awaitingAuth) return false;
    return true;
  };

  const performSwap = async (profile: ProfileView["profile"], forceKill: boolean) => {
    clearHideTimer();
    setBusy(true);
    setError(null);
    setKillPending(null);
    setDoneMessage(null);
    try {
      await api.swapNow(profile.id, forceKill, true);
      setDoneMessage(`Conta '${profile.alias}' ativa.`);
      closeProgress();
      await refresh();
      clearHideTimer();
      hideTimerRef.current = window.setTimeout(() => {
        hideTimerRef.current = null;
        void api.hideQuickWindow();
      }, 1100);
    } catch (err) {
      const e = normalizeError(err);
      if (e.code === "kill_confirmation_required") {
        setKillPending({ profile, message: e.message, details: e.details ?? null });
      } else {
        setError({ code: e.code, message: e.message, details: e.details ?? null });
      }
    } finally {
      setBusy(false);
    }
  };

  const openMainWindow = async () => {
    await api.showMainWindow();
    await api.hideQuickWindow();
  };

  const selectedView = filtered.find((pv) => pv.profile.id === selectedId) ?? null;

  const onRootKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      if (killPending) {
        setKillPending(null);
      } else {
        close();
      }
      return;
    }
    if (killPending || busy) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (filtered.length === 0) return;
      e.preventDefault();
      const idx = filtered.findIndex((pv) => pv.profile.id === selectedId);
      const delta = e.key === "ArrowDown" ? 1 : -1;
      const next = idx < 0 ? 0 : (idx + delta + filtered.length) % filtered.length;
      setSelectedId(filtered[next].profile.id);
      return;
    }
    if (e.key === "Enter") {
      const el = e.target as HTMLElement;
      if (el.tagName === "BUTTON" || el.tagName === "A") return;
      e.preventDefault();
      if (selectedView && canSwap(selectedView)) {
        void performSwap(selectedView.profile, false);
      }
    }
  };

  const stages = busy ? progress?.stages ?? [] : [];
  const runningStage =
    stages.find((s) => s.status === "running") ?? [...stages].reverse().find((s) => s.status !== "pending") ?? null;
  const doneStages = stages.filter((s) => s.status === "done" || s.status === "skipped" || s.status === "warning").length;

  return (
    <div className="h-screen w-screen p-2.5" onKeyDown={onRootKeyDown}>
      <div className="flex h-full w-full flex-col overflow-hidden rounded-2xl border border-ink-600 bg-ink-850/95 shadow-panel backdrop-blur-xl">
        {/* Cabeçalho / zona de arrasto */}
        <div
          className="flex shrink-0 items-center gap-3 border-b border-ink-700/70 bg-ink-900/70 px-4 py-3"
          data-tauri-drag-region
        >
          <div
            className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-signal-amber/40 bg-signal-amber/10 text-signal-amber"
            data-tauri-drag-region
          >
            <Zap className="h-4 w-4" data-tauri-drag-region />
          </div>
          <div className="min-w-0 flex-1" data-tauri-drag-region>
            <p className="text-sm font-bold leading-tight text-slate-100" data-tauri-drag-region>
              Troca rápida
            </p>
            <p className="truncate text-[10px] text-slate-500" data-tauri-drag-region>
              {target
                ? `${target.name} · ${swapModeLabel(target.mode)}${
                    target.mode === "junction" && target.junction.active ? " (ativa)" : ""
                  }`
                : "WorkBuddy Harness"}
            </p>
          </div>
          {ready && !busy ? (
            <span className="hidden shrink-0 items-center gap-1 rounded-full border border-ink-700 bg-ink-850 px-2 py-0.5 text-[10px] text-slate-500 sm:inline-flex">
              <KeyRound className="h-2.5 w-2.5" />
              Esc fecha
            </span>
          ) : null}
          <button
            type="button"
            className="rounded-lg p-1.5 text-slate-400 transition hover:bg-ink-700 hover:text-slate-100"
            onClick={close}
            aria-label="Fechar troca rápida"
            title="Fechar (Esc)"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {!ready ? (
          <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 px-6 py-6 text-center">
            {loading && !snapshot ? (
              <>
                <Loader2 className="h-6 w-6 animate-spin text-signal-amber" />
                <p className="text-sm text-slate-400">A carregar estado…</p>
              </>
            ) : loadError && !snapshot ? (
              <>
                <AlertTriangle className="h-7 w-7 text-signal-red" />
                <p className="text-sm font-semibold text-slate-100">Não foi possível carregar o estado</p>
                <p className="max-w-sm text-xs leading-relaxed text-slate-400">{loadError}</p>
                <button type="button" className="btn-secondary btn-xs" onClick={() => void refresh()}>
                  Tentar novamente
                </button>
              </>
            ) : (
              <>
                <div className="flex h-12 w-12 items-center justify-center rounded-2xl border border-signal-amber/35 bg-signal-amber/10 text-signal-amber">
                  {locked ? <Lock className="h-5 w-5" /> : junctionBlocked ? <GitBranch className="h-5 w-5" /> : <Info className="h-5 w-5" />}
                </div>
                <p className="text-sm font-semibold text-slate-100">
                  {locked ? "Cofre bloqueado" : junctionBlocked ? "Junction inativa" : "Configuração necessária"}
                </p>
                <p className="max-w-sm text-xs leading-relaxed text-slate-400">{unavailableReason}</p>
                <button type="button" className="btn-primary btn-xs mt-1" onClick={() => void openMainWindow()}>
                  Abrir janela principal
                </button>
              </>
            )}
          </div>
        ) : (
          <>
            {/* Pesquisa */}
            <div className="shrink-0 px-4 pb-2 pt-3">
              <div className="relative">
                <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-500" />
                <input
                  ref={inputRef}
                  className="input !py-2 !pl-9"
                  placeholder="Pesquisar conta e premir Enter…"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  disabled={busy}
                  autoFocus
                  spellCheck={false}
                  aria-label="Pesquisar conta"
                />
              </div>
            </div>

            {/* Aviso de operação em curso vinda da janela principal */}
            {backendBusy && !busy ? (
              <div className="mx-4 mb-2 flex shrink-0 items-center gap-2 rounded-lg border border-signal-amber/30 bg-signal-amber/[0.07] px-3 py-2 text-[11px] text-amber-100">
                <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
                <span className="truncate">Operação em curso: {backendBusy.label}</span>
              </div>
            ) : null}

            {/* Lista de contas */}
            <div className="min-h-0 flex-1 overflow-y-auto px-4 pb-2">
              {profiles.length === 0 ? (
                <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                  <UserRound className="h-6 w-6 text-slate-600" />
                  <p className="text-sm text-slate-300">Ainda não há contas neste alvo.</p>
                  <button type="button" className="btn-secondary btn-xs" onClick={() => void openMainWindow()}>
                    Abrir janela principal
                  </button>
                </div>
              ) : filtered.length === 0 ? (
                <div className="flex h-full flex-col items-center justify-center gap-2 text-center">
                  <Search className="h-6 w-6 text-slate-600" />
                  <p className="text-sm text-slate-300">Nenhuma conta corresponde a “{query.trim()}”.</p>
                  <button type="button" className="btn-ghost btn-xs" onClick={() => setQuery("")}>
                    Limpar pesquisa
                  </button>
                </div>
              ) : (
                <ul className="flex flex-col gap-1.5" role="listbox" aria-label="Contas">
                  {filtered.map((pv) => {
                    const p = pv.profile;
                    const selected = p.id === selectedId;
                    const swappable = canSwap(pv);
                    const alreadyActive = pv.isActive && !p.awaitingAuth;
                    const initials = p.alias
                      .trim()
                      .split(/\s+/)
                      .filter(Boolean)
                      .slice(0, 2)
                      .map((x) => x[0]?.toUpperCase() ?? "")
                      .join("");
                    return (
                      <li key={p.id} role="presentation">
                        <button
                          type="button"
                          role="option"
                          aria-selected={selected}
                          tabIndex={-1}
                          ref={(el) => {
                            if (el) rowRefs.current.set(p.id, el);
                            else rowRefs.current.delete(p.id);
                          }}
                          disabled={busy}
                          onClick={() => {
                            setSelectedId(p.id);
                            focusInput();
                          }}
                          onDoubleClick={() => {
                            if (swappable) void performSwap(p, false);
                          }}
                          className={cls(
                            "flex w-full items-center gap-3 rounded-xl border px-3 py-2.5 text-left transition",
                            selected
                              ? "border-signal-amber/60 bg-signal-amber/[0.08] shadow-glow"
                              : "border-ink-700/70 bg-ink-900/50 hover:border-ink-500",
                            alreadyActive && "opacity-80",
                            busy && "cursor-wait",
                          )}
                        >
                          <span
                            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border text-xs font-extrabold"
                            style={{
                              backgroundColor: `${p.color}1f`,
                              borderColor: `${p.color}66`,
                              color: p.color,
                            }}
                          >
                            {initials || "?"}
                          </span>
                          <span className="min-w-0 flex-1">
                            <span className="flex flex-wrap items-center gap-1.5">
                              <span className="truncate text-sm font-semibold text-slate-100">{p.alias}</span>
                              {pv.isActive ? (
                                <span className="badge-amber">
                                  <CheckCircle2 className="h-2.5 w-2.5" /> Ativa
                                </span>
                              ) : null}
                              {pv.isRunning && !pv.isActive ? (
                                <span className="badge-green">Em execução</span>
                              ) : null}
                              {p.awaitingAuth ? <span className="badge-violet">Por autenticar</span> : null}
                              {pv.divergent && !pv.isActive ? (
                                <span className="badge-amber">
                                  <AlertTriangle className="h-2.5 w-2.5" /> Por guardar
                                </span>
                              ) : null}
                              {p.tag.trim() ? <span className="badge-neutral">#{p.tag.trim()}</span> : null}
                            </span>
                            <span className="mt-0.5 block truncate text-[11px] text-slate-500">
                              {p.identifier || "Sem identificador"}
                              {p.snapshot
                                ? ` · snapshot ${p.snapshot.fileCount} ficheiro(s)`
                                : " · sem snapshot"}
                            </span>
                          </span>
                          <span className="shrink-0">
                            {alreadyActive ? (
                              <span className="text-[10px] font-semibold uppercase tracking-wider text-signal-amber/80">
                                Atual
                              </span>
                            ) : selected ? (
                              <CornerDownLeft className="h-4 w-4 text-signal-amber" />
                            ) : (
                              <span className="text-[10px] text-slate-600">Enter</span>
                            )}
                          </span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>

            {/* Estado: progresso / erro / confirmação de fecho forçado / sucesso */}
            <div className="shrink-0 px-4">
              {busy ? (
                <div className="mb-3 rounded-xl border border-signal-amber/35 bg-signal-amber/[0.07] px-3.5 py-3">
                  <div className="flex items-center gap-2.5">
                    <Loader2 className="h-4 w-4 shrink-0 animate-spin text-signal-amber" />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-xs font-semibold text-amber-50">
                        {progress?.title || "A trocar de conta…"}
                      </p>
                      <p className="truncate text-[11px] text-amber-100/80">
                        {runningStage ? runningStage.label : "A preparar a operação…"}
                        {runningStage?.detail ? ` — ${runningStage.detail}` : ""}
                      </p>
                    </div>
                    {stages.length > 0 ? (
                      <span className="shrink-0 font-mono text-[10px] text-amber-100/70">
                        {doneStages}/{stages.length}
                      </span>
                    ) : null}
                  </div>
                  {stages.length > 0 ? (
                    <div className="mt-2.5 flex gap-1">
                      {stages.map((s, i) => (
                        <span
                          key={`${s.id}-${i}`}
                          className={cls(
                            "h-1 flex-1 rounded-full",
                            s.status === "done" || s.status === "skipped" || s.status === "warning"
                              ? "bg-signal-green"
                              : s.status === "running"
                                ? "bg-signal-amber animate-pulse-soft"
                                : s.status === "error"
                                  ? "bg-signal-red"
                                  : "bg-ink-600",
                          )}
                          title={s.label}
                        />
                      ))}
                    </div>
                  ) : null}
                </div>
              ) : null}

              {doneMessage ? (
                <div className="mb-3 flex items-center gap-2.5 rounded-xl border border-signal-green/40 bg-signal-green/[0.08] px-3.5 py-2.5 text-xs font-semibold text-emerald-100">
                  <CheckCircle2 className="h-4 w-4 shrink-0 text-signal-green" />
                  {doneMessage}
                </div>
              ) : null}

              {killPending ? (
                <div className="mb-3 rounded-xl border border-signal-red/40 bg-signal-red/[0.08] px-3.5 py-3">
                  <div className="flex items-start gap-2.5">
                    <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-signal-red" />
                    <div className="min-w-0 flex-1">
                      <p className="text-xs font-semibold text-red-50">O cliente não fechou a tempo</p>
                      <p className="mt-0.5 text-[11px] leading-relaxed text-red-100/85">{killPending.message}</p>
                      {killPending.details ? (
                        <p className="mt-1 break-words font-mono text-[10px] text-red-200/70">{killPending.details}</p>
                      ) : null}
                      <div className="mt-2 flex flex-wrap gap-2">
                        <button
                          type="button"
                          className="btn-danger-solid btn-xs"
                          onClick={() => void performSwap(killPending.profile, true)}
                        >
                          Forçar fecho e trocar
                        </button>
                        <button
                          type="button"
                          className="btn-ghost btn-xs"
                          onClick={() => setKillPending(null)}
                        >
                          Cancelar
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              ) : null}

              {error ? (
                <div className="mb-3 flex items-start gap-2.5 rounded-xl border border-signal-red/40 bg-signal-red/[0.08] px-3.5 py-3">
                  <XCircle className="mt-0.5 h-4 w-4 shrink-0 text-signal-red" />
                  <div className="min-w-0 flex-1">
                    <p className="break-words text-xs font-semibold text-red-50">{error.message}</p>
                    {error.details ? (
                      <p className="mt-1 break-words font-mono text-[10px] leading-relaxed text-red-200/75">
                        {error.details}
                      </p>
                    ) : null}
                  </div>
                  <button
                    type="button"
                    className="rounded p-1 text-red-200/70 transition hover:bg-red-500/20 hover:text-red-100"
                    onClick={() => setError(null)}
                    aria-label="Fechar erro"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
              ) : null}
            </div>

            {/* Rodapé */}
            <div className="flex shrink-0 items-center justify-between gap-2 border-t border-ink-700/70 bg-ink-900/60 px-4 py-2.5">
              <div className="flex items-center gap-2 text-[10px] text-slate-500">
                <span className="inline-flex items-center gap-1">
                  <ArrowUp className="h-3 w-3" />
                  <ArrowDown className="h-3 w-3" />
                  navegar
                </span>
                <span className="inline-flex items-center gap-1">
                  <CornerDownLeft className="h-3 w-3" />
                  trocar
                </span>
                {progress?.kind && busy ? (
                  <span className="inline-flex items-center gap-1">
                    <Database className="h-3 w-3" />
                    {target?.mode === "junction" ? "Junction" : target?.mode === "isolated" ? "Isolado" : "Swap Atómico"}
                  </span>
                ) : null}
              </div>
              <div className="flex items-center gap-2">
                <button type="button" className="btn-ghost btn-xs" onClick={() => void openMainWindow()} disabled={busy}>
                  <ShieldCheck className="h-3.5 w-3.5" />
                  Painel
                </button>
                <button
                  type="button"
                  className="btn-primary btn-xs"
                  disabled={!selectedView || (selectedView ? !canSwap(selectedView) : true)}
                  onClick={() => {
                    if (selectedView && canSwap(selectedView)) void performSwap(selectedView.profile, false);
                  }}
                >
                  {busy ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Zap className="h-3.5 w-3.5" />
                  )}
                  {selectedView && selectedView.isActive && !selectedView.profile.awaitingAuth
                    ? "Conta já ativa"
                    : busy
                      ? "A trocar…"
                      : "Trocar agora"}
                </button>
              </div>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
