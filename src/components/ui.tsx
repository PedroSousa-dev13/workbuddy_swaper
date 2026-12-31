import { useEffect, type ReactNode } from "react";
import { Loader2, X } from "lucide-react";
import { cls } from "../lib/format";

export function Spinner({ className }: { className?: string }) {
  return <Loader2 className={cls("h-4 w-4 animate-spin", className)} aria-hidden="true" />;
}

interface ModalProps {
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  size?: "sm" | "md" | "lg" | "xl";
  dismissible?: boolean;
  tone?: "default" | "danger" | "warning";
}

const sizeClass: Record<NonNullable<ModalProps["size"]>, string> = {
  sm: "max-w-md",
  md: "max-w-xl",
  lg: "max-w-3xl",
  xl: "max-w-5xl",
};

export function Modal({
  title,
  subtitle,
  icon,
  onClose,
  children,
  footer,
  size = "md",
  dismissible = true,
  tone = "default",
}: ModalProps) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && dismissible) {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dismissible, onClose]);

  const toneRing =
    tone === "danger"
      ? "border-signal-red/40"
      : tone === "warning"
        ? "border-signal-amber/40"
        : "border-ink-700";

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm animate-fade-in"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && dismissible) onClose();
      }}
      role="presentation"
    >
      <div
        className={cls(
          "flex max-h-[90vh] w-full flex-col overflow-hidden rounded-2xl border bg-ink-850 shadow-panel animate-fade-up",
          sizeClass[size],
          toneRing,
        )}
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <div className="flex items-start gap-3 border-b border-ink-700/70 px-5 py-4">
          {icon ? <div className="mt-0.5 text-signal-amber">{icon}</div> : null}
          <div className="min-w-0 flex-1">
            <h2 className="text-base font-bold text-slate-100">{title}</h2>
            {subtitle ? <p className="mt-1 text-xs leading-relaxed text-slate-400">{subtitle}</p> : null}
          </div>
          {dismissible ? (
            <button
              type="button"
              onClick={onClose}
              className="rounded-md p-1.5 text-slate-400 transition hover:bg-ink-700 hover:text-slate-100"
              aria-label="Fechar"
            >
              <X className="h-4 w-4" />
            </button>
          ) : null}
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">{children}</div>
        {footer ? (
          <div className="flex flex-wrap items-center justify-end gap-2 border-t border-ink-700/70 bg-ink-900/50 px-5 py-3.5">
            {footer}
          </div>
        ) : null}
      </div>
    </div>
  );
}

export function EmptyState({
  icon,
  title,
  description,
  action,
}: {
  icon: ReactNode;
  title: string;
  description: string;
  action?: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-ink-700 bg-ink-900/40 px-6 py-14 text-center">
      <div className="mb-4 flex h-14 w-14 items-center justify-center rounded-2xl border border-ink-700 bg-ink-800 text-signal-amber">
        {icon}
      </div>
      <h3 className="text-base font-semibold text-slate-100">{title}</h3>
      <p className="mt-1.5 max-w-md text-sm leading-relaxed text-slate-400">{description}</p>
      {action ? <div className="mt-5">{action}</div> : null}
    </div>
  );
}

export function Notice({
  tone = "info",
  icon,
  title,
  children,
  className,
}: {
  tone?: "info" | "warning" | "danger" | "success";
  icon?: ReactNode;
  title?: string;
  children?: ReactNode;
  className?: string;
}) {
  const styles = {
    info: "border-signal-cyan/30 bg-signal-cyan/[0.06] text-cyan-100",
    warning: "border-signal-amber/30 bg-signal-amber/[0.07] text-amber-100",
    danger: "border-signal-red/35 bg-signal-red/[0.08] text-red-100",
    success: "border-signal-green/30 bg-signal-green/[0.07] text-emerald-100",
  } as const;
  const iconColor = {
    info: "text-signal-cyan",
    warning: "text-signal-amber",
    danger: "text-signal-red",
    success: "text-signal-green",
  } as const;
  return (
    <div className={cls("flex gap-3 rounded-xl border px-3.5 py-3 text-xs leading-relaxed", styles[tone], className)}>
      {icon ? <div className={cls("mt-0.5 shrink-0", iconColor[tone])}>{icon}</div> : null}
      <div className="min-w-0 flex-1">
        {title ? <p className="mb-0.5 text-[13px] font-semibold">{title}</p> : null}
        {children}
      </div>
    </div>
  );
}
