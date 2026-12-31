import {
  Database,
  History,
  KeyRound,
  LayoutDashboard,
  Lock,
  Settings,
  ShieldCheck,
  Unlock,
  Zap,
} from "lucide-react";
import { api } from "../api";
import { cls, formatBytes, platformLabel } from "../lib/format";
import type { AppSnapshot, MainView } from "../types";

interface SidebarProps {
  snapshot: AppSnapshot;
  view: MainView;
  onView: (view: MainView) => void;
}

const NAV: Array<{ id: MainView; label: string; icon: typeof LayoutDashboard }> = [
  { id: "dashboard", label: "Painel", icon: LayoutDashboard },
  { id: "history", label: "Histórico", icon: History },
  { id: "credentials", label: "Credenciais", icon: KeyRound },
  { id: "settings", label: "Definições", icon: Settings },
];

export function Sidebar({ snapshot, view, onView }: SidebarProps) {
  const target = snapshot.config.targets.find((t) => t.id === snapshot.config.activeTargetId) ?? null;
  const settings = snapshot.config.settings;
  const historyCount = snapshot.history.length;
  const credentialCount = target?.credentials.length ?? 0;
  const encrypted = snapshot.runtime.encryptionEnabled;
  const locked = snapshot.vaultLocked;

  const counts: Record<MainView, number | null> = {
    dashboard: snapshot.profiles.length,
    history: historyCount,
    credentials: credentialCount,
    settings: null,
  };

  return (
    <aside className="flex h-full w-[252px] shrink-0 flex-col border-r border-ink-700/70 bg-ink-900/70 backdrop-blur">
      <div className="flex items-center gap-3 px-5 pb-5 pt-6">
        <div className="flex h-10 w-10 items-center justify-center rounded-xl border border-signal-amber/40 bg-signal-amber/10 text-signal-amber shadow-glow">
          <ShieldCheck className="h-5 w-5" />
        </div>
        <div className="min-w-0">
          <p className="truncate text-sm font-bold tracking-tight text-slate-100">WorkBuddy Harness</p>
          <p className="truncate text-[11px] text-slate-500">Orquestrador nativo de contas</p>
        </div>
      </div>

      <nav className="flex flex-col gap-1 px-3">
        {NAV.map((item) => {
          const Icon = item.icon;
          const active = view === item.id;
          const count = counts[item.id];
          return (
            <button
              key={item.id}
              type="button"
              className={cls("nav-item", active && "nav-item-active")}
              onClick={() => onView(item.id)}
            >
              <Icon className="h-4 w-4 shrink-0" />
              <span className="flex-1 text-left">{item.label}</span>
              {count !== null ? (
                <span
                  className={cls(
                    "rounded-full px-1.5 py-0.5 font-mono text-[10px]",
                    active ? "bg-signal-amber/20 text-signal-amber" : "bg-ink-700 text-slate-400",
                  )}
                >
                  {count}
                </span>
              ) : null}
            </button>
          );
        })}
      </nav>

      <div className="mx-3 mt-5 rounded-xl border border-ink-700/70 bg-ink-850/70 p-3">
        <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
          <Zap className="h-3.5 w-3.5 text-signal-amber" />
          Troca rápida
        </div>
        <p className="mt-1 text-[11px] leading-relaxed text-slate-500">
          Janela flutuante para alternar de conta sem abrir o painel.
        </p>
        <button
          type="button"
          className="btn-secondary btn-xs mt-2.5 w-full"
          onClick={() => {
            void api.showQuickWindow();
          }}
        >
          Abrir troca rápida
        </button>
        {settings.globalShortcutEnabled && settings.globalShortcut ? (
          <p className="mt-2 flex flex-wrap items-center gap-1 text-[10px] text-slate-500">
            Atalho global: <span className="kbd">{settings.globalShortcut}</span>
          </p>
        ) : (
          <p className="mt-2 text-[10px] text-slate-500">Atalho global desativado nas Definições.</p>
        )}
      </div>

      <div className="mx-3 mt-3 rounded-xl border border-ink-700/70 bg-ink-850/70 p-3">
        <div className="flex items-center justify-between text-xs font-semibold text-slate-200">
          <span className="flex items-center gap-1.5">
            <Database className="h-3.5 w-3.5 text-signal-cyan" />
            Cofre
          </span>
          {locked ? (
            <span className="flex items-center gap-1 text-[10px] font-semibold text-signal-amber">
              <Lock className="h-3 w-3" /> Bloqueado
            </span>
          ) : encrypted ? (
            <span className="flex items-center gap-1 text-[10px] font-semibold text-signal-green">
              <Lock className="h-3 w-3" /> Encriptado
            </span>
          ) : (
            <span className="flex items-center gap-1 text-[10px] font-semibold text-slate-400">
              <Unlock className="h-3 w-3" /> Simples
            </span>
          )}
        </div>
        <p className="mt-1.5 text-[11px] text-slate-400">{formatBytes(snapshot.runtime.vaultSizeBytes)} em uso</p>
        <p className="mt-0.5 truncate font-mono text-[10px] text-slate-500" title={snapshot.config.vaultPath}>
          {snapshot.config.vaultPath}
        </p>
      </div>

      <div className="mt-auto px-5 py-4">
        <div className="flex items-center justify-between text-[10px] uppercase tracking-[0.14em] text-slate-600">
          <span>{platformLabel(snapshot.platform)}</span>
          <span>v0.1.0</span>
        </div>
      </div>
    </aside>
  );
}
