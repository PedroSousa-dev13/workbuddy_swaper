import { AlertTriangle, CheckCircle2, Info, X, XCircle } from "lucide-react";
import { useApp } from "../store";
import { cls } from "../lib/format";
import type { ToastKind } from "../types";

const kindStyles: Record<ToastKind, { border: string; icon: string; Icon: typeof Info }> = {
  success: { border: "border-signal-green/40", icon: "text-signal-green", Icon: CheckCircle2 },
  error: { border: "border-signal-red/45", icon: "text-signal-red", Icon: XCircle },
  warning: { border: "border-signal-amber/45", icon: "text-signal-amber", Icon: AlertTriangle },
  info: { border: "border-signal-cyan/40", icon: "text-signal-cyan", Icon: Info },
};

export function Toasts() {
  const toasts = useApp((s) => s.toasts);
  const dismiss = useApp((s) => s.dismissToast);

  return (
    <div className="pointer-events-none fixed right-4 top-4 z-[90] flex w-[min(420px,calc(100vw-2rem))] flex-col gap-2">
      {toasts.map((t) => {
        const style = kindStyles[t.kind];
        return (
          <div
            key={t.id}
            className={cls(
              "pointer-events-auto flex items-start gap-3 rounded-xl border bg-ink-850/95 px-3.5 py-3 shadow-panel backdrop-blur animate-fade-up",
              style.border,
            )}
            role="status"
          >
            <style.Icon className={cls("mt-0.5 h-4 w-4 shrink-0", style.icon)} />
            <div className="min-w-0 flex-1">
              <p className="break-words text-sm leading-snug text-slate-100">{t.message}</p>
              {t.details ? (
                <p className="mt-1 break-words font-mono text-[11px] leading-relaxed text-slate-400">{t.details}</p>
              ) : null}
            </div>
            <button
              type="button"
              onClick={() => dismiss(t.id)}
              className="rounded p-1 text-slate-500 transition hover:bg-ink-700 hover:text-slate-200"
              aria-label="Fechar notificação"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
