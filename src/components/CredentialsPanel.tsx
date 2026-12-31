import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  Info,
  KeyRound,
  Link2,
  Link2Off,
  Loader2,
  Monitor,
  Plus,
  RefreshCw,
  Search,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import { api } from "../api";
import { cls, formatDateTime, normalizeError } from "../lib/format";
import { useApp } from "../store";
import type { AppSnapshot, CredentialSummary } from "../types";
import { EmptyState, Notice } from "./ui";

interface CredentialsPanelProps {
  snapshot: AppSnapshot;
}

function persistLabel(persist: string): string {
  switch (persist) {
    case "session":
      return "Sessão";
    case "localMachine":
      return "Máquina local";
    case "enterprise":
      return "Empresa";
    default:
      return persist || "—";
  }
}

export function CredentialsPanel({ snapshot }: CredentialsPanelProps) {
  const runSimple = useApp((s) => s.runSimple);
  const toast = useApp((s) => s.toast);
  const config = snapshot.config;
  const target = config.targets.find((t) => t.id === config.activeTargetId) ?? null;
  const isWindows = snapshot.platform === "windows";

  const [filter, setFilter] = useState("");
  const [list, setList] = useState<CredentialSummary[] | null>(null);
  const [listLoading, setListLoading] = useState(false);
  const [listError, setListError] = useState<{ code: string; message: string } | null>(null);
  const [manualTarget, setManualTarget] = useState("");
  const [manualLabel, setManualLabel] = useState("");
  const [saving, setSaving] = useState(false);

  const loadCredentials = useCallback(async (filterText: string) => {
    setListLoading(true);
    setListError(null);
    try {
      const result = await api.listCredentials(filterText.trim());
      setList(result);
    } catch (err) {
      const e = normalizeError(err);
      setList(null);
      setListError({ code: e.code, message: e.message });
    } finally {
      setListLoading(false);
    }
  }, []);

  useEffect(() => {
    if (isWindows) void loadCredentials("");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isWindows]);

  if (!target) {
    return (
      <EmptyState
        icon={<KeyRound className="h-6 w-6" />}
        title="Nenhum alvo ativo"
        description="Conclua o assistente de configuração para poder associar credenciais do sistema operativo."
      />
    );
  }

  const bindings = target.credentials;
  const isBound = (credTarget: string) =>
    bindings.some((b) => b.target.toLowerCase() === credTarget.toLowerCase());

  const applyBindings = async (next: Array<{ target: string; label: string }>, successMessage: string) => {
    setSaving(true);
    const result = await runSimple(() => api.setCredentialBindings(target.id, next), {
      successMessage,
      errorPrefix: "Não foi possível atualizar as credenciais",
    });
    setSaving(false);
    return result !== null;
  };

  const bind = async (credTarget: string, label: string) => {
    const clean = credTarget.trim();
    if (!clean || isBound(clean)) return;
    const ok = await applyBindings(
      [...bindings.map((b) => ({ target: b.target, label: b.label })), { target: clean, label: label.trim() }],
      `Credencial '${clean}' associada ao alvo '${target.name}'.`,
    );
    if (ok) {
      setManualTarget("");
      setManualLabel("");
    }
  };

  const unbind = async (credTarget: string) => {
    await applyBindings(
      bindings.filter((b) => b.target !== credTarget).map((b) => ({ target: b.target, label: b.label })),
      `Credencial '${credTarget}' desassociada.`,
    );
  };

  const submitManual = async () => {
    if (!manualTarget.trim()) {
      toast("warning", "Indique o nome exato da credencial no Cofre de Credenciais do Windows.");
      return;
    }
    await bind(manualTarget, manualLabel);
  };

  return (
    <div className="flex flex-col gap-4 pb-6">
      <div>
        <h2 className="flex items-center gap-2 text-base font-bold text-slate-100">
          <KeyRound className="h-4 w-4 text-signal-amber" />
          Credenciais do sistema operativo
          <span className="badge-neutral">{bindings.length} associada(s)</span>
        </h2>
        <p className="mt-0.5 text-xs text-slate-400">
          Associa entradas do Cofre de Credenciais do Windows ao alvo <span className="font-semibold">{target.name}</span>.
          As credenciais associadas são incluídas nos snapshots das contas e restauradas nas trocas.
        </p>
      </div>

      <Notice tone="warning" icon={<ShieldAlert className="h-4 w-4" />} title="Segredos nunca são mostrados">
        O WorkBuddy Harness nunca exibe palavras-passe nem blobs de credenciais na interface, nos registos ou no
        histórico. A lista mostra apenas o nome do alvo, o utilizador e a data da última escrita. Os segredos são
        lidos do Cofre de Credenciais do Windows e guardados nos snapshots protegidos com DPAPI.
      </Notice>

      <div className="grid gap-4 lg:grid-cols-2">
        <section className="panel flex flex-col gap-3 px-5 py-4">
          <div className="flex items-center justify-between gap-2">
            <p className="section-title flex items-center gap-2">
              <ShieldCheck className="h-4 w-4 text-signal-cyan" />
              Credenciais associadas
            </p>
            <span className="text-[11px] text-slate-500">Alvo: {target.name}</span>
          </div>

          {bindings.length === 0 ? (
            <div className="rounded-xl border border-dashed border-ink-600 px-4 py-6 text-center text-xs leading-relaxed text-slate-500">
              Nenhuma credencial associada. Sem associações, as trocas de conta gerem apenas os ficheiros de sessão
              do WorkBuddy.
            </div>
          ) : (
            <ul className="flex flex-col gap-2">
              {bindings.map((b) => (
                <li
                  key={b.target}
                  className="flex items-center gap-3 rounded-lg border border-ink-700/70 bg-ink-900/50 px-3 py-2.5"
                >
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-signal-cyan/30 bg-signal-cyan/10 text-signal-cyan">
                    <KeyRound className="h-3.5 w-3.5" />
                  </div>
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-mono text-xs font-semibold text-slate-100" title={b.target}>
                      {b.target}
                    </p>
                    <p className="truncate text-[11px] text-slate-500">
                      {b.label.trim() ? b.label : "Sem etiqueta"}
                    </p>
                  </div>
                  <button
                    type="button"
                    className="btn-ghost btn-xs text-signal-red/80 hover:bg-signal-red/10 hover:text-signal-red"
                    disabled={saving}
                    onClick={() => void unbind(b.target)}
                    title="Desassociar esta credencial do alvo"
                  >
                    <Link2Off className="h-3.5 w-3.5" />
                    Desassociar
                  </button>
                </li>
              ))}
            </ul>
          )}

          <div className="rounded-xl border border-ink-700 bg-ink-900/40 p-3">
            <p className="mb-2 text-xs font-semibold text-slate-200">Associar manualmente</p>
            <div className="flex flex-col gap-2 sm:flex-row">
              <input
                className="input-mono flex-1 !py-1.5"
                value={manualTarget}
                onChange={(e) => setManualTarget(e.target.value)}
                placeholder="Nome exato da credencial (ex.: WorkBuddy:session)"
                aria-label="Nome da credencial"
              />
              <input
                className="input sm:w-36 !py-1.5"
                value={manualLabel}
                onChange={(e) => setManualLabel(e.target.value)}
                placeholder="Etiqueta"
                aria-label="Etiqueta"
              />
              <button
                type="button"
                className="btn-secondary btn-xs shrink-0"
                disabled={saving || !manualTarget.trim()}
                onClick={() => void submitManual()}
              >
                <Plus className="h-3.5 w-3.5" />
                Associar
              </button>
            </div>
            <p className="hint mt-1.5">
              Use se a credencial não aparecer na lista (por exemplo, criada por outro processo ou com nome
              personalizado).
            </p>
          </div>
        </section>

        <section className="panel flex flex-col gap-3 px-5 py-4">
          <div className="flex items-center justify-between gap-2">
            <p className="section-title flex items-center gap-2">
              <Monitor className="h-4 w-4 text-signal-amber" />
              Cofre de Credenciais do Windows
            </p>
            {isWindows ? (
              <button
                type="button"
                className="btn-ghost btn-xs"
                onClick={() => void loadCredentials(filter)}
                disabled={listLoading}
              >
                <RefreshCw className={cls("h-3.5 w-3.5", listLoading && "animate-spin")} />
                Atualizar
              </button>
            ) : null}
          </div>

          {!isWindows ? (
            <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />} title="Integração indisponível nesta plataforma">
              A integração com o Cofre de Credenciais do Windows só está disponível no Windows. Neste sistema
              operativo ({snapshot.platform}) as credenciais do SO não são lidas nem guardadas nos snapshots; as
              trocas gerem apenas os ficheiros de sessão do WorkBuddy. Pode continuar a manter associações na
              configuração, mas não serão aplicadas.
            </Notice>
          ) : (
            <>
              <div className="flex gap-2">
                <div className="relative flex-1">
                  <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-500" />
                  <input
                    className="input !py-1.5 !pl-9 !text-xs"
                    value={filter}
                    onChange={(e) => setFilter(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void loadCredentials(filter);
                    }}
                    placeholder="Filtrar por nome do alvo (ex.: workbuddy, session)"
                  />
                </div>
                <button
                  type="button"
                  className="btn-secondary btn-xs shrink-0"
                  onClick={() => void loadCredentials(filter)}
                  disabled={listLoading}
                >
                  {listLoading ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Search className="h-3.5 w-3.5" />}
                  Procurar
                </button>
              </div>

              {listError ? (
                <Notice tone="danger" icon={<AlertTriangle className="h-4 w-4" />} title="Não foi possível listar credenciais">
                  <p>{listError.message}</p>
                  {listError.code === "credential_store_unsupported" ? (
                    <p className="mt-1">Esta limitação é esperada fora do Windows.</p>
                  ) : (
                    <p className="mt-1 font-mono text-[10px] opacity-80">Código: {listError.code}</p>
                  )}
                </Notice>
              ) : listLoading && list === null ? (
                <div className="flex items-center gap-2 rounded-xl border border-ink-700 bg-ink-900/50 px-3 py-4 text-xs text-slate-400">
                  <Loader2 className="h-4 w-4 animate-spin text-signal-amber" />
                  A consultar o Cofre de Credenciais do Windows…
                </div>
              ) : list === null ? (
                <div className="rounded-xl border border-dashed border-ink-600 px-4 py-6 text-center text-xs text-slate-500">
                  Prima "Procurar" para listar as credenciais genéricas guardadas pelo WorkBuddy.
                </div>
              ) : list.length === 0 ? (
                <div className="rounded-xl border border-dashed border-ink-600 px-4 py-6 text-center text-xs leading-relaxed text-slate-500">
                  Nenhuma credencial genérica encontrada{filter.trim() ? ` para o filtro '${filter.trim()}'` : ""}. O
                  cliente pode guardar a sessão apenas em ficheiros ou com outro tipo de credencial.
                </div>
              ) : (
                <ul className="flex max-h-[380px] flex-col gap-1.5 overflow-y-auto pr-1">
                  {list.map((c) => {
                    const bound = isBound(c.target);
                    return (
                      <li
                        key={c.target}
                        className="flex items-center gap-3 rounded-lg border border-ink-700/70 bg-ink-900/50 px-3 py-2"
                      >
                        <div className="min-w-0 flex-1">
                          <p className="truncate font-mono text-[11px] font-semibold text-slate-100" title={c.target}>
                            {c.target}
                          </p>
                          <p className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[10px] text-slate-500">
                            <span>Utilizador: {c.username || "—"}</span>
                            <span>· {persistLabel(c.persist)}</span>
                            {c.lastWrittenMs ? <span>· {formatDateTime(c.lastWrittenMs)}</span> : null}
                          </p>
                        </div>
                        <button
                          type="button"
                          className={cls("btn-xs shrink-0", bound ? "btn-ghost text-signal-green" : "btn-secondary")}
                          disabled={bound || saving}
                          onClick={() => void bind(c.target, c.username)}
                          title={bound ? "Já associada a este alvo" : "Associar ao alvo ativo"}
                        >
                          <Link2 className="h-3 w-3" />
                          {bound ? "Associada" : "Associar"}
                        </button>
                      </li>
                    );
                  })}
                </ul>
              )}
            </>
          )}
        </section>
      </div>

      <section className="panel px-5 py-4">
        <p className="section-title mb-3 flex items-center gap-2">
          <Info className="h-4 w-4 text-signal-cyan" />
          Portabilidade e rotação de credenciais
        </p>
        <ul className="grid gap-2 text-xs leading-relaxed text-slate-400 md:grid-cols-2">
          <li className="flex gap-2">
            <span className="text-signal-amber">•</span>
            <span>
              <span className="font-semibold text-slate-200">Bloqueadas ao utilizador Windows.</span> Os segredos
              são protegidos com DPAPI (âmbito do utilizador atual). Um snapshot copiado para outro utilizador ou
              computador não consegue restaurar estas credenciais; os dados de sessão continuam a funcionar.
            </span>
          </li>
          <li className="flex gap-2">
            <span className="text-signal-amber">•</span>
            <span>
              <span className="font-semibold text-slate-200">Cópias protegidas no cofre.</span> Cada perfil guarda
              as credenciais associadas em <span className="font-mono">credentials.snapshot.json</span> com os
              blobs cifrados por DPAPI, nunca em texto simples.
            </span>
          </li>
          <li className="flex gap-2">
            <span className="text-signal-amber">•</span>
            <span>
              <span className="font-semibold text-slate-200">Rotação.</span> Se alterar a palavra-passe no cliente
              ou no site, faça "Sync / Capturar" na conta ativa para atualizar o snapshot de credenciais antes de
              trocar para outra conta.
            </span>
          </li>
          <li className="flex gap-2">
            <span className="text-signal-amber">•</span>
            <span>
              <span className="font-semibold text-slate-200">Sem bypass.</span> O Harness não contorna CAPTCHA,
              MFA, limites de tentativas nem proteções do cliente; apenas guarda e repõe o que o sistema
              operativo e o cliente já criaram localmente.
            </span>
          </li>
        </ul>
      </section>
    </div>
  );
}
