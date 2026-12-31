import { useMemo, useState } from "react";
import {
  Filter,
  GitBranch,
  Info,
  Layers,
  Plus,
  Search,
  ShieldCheck,
  Star,
  Users,
  X,
} from "lucide-react";
import { api } from "../api";
import { cls } from "../lib/format";
import { useApp } from "../store";
import type { AppSnapshot, Profile } from "../types";
import { EmptyState, Notice } from "./ui";
import { ProfileCard } from "./ProfileCard";
import { ProfileModal } from "./ProfileModal";
import { NewProfileModal } from "./NewProfileModal";
import { DeleteProfileModal } from "./DeleteProfileModal";

interface DashboardProps {
  snapshot: AppSnapshot;
}

export function Dashboard({ snapshot }: DashboardProps) {
  const runtime = useApp((s) => s.runtime) ?? snapshot.runtime;
  const busy = runtime.busy !== null;
  const startPipeline = useApp((s) => s.startPipeline);
  const runSimple = useApp((s) => s.runSimple);

  const [query, setQuery] = useState("");
  const [tagFilter, setTagFilter] = useState<string | null>(null);
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const [dragId, setDragId] = useState<string | null>(null);
  const [dragOverId, setDragOverId] = useState<string | null>(null);
  const [editing, setEditing] = useState<Profile | null>(null);
  const [deleting, setDeleting] = useState<Profile | null>(null);
  const [creating, setCreating] = useState(false);

  const config = snapshot.config;
  const target = config.targets.find((t) => t.id === (config.activeTargetId ?? runtime.targetId)) ?? null;

  const tags = useMemo(() => {
    const set = new Set<string>();
    for (const pv of snapshot.profiles) {
      const t = pv.profile.tag.trim();
      if (t) set.add(t);
    }
    return Array.from(set).sort((a, b) => a.localeCompare(b, "pt"));
  }, [snapshot.profiles]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return snapshot.profiles.filter((pv) => {
      const p = pv.profile;
      if (favoritesOnly && !p.favorite) return false;
      if (tagFilter && p.tag.trim() !== tagFilter) return false;
      if (!q) return true;
      const haystack = `${p.alias} ${p.identifier} ${p.tag} ${p.notes}`.toLowerCase();
      return haystack.includes(q);
    });
  }, [snapshot.profiles, query, tagFilter, favoritesOnly]);

  const filtersActive = query.trim().length > 0 || tagFilter !== null || favoritesOnly;
  const locked = snapshot.vaultLocked;

  const handleSwap = (p: Profile) => {
    void startPipeline(`Trocar para ${p.alias}`, (forceKill) => api.swapNow(p.id, forceKill, true));
  };

  const handleLaunch = (p: Profile) => {
    void startPipeline(`Lançar ${p.alias} (Isolado)`, () => api.launchProfile(p.id));
  };

  const handleParallel = (p: Profile) => {
    void startPipeline(`Lançar ${p.alias} em paralelo`, () => api.launchParallel(p.id));
  };

  const handleCapture = (p: Profile) => {
    void startPipeline(`Sync / Capturar — ${p.alias}`, (forceKill) => api.captureProfile(p.id, forceKill));
  };

  const handleToggleFavorite = (p: Profile) => {
    void runSimple(() => api.toggleFavorite(p.id));
  };

  const resetDrag = () => {
    setDragId(null);
    setDragOverId(null);
  };

  const handleDrop = (targetId: string) => {
    const current = useApp.getState().snapshot ?? snapshot;
    const sourceId = dragId;
    resetDrag();
    if (!sourceId || sourceId === targetId) return;
    const ids = current.profiles.map((pv) => pv.profile.id);
    const from = ids.indexOf(sourceId);
    const to = ids.indexOf(targetId);
    if (from < 0 || to < 0) return;
    ids.splice(from, 1);
    ids.splice(to, 0, sourceId);
    void runSimple(() => api.reorderProfiles(ids), { errorPrefix: "Não foi possível reordenar" });
  };

  if (!target) {
    return (
      <EmptyState
        icon={<Layers className="h-6 w-6" />}
        title="Nenhum alvo configurado"
        description="Conclua o assistente de configuração para definir o executável e as pastas de estado do WorkBuddy."
      />
    );
  }

  return (
    <div className="flex flex-col gap-4 pb-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="flex items-center gap-2 text-base font-bold text-slate-100">
            <Users className="h-4 w-4 text-signal-amber" />
            Contas
            <span className="badge-neutral">{snapshot.profiles.length}</span>
          </h2>
          <p className="mt-0.5 text-xs text-slate-400">
            {target.mode === "snapshot_swap" && (
              <>
                <ShieldCheck className="mr-1 inline h-3 w-3 text-signal-amber" />
                Swap Atómico: cada troca guarda automaticamente a conta atual, cria um rollback e relança o cliente.
              </>
            )}
            {target.mode === "isolated" && (
              <>
                <Layers className="mr-1 inline h-3 w-3 text-signal-cyan" />
                Isolado: cada conta usa a sua própria pasta de dados
                {target.isolated.allowParallel
                  ? " e pode ser lançada em paralelo."
                  : " (paralelismo desativado nas Definições do alvo)."}
              </>
            )}
            {target.mode === "junction" && (
              <>
                <GitBranch className="mr-1 inline h-3 w-3 text-signal-violet" />
                Junction: as pastas de estado originais apontam para os dados do perfil ativo.
              </>
            )}
          </p>
        </div>
        <div className="flex items-center gap-2">
          <button
            type="button"
            className="btn-secondary btn-xs"
            onClick={() => void useApp.getState().refresh()}
            disabled={busy}
          >
            Atualizar estado
          </button>
          <button type="button" className="btn-primary" onClick={() => setCreating(true)} disabled={busy}>
            + Nova Conta
          </button>
        </div>
      </div>

      {target.mode === "junction" && !target.junction.active ? (
        <Notice
          tone="warning"
          icon={<Info className="h-4 w-4" />}
          title="Modo Junction selecionado mas ainda não ativado"
        >
          As operações de troca estão bloqueadas até ativar a Junction nas Definições. A ativação faz uma cópia de
          segurança das pastas originais e substitui-as por ligações.
        </Notice>
      ) : null}

      {locked ? (
        <Notice tone="warning" icon={<Info className="h-4 w-4" />}>
          O cofre está bloqueado. Desbloqueie-o para trocar, capturar ou eliminar contas.
        </Notice>
      ) : null}

      <div className="panel-soft flex flex-col gap-3 px-4 py-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-[220px] flex-1">
            <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-500" />
            <input
              className="input !pl-9"
              placeholder="Pesquisar por alias, identificador, tag ou notas…"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
          <button
            type="button"
            className={cls(
              "btn-secondary",
              favoritesOnly && "!border-signal-amber/60 !bg-signal-amber/10 !text-signal-amber",
            )}
            onClick={() => setFavoritesOnly((v) => !v)}
            title="Mostrar apenas contas favoritas"
          >
            <Star className={cls("h-4 w-4", favoritesOnly && "fill-current")} />
            Favoritas
          </button>
          {filtersActive ? (
            <button
              type="button"
              className="btn-ghost"
              onClick={() => {
                setQuery("");
                setTagFilter(null);
                setFavoritesOnly(false);
              }}
            >
              <X className="h-4 w-4" />
              Limpar filtros
            </button>
          ) : null}
        </div>
        {tags.length > 0 ? (
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="mr-1 inline-flex items-center gap-1 text-[11px] font-semibold uppercase tracking-wider text-slate-500">
              <Filter className="h-3 w-3" /> Tags
            </span>
            <button
              type="button"
              className={cls("badge cursor-pointer", tagFilter === null ? "badge-amber" : "badge-neutral hover:border-ink-500")}
              onClick={() => setTagFilter(null)}
            >
              Todas
            </button>
            {tags.map((t) => (
              <button
                key={t}
                type="button"
                className={cls(
                  "badge cursor-pointer",
                  tagFilter === t ? "badge-amber" : "badge-neutral hover:border-ink-500",
                )}
                onClick={() => setTagFilter((cur) => (cur === t ? null : t))}
              >
                #{t}
              </button>
            ))}
          </div>
        ) : null}
        <p className="text-[11px] text-slate-500">
          {filtered.length} de {snapshot.profiles.length} conta(s) visível(is). Arraste pelo ícone de pega para
          reordenar; use a estrela para marcar favoritas.
        </p>
      </div>

      {snapshot.profiles.length === 0 ? (
        <EmptyState
          icon={<Plus className="h-6 w-6" />}
          title="Ainda não há contas neste alvo"
          description="Crie a primeira conta: escolha 'Nova conta limpa' para iniciar sessão do zero ou 'Capturar sessão atual' para guardar o estado do WorkBuddy já aberto."
          action={
            <button type="button" className="btn-primary" onClick={() => setCreating(true)}>
              + Nova Conta
            </button>
          }
        />
      ) : filtered.length === 0 ? (
        <EmptyState
          icon={<Search className="h-6 w-6" />}
          title="Nenhuma conta corresponde aos filtros"
          description="Ajuste a pesquisa, a tag selecionada ou o filtro de favoritas para ver mais contas."
          action={
            <button
              type="button"
              className="btn-secondary"
              onClick={() => {
                setQuery("");
                setTagFilter(null);
                setFavoritesOnly(false);
              }}
            >
              Limpar filtros
            </button>
          }
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2 2xl:grid-cols-3">
          {filtered.map((pv) => (
            <ProfileCard
              key={pv.profile.id}
              view={pv}
              target={target}
              busy={busy}
              locked={locked}
              dragging={dragId === pv.profile.id}
              dragOver={dragOverId === pv.profile.id && dragId !== pv.profile.id}
              onSwap={handleSwap}
              onLaunch={handleLaunch}
              onParallel={handleParallel}
              onCapture={handleCapture}
              onEdit={(p) => setEditing(p)}
              onDelete={(p) => setDeleting(p)}
              onToggleFavorite={handleToggleFavorite}
              onDragStart={(id) => setDragId(id)}
              onDragOver={(id) => setDragOverId(id)}
              onDrop={handleDrop}
              onDragEnd={resetDrag}
            />
          ))}
        </div>
      )}

      {creating ? <NewProfileModal onClose={() => setCreating(false)} /> : null}
      {editing ? <ProfileModal profile={editing} onClose={() => setEditing(null)} /> : null}
      {deleting ? <DeleteProfileModal profile={deleting} onClose={() => setDeleting(null)} /> : null}
    </div>
  );
}
