import {
  AlertTriangle,
  CheckCircle2,
  Clock3,
  Database,
  GitBranch,
  GripVertical,
  HardDrive,
  KeyRound,
  Lock,
  Pencil,
  Play,
  RefreshCw,
  Rocket,
  SquareArrowOutUpRight,
  Star,
  Trash2,
  UserRoundCheck,
} from "lucide-react";
import { cls, formatBytes, formatRelative } from "../lib/format";
import type { Profile, ProfileView, TargetConfig } from "../types";

interface ProfileCardProps {
  view: ProfileView;
  target: TargetConfig;
  busy: boolean;
  locked: boolean;
  dragging: boolean;
  dragOver: boolean;
  onSwap: (profile: Profile) => void;
  onLaunch: (profile: Profile) => void;
  onParallel: (profile: Profile) => void;
  onCapture: (profile: Profile) => void;
  onEdit: (profile: Profile) => void;
  onDelete: (profile: Profile) => void;
  onToggleFavorite: (profile: Profile) => void;
  onDragStart: (id: string) => void;
  onDragOver: (id: string) => void;
  onDrop: (id: string) => void;
  onDragEnd: () => void;
}

function stateBadgeClass(state: ProfileView["state"], isRunning: boolean): string {
  if (isRunning && state !== "active") return "badge-green";
  switch (state) {
    case "active":
      return "badge-amber";
    case "awaiting_auth":
      return "badge-violet";
    case "running":
      return "badge-green";
    case "ready":
      return "badge-cyan";
    case "empty":
      return "badge-neutral";
  }
}

export function ProfileCard({
  view,
  target,
  busy,
  locked,
  dragging,
  dragOver,
  onSwap,
  onLaunch,
  onParallel,
  onCapture,
  onEdit,
  onDelete,
  onToggleFavorite,
  onDragStart,
  onDragOver,
  onDrop,
  onDragEnd,
}: ProfileCardProps) {
  const p = view.profile;
  const isIsolated = target.mode === "isolated";
  const isSnapshot = target.mode === "snapshot_swap";
  const isJunction = target.mode === "junction";
  const junctionBlocked = isJunction && !target.junction.active;

  const alreadyActive = view.isActive && !p.awaitingAuth;
  const swapDisabled = busy || locked || junctionBlocked || alreadyActive;
  const swapTitle = locked
    ? "Desbloqueie o cofre para trocar de conta"
    : junctionBlocked
      ? "Ative o modo Junction nas Definições antes de trocar de conta"
      : alreadyActive
        ? "Esta conta já está ativa"
        : `Guardar a conta atual e aplicar ${p.alias}`;

  const captureDisabled = busy || locked || (isSnapshot && !view.isActive);
  const captureTitle = locked
    ? "Desbloqueie o cofre para capturar"
    : isSnapshot && !view.isActive
      ? "No modo Swap Atómico só é possível capturar a conta ativa"
      : `Capturar o estado atual para o snapshot de ${p.alias}`;

  const parallelEnabled = isIsolated && target.isolated.allowParallel;
  const parallelDisabled = busy || locked || view.isRunning;

  const initials = p.alias
    .trim()
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((x) => x[0]?.toUpperCase() ?? "")
    .join("");

  return (
    <article
      onDragOver={(e) => {
        e.preventDefault();
        e.dataTransfer.dropEffect = "move";
        onDragOver(p.id);
      }}
      onDrop={(e) => {
        e.preventDefault();
        onDrop(p.id);
      }}
      className={cls(
        "group relative flex flex-col overflow-hidden rounded-2xl border bg-ink-850/85 shadow-panel transition duration-150",
        view.isActive ? "border-signal-amber/50 shadow-glow" : "border-ink-700/80 hover:border-ink-500",
        dragOver && "border-signal-cyan/70 ring-2 ring-signal-cyan/25",
        dragging && "opacity-45",
        view.divergent && !view.isActive && "border-signal-amber/30",
      )}
    >
      <div className="absolute inset-x-0 top-0 h-[3px]" style={{ backgroundColor: p.color }} />

      <div className="flex items-start gap-3 px-4 pb-3 pt-4">
        <div
          className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl border text-sm font-extrabold"
          style={{
            backgroundColor: `${p.color}1f`,
            borderColor: `${p.color}66`,
            color: p.color,
          }}
        >
          {initials || "?"}
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <h3 className="truncate text-[15px] font-bold leading-tight text-slate-100" title={p.alias}>
              {p.alias}
            </h3>
            {view.isActive ? (
              <span className="badge-amber shrink-0">
                <CheckCircle2 className="h-3 w-3" /> Ativa
              </span>
            ) : null}
          </div>
          <p className="mt-0.5 truncate text-xs text-slate-400" title={p.identifier || undefined}>
            {p.identifier || "Sem identificador"}
          </p>
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            <span className={stateBadgeClass(view.state, view.isRunning)}>
              {view.isRunning ? (
                <span className="h-1.5 w-1.5 rounded-full bg-signal-green" />
              ) : null}
              {view.statusLabel}
            </span>
            {p.favorite ? (
              <span className="badge-amber">
                <Star className="h-2.5 w-2.5 fill-current" /> Favorita
              </span>
            ) : null}
            {p.tag.trim() ? <span className="badge-neutral">#{p.tag.trim()}</span> : null}
            {view.divergent ? (
              <span className="badge-amber">
                <AlertTriangle className="h-2.5 w-2.5" /> Alterações por guardar
              </span>
            ) : null}
          </div>
        </div>
        <div className="flex shrink-0 flex-col items-center gap-1">
          <button
            type="button"
            draggable
            onDragStart={(e) => {
              e.dataTransfer.effectAllowed = "move";
              e.dataTransfer.setData("text/plain", p.id);
              onDragStart(p.id);
            }}
            onDragEnd={onDragEnd}
            className="cursor-grab rounded-md p-1 text-slate-600 transition hover:bg-ink-700 hover:text-slate-300 active:cursor-grabbing"
            title="Arrastar para reordenar"
            aria-label="Arrastar para reordenar"
          >
            <GripVertical className="h-4 w-4" />
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => onToggleFavorite(p)}
            className={cls(
              "rounded-md p-1 transition disabled:opacity-40",
              p.favorite
                ? "text-signal-amber hover:bg-signal-amber/10"
                : "text-slate-600 hover:bg-ink-700 hover:text-slate-300",
            )}
            title={p.favorite ? "Remover dos favoritos" : "Marcar como favorita"}
            aria-label={p.favorite ? "Remover dos favoritos" : "Marcar como favorita"}
          >
            <Star className={cls("h-4 w-4", p.favorite && "fill-current")} />
          </button>
        </div>
      </div>

      {p.notes.trim() ? (
        <p className="mx-4 mb-3 line-clamp-2 rounded-lg border border-ink-700/60 bg-ink-900/50 px-2.5 py-1.5 text-[11px] leading-relaxed text-slate-400">
          {p.notes.trim()}
        </p>
      ) : null}

      <div className="mx-4 mb-3 grid grid-cols-2 gap-2 text-[11px]">
        <div className="rounded-lg border border-ink-700/60 bg-ink-900/40 px-2.5 py-2">
          <div className="flex items-center gap-1.5 text-slate-500">
            <Database className="h-3 w-3" />
            Snapshot
          </div>
          <p className="mt-0.5 font-mono text-xs font-semibold text-slate-200">
            {p.snapshot ? formatBytes(view.snapshotBytes) : "—"}
          </p>
          <p className="mt-0.5 truncate text-[10px] text-slate-500">
            {p.snapshot
              ? `${p.snapshot.fileCount} ficheiro(s) · ${formatRelative(p.snapshot.capturedAt)}`
              : "Ainda sem captura"}
          </p>
        </div>
        <div className="rounded-lg border border-ink-700/60 bg-ink-900/40 px-2.5 py-2">
          <div className="flex items-center gap-1.5 text-slate-500">
            {isJunction ? <GitBranch className="h-3 w-3" /> : <HardDrive className="h-3 w-3" />}
            {isJunction ? "Dados ligados" : isSnapshot ? "Estado em disco" : "Dados isolados"}
          </div>
          <p className="mt-0.5 font-mono text-xs font-semibold text-slate-200">
            {view.liveBytes > 0 ? formatBytes(view.liveBytes) : "—"}
          </p>
          <p className="mt-0.5 flex items-center gap-1 truncate text-[10px] text-slate-500">
            <Clock3 className="h-2.5 w-2.5" />
            {p.lastUsedAt ? `Usada ${formatRelative(p.lastUsedAt)}` : "Ainda não utilizada"}
          </p>
        </div>
      </div>

      <div className="mx-4 mb-3 flex flex-wrap items-center gap-x-3 gap-y-1 text-[10px] text-slate-500">
        {p.snapshot ? (
          <span className="inline-flex items-center gap-1">
            {p.snapshot.encrypted ? <Lock className="h-3 w-3 text-signal-green" /> : <Lock className="h-3 w-3 text-slate-600" />}
            {p.snapshot.encrypted ? "Snapshot encriptado" : "Snapshot em texto simples"}
          </span>
        ) : null}
        {p.snapshot && p.snapshot.credentialCount > 0 ? (
          <span className="inline-flex items-center gap-1">
            <KeyRound className="h-3 w-3 text-signal-cyan" />
            {p.snapshot.credentialCount === 1
              ? "1 credencial do SO"
              : `${p.snapshot.credentialCount} credenciais do SO`}
          </span>
        ) : null}
        {p.awaitingAuth ? (
          <span className="inline-flex items-center gap-1 text-signal-violet">
            <UserRoundCheck className="h-3 w-3" />
            Inicie sessão no cliente e use Sync / Capturar
          </span>
        ) : null}
        {isJunction && target.junction.active && view.isActive ? (
          <span className="inline-flex items-center gap-1 text-signal-violet">
            <GitBranch className="h-3 w-3" />
            Pasta original ligada a este perfil
          </span>
        ) : null}
      </div>

      <div className="mt-auto border-t border-ink-700/60 bg-ink-900/40 px-4 py-3">
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            className="btn-primary btn-xs flex-1 whitespace-nowrap"
            disabled={swapDisabled}
            title={swapTitle}
            onClick={() => onSwap(p)}
          >
            <SquareArrowOutUpRight className="h-3.5 w-3.5" />
            Trocar agora
          </button>
          <button
            type="button"
            className="btn-secondary btn-xs flex-1 whitespace-nowrap"
            disabled={captureDisabled}
            title={captureTitle}
            onClick={() => onCapture(p)}
          >
            <RefreshCw className="h-3.5 w-3.5" />
            Sync / Capturar
          </button>
        </div>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          {isIsolated ? (
            <>
              <button
                type="button"
                className="btn-secondary btn-xs"
                disabled={busy || locked}
                title="Lançar uma instância isolada do cliente para esta conta"
                onClick={() => onLaunch(p)}
              >
                <Play className="h-3 w-3" />
                Lançar
              </button>
              {parallelEnabled ? (
                <button
                  type="button"
                  className="btn-secondary btn-xs"
                  disabled={parallelDisabled}
                  title={
                    view.isRunning
                      ? "Esta conta já tem uma instância em execução"
                      : "Lançar uma instância adicional em paralelo, sem fechar as restantes"
                  }
                  onClick={() => onParallel(p)}
                >
                  <Rocket className="h-3 w-3" />
                  Lançar em paralelo
                </button>
              ) : null}
            </>
          ) : null}
          <button
            type="button"
            className="btn-ghost btn-xs ml-auto"
            disabled={busy}
            onClick={() => onEdit(p)}
          >
            <Pencil className="h-3 w-3" />
            Editar
          </button>
          <button
            type="button"
            className="btn-ghost btn-xs text-signal-red/80 hover:bg-signal-red/10 hover:text-signal-red"
            disabled={busy}
            onClick={() => onDelete(p)}
          >
            <Trash2 className="h-3 w-3" />
            Eliminar
          </button>
        </div>
      </div>
    </article>
  );
}
