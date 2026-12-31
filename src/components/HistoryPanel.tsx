import { useMemo, useState } from "react";
import {
  AlertTriangle,
  ArchiveRestore,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock3,
  History,
  RefreshCw,
  RotateCcw,
  Search,
  ShieldAlert,
  XCircle,
} from "lucide-react";
import { api } from "../api";
import {
  cls,
  formatBytes,
  formatDateTime,
  formatMs,
  formatRelative,
  operationKindLabel,
  stageStatusLabel,
} from "../lib/format";
import { useApp } from "../store";
import type { AppSnapshot, OperationRecord, OperationStatus, StageStatus } from "../types";
import { EmptyState, Modal, Notice } from "./ui";

interface HistoryPanelProps {
  snapshot: AppSnapshot;
}

function statusMeta(status: OperationStatus): { label: string; badge: string; icon: typeof CheckCircle2; border: string } {
  switch (status) {
    case "success":
      return { label: "Sucesso", badge: "badge-green", icon: CheckCircle2, border: "border-l-signal-green" };
    case "error":
      return { label: "Erro", badge: "badge-red", icon: XCircle, border: "border-l-signal-red" };
    case "rolledBack":
      return { label: "Revertido", badge: "badge-amber", icon: RotateCcw, border: "border-l-signal-amber" };
  }
}

function StageDot({ status }: { status: StageStatus }) {
  const tone =
    status === "done"
      ? "bg-signal-green"
      : status === "error"
        ? "bg-signal-red"
        : status === "warning"
          ? "bg-signal-amber"
          : status === "running"
            ? "bg-signal-cyan animate-pulse-soft"
            : status === "skipped"
              ? "bg-slate-600"
              : "bg-ink-600";
  return <span className={cls("mt-1 h-2 w-2 shrink-0 rounded-full", tone)} />;
}

function RecordCard({ record }: { record: OperationRecord }) {
  const [open, setOpen] = useState(false);
  const meta = statusMeta(record.status);
  const Icon = meta.icon;
  const route =
    record.fromAlias || record.toAlias
      ? `${record.fromAlias ?? "(nenhuma)"} → ${record.toAlias ?? "(nenhuma)"}`
      : null;

  return (
    <div className={cls("overflow-hidden rounded-xl border border-ink-700/70 border-l-4 bg-ink-850/70", meta.border)}>
      <button
        type="button"
        className="flex w-full items-start gap-3 px-4 py-3 text-left transition hover:bg-ink-800/50"
        onClick={() => setOpen((v) => !v)}
      >
        <Icon
          className={cls(
            "mt-0.5 h-4 w-4 shrink-0",
            record.status === "success"
              ? "text-signal-green"
              : record.status === "error"
                ? "text-signal-red"
                : "text-signal-amber",
          )}
        />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-sm font-semibold text-slate-100">{record.title}</span>
            <span className={meta.badge}>{meta.label}</span>
            <span className="badge-neutral">{operationKindLabel(record.kind)}</span>
            {record.rolledBack ? <span className="badge-amber">Auto-rollback efetuado</span> : null}
          </div>
          <p className="mt-1 break-words text-xs leading-relaxed text-slate-400">{record.message}</p>
          <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-[10px] text-slate-500">
            <span className="inline-flex items-center gap-1" title={formatDateTime(record.finishedAt)}>
              <Clock3 className="h-3 w-3" />
              {formatRelative(record.finishedAt)} · {formatDateTime(record.finishedAt)}
            </span>
            <span>{formatMs(record.durationMs)}</span>
            {route ? <span>{route}</span> : null}
            {record.bytesMoved > 0 ? <span>{formatBytes(record.bytesMoved)}</span> : null}
            {record.rollbackId ? (
              <span className="font-mono" title={record.rollbackId}>
                rollback {record.rollbackId.slice(0, 8)}
              </span>
            ) : null}
            {record.errorCode ? (
              <span className="font-mono text-signal-red/80">[{record.errorCode}]</span>
            ) : null}
          </div>
        </div>
        <span className="mt-0.5 shrink-0 text-slate-500">
          {open ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
        </span>
      </button>

      {open ? (
        <div className="border-t border-ink-700/60 bg-ink-900/50 px-4 py-3">
          <div className="grid gap-x-4 gap-y-1 text-[11px] sm:grid-cols-[140px_1fr]">
            <span className="text-slate-500">Operação</span>
            <span className="break-all font-mono text-slate-300">{record.id}</span>
            <span className="text-slate-500">Início / fim</span>
            <span className="text-slate-300">
              {formatDateTime(record.startedAt)} → {formatDateTime(record.finishedAt)}
            </span>
            {record.targetName ? (
              <>
                <span className="text-slate-500">Alvo</span>
                <span className="text-slate-300">{record.targetName}</span>
              </>
            ) : null}
            {record.fromAlias || record.toAlias ? (
              <>
                <span className="text-slate-500">Contas</span>
                <span className="text-slate-300">{route}</span>
              </>
            ) : null}
            {record.rollbackId ? (
              <>
                <span className="text-slate-500">Rollback</span>
                <span className="break-all font-mono text-slate-300">{record.rollbackId}</span>
              </>
            ) : null}
          </div>

          {record.stages.length > 0 ? (
            <ol className="mt-3 space-y-1.5">
              {record.stages.map((st, idx) => (
                <li key={`${st.id}-${idx}`} className="flex gap-2.5">
                  <StageDot status={st.status} />
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2 text-xs">
                      <span className="font-mono text-[10px] text-slate-600">{String(idx + 1).padStart(2, "0")}</span>
                      <span
                        className={cls(
                          "font-semibold",
                          st.status === "error"
                            ? "text-signal-red"
                            : st.status === "warning"
                              ? "text-signal-amber"
                              : st.status === "skipped"
                                ? "text-slate-500"
                                : "text-slate-200",
                        )}
                      >
                        {st.label}
                      </span>
                      <span className="text-[10px] uppercase tracking-wider text-slate-600">
                        {stageStatusLabel(st.status)}
                      </span>
                    </div>
                    {st.detail ? (
                      <p className="mt-0.5 break-words text-[11px] leading-relaxed text-slate-400">{st.detail}</p>
                    ) : null}
                  </div>
                </li>
              ))}
            </ol>
          ) : (
            <p className="mt-3 text-[11px] text-slate-500">Esta operação não registou fases detalhadas.</p>
          )}
        </div>
      ) : null}
    </div>
  );
}

export function HistoryPanel({ snapshot }: HistoryPanelProps) {
  const runtime = useApp((s) => s.runtime) ?? snapshot.runtime;
  const busy = runtime.busy !== null;
  const startPipeline = useApp((s) => s.startPipeline);
  const refresh = useApp((s) => s.refresh);

  const [query, setQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<"all" | OperationStatus>("all");
  const [confirmOpen, setConfirmOpen] = useState(false);

  const rollback = snapshot.lastRollback;
  const relaunchAfterRollback = snapshot.config.settings.relaunchAfterRollback;
  const restorable = rollback?.restorable === true;

  const records = useMemo(() => {
    const q = query.trim().toLowerCase();
    return snapshot.history
      .filter((r) => {
        if (statusFilter !== "all" && r.status !== statusFilter) return false;
        if (!q) return true;
        return `${r.title} ${r.message} ${r.kind} ${r.fromAlias ?? ""} ${r.toAlias ?? ""} ${r.targetName ?? ""}`
          .toLowerCase()
          .includes(q);
      })
      .slice()
      .sort((a, b) => (a.finishedAt < b.finishedAt ? 1 : a.finishedAt > b.finishedAt ? -1 : 0));
  }, [snapshot.history, query, statusFilter]);

  const doRestore = async () => {
    setConfirmOpen(false);
    await startPipeline("Restaurar último rollback", (forceKill) =>
      api.restoreRollback(null, forceKill, relaunchAfterRollback),
    );
  };

  return (
    <div className="flex flex-col gap-4 pb-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="flex items-center gap-2 text-base font-bold text-slate-100">
            <History className="h-4 w-4 text-signal-amber" />
            Histórico e auditoria
            <span className="badge-neutral">{snapshot.history.length}</span>
          </h2>
          <p className="mt-0.5 text-xs text-slate-400">
            Registo local de todas as operações do WorkBuddy Harness. Nada é enviado para a rede.
          </p>
        </div>
        <button type="button" className="btn-secondary btn-xs" onClick={() => void refresh()} disabled={busy}>
          <RefreshCw className={cls("h-3.5 w-3.5", busy && "animate-spin")} />
          Atualizar
        </button>
      </div>

      <section className="panel px-5 py-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="min-w-0 flex-1">
            <p className="section-title mb-2">Último rollback</p>
            {rollback ? (
              <>
                <div className="flex flex-wrap items-center gap-2">
                  <span className={restorable ? "badge-green" : "badge-neutral"}>
                    {restorable ? "Disponível para restaurar" : "Já restaurado / indisponível"}
                  </span>
                  <span className="font-mono text-[11px] text-slate-400" title={rollback.id}>
                    {rollback.id.slice(0, 8)}
                  </span>
                  <span className="text-[11px] text-slate-500">{formatDateTime(rollback.createdAt)}</span>
                </div>
                <p className="mt-2 text-sm text-slate-200">
                  {rollback.fromAlias ?? "(nenhuma)"} → {rollback.toAlias ?? "(nenhuma)"}
                  <span className="text-slate-500"> · alvo {rollback.targetName}</span>
                </p>
                <p className="mt-1 text-xs text-slate-400">
                  {rollback.fileCount} ficheiro(s) · {formatBytes(rollback.bytes)} · {formatRelative(rollback.createdAt)}
                </p>
                {rollback.reason ? (
                  <p className="mt-1.5 text-xs text-slate-400">Motivo: {rollback.reason}</p>
                ) : null}
              </>
            ) : (
              <p className="text-sm text-slate-400">
                Ainda não existe nenhum rollback. É criado automaticamente antes de cada troca no modo Swap
                Atómico.
              </p>
            )}
          </div>
          <button
            type="button"
            className="btn-primary shrink-0"
            disabled={!restorable || busy}
            onClick={() => setConfirmOpen(true)}
            title={
              !rollback
                ? "Sem rollback disponível"
                : !restorable
                  ? "O último rollback já foi restaurado"
                  : "Restaurar as pastas de estado e credenciais guardadas no último rollback"
            }
          >
            <ArchiveRestore className="h-4 w-4" />
            Restaurar último rollback
          </button>
        </div>
        {!restorable && rollback ? (
          <Notice tone="info" className="mt-3">
            O último rollback registado já não está disponível para restauro (foi aplicado ou substituído). Novas
            trocas criam um novo rollback.
          </Notice>
        ) : null}
      </section>

      <div className="panel-soft flex flex-wrap items-center gap-2 px-4 py-3">
        <div className="relative min-w-[220px] flex-1">
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-500" />
          <input
            className="input !pl-9"
            placeholder="Pesquisar no histórico por título, conta, mensagem ou código…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <div className="flex items-center gap-1">
          {(
            [
              ["all", "Todas"],
              ["success", "Sucesso"],
              ["error", "Erro"],
              ["rolledBack", "Revertido"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              className={cls(
                "badge cursor-pointer px-2.5 py-1",
                statusFilter === id ? "badge-amber" : "badge-neutral hover:border-ink-500",
              )}
              onClick={() => setStatusFilter(id)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {records.length === 0 ? (
        <EmptyState
          icon={<History className="h-6 w-6" />}
          title={snapshot.history.length === 0 ? "Sem operações registadas" : "Nenhum registo corresponde ao filtro"}
          description={
            snapshot.history.length === 0
              ? "As trocas, capturas, rollbacks e configurações aparecem aqui com o detalhe de cada fase."
              : "Altere a pesquisa ou o filtro de estado para ver outros registos."
          }
        />
      ) : (
        <div className="flex flex-col gap-2">
          {records.map((r) => (
            <RecordCard key={r.id} record={r} />
          ))}
        </div>
      )}

      {confirmOpen && rollback ? (
        <Modal
          title="Restaurar último rollback"
          subtitle={`Rollback ${rollback.id.slice(0, 8)} · ${rollback.fromAlias ?? "(nenhuma)"} → ${rollback.toAlias ?? "(nenhuma)"}`}
          icon={<ShieldAlert className="h-5 w-5" />}
          tone="warning"
          size="sm"
          onClose={() => setConfirmOpen(false)}
          footer={
            <>
              <button type="button" className="btn-ghost" onClick={() => setConfirmOpen(false)}>
                Cancelar
              </button>
              <button type="button" className="btn-primary" onClick={() => void doRestore()}>
                <ArchiveRestore className="h-4 w-4" />
                Restaurar agora
              </button>
            </>
          }
        >
          <div className="flex flex-col gap-3 text-sm leading-relaxed text-slate-200">
            <p>
              As pastas de estado do WorkBuddy e as credenciais do SO associadas vão ser substituídas pelo
              conteúdo de segurança criado antes da troca para{" "}
              <span className="font-semibold text-slate-100">{rollback.toAlias ?? "(conta desconhecida)"}</span>.
            </p>
            <p className="text-xs text-slate-400">
              A conta ativa volta a ser <span className="font-semibold">{rollback.fromAlias ?? "(nenhuma)"}</span>.
              O cliente é fechado antes do restauro e a integridade SHA-256 é verificada no fim.
              {relaunchAfterRollback
                ? " O cliente será relançado no fim, conforme as Definições."
                : " O relançamento automático está desativado nas Definições."}
            </p>
            <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
              Alterações feitas na conta ativa depois da última captura podem perder-se. Se quiser preservá-las,
              use primeiro "Sync / Capturar" na conta ativa.
            </Notice>
          </div>
        </Modal>
      ) : null}
    </div>
  );
}
