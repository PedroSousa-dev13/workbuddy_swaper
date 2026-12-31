import {
  Activity,
  Clock3,
  Database,
  GitBranch,
  Lock,
  Power,
  RefreshCw,
  RotateCw,
  ShieldAlert,
  Square,
  UserRound,
  Zap,
} from "lucide-react";
import { api } from "../api";
import { cls, formatBytes, formatDuration, processStateLabel } from "../lib/format";
import { useApp } from "../store";
import { swapModeLabel, type AppSnapshot, type SwapMode } from "../types";

interface StatusHeaderProps {
  snapshot: AppSnapshot;
}

function modeBadgeClass(mode: SwapMode): string {
  switch (mode) {
    case "isolated":
      return "badge-cyan";
    case "snapshot_swap":
      return "badge-amber";
    case "junction":
      return "badge-violet";
  }
}

export function StatusHeader({ snapshot }: StatusHeaderProps) {
  const runtime = useApp((s) => s.runtime) ?? snapshot.runtime;
  const runSimple = useApp((s) => s.runSimple);
  const startPipeline = useApp((s) => s.startPipeline);
  const refresh = useApp((s) => s.refresh);

  const config = snapshot.config;
  const target = config.targets.find((t) => t.id === (runtime.targetId ?? config.activeTargetId)) ?? null;
  const activeProfile = snapshot.profiles.find((p) => p.isActive)?.profile ?? null;
  const busy = runtime.busy !== null;
  const running = runtime.processes.length > 0;

  const processTone =
    runtime.processState === "running"
      ? "text-signal-green"
      : runtime.processState === "stopped"
        ? "text-slate-400"
        : "text-signal-amber";
  const processDot =
    runtime.processState === "running"
      ? "bg-signal-green"
      : runtime.processState === "stopped"
        ? "bg-slate-500"
        : "bg-signal-amber animate-pulse-soft";

  const handleTargetChange = async (targetId: string) => {
    if (!targetId || targetId === config.activeTargetId) return;
    await runSimple(() => api.setActiveTarget(targetId), {
      successMessage: "Alvo ativo alterado.",
    });
  };

  const handleClose = async () => {
    await startPipeline("Fechar cliente WorkBuddy", (forceKill) => api.closeClient(forceKill));
  };

  const handleRestart = async () => {
    await startPipeline("Reiniciar cliente WorkBuddy", (forceKill) => api.restartClient(forceKill));
  };

  return (
    <header className="panel px-5 py-4">
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="truncate text-lg font-bold tracking-tight text-slate-100">
              {target ? target.name : "WorkBuddy Harness"}
            </h1>
            {target ? (
              <span className={modeBadgeClass(target.mode)}>{swapModeLabel(target.mode)}</span>
            ) : null}
            {target?.mode === "junction" && runtime.junctionActive ? (
              <span className="badge-violet">
                <GitBranch className="h-3 w-3" /> Junction ativa
              </span>
            ) : null}
            {target?.mode === "junction" && !runtime.junctionActive ? (
              <span className="badge-red">
                <ShieldAlert className="h-3 w-3" /> Junction por ativar
              </span>
            ) : null}
            {runtime.encryptionEnabled ? (
              <span className={snapshot.vaultLocked ? "badge-amber" : "badge-green"}>
                <Lock className="h-3 w-3" />
                {snapshot.vaultLocked ? "Cofre bloqueado" : "Cofre encriptado"}
              </span>
            ) : null}
          </div>

          <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs text-slate-400">
            {config.targets.length > 1 ? (
              <label className="flex items-center gap-2">
                <span className="text-slate-500">Alvo ativo</span>
                <select
                  className="input !w-auto !py-1 !text-xs"
                  value={config.activeTargetId ?? ""}
                  disabled={busy}
                  onChange={(e) => void handleTargetChange(e.target.value)}
                >
                  {config.targets.map((t) => (
                    <option key={t.id} value={t.id}>
                      {t.name}
                    </option>
                  ))}
                </select>
              </label>
            ) : (
              <span className="truncate font-mono text-[11px] text-slate-500" title={target?.executablePath}>
                {target?.executablePath || "Executável por configurar"}
              </span>
            )}
            <button
              type="button"
              className="inline-flex items-center gap-1.5 rounded-md px-1.5 py-0.5 text-slate-400 transition hover:bg-ink-800 hover:text-slate-200"
              onClick={() => void refresh()}
              title="Atualizar estado"
            >
              <RefreshCw className={cls("h-3 w-3", busy && "animate-spin")} />
              Atualizar
            </button>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            className="btn-secondary"
            onClick={() => {
              void api.showQuickWindow();
            }}
          >
            <Zap className="h-4 w-4 text-signal-amber" />
            Troca rápida
          </button>
          <button
            type="button"
            className="btn-secondary"
            disabled={busy || !running}
            onClick={() => void handleClose()}
            title={running ? "Fechar o cliente WorkBuddy de forma graciosa" : "O cliente não está em execução"}
          >
            <Square className="h-3.5 w-3.5" />
            Fechar cliente
          </button>
          <button
            type="button"
            className="btn-secondary"
            disabled={busy || !target}
            onClick={() => void handleRestart()}
            title="Fechar (se necessário) e relançar o cliente com a conta ativa"
          >
            <RotateCw className="h-4 w-4" />
            Reiniciar cliente
          </button>
        </div>
      </div>

      <div className="mt-4 grid grid-cols-2 gap-3 lg:grid-cols-4">
        <div className="panel-soft flex items-center gap-3 px-3.5 py-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-ink-600 bg-ink-900 text-signal-amber">
            <UserRound className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <p className="text-[10px] font-semibold uppercase tracking-[0.14em] text-slate-500">Conta ativa</p>
            {activeProfile ? (
              <div className="mt-0.5 flex items-center gap-1.5">
                <span
                  className="h-2 w-2 shrink-0 rounded-full"
                  style={{ backgroundColor: activeProfile.color }}
                />
                <span className="truncate text-sm font-semibold text-slate-100">{activeProfile.alias}</span>
                {activeProfile.awaitingAuth ? <span className="badge-amber">Por autenticar</span> : null}
              </div>
            ) : (
              <p className="mt-0.5 text-sm font-semibold text-slate-400">Nenhuma conta ativa</p>
            )}
          </div>
        </div>

        <div className="panel-soft flex items-center gap-3 px-3.5 py-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-ink-600 bg-ink-900 text-signal-cyan">
            <Activity className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <p className="text-[10px] font-semibold uppercase tracking-[0.14em] text-slate-500">Processo</p>
            <div className="mt-0.5 flex items-center gap-1.5">
              <span className={cls("h-2 w-2 shrink-0 rounded-full", processDot)} />
              <span className={cls("truncate text-sm font-semibold", processTone)}>
                {runtime.busy ? runtime.busy.label : processStateLabel(runtime.processState)}
              </span>
            </div>
            <p className="text-[10px] text-slate-500">
              {running
                ? `${runtime.processes.length} processo(s) · PID ${runtime.processes
                    .slice(0, 3)
                    .map((p) => p.pid)
                    .join(", ")}${runtime.processes.length > 3 ? "…" : ""}`
                : "Sem processos do cliente"}
            </p>
          </div>
        </div>

        <div className="panel-soft flex items-center gap-3 px-3.5 py-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-ink-600 bg-ink-900 text-signal-green">
            <Clock3 className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <p className="text-[10px] font-semibold uppercase tracking-[0.14em] text-slate-500">Tempo ativo</p>
            <p className="mt-0.5 truncate font-mono text-sm font-semibold text-slate-100">
              {runtime.totalUptimeSecs !== null ? formatDuration(runtime.totalUptimeSecs) : "—"}
            </p>
            <p className="text-[10px] text-slate-500">
              {runtime.runningProfileIds.length > 1
                ? `${runtime.runningProfileIds.length} contas com processos`
                : "Sessão do cliente em execução"}
            </p>
          </div>
        </div>

        <div className="panel-soft flex items-center gap-3 px-3.5 py-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-ink-600 bg-ink-900 text-signal-violet">
            <Database className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <p className="text-[10px] font-semibold uppercase tracking-[0.14em] text-slate-500">Cofre</p>
            <p className="mt-0.5 truncate font-mono text-sm font-semibold text-slate-100">
              {formatBytes(runtime.vaultSizeBytes)}
            </p>
            <p className="truncate text-[10px] text-slate-500">
              {runtime.encryptionEnabled ? "Encriptação AES-256-GCM ativa" : "Sem encriptação em repouso"}
            </p>
          </div>
        </div>
      </div>

      {runtime.busy ? (
        <div className="mt-3 flex items-center gap-2 rounded-lg border border-signal-amber/30 bg-signal-amber/[0.06] px-3 py-2 text-xs text-amber-100">
          <Power className="h-3.5 w-3.5 animate-pulse-soft" />
          Operação em curso: <span className="font-semibold">{runtime.busy.label}</span>
        </div>
      ) : null}
    </header>
  );
}
