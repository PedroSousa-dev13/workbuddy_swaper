import {
  AlertTriangle,
  CheckCircle2,
  Circle,
  Loader2,
  MinusCircle,
  ShieldAlert,
  TerminalSquare,
  XCircle,
} from "lucide-react";
import { useApp } from "../store";
import { cls, operationKindLabel, stageStatusLabel } from "../lib/format";
import type { ProgressStage, StageStatus } from "../types";
import { Modal } from "./ui";

function StageIcon({ status }: { status: StageStatus }) {
  switch (status) {
    case "running":
      return <Loader2 className="h-4 w-4 animate-spin text-signal-amber" />;
    case "done":
      return <CheckCircle2 className="h-4 w-4 text-signal-green" />;
    case "error":
      return <XCircle className="h-4 w-4 text-signal-red" />;
    case "warning":
      return <AlertTriangle className="h-4 w-4 text-signal-amber" />;
    case "skipped":
      return <MinusCircle className="h-4 w-4 text-slate-500" />;
    default:
      return <Circle className="h-4 w-4 text-ink-600" />;
  }
}

function stageTextClass(status: StageStatus): string {
  switch (status) {
    case "running":
      return "text-signal-amber";
    case "done":
      return "text-slate-100";
    case "error":
      return "text-signal-red";
    case "warning":
      return "text-signal-amber";
    case "skipped":
      return "text-slate-500";
    default:
      return "text-slate-500";
  }
}

function StageRow({ index, stage }: { index: number; stage: ProgressStage }) {
  return (
    <li className="relative flex gap-3 pb-4 last:pb-0">
      <div className="relative z-10 flex h-7 w-7 shrink-0 items-center justify-center rounded-full border border-ink-600 bg-ink-900">
        <StageIcon status={stage.status} />
      </div>
      <div className="min-w-0 flex-1 pt-0.5">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span className="font-mono text-[10px] text-slate-500">{String(index + 1).padStart(2, "0")}</span>
          <span className={cls("text-sm font-semibold", stageTextClass(stage.status))}>{stage.label}</span>
          <span className="text-[10px] uppercase tracking-wider text-slate-500">
            {stageStatusLabel(stage.status)}
          </span>
        </div>
        {stage.detail ? (
          <p
            className={cls(
              "mt-1 break-words text-xs leading-relaxed",
              stage.status === "error" ? "text-red-200/90" : "text-slate-400",
            )}
          >
            {stage.detail}
          </p>
        ) : null}
      </div>
    </li>
  );
}

export function PipelineOverlay() {
  const open = useApp((s) => s.progressOpen);
  const progress = useApp((s) => s.progress);
  const title = useApp((s) => s.progressTitle);
  const close = useApp((s) => s.closeProgress);

  if (!open) return null;

  const status = progress?.status ?? "running";
  const stages = progress?.stages ?? [];
  const doneCount = stages.filter((s) => s.status === "done" || s.status === "skipped" || s.status === "warning").length;
  const total = stages.length;
  const pct = total > 0 ? Math.round((doneCount / total) * 100) : 0;
  const isError = status === "error";
  const isDone = status === "done";
  const message = progress?.message ?? (isDone ? "Operação concluída." : null);

  return (
    <div className="fixed inset-0 z-[70] flex items-center justify-center bg-ink-950/80 p-4 backdrop-blur-md animate-fade-in">
      <div
        className={cls(
          "flex max-h-[86vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border bg-ink-850 shadow-panel animate-fade-up",
          isError ? "border-signal-red/45" : isDone ? "border-signal-green/40" : "border-signal-amber/35",
        )}
        role="dialog"
        aria-modal="true"
        aria-label={title || "Operação em curso"}
      >
        <div className="border-b border-ink-700/70 px-5 py-4">
          <div className="flex items-start gap-3">
            <div
              className={cls(
                "flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border",
                isError
                  ? "border-signal-red/40 bg-signal-red/10 text-signal-red"
                  : isDone
                    ? "border-signal-green/40 bg-signal-green/10 text-signal-green"
                    : "border-signal-amber/40 bg-signal-amber/10 text-signal-amber",
              )}
            >
              {isError ? (
                <XCircle className="h-5 w-5" />
              ) : isDone ? (
                <CheckCircle2 className="h-5 w-5" />
              ) : (
                <TerminalSquare className="h-5 w-5" />
              )}
            </div>
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-base font-bold text-slate-100">
                  {progress?.title || title || "Operação em curso"}
                </h2>
                {progress?.kind ? (
                  <span className="badge-neutral">{operationKindLabel(progress.kind)}</span>
                ) : null}
              </div>
              <p className="mt-0.5 text-xs text-slate-400">
                {isError
                  ? "A operação não foi concluída. Reveja os detalhes abaixo."
                  : isDone
                    ? "Operação concluída com sucesso."
                    : "Não feche a aplicação enquanto a operação decorre."}
              </p>
            </div>
          </div>
          {total > 0 ? (
            <div className="mt-4">
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-ink-700">
                <div
                  className={cls(
                    "h-full rounded-full transition-all duration-300",
                    isError ? "bg-signal-red" : isDone ? "bg-signal-green" : "bg-signal-amber",
                  )}
                  style={{ width: `${isError || isDone ? 100 : Math.max(4, pct)}%` }}
                />
              </div>
              <div className="mt-1.5 flex justify-between text-[11px] text-slate-500">
                <span>
                  {doneCount} de {total} fases
                </span>
                <span>{isError ? "Interrompida" : isDone ? "100%" : `${pct}%`}</span>
              </div>
            </div>
          ) : null}
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
          {progress === null ? (
            <div className="flex items-center gap-3 rounded-xl border border-ink-700 bg-ink-900/60 px-4 py-5 text-sm text-slate-300">
              <Loader2 className="h-4 w-4 animate-spin text-signal-amber" />
              A preparar a operação…
            </div>
          ) : stages.length === 0 ? (
            <p className="text-sm text-slate-400">Sem fases registadas.</p>
          ) : (
            <ol className="relative">
              {stages.map((stage, idx) => (
                <StageRow key={`${stage.id}-${idx}`} index={idx} stage={stage} />
              ))}
            </ol>
          )}

          {isError && message ? (
            <div className="mt-4 rounded-xl border border-signal-red/35 bg-signal-red/[0.08] px-3.5 py-3 text-sm leading-relaxed text-red-100">
              {message}
            </div>
          ) : null}
          {isDone && message ? (
            <div className="mt-4 rounded-xl border border-signal-green/30 bg-signal-green/[0.07] px-3.5 py-3 text-sm leading-relaxed text-emerald-100">
              {message}
            </div>
          ) : null}
        </div>

        {isError ? (
          <div className="flex justify-end border-t border-ink-700/70 bg-ink-900/50 px-5 py-3">
            <button type="button" className="btn-secondary" onClick={close}>
              Fechar
            </button>
          </div>
        ) : null}
      </div>
    </div>
  );
}

export function KillPromptModal() {
  const prompt = useApp((s) => s.killPrompt);
  const clear = useApp((s) => s.clearKillPrompt);
  if (!prompt) return null;

  return (
    <Modal
      title="O cliente não fechou a tempo"
      subtitle={prompt.title}
      icon={<ShieldAlert className="h-5 w-5" />}
      tone="warning"
      size="sm"
      onClose={clear}
      footer={
        <>
          <button type="button" className="btn-ghost" onClick={clear}>
            Cancelar
          </button>
          <button type="button" className="btn-primary" onClick={prompt.onForce}>
            Forçar fecho do cliente
          </button>
        </>
      }
    >
      <p className="text-sm leading-relaxed text-slate-200">{prompt.message}</p>
      {prompt.details ? (
        <p className="mt-2 rounded-lg border border-ink-700 bg-ink-900/70 px-3 py-2 font-mono text-[11px] leading-relaxed text-slate-400">
          {prompt.details}
        </p>
      ) : null}
      <div className="mt-4 rounded-xl border border-signal-amber/30 bg-signal-amber/[0.07] px-3.5 py-3 text-xs leading-relaxed text-amber-100">
        O fecho forçado termina imediatamente os processos do cliente WorkBuddy. Pode perder alterações não
        guardadas no próprio cliente; o WorkBuddy Harness já guardou o estado da conta ativa antes de tentar fechar.
      </div>
    </Modal>
  );
}
