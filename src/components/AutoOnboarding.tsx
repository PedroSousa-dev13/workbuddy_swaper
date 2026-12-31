import { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  Camera,
  CheckCircle2,
  File,
  FolderOpen,
  Info,
  Plus,
  RefreshCw,
  Rocket,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { api, pickExecutable, pickFile, pickFolder } from "../api";
import { cls, formatBytes, normalizeError, statePathToInput } from "../lib/format";
import { useApp } from "../store";
import {
  type AutoSetupProposal,
  type PathKind,
  type StatePath,
  type WizardCompleteInput,
} from "../types";
import { Notice, Spinner } from "./ui";
import { Wizard } from "./Wizard";

function baseName(p: string): string {
  const parts = p.split(/[\\/]+/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : p;
}

function kindLabel(kind: PathKind): string {
  return kind === "dir" ? "Pasta" : "Ficheiro";
}

export function AutoOnboarding() {
  const startPipeline = useApp((s) => s.startPipeline);
  const applySnapshot = useApp((s) => s.applySnapshot);
  const vaultLocked = useApp((s) => s.snapshot?.vaultLocked) ?? false;

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [proposal, setProposal] = useState<AutoSetupProposal | null>(null);
  const [manual, setManual] = useState(false);
  const [reviewOpen, setReviewOpen] = useState(false);

  const [executablePath, setExecutablePath] = useState("");
  const [statePaths, setStatePaths] = useState<StatePath[]>([]);
  const [profileAlias, setProfileAlias] = useState("Conta principal");
  const [captureCurrent, setCaptureCurrent] = useState(true);
  const [edited, setEdited] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  const applyProposal = useCallback((p: AutoSetupProposal) => {
    setProposal(p);
    setExecutablePath(p.executablePath);
    setStatePaths(p.statePaths.map((sp) => ({ ...sp })));
    setProfileAlias(p.profileAlias.trim() || "Conta principal");
    setCaptureCurrent(p.captureCurrentState);
    setEdited(false);
    setReviewOpen(!p.completeReady);
  }, []);

  const runProbe = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const p = await api.detectAutoSetup([]);
      applyProposal(p);
    } catch (err) {
      setError(normalizeError(err).message);
      setProposal(null);
    } finally {
      setLoading(false);
    }
  }, [applyProposal]);

  useEffect(() => {
    void runProbe();
  }, [runProbe]);

  const statsText = useMemo(() => {
    if (!proposal) return "";
    if (!edited && proposal.captureFileCount > 0) {
      return `${proposal.captureFileCount} ficheiro(s) · ${formatBytes(proposal.captureBytes)} prontos a capturar`;
    }
    return "A captura será calculada ao configurar.";
  }, [proposal, edited]);

  if (manual) {
    return <Wizard mode="onboarding" />;
  }

  const updatePath = (index: number, patch: Partial<StatePath>) => {
    setStatePaths((prev) => prev.map((sp, i) => (i === index ? { ...sp, ...patch } : sp)));
    setEdited(true);
  };

  const removePath = (index: number) => {
    setStatePaths((prev) => prev.filter((_, i) => i !== index));
    setEdited(true);
  };

  const addPath = (kind: PathKind, path: string) => {
    const trimmed = path.trim();
    if (!trimmed) return;
    setStatePaths((prev) => {
      if (prev.some((sp) => sp.path.toLowerCase() === trimmed.toLowerCase())) return prev;
      return [
        ...prev,
        {
          id: "",
          label: baseName(trimmed) || kindLabel(kind),
          path: trimmed,
          kind,
        },
      ];
    });
    setEdited(true);
  };

  const browseAdd = async (kind: PathKind) => {
    const picked =
      kind === "dir"
        ? await pickFolder("Selecionar pasta de estado do WorkBuddy")
        : await pickFile("Selecionar ficheiro de estado do WorkBuddy");
    if (picked) addPath(kind, picked);
  };

  const browseExecutable = async () => {
    const picked = await pickExecutable();
    if (picked) {
      setExecutablePath(picked);
      setEdited(true);
    }
  };

  const resetToProposal = () => {
    if (proposal) applyProposal(proposal);
  };

  const hasEmptyPath = statePaths.some((sp) => sp.path.trim().length === 0);
  const canConfirm =
    executablePath.trim().length > 0 &&
    statePaths.length > 0 &&
    !hasEmptyPath &&
    profileAlias.trim().length > 0 &&
    !vaultLocked &&
    !submitting;

  const submit = async () => {
    if (!proposal || !canConfirm) return;
    const input: WizardCompleteInput = {
      targetName: proposal.targetName.trim() || "WorkBuddy",
      executablePath: executablePath.trim(),
      launchArgs: proposal.launchArgs,
      statePaths: statePaths.map((sp) =>
        statePathToInput({
          ...sp,
          label: sp.label.trim() || kindLabel(sp.kind),
          path: sp.path.trim(),
        }),
      ),
      mode: proposal.mode,
      processNames: proposal.processNames,
      processTerms: proposal.processTerms,
      includes: proposal.includes,
      excludes: proposal.excludes,
      env: [],
      isolated: proposal.isolated,
      closeTimeoutMs: 8000,
      lockTimeoutMs: 6000,
      autoKill: false,
      relaunchAfterSwap: true,
      captureCurrentState: captureCurrent,
      profileAlias: profileAlias.trim(),
      profileIdentifier: "",
      profileTag: "",
      profileColor: proposal.profileColor,
      profileNotes: "",
    };
    setSubmitting(true);
    const result = await startPipeline(
      "Concluir configuração inicial",
      (forceKill) => api.completeWizard(input, forceKill),
      (snapshot) => {
        applySnapshot(snapshot);
      },
    );
    if (!result) setSubmitting(false);
  };

  const runningCount = proposal?.runningProcesses.length ?? 0;

  return (
    <div className="flex h-screen items-start justify-center overflow-y-auto px-4 py-8">
      <div className="w-full max-w-4xl animate-fade-up overflow-hidden rounded-2xl border border-ink-700 bg-ink-850 shadow-panel">
        <div className="border-b border-ink-700/70 bg-gradient-to-r from-ink-900 via-ink-850 to-ink-900 px-6 py-5">
          <div className="flex items-start justify-between gap-4">
            <div className="flex items-center gap-3">
              <div className="flex h-11 w-11 items-center justify-center rounded-xl border border-signal-amber/40 bg-signal-amber/10 text-signal-amber shadow-glow">
                <ShieldCheck className="h-5 w-5" />
              </div>
              <div>
                <h1 className="text-lg font-bold tracking-tight text-slate-100">
                  Configurar WorkBuddy Harness
                </h1>
                <p className="text-xs text-slate-400">
                  Deteção automática do cliente e dos dados de sessão · tudo editável nas Definições.
                </p>
              </div>
            </div>
            <span className="badge-cyan shrink-0">Automático</span>
          </div>
        </div>

        <div className="flex flex-col gap-4 px-6 py-5">
          <Notice tone="info" icon={<Info className="h-4 w-4" />}>
            O Harness procura a instalação do WorkBuddy e apenas os dados de sessão, credenciais e estado
            da conta. Pastas grandes de trabalho, registos e os dados do próprio Harness são ignorados.
          </Notice>

          {loading ? (
            <div className="flex items-center gap-3 rounded-xl border border-ink-700 bg-ink-900/50 px-4 py-6">
              <Spinner className="h-5 w-5 text-signal-amber" />
              <div>
                <p className="text-sm font-semibold text-slate-100">
                  A detetar a instalação e os dados de sessão…
                </p>
                <p className="mt-0.5 text-xs text-slate-400">
                  Pode demorar alguns segundos. Nada é alterado durante a deteção.
                </p>
              </div>
            </div>
          ) : error ? (
            <div className="flex flex-col gap-3">
              <Notice tone="danger" title="Não foi possível concluir a deteção automática" icon={<AlertTriangle className="h-4 w-4" />}>
                {error}
              </Notice>
              <div className="flex flex-wrap gap-2">
                <button type="button" className="btn-primary" onClick={() => void runProbe()}>
                  <RefreshCw className="h-4 w-4" />
                  Tentar novamente
                </button>
                <button type="button" className="btn-secondary" onClick={() => setManual(true)}>
                  Abrir assistente manual
                </button>
              </div>
            </div>
          ) : proposal ? (
            <>
              {!proposal.completeReady ? (
                <Notice
                  tone="warning"
                  title="Deteção automática incompleta"
                  icon={<AlertTriangle className="h-4 w-4" />}
                >
                  Não foram encontrados todos os dados necessários. Reveja e complete os campos abaixo ou
                  use o assistente manual.
                </Notice>
              ) : null}

              <div className="grid gap-4 md:grid-cols-2">
                <div className="panel-soft p-4">
                  <div className="flex items-start justify-between gap-2">
                    <p className="section-title">Executável do cliente</p>
                    {executablePath.trim() ? (
                      <span className="badge-green shrink-0">Detetado</span>
                    ) : (
                      <span className="badge-red shrink-0">Em falta</span>
                    )}
                  </div>
                  <p
                    className="mt-2 break-all font-mono text-xs leading-relaxed text-slate-200"
                    title={executablePath}
                  >
                    {executablePath.trim() || "Não foi encontrado nenhum executável."}
                  </p>
                  <p className="mt-1.5 text-[11px] text-slate-500">
                    {proposal.executableCandidates.length > 0
                      ? `${proposal.executableCandidates.length} candidato(s) analisado(s)`
                      : "Pode indicar o caminho manualmente na revisão."}
                  </p>
                </div>

                <div className="panel-soft p-4">
                  <div className="flex items-start justify-between gap-2">
                    <p className="section-title">Dados de sessão e conta</p>
                    {statePaths.length > 0 ? (
                      <span className="badge-green shrink-0">Prontos</span>
                    ) : (
                      <span className="badge-red shrink-0">Em falta</span>
                    )}
                  </div>
                  <p className="mt-2 text-sm font-semibold text-slate-100">
                    {statePaths.length} caminho(s) selecionado(s)
                  </p>
                  <p className="mt-0.5 text-xs text-slate-400">{statsText}</p>
                  <p className="mt-1.5 text-[11px] text-slate-500">
                    Apenas marcadores de sessão/credenciais; caminhos grandes ignorados.
                  </p>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-x-6 gap-y-1.5 rounded-xl border border-ink-700 bg-ink-900/40 px-4 py-3 text-xs text-slate-300">
                <span>
                  <span className="text-slate-500">Modo proposto:</span> Swap Atómico
                </span>
                <span>
                  <span className="text-slate-500">Conta inicial:</span> {profileAlias.trim() || "—"}
                </span>
                <span>
                  <span className="text-slate-500">Capturar estado atual:</span>{" "}
                  {captureCurrent ? "Sim" : "Não (conta por autenticar)"}
                </span>
              </div>

              {proposal.warnings.length > 0 ? (
                <Notice
                  tone="warning"
                  title="Atenção antes de continuar"
                  icon={<AlertTriangle className="h-4 w-4" />}
                >
                  <ul className="list-disc space-y-1 pl-4">
                    {proposal.warnings.map((w, i) => (
                      <li key={i}>{w}</li>
                    ))}
                  </ul>
                </Notice>
              ) : null}

              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  className="btn-primary"
                  disabled={!canConfirm}
                  onClick={() => void submit()}
                >
                  {submitting ? <Spinner className="h-4 w-4" /> : <Rocket className="h-4 w-4" />}
                  {submitting ? "A configurar…" : "Configurar automaticamente"}
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  onClick={() => setReviewOpen((v) => !v)}
                  disabled={submitting}
                >
                  <FolderOpen className="h-4 w-4" />
                  {reviewOpen ? "Ocultar revisão" : "Rever e ajustar"}
                </button>
                <button
                  type="button"
                  className="btn-ghost ml-auto"
                  onClick={() => setManual(true)}
                  disabled={submitting}
                >
                  Assistente manual
                </button>
              </div>

              <p className="hint">
                {captureCurrent
                  ? runningCount > 0
                    ? `O WorkBuddy está aberto (${runningCount} processo(s)): a captura fecha-o e relança-o no fim.`
                    : "A conta inicial será preenchida com o snapshot do estado atual do WorkBuddy."
                  : "Sem captura será criada uma conta por autenticar; pode capturar mais tarde no painel de contas."}{" "}
                Tudo pode ser revisto e alterado nas Definições depois de configurar.
              </p>

              {reviewOpen ? (
                <div className="flex flex-col gap-4 rounded-xl border border-ink-700 bg-ink-900/40 p-4">
                  <div className="flex items-center justify-between gap-2">
                    <p className="section-title">Rever e ajustar antes de configurar</p>
                    {edited ? (
                      <button
                        type="button"
                        className="btn-ghost btn-xs"
                        onClick={resetToProposal}
                        disabled={submitting}
                      >
                        <RefreshCw className="h-3.5 w-3.5" />
                        Repor proposta
                      </button>
                    ) : null}
                  </div>

                  <div className="grid gap-4 sm:grid-cols-2">
                    <div>
                      <label className="label" htmlFor="ao-alias">
                        Alias da conta inicial
                      </label>
                      <input
                        id="ao-alias"
                        className="input"
                        value={profileAlias}
                        onChange={(e) => {
                          setProfileAlias(e.target.value);
                          setEdited(true);
                        }}
                        placeholder="Ex.: Conta principal"
                        disabled={submitting}
                      />
                    </div>

                    <div>
                      <span className="label">Captura inicial</span>
                      <label className="check-row">
                        <input
                          type="checkbox"
                          className="mt-0.5 h-4 w-4 accent-amber-450"
                          checked={captureCurrent}
                          onChange={(e) => {
                            setCaptureCurrent(e.target.checked);
                            setEdited(true);
                          }}
                          disabled={submitting}
                        />
                        <span>
                          <Camera className="mr-1 inline h-3.5 w-3.5 text-signal-amber" />
                          Capturar o estado atual do WorkBuddy
                        </span>
                      </label>
                      {!proposal.captureAvailable && !edited ? (
                        <p className="hint mt-1">
                          Não foram detetados ficheiros capturáveis; a conta ficará por autenticar.
                        </p>
                      ) : null}
                    </div>

                    <div className="sm:col-span-2">
                      <label className="label" htmlFor="ao-exe">
                        Executável do WorkBuddy
                      </label>
                      <div className="flex gap-2">
                        <input
                          id="ao-exe"
                          className="input-mono flex-1"
                          value={executablePath}
                          onChange={(e) => {
                            setExecutablePath(e.target.value);
                            setEdited(true);
                          }}
                          placeholder="Caminho completo para o executável do cliente"
                          disabled={submitting}
                        />
                        <button
                          type="button"
                          className="btn-secondary shrink-0"
                          onClick={() => void browseExecutable()}
                          disabled={submitting}
                        >
                          <FolderOpen className="h-4 w-4" />
                          Escolher…
                        </button>
                      </div>
                      {proposal.executableCandidates.length > 1 ? (
                        <ul className="mt-2 max-h-36 space-y-1 overflow-y-auto pr-1">
                          {proposal.executableCandidates.map((c) => {
                            const selected =
                              executablePath.trim().toLowerCase() === c.path.toLowerCase();
                            return (
                              <li key={c.path}>
                                <button
                                  type="button"
                                  onClick={() => {
                                    setExecutablePath(c.path);
                                    setEdited(true);
                                  }}
                                  disabled={submitting}
                                  className={cls(
                                    "w-full rounded-lg border px-2.5 py-1.5 text-left transition",
                                    selected
                                      ? "border-signal-amber/60 bg-signal-amber/[0.07]"
                                      : "border-ink-700 bg-ink-850/60 hover:border-ink-500",
                                  )}
                                >
                                  <div className="flex items-center justify-between gap-2">
                                    <span className="truncate text-[11px] font-semibold text-slate-100">
                                      {c.name}
                                    </span>
                                    <span className="badge-neutral shrink-0">{c.source}</span>
                                  </div>
                                  <p
                                    className="mt-0.5 truncate font-mono text-[10px] text-slate-400"
                                    title={c.path}
                                  >
                                    {c.path}
                                  </p>
                                </button>
                              </li>
                            );
                          })}
                        </ul>
                      ) : null}
                    </div>

                    <div className="sm:col-span-2">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="label mb-0">
                          Pastas e ficheiros de estado ({statePaths.length})
                        </span>
                        <div className="flex gap-1.5">
                          <button
                            type="button"
                            className="btn-secondary btn-xs"
                            onClick={() => void browseAdd("dir")}
                            disabled={submitting}
                          >
                            <Plus className="h-3.5 w-3.5" />
                            Pasta
                          </button>
                          <button
                            type="button"
                            className="btn-secondary btn-xs"
                            onClick={() => void browseAdd("file")}
                            disabled={submitting}
                          >
                            <Plus className="h-3.5 w-3.5" />
                            Ficheiro
                          </button>
                        </div>
                      </div>
                      <p className="hint mt-1">
                        A seleção automática evita pastas de trabalho/logs volumosas. Pode remover ou
                        adicionar caminhos aqui e editá-los depois nas Definições.
                      </p>
                      {statePaths.length === 0 ? (
                        <p className="mt-2 rounded-lg border border-dashed border-ink-600 px-3 py-3 text-xs text-slate-500">
                          Nenhum caminho de estado selecionado. Adicione pelo menos uma pasta ou ficheiro.
                        </p>
                      ) : (
                        <ul className="mt-2 max-h-64 space-y-1.5 overflow-y-auto pr-1">
                          {statePaths.map((sp, i) => (
                            <li
                              key={`${sp.kind}:${sp.path}:${i}`}
                              className="flex items-center gap-2 rounded-lg border border-ink-700 bg-ink-850/70 px-2.5 py-1.5"
                            >
                              {sp.kind === "dir" ? (
                                <FolderOpen className="h-3.5 w-3.5 shrink-0 text-signal-amber" />
                              ) : (
                                <File className="h-3.5 w-3.5 shrink-0 text-signal-cyan" />
                              )}
                              <span className="badge-neutral max-w-[10rem] shrink-0 truncate">
                                {sp.label.trim() || kindLabel(sp.kind)}
                              </span>
                              <input
                                className="min-w-0 flex-1 truncate border-0 bg-transparent p-0 font-mono text-[11px] text-slate-300 outline-none focus:text-slate-100"
                                value={sp.path}
                                onChange={(e) => updatePath(i, { path: e.target.value })}
                                title={sp.path}
                                aria-label={`Caminho de estado ${i + 1}`}
                                disabled={submitting}
                              />
                              <button
                                type="button"
                                className="shrink-0 rounded p-1 text-slate-500 transition hover:bg-ink-700 hover:text-signal-red"
                                onClick={() => removePath(i)}
                                title="Remover caminho"
                                aria-label={`Remover ${sp.path}`}
                                disabled={submitting}
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                              </button>
                            </li>
                          ))}
                        </ul>
                      )}
                    </div>
                  </div>

                  {proposal.notes.length > 0 ? (
                    <details className="rounded-lg border border-ink-700/70 bg-ink-850/50 px-3 py-2">
                      <summary className="cursor-pointer text-xs font-semibold text-slate-300">
                        Notas da deteção automática ({proposal.notes.length})
                      </summary>
                      <ul className="mt-2 space-y-1 text-[11px] leading-relaxed text-slate-400">
                        {proposal.notes.map((n, i) => (
                          <li key={i} className="flex gap-1.5">
                            <span className="text-signal-cyan">•</span>
                            <span>{n}</span>
                          </li>
                        ))}
                      </ul>
                    </details>
                  ) : null}
                </div>
              ) : null}

              {canConfirm && !submitting ? (
                <p className="flex items-center gap-1.5 text-[11px] text-slate-500">
                  <CheckCircle2 className="h-3.5 w-3.5 text-signal-green" />
                  Pronto: um clique configura o alvo, o modo e a conta inicial.
                </p>
              ) : null}
            </>
          ) : null}
        </div>
      </div>
    </div>
  );
}
