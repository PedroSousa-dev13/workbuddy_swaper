import type { AppErrorShape, EnvVar, PathKind, StatePath, StageStatus } from "../types";

export function cls(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(" ");
}

export function formatBytes(bytes: number | null | undefined): string {
  const n = typeof bytes === "number" && Number.isFinite(bytes) ? Math.max(0, bytes) : 0;
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = n / 1024;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits).replace(".", ",")} ${units[idx]}`;
}

export function formatDuration(totalSecs: number | null | undefined): string {
  if (totalSecs === null || totalSecs === undefined || !Number.isFinite(totalSecs)) return "—";
  const secs = Math.max(0, Math.floor(totalSecs));
  const days = Math.floor(secs / 86400);
  const hours = Math.floor((secs % 86400) / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (days > 0) return `${days}d ${hours}h ${String(mins).padStart(2, "0")}m`;
  if (hours > 0) return `${hours}h ${String(mins).padStart(2, "0")}m`;
  if (mins > 0) return `${mins}m ${String(s).padStart(2, "0")}s`;
  return `${s}s`;
}

function parseDate(value: string | null | undefined): Date | null {
  if (!value) return null;
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return null;
  return d;
}

const dateTimeFmt = new Intl.DateTimeFormat("pt-PT", {
  day: "2-digit",
  month: "2-digit",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

const dateFmt = new Intl.DateTimeFormat("pt-PT", {
  day: "2-digit",
  month: "2-digit",
  year: "numeric",
});

const timeFmt = new Intl.DateTimeFormat("pt-PT", {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

export function formatDateTime(value: string | number | null | undefined): string {
  if (value === null || value === undefined) return "—";
  const d = typeof value === "number" ? new Date(value) : parseDate(value);
  if (!d) return "—";
  return dateTimeFmt.format(d);
}

export function formatDate(value: string | number | null | undefined): string {
  if (value === null || value === undefined) return "—";
  const d = typeof value === "number" ? new Date(value) : parseDate(value);
  if (!d) return "—";
  return dateFmt.format(d);
}

export function formatTime(value: string | number | null | undefined): string {
  if (value === null || value === undefined) return "—";
  const d = typeof value === "number" ? new Date(value) : parseDate(value);
  if (!d) return "—";
  return timeFmt.format(d);
}

export function formatRelative(value: string | null | undefined): string {
  const d = parseDate(value);
  if (!d) return "—";
  const diff = Date.now() - d.getTime();
  if (diff < 0) return formatDateTime(value);
  const secs = Math.floor(diff / 1000);
  if (secs < 45) return "agora mesmo";
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `há ${mins} min`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `há ${hours} h`;
  const days = Math.floor(hours / 24);
  if (days < 30) return `há ${days} d`;
  return formatDate(value);
}

export function formatMs(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return "—";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(ms < 10000 ? 2 : 1).replace(".", ",")} s`;
}

export function normalizeError(err: unknown): AppErrorShape {
  if (typeof err === "object" && err !== null) {
    const obj = err as Record<string, unknown>;
    if (typeof obj.code === "string" && typeof obj.message === "string") {
      return {
        code: obj.code,
        message: obj.message,
        details: typeof obj.details === "string" ? obj.details : null,
      };
    }
    if (typeof obj.message === "string") {
      return { code: "error", message: obj.message, details: null };
    }
  }
  if (typeof err === "string") {
    return { code: "error", message: err, details: null };
  }
  return { code: "error", message: "Ocorreu um erro inesperado.", details: null };
}

export function linesToList(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.length > 0);
}

export function listToLines(items: string[]): string {
  return items.join("\n");
}

export function commasToList(text: string): string[] {
  return text
    .split(",")
    .map((l) => l.trim())
    .filter((l) => l.length > 0);
}

export function listToCommas(items: string[]): string {
  return items.join(", ");
}

export function envToLines(items: EnvVar[]): string {
  return items.map((e) => `${e.key}=${e.value}`).join("\n");
}

export function linesToEnv(text: string): EnvVar[] {
  const out: EnvVar[] = [];
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    const eq = line.indexOf("=");
    if (eq <= 0) {
      // Linha sem '=': tratada como chave sem valor para o backend validar/guardar.
      out.push({ key: line, value: "" });
      continue;
    }
    out.push({ key: line.slice(0, eq).trim(), value: line.slice(eq + 1) });
  }
  return out;
}

export function statePathToInput(sp: StatePath): StatePath {
  return { id: sp.id, label: sp.label, path: sp.path, kind: sp.kind };
}

export function newStatePath(kind: PathKind): StatePath {
  return { id: "", label: "", path: "", kind };
}

export function stageStatusLabel(status: StageStatus): string {
  switch (status) {
    case "pending":
      return "Pendente";
    case "running":
      return "Em curso";
    case "done":
      return "Concluído";
    case "error":
      return "Erro";
    case "warning":
      return "Aviso";
    case "skipped":
      return "Ignorado";
  }
}

export function operationKindLabel(kind: string): string {
  const map: Record<string, string> = {
    swap: "Troca",
    swap_isolated: "Troca (Isolado)",
    swap_snapshot: "Troca (Swap Atómico)",
    swap_junction: "Troca (Junction)",
    capture: "Captura",
    new_capture: "Nova conta (captura)",
    new_clean: "Nova conta (limpa)",
    rollback: "Rollback",
    enable_junction: "Ativar Junction",
    undo_junction: "Desfazer Junction",
    close: "Fechar cliente",
    restart: "Reiniciar cliente",
    launch: "Lançamento",
    launch_parallel: "Lançamento paralelo",
    delete: "Eliminação",
    wizard: "Assistente",
    test_isolated: "Teste Isolado",
    vault: "Cofre",
  };
  return map[kind] ?? kind;
}

export function processStateLabel(state: string): string {
  switch (state) {
    case "running":
      return "Em execução";
    case "stopped":
      return "Parado";
    case "closing":
      return "A fechar…";
    case "swapping":
      return "A trocar…";
    default:
      return state;
  }
}

export function platformLabel(platform: string): string {
  switch (platform) {
    case "windows":
      return "Windows";
    case "macos":
      return "macOS";
    case "linux":
      return "Linux";
    default:
      return platform;
  }
}

export function profileInitials(alias: string): string {
  const parts = alias
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (parts.length === 0) return "?";
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
}
