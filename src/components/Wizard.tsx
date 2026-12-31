import { useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  Camera,
  Check,
  CheckCircle2,
  Eraser,
  File,
  FolderOpen,
  GitBranch,
  HardDrive,
  Info,
  Layers,
  Play,
  Plus,
  RefreshCw,
  Rocket,
  Search,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { api, pickExecutable, pickFile, pickFolder } from "../api";
import {
  cls,
  commasToList,
  formatBytes,
  formatDateTime,
  linesToEnv,
  linesToList,
  normalizeError,
  statePathToInput,
} from "../lib/format";
import { useApp } from "../store";
import {
  DEFAULT_EXCLUDES,
  PROFILE_COLORS,
  type DetectionReport,
  type IsolatedTestReport,
  type PathKind,
  type StateCandidate,
  type StatePath,
  type SwapMode,
  type WizardCompleteInput,
} from "../types";
import { Notice } from "./ui";

interface WizardProps {
  mode: "onboarding" | "new-target";
  onFinished?: () => void;
  onCancel?: () => void;
}

const STEPS = [
  { n: 1, title: "Deteção e executável", hint: "Localizar o cliente WorkBuddy" },
  { n: 2, title: "Pastas de estado e modo", hint: "O que é guardado e como trocar" },
  { n: 3, title: "Conta inicial", hint: "Primeiro perfil do cofre" },
] as const;

const MODE_INFO: Array<{
  id: SwapMode;
  title: string;
  tag: string;
  icon: typeof Layers;
  accent: string;
  description: string;
  bullets: string[];
}> = [
  {
    id: "snapshot_swap",
    title: "Swap Atómico",
    tag: "Recomendado",
    icon: ShieldCheck,
    accent: "text-signal-amber",
    description:
      "As pastas originais do WorkBuddy são geridas pelo Harness: cada troca guarda a conta atual, cria um rollback e aplica o snapshot de destino com verificação SHA-256.",
    bullets: [
      "Funciona com o cliente standard, sem argumentos especiais.",
      "Auto-save obrigatório da conta atual antes de substituir.",
      "Rollback automático em caso de erro e restauro manual no Histórico.",
    ],
  },
  {
    id: "isolated",
    title: "Isolado",
    tag: "Paralelo",
    icon: Layers,
    accent: "text-signal-cyan",
    description:
      "Cada conta usa a sua própria pasta de dados dentro do cofre. O cliente é lançado com os argumentos/variáveis de ambiente que indicar, apontando para essa pasta.",
    bullets: [
      "Permite lançar várias contas em paralelo (opcional).",
      "Exige exatamente uma pasta de estado e um template com {profile_dir}.",
      "Os dados de cada conta ficam sempre dentro do cofre.",
    ],
  },
  {
    id: "junction",
    title: "Junction",
    tag: "Avançado (opt-in)",
    icon: GitBranch,
    accent: "text-signal-violet",
    description:
      "As pastas originais do WorkBuddy passam a ser ligações (NTFS Junction no Windows) para os dados do perfil ativo. A troca apenas reaponta as ligações.",
    bullets: [
      "Ativação explícita nas Definições, com verificação prévia e cópia de segurança.",
      "Não altera argumentos do cliente; funciona com o executável normal.",
      "Pode ser desfeito a qualquer momento restaurando as pastas originais.",
    ],
  },
];

export function Wizard({ mode, onFinished, onCancel }: WizardProps) {
  const startPipeline = useApp((s) => s.startPipeline);
  const applySnapshot = useApp((s) => s.applySnapshot);
  const vaultLocked = useApp((s) => s.snapshot?.vaultLocked) ?? false;
  const vaultPath = useApp((s) => s.snapshot?.config.vaultPath ?? "");

  const [step, setStep] = useState<1 | 2 | 3>(1);

  // Passo 1
  const [termsInput, setTermsInput] = useState("workbuddy, tencent");
  const [detecting, setDetecting] = useState(false);
  const [detectionError, setDetectionError] = useState<string | null>(null);
  const [detection, setDetection] = useState<DetectionReport | null>(null);
  const [executablePath, setExecutablePath] = useState("");
  const [targetName, setTargetName] = useState("WorkBuddy");
  const [launchArgsText, setLaunchArgsText] = useState("");
  const [processNamesText, setProcessNamesText] = useState("");
  const [processTermsText, setProcessTermsText] = useState("");

  // Passo 2
  const [candidates, setCandidates] = useState<StateCandidate[]>([]);
  const [loadingCandidates, setLoadingCandidates] = useState(false);
  const [candidatesLoaded, setCandidatesLoaded] = useState(false);
  const [candidatesError, setCandidatesError] = useState<string | null>(null);
  const [statePaths, setStatePaths] = useState<StatePath[]>([]);
  const [selectedMode, setSelectedMode] = useState<SwapMode>("snapshot_swap");
  const [includesText, setIncludesText] = useState("");
  const [excludesText, setExcludesText] = useState(DEFAULT_EXCLUDES.join("\n"));
  const [envText, setEnvText] = useState("");
  const [isolatedParallel, setIsolatedParallel] = useState(false);
  const [argsTemplateText, setArgsTemplateText] = useState("");
  const [envTemplateText, setEnvTemplateText] = useState("");
  const [testing, setTesting] = useState(false);
  const [testReport, setTestReport] = useState<IsolatedTestReport | null>(null);
  const [testError, setTestError] = useState<string | null>(null);

  // Passo 3
  const [captureCurrentState, setCaptureCurrentState] = useState(true);
  const [profileAlias, setProfileAlias] = useState("Conta principal");
  const [profileIdentifier, setProfileIdentifier] = useState("");
  const [profileTag, setProfileTag] = useState("");
  const [profileColor, setProfileColor] = useState(PROFILE_COLORS[0]);
  const [profileNotes, setProfileNotes] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const termsList = () => commasToList(termsInput);

  async function runDetection() {
    setDetecting(true);
    setDetectionError(null);
    try {
      const report = await api.detectInstallation(termsList());
      setDetection(report);
      if (!executablePath && report.executables.length > 0) {
        setExecutablePath(report.executables[0].path);
      }
    } catch (err) {
      setDetectionError(normalizeError(err).message);
    } finally {
      setDetecting(false);
    }
  }

  useEffect(() => {
    void runDetection();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function loadStateFolders() {
    setLoadingCandidates(true);
    setCandidatesError(null);
    try {
      const found = await api.detectStateFolders(termsList());
      setCandidates(found);
      setCandidatesLoaded(true);
    } catch (err) {
      setCandidatesError(normalizeError(err).message);
    } finally {
      setLoadingCandidates(false);
    }
  }

  const addCandidate = (c: StateCandidate) => {
    if (statePaths.some((sp) => sp.path.toLowerCase() === c.path.toLowerCase())) return;
    setStatePaths((prev) => [...prev, { id: "", label: c.name || "Dados", path: c.path, kind: "dir" }]);
  };

  const updateStatePath = (index: number, patch: Partial<StatePath>) => {
    setStatePaths((prev) => prev.map((sp, i) => (i === index ? { ...sp, ...patch } : sp)));
  };

  const addStatePath = (kind: PathKind) => {
    setStatePaths((prev) => [
      ...prev,
      { id: "", label: kind === "dir" ? "Dados" : "Ficheiro", path: "", kind },
    ]);
  };

  const removeStatePath = (index: number) => {
    setStatePaths((prev) => prev.filter((_, i) => i !== index));
  };

  const browseStatePath = async (index: number) => {
    const sp = statePaths[index];
    const picked =
      sp.kind === "dir"
        ? await pickFolder("Selecionar pasta de estado do WorkBuddy")
        : await pickFile("Selecionar ficheiro de estado do WorkBuddy");
    if (picked) updateStatePath(index, { path: picked });
  };

  const browseExecutable = async () => {
    const picked = await pickExecutable();
    if (picked) setExecutablePath(picked);
  };

  const hasProfileDirMarker =
    argsTemplateText.includes("{profile_dir}") ||
    argsTemplateText.includes("{profile_data}") ||
    envTemplateText.includes("{profile_dir}") ||
    envTemplateText.includes("{profile_data}");

  const isolatedProblem: string | null =
    selectedMode !== "isolated"
      ? null
      : statePaths.length !== 1 || statePaths[0]?.kind !== "dir"
        ? "O modo Isolado exige exatamente uma pasta de estado (tipo pasta)."
        : !hasProfileDirMarker
          ? "Indique pelo menos um argumento ou variável de ambiente com o marcador {profile_dir} (ou {profile_data})."
          : null;

  const hasEmptyPaths = statePaths.some((sp) => sp.path.trim().length === 0);

  const step1Valid = executablePath.trim().length > 0 && targetName.trim().length > 0;
  const step2Valid = statePaths.length > 0 && !hasEmptyPaths && isolatedProblem === null;
  const step3Valid = profileAlias.trim().length > 0 && !vaultLocked;

  const runIsolatedTest = async () => {
    setTesting(true);
    setTestError(null);
    setTestReport(null);
    try {
      const report = await api.testIsolated({
        executablePath: executablePath.trim(),
        baseArgs: linesToList(launchArgsText),
        argsTemplate: linesToList(argsTemplateText),
        envTemplate: linesToEnv(envTemplateText),
        env: linesToEnv(envText),
        processNames: linesToList(processNamesText),
      });
      setTestReport(report);
    } catch (err) {
      const e = normalizeError(err);
      setTestError(e.details ? `${e.message} (${e.details})` : e.message);
    } finally {
      setTesting(false);
    }
  };

  const submit = async () => {
    if (submitting || !step3Valid || !step2Valid || !step1Valid) return;
    setSubmitting(true);
    const input: WizardCompleteInput = {
      targetName: targetName.trim(),
      executablePath: executablePath.trim(),
      launchArgs: linesToList(launchArgsText),
      statePaths: statePaths.map((sp) => statePathToInput({ ...sp, path: sp.path.trim(), label: sp.label.trim() })),
      mode: selectedMode,
      processNames: linesToList(processNamesText),
      processTerms: linesToList(processTermsText),
      includes: linesToList(includesText),
      excludes: linesToList(excludesText),
      env: linesToEnv(envText),
      isolated: {
        allowParallel: isolatedParallel,
        argsTemplate: linesToList(argsTemplateText),
        envTemplate: linesToEnv(envTemplateText),
      },
      closeTimeoutMs: 8000,
      lockTimeoutMs: 6000,
      autoKill: false,
      relaunchAfterSwap: true,
      captureCurrentState,
      profileAlias: profileAlias.trim(),
      profileIdentifier: profileIdentifier.trim(),
      profileTag: profileTag.trim(),
      profileColor,
      profileNotes,
    };
    const result = await startPipeline(
      "Concluir configuração inicial",
      (forceKill) => api.completeWizard(input, forceKill),
      (snapshot) => {
        applySnapshot(snapshot);
        onFinished?.();
      },
    );
    if (!result) setSubmitting(false);
  };

  const outerClass =
    mode === "onboarding"
      ? "flex h-screen items-start justify-center overflow-y-auto px-4 py-8"
      : "fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/75 px-4 py-8 backdrop-blur-sm";

  const selectedModeInfo = MODE_INFO.find((m) => m.id === selectedMode) ?? MODE_INFO[0];

  return (
    <div className={outerClass}>
      <div className="w-full max-w-4xl animate-fade-up overflow-hidden rounded-2xl border border-ink-700 bg-ink-850 shadow-panel">
        <div className="border-b border-ink-700/70 bg-gradient-to-r from-ink-900 via-ink-850 to-ink-900 px-6 py-5">
          <div className="flex items-start justify-between gap-4">
            <div className="flex items-center gap-3">
              <div className="flex h-11 w-11 items-center justify-center rounded-xl border border-signal-amber/40 bg-signal-amber/10 text-signal-amber shadow-glow">
                <ShieldCheck className="h-5 w-5" />
              </div>
              <div>
                <h1 className="text-lg font-bold tracking-tight text-slate-100">
                  {mode === "onboarding" ? "Configurar WorkBuddy Harness" : "Adicionar novo alvo"}
                </h1>
                <p className="text-xs text-slate-400">
                  Assistente em 3 passos · tudo o que é detetado fica editável nas Definições.
                </p>
              </div>
            </div>
            {mode === "new-target" && onCancel ? (
              <button type="button" className="btn-ghost btn-xs" onClick={onCancel} disabled={submitting}>
                Cancelar
              </button>
            ) : null}
          </div>

          <ol className="mt-5 flex items-center gap-2">
            {STEPS.map((s, idx) => {
              const done = step > s.n;
              const active = step === s.n;
              return (
                <li key={s.n} className="flex min-w-0 flex-1 items-center gap-2">
                  <div
                    className={cls(
                      "flex h-7 w-7 shrink-0 items-center justify-center rounded-full border text-xs font-bold",
                      active
                        ? "border-signal-amber bg-signal-amber/15 text-signal-amber"
                        : done
                          ? "border-signal-green/60 bg-signal-green/10 text-signal-green"
                          : "border-ink-600 bg-ink-900 text-slate-500",
                    )}
                  >
                    {done ? <Check className="h-3.5 w-3.5" /> : s.n}
                  </div>
                  <div className="min-w-0">
                    <p className={cls("truncate text-xs font-semibold", active ? "text-slate-100" : "text-slate-400")}>
                      {s.title}
                    </p>
                    <p className="hidden truncate text-[10px] text-slate-500 sm:block">{s.hint}</p>
                  </div>
                  {idx < STEPS.length - 1 ? (
                    <div className={cls("mx-1 h-px flex-1", done ? "bg-signal-green/40" : "bg-ink-700")} />
                  ) : null}
                </li>
              );
            })}
          </ol>
        </div>

        <div className="px-6 py-5">
          {step === 1 ? (
            <div className="flex flex-col gap-4">
              <Notice tone="info" icon={<Info className="h-4 w-4" />}>
                O WorkBuddy Harness não assume caminhos, nomes de executáveis nem argumentos fixos. A deteção
                abaixo é apenas uma ajuda: confirme ou corrija sempre o executável e as pastas.
              </Notice>

              <div className="panel-soft p-4">
                <p className="section-title mb-3">1 · Procurar a instalação</p>
                <div className="flex flex-wrap gap-2">
                  <input
                    className="input min-w-[220px] flex-1"
                    value={termsInput}
                    onChange={(e) => setTermsInput(e.target.value)}
                    placeholder="Termos de pesquisa separados por vírgula (ex.: workbuddy, tencent)"
                  />
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => void runDetection()}
                    disabled={detecting}
                  >
                    <RefreshCw className={cls("h-4 w-4", detecting && "animate-spin")} />
                    {detecting ? "A procurar…" : "Procurar instalação"}
                  </button>
                </div>
                {detectionError ? (
                  <p className="mt-2 text-xs text-signal-red">Falha na deteção: {detectionError}</p>
                ) : null}

                {detection ? (
                  <div className="mt-3 grid gap-3 lg:grid-cols-2">
                    <div>
                      <p className="mb-1.5 text-xs font-semibold text-slate-300">
                        Executáveis candidatos ({detection.executables.length})
                      </p>
                      {detection.executables.length === 0 ? (
                        <p className="rounded-lg border border-dashed border-ink-600 px-3 py-3 text-xs text-slate-500">
                          Nenhum executável encontrado com estes termos. Selecione o caminho manualmente abaixo.
                        </p>
                      ) : (
                        <ul className="max-h-56 space-y-1.5 overflow-y-auto pr-1">
                          {detection.executables.map((e) => {
                            const selected = executablePath.trim().toLowerCase() === e.path.toLowerCase();
                            return (
                              <li key={e.path}>
                                <button
                                  type="button"
                                  onClick={() => setExecutablePath(e.path)}
                                  className={cls(
                                    "w-full rounded-lg border px-3 py-2 text-left transition",
                                    selected
                                      ? "border-signal-amber/60 bg-signal-amber/[0.07]"
                                      : "border-ink-700 bg-ink-900/50 hover:border-ink-500",
                                  )}
                                >
                                  <div className="flex items-center justify-between gap-2">
                                    <span className="truncate text-xs font-semibold text-slate-100">{e.name}</span>
                                    <span className="badge-neutral shrink-0">{e.source}</span>
                                  </div>
                                  <p className="mt-0.5 truncate font-mono text-[10px] text-slate-400" title={e.path}>
                                    {e.path}
                                  </p>
                                  <p className="mt-0.5 text-[10px] text-slate-500">
                                    {formatBytes(e.sizeBytes)}
                                    {e.modifiedMs ? ` · modificado ${formatDateTime(e.modifiedMs)}` : ""}
                                  </p>
                                </button>
                              </li>
                            );
                          })}
                        </ul>
                      )}
                    </div>
                    <div className="flex flex-col gap-3">
                      <div>
                        <p className="mb-1.5 text-xs font-semibold text-slate-300">
                          Processos do cliente em execução ({detection.processes.length})
                        </p>
                        {detection.processes.length === 0 ? (
                          <p className="rounded-lg border border-dashed border-ink-600 px-3 py-2 text-xs text-slate-500">
                            Nenhum processo correspondente neste momento.
                          </p>
                        ) : (
                          <ul className="max-h-28 space-y-1 overflow-y-auto pr-1">
                            {detection.processes.map((p) => (
                              <li
                                key={p.pid}
                                className="flex items-center gap-2 rounded-md border border-ink-700/70 bg-ink-900/40 px-2.5 py-1.5 text-[11px]"
                              >
                                <span className="font-mono text-slate-500">PID {p.pid}</span>
                                <span className="truncate font-semibold text-slate-200">{p.name}</span>
                                <span className="truncate font-mono text-[10px] text-slate-500" title={p.exePath ?? p.cmd}>
                                  {p.exePath ?? p.cmd}
                                </span>
                              </li>
                            ))}
                          </ul>
                        )}
                      </div>
                      {detection.notes.length > 0 ? (
                        <div>
                          <p className="mb-1 text-xs font-semibold text-slate-300">Notas da deteção</p>
                          <ul className="space-y-1 text-[11px] leading-relaxed text-slate-400">
                            {detection.notes.slice(0, 6).map((n, i) => (
                              <li key={i} className="flex gap-1.5">
                                <span className="text-signal-cyan">•</span>
                                <span>{n}</span>
                              </li>
                            ))}
                          </ul>
                        </div>
                      ) : null}
                    </div>
                  </div>
                ) : null}
              </div>

              <div className="grid gap-4 sm:grid-cols-2">
                <div className="sm:col-span-2">
                  <label className="label" htmlFor="wz-exe">
                    Executável do WorkBuddy *
                  </label>
                  <div className="flex gap-2">
                    <input
                      id="wz-exe"
                      className="input-mono flex-1"
                      value={executablePath}
                      onChange={(e) => setExecutablePath(e.target.value)}
                      placeholder="Caminho completo para o executável do cliente"
                    />
                    <button type="button" className="btn-secondary shrink-0" onClick={() => void browseExecutable()}>
                      <FolderOpen className="h-4 w-4" />
                      Escolher…
                    </button>
                  </div>
                  <p className="hint mt-1">
                    Pode escolher um candidato acima ou apontar manualmente para o executável real.
                  </p>
                </div>
                <div>
                  <label className="label" htmlFor="wz-name">
                    Nome do alvo *
                  </label>
                  <input
                    id="wz-name"
                    className="input"
                    value={targetName}
                    onChange={(e) => setTargetName(e.target.value)}
                    placeholder="Ex.: WorkBuddy"
                  />
                </div>
                <div>
                  <label className="label" htmlFor="wz-args">
                    Argumentos de lançamento (um por linha, opcional)
                  </label>
                  <textarea
                    id="wz-args"
                    className="input-mono min-h-[42px] resize-y"
                    value={launchArgsText}
                    onChange={(e) => setLaunchArgsText(e.target.value)}
                    placeholder="Argumentos fixos passados ao executável"
                  />
                </div>
              </div>

              <details className="rounded-xl border border-ink-700/70 bg-ink-900/40 px-4 py-3">
                <summary className="cursor-pointer text-xs font-semibold text-slate-300">
                  Opções avançadas de deteção de processos
                </summary>
                <div className="mt-3 grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="label" htmlFor="wz-pnames">
                      Nomes de processo (um por linha)
                    </label>
                    <textarea
                      id="wz-pnames"
                      className="input-mono min-h-[64px] resize-y"
                      value={processNamesText}
                      onChange={(e) => setProcessNamesText(e.target.value)}
                      placeholder="Ex.: WorkBuddy.exe (se vazio, é usado o nome do executável)"
                    />
                  </div>
                  <div>
                    <label className="label" htmlFor="wz-pterms">
                      Termos de processo (um por linha)
                    </label>
                    <textarea
                      id="wz-pterms"
                      className="input-mono min-h-[64px] resize-y"
                      value={processTermsText}
                      onChange={(e) => setProcessTermsText(e.target.value)}
                      placeholder="Substrings para reconhecer processos do cliente"
                    />
                  </div>
                </div>
              </details>
            </div>
          ) : null}

          {step === 2 ? (
            <div className="flex flex-col gap-4">
              <div className="panel-soft p-4">
                <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                  <p className="section-title">1 · Pastas de estado do WorkBuddy</p>
                  <button
                    type="button"
                    className="btn-secondary btn-xs"
                    onClick={() => void loadStateFolders()}
                    disabled={loadingCandidates}
                  >
                    <Search className={cls("h-3.5 w-3.5", loadingCandidates && "animate-pulse")} />
                    {loadingCandidates ? "A procurar…" : "Procurar pastas de estado"}
                  </button>
                </div>
                <p className="hint mb-3">
                  São as pastas ou ficheiros onde o cliente guarda a sessão (perfil, cookies, tokens, definições).
                  Pode adicionar várias pastas ou ficheiros individuais.
                </p>

                {candidatesError ? (
                  <p className="mb-2 text-xs text-signal-red">Falha na procura: {candidatesError}</p>
                ) : null}
                {candidatesLoaded ? (
                  candidates.length === 0 ? (
                    <p className="mb-3 rounded-lg border border-dashed border-ink-600 px-3 py-2.5 text-xs text-slate-500">
                      Nenhuma pasta candidata encontrada. Adicione o caminho manualmente abaixo.
                    </p>
                  ) : (
                    <ul className="mb-3 grid max-h-48 gap-1.5 overflow-y-auto pr-1 sm:grid-cols-2">
                      {candidates.map((c) => {
                        const already = statePaths.some(
                          (sp) => sp.path.toLowerCase() === c.path.toLowerCase(),
                        );
                        return (
                          <li key={c.path}>
                            <button
                              type="button"
                              disabled={already}
                              onClick={() => addCandidate(c)}
                              className={cls(
                                "w-full rounded-lg border px-3 py-2 text-left transition",
                                already
                                  ? "cursor-default border-signal-green/40 bg-signal-green/[0.06]"
                                  : "border-ink-700 bg-ink-900/50 hover:border-signal-cyan/50",
                              )}
                              title={already ? "Já adicionada" : "Adicionar esta pasta"}
                            >
                              <div className="flex items-center justify-between gap-2">
                                <span className="truncate text-xs font-semibold text-slate-100">{c.name}</span>
                                <span className="shrink-0 text-[10px] text-slate-400">{formatBytes(c.sizeBytes)}</span>
                              </div>
                              <p className="mt-0.5 truncate font-mono text-[10px] text-slate-500" title={c.path}>
                                {c.path}
                              </p>
                              <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-[10px] text-slate-500">
                                <span>{already ? "Adicionada" : "Clique para adicionar"}</span>
                                {c.simulated ? <span className="badge-amber">pasta de teste</span> : null}
                                {c.modifiedMs ? <span>· {formatDateTime(c.modifiedMs)}</span> : null}
                              </div>
                            </button>
                          </li>
                        );
                      })}
                    </ul>
                  )
                ) : null}

                <div className="flex flex-col gap-2">
                  {statePaths.length === 0 ? (
                    <p className="rounded-lg border border-dashed border-ink-600 px-3 py-3 text-xs text-slate-500">
                      Ainda sem pastas de estado. Adicione as pastas onde o WorkBuddy guarda os dados de sessão.
                    </p>
                  ) : (
                    statePaths.map((sp, idx) => (
                      <div
                        key={idx}
                        className="grid gap-2 rounded-lg border border-ink-700/70 bg-ink-900/50 p-2.5 sm:grid-cols-[140px_92px_1fr_auto]"
                      >
                        <input
                          className="input !py-1.5 !text-xs"
                          value={sp.label}
                          onChange={(e) => updateStatePath(idx, { label: e.target.value })}
                          placeholder="Etiqueta"
                          aria-label="Etiqueta da pasta de estado"
                        />
                        <select
                          className="input !py-1.5 !text-xs"
                          value={sp.kind}
                          onChange={(e) => updateStatePath(idx, { kind: e.target.value as PathKind })}
                          aria-label="Tipo de caminho"
                        >
                          <option value="dir">Pasta</option>
                          <option value="file">Ficheiro</option>
                        </select>
                        <input
                          className="input-mono !py-1.5"
                          value={sp.path}
                          onChange={(e) => updateStatePath(idx, { path: e.target.value })}
                          placeholder="Caminho completo"
                          aria-label="Caminho da pasta de estado"
                        />
                        <div className="flex items-center gap-1">
                          <button
                            type="button"
                            className="btn-ghost btn-xs"
                            onClick={() => void browseStatePath(idx)}
                            title={sp.kind === "dir" ? "Escolher pasta" : "Escolher ficheiro"}
                            aria-label="Escolher caminho"
                          >
                            {sp.kind === "dir" ? (
                              <FolderOpen className="h-3.5 w-3.5" />
                            ) : (
                              <File className="h-3.5 w-3.5" />
                            )}
                          </button>
                          <button
                            type="button"
                            className="btn-ghost btn-xs text-signal-red/80 hover:bg-signal-red/10 hover:text-signal-red"
                            onClick={() => removeStatePath(idx)}
                            title="Remover"
                            aria-label="Remover caminho"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      </div>
                    ))
                  )}
                  <div className="flex flex-wrap gap-2">
                    <button type="button" className="btn-secondary btn-xs" onClick={() => addStatePath("dir")}>
                      <Plus className="h-3.5 w-3.5" /> Adicionar pasta
                    </button>
                    <button type="button" className="btn-secondary btn-xs" onClick={() => addStatePath("file")}>
                      <Plus className="h-3.5 w-3.5" /> Adicionar ficheiro
                    </button>
                  </div>
                </div>
              </div>

              <div className="panel-soft p-4">
                <p className="section-title mb-3">2 · Modo de troca de contas</p>
                <div className="grid gap-3 lg:grid-cols-3">
                  {MODE_INFO.map((m) => {
                    const Icon = m.icon;
                    const active = selectedMode === m.id;
                    return (
                      <button
                        key={m.id}
                        type="button"
                        onClick={() => setSelectedMode(m.id)}
                        className={cls("radio-card text-left", active && "radio-card-active")}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className={cls("flex items-center gap-2 text-sm font-bold text-slate-100")}>
                            <Icon className={cls("h-4 w-4", m.accent)} />
                            {m.title}
                          </span>
                          <span
                            className={cls(
                              "h-4 w-4 shrink-0 rounded-full border-2",
                              active ? "border-signal-amber bg-signal-amber" : "border-ink-500",
                            )}
                          />
                        </div>
                        <span className="mt-1.5 inline-block rounded-full border border-ink-600 bg-ink-900/70 px-2 py-0.5 text-[10px] font-semibold text-slate-400">
                          {m.tag}
                        </span>
                        <p className="mt-2 text-[11px] leading-relaxed text-slate-400">{m.description}</p>
                        <ul className="mt-2 space-y-1">
                          {m.bullets.map((b, i) => (
                            <li key={i} className="flex gap-1.5 text-[10px] leading-relaxed text-slate-500">
                              <span className={m.accent}>•</span>
                              <span>{b}</span>
                            </li>
                          ))}
                        </ul>
                      </button>
                    );
                  })}
                </div>

                {selectedModeInfo.id === "isolated" ? (
                  <div className="mt-4 rounded-xl border border-signal-cyan/25 bg-signal-cyan/[0.04] p-3.5">
                    <p className="text-xs font-semibold text-slate-100">Configuração do modo Isolado</p>
                    <p className="hint mt-1">
                      O cliente tem de aceitar pelo menos um argumento ou variável de ambiente com o marcador{" "}
                      <span className="font-mono text-signal-cyan">{"{profile_dir}"}</span>. Marcadores
                      disponíveis: <span className="font-mono">{"{profile_dir}"}</span>,{" "}
                      <span className="font-mono">{"{profile_data}"}</span>, <span className="font-mono">{"{vault}"}</span>,{" "}
                      <span className="font-mono">{"{profile_id}"}</span>, <span className="font-mono">{"{profile_alias}"}</span>,{" "}
                      <span className="font-mono">{"{target_name}"}</span>.
                    </p>
                    <div className="mt-3 grid gap-3 sm:grid-cols-2">
                      <div>
                        <label className="label" htmlFor="wz-args-tpl">
                          Argumentos template (um por linha)
                        </label>
                        <textarea
                          id="wz-args-tpl"
                          className="input-mono min-h-[72px] resize-y"
                          value={argsTemplateText}
                          onChange={(e) => setArgsTemplateText(e.target.value)}
                          placeholder="--user-data-dir={profile_dir}"
                        />
                      </div>
                      <div>
                        <label className="label" htmlFor="wz-env-tpl">
                          Variáveis de ambiente template (KEY=VALOR)
                        </label>
                        <textarea
                          id="wz-env-tpl"
                          className="input-mono min-h-[72px] resize-y"
                          value={envTemplateText}
                          onChange={(e) => setEnvTemplateText(e.target.value)}
                          placeholder="WORKBUDDY_DATA_DIR={profile_dir}"
                        />
                        <p className="hint mt-1">
                          Os argumentos fixos de lançamento (passo 1) são mantidos à frente destes templates.
                        </p>
                      </div>
                    </div>
                    <label className="check-row mt-2 px-0">
                      <input
                        type="checkbox"
                        className="mt-0.5 h-4 w-4 accent-sky-400"
                        checked={isolatedParallel}
                        onChange={(e) => setIsolatedParallel(e.target.checked)}
                      />
                      <span>
                        <span className="font-semibold text-slate-100">Permitir lançamento em paralelo</span>
                        <span className="block text-xs text-slate-400">
                          Habilita "Lançar em paralelo" para abrir várias contas ao mesmo tempo, cada uma na sua
                          pasta.
                        </span>
                      </span>
                    </label>
                    <div className="mt-3 flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        className="btn-secondary btn-xs"
                        onClick={() => void runIsolatedTest()}
                        disabled={testing || executablePath.trim().length === 0}
                      >
                        <Play className="h-3.5 w-3.5" />
                        {testing ? "A testar isolamento…" : "Testar modo Isolado"}
                      </button>
                      <span className="text-[11px] text-slate-500">
                        Lança o cliente com os templates numa pasta temporária e verifica se cria dados isolados.
                      </span>
                    </div>
                    {testError ? (
                      <div className="mt-2 rounded-lg border border-signal-red/35 bg-signal-red/[0.08] px-3 py-2 text-xs text-red-100">
                        {testError}
                      </div>
                    ) : null}
                    {testReport ? (
                      <div
                        className={cls(
                          "mt-2 rounded-lg border px-3 py-2.5 text-xs leading-relaxed",
                          testReport.success
                            ? "border-signal-green/35 bg-signal-green/[0.07] text-emerald-100"
                            : "border-signal-amber/35 bg-signal-amber/[0.07] text-amber-100",
                        )}
                      >
                        <div className="flex items-center gap-2 font-semibold">
                          {testReport.success ? (
                            <CheckCircle2 className="h-4 w-4 text-signal-green" />
                          ) : (
                            <AlertTriangle className="h-4 w-4 text-signal-amber" />
                          )}
                          {testReport.success ? "Teste de isolamento bem-sucedido" : "Teste sem sucesso"}
                        </div>
                        <p className="mt-1">{testReport.message}</p>
                        <p className="mt-1 font-mono text-[10px] opacity-80">
                          {testReport.elapsedMs} ms · {testReport.filesCreated} ficheiro(s) ·{" "}
                          {formatBytes(testReport.bytesCreated)}
                          {testReport.pid ? ` · PID ${testReport.pid}` : ""}
                        </p>
                      </div>
                    ) : null}
                  </div>
                ) : null}

                {selectedMode === "junction" ? (
                  <Notice tone="warning" className="mt-4" icon={<GitBranch className="h-4 w-4" />} title="Ativação posterior nas Definições">
                    Ao concluir, o alvo fica em modo Junction mas <span className="font-semibold">inativo</span>.
                    As operações ficam bloqueadas até executar "Ativar modo Junction" nas Definições, que verifica
                    os pré-requisitos, fecha o cliente, guarda a conta ativa e cria uma cópia de segurança das
                    pastas originais antes de as substituir por ligações. Pode desfazer a qualquer momento com
                    "Desfazer Junction e restaurar pasta original".
                  </Notice>
                ) : null}
              </div>

              <details className="rounded-xl border border-ink-700/70 bg-ink-900/40 px-4 py-3">
                <summary className="cursor-pointer text-xs font-semibold text-slate-300">
                  Filtros de ficheiros e variáveis de ambiente (opcional)
                </summary>
                <p className="hint mt-2">
                  Os filtros decidem o que entra no snapshot e o que fica de fora (por omissão: cache, logs e
                  temporários). Cada linha é um padrão; os nomes sem barra aplicam-se a qualquer pasta.
                </p>
                <div className="mt-3 grid gap-3 sm:grid-cols-2">
                  <div>
                    <label className="label" htmlFor="wz-inc">
                      Incluir (um padrão por linha; vazio = tudo)
                    </label>
                    <textarea
                      id="wz-inc"
                      className="input-mono min-h-[96px] resize-y"
                      value={includesText}
                      onChange={(e) => setIncludesText(e.target.value)}
                      placeholder="Ex.: Cookies&#10;Local Storage&#10;auth*"
                    />
                  </div>
                  <div>
                    <label className="label" htmlFor="wz-exc">
                      Excluir (um padrão por linha)
                    </label>
                    <textarea
                      id="wz-exc"
                      className="input-mono min-h-[96px] resize-y"
                      value={excludesText}
                      onChange={(e) => setExcludesText(e.target.value)}
                    />
                  </div>
                  <div className="sm:col-span-2">
                    <label className="label" htmlFor="wz-env">
                      Variáveis de ambiente fixas para lançar o cliente (KEY=VALOR por linha)
                    </label>
                    <textarea
                      id="wz-env"
                      className="input-mono min-h-[56px] resize-y"
                      value={envText}
                      onChange={(e) => setEnvText(e.target.value)}
                      placeholder="NOME=valor"
                    />
                  </div>
                </div>
              </details>

              {isolatedProblem ? (
                <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
                  {isolatedProblem}
                </Notice>
              ) : null}
              {statePaths.length > 0 && hasEmptyPaths ? (
                <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
                  Preencha o caminho de todas as pastas/ficheiros de estado.
                </Notice>
              ) : null}
            </div>
          ) : null}

          {step === 3 ? (
            <div className="flex flex-col gap-4">
              <div className="panel-soft p-4">
                <p className="section-title mb-3">1 · Estado inicial desta conta</p>
                <div className="grid gap-3 sm:grid-cols-2">
                  <button
                    type="button"
                    className={cls("radio-card text-left", captureCurrentState && "radio-card-active")}
                    onClick={() => setCaptureCurrentState(true)}
                  >
                    <div className="flex items-center gap-2">
                      <Camera className="h-4 w-4 text-signal-amber" />
                      <span className="text-sm font-bold text-slate-100">Capturar sessão atual</span>
                    </div>
                    <p className="mt-1.5 text-[11px] leading-relaxed text-slate-400">
                      Fecha o cliente (se necessário), captura o estado real que está nas pastas de estado
                      configuradas e guarda-o como snapshot desta conta. Use se o WorkBuddy já tem sessão iniciada.
                    </p>
                  </button>
                  <button
                    type="button"
                    className={cls("radio-card text-left", !captureCurrentState && "radio-card-active")}
                    onClick={() => setCaptureCurrentState(false)}
                  >
                    <div className="flex items-center gap-2">
                      <Eraser className="h-4 w-4 text-signal-cyan" />
                      <span className="text-sm font-bold text-slate-100">Conta limpa / login</span>
                    </div>
                    <p className="mt-1.5 text-[11px] leading-relaxed text-slate-400">
                      Cria a conta vazia e marcada como "por autenticar". Depois de iniciar sessão no cliente,
                      use "Sync / Capturar" para guardar a sessão. Não toca no estado atual do cliente.
                    </p>
                  </button>
                </div>
                {captureCurrentState ? (
                  <p className="hint mt-2">
                    A captura exige que existam ficheiros geridos nas pastas de estado (respeitando os filtros).
                    Se o cliente ainda não tiver sessão, escolha "Conta limpa / login".
                  </p>
                ) : null}
              </div>

              <div className="panel-soft p-4">
                <p className="section-title mb-3">2 · Identidade da conta</p>
                <div className="grid gap-4 sm:grid-cols-2">
                  <div>
                    <label className="label" htmlFor="wz-palias">
                      Alias *
                    </label>
                    <input
                      id="wz-palias"
                      className="input"
                      value={profileAlias}
                      onChange={(e) => setProfileAlias(e.target.value)}
                      placeholder="Ex.: Conta principal"
                    />
                  </div>
                  <div>
                    <label className="label" htmlFor="wz-pident">
                      Identificador / e-mail
                    </label>
                    <input
                      id="wz-pident"
                      className="input"
                      value={profileIdentifier}
                      onChange={(e) => setProfileIdentifier(e.target.value)}
                      placeholder="Opcional"
                    />
                  </div>
                  <div>
                    <label className="label" htmlFor="wz-ptag">
                      Tag
                    </label>
                    <input
                      id="wz-ptag"
                      className="input"
                      value={profileTag}
                      onChange={(e) => setProfileTag(e.target.value)}
                      placeholder="Ex.: trabalho"
                    />
                  </div>
                  <div>
                    <span className="label">Cor</span>
                    <div className="flex flex-wrap items-center gap-2">
                      {PROFILE_COLORS.map((c) => (
                        <button
                          key={c}
                          type="button"
                          className={cls(
                            "h-7 w-7 rounded-full border-2 transition",
                            profileColor.toLowerCase() === c.toLowerCase()
                              ? "scale-110 border-white shadow-glow"
                              : "border-transparent hover:scale-105",
                          )}
                          style={{ backgroundColor: c }}
                          onClick={() => setProfileColor(c)}
                          title={c}
                          aria-label={`Selecionar cor ${c}`}
                        />
                      ))}
                    </div>
                  </div>
                  <div className="sm:col-span-2">
                    <label className="label" htmlFor="wz-pnotes">
                      Notas
                    </label>
                    <textarea
                      id="wz-pnotes"
                      className="input min-h-[56px] resize-y"
                      value={profileNotes}
                      onChange={(e) => setProfileNotes(e.target.value)}
                      placeholder="Opcional"
                    />
                  </div>
                </div>
              </div>

              <div className="panel-soft p-4">
                <p className="section-title mb-2">3 · Resumo</p>
                <dl className="grid gap-x-4 gap-y-1.5 text-xs sm:grid-cols-[160px_1fr]">
                  <dt className="text-slate-500">Alvo</dt>
                  <dd className="text-slate-200">{targetName.trim() || "—"}</dd>
                  <dt className="text-slate-500">Executável</dt>
                  <dd className="break-all font-mono text-[11px] text-slate-300">{executablePath.trim() || "—"}</dd>
                  <dt className="text-slate-500">Modo</dt>
                  <dd className="text-slate-200">{selectedModeInfo.title}</dd>
                  <dt className="text-slate-500">Pastas / ficheiros</dt>
                  <dd className="text-slate-200">{statePaths.length} caminho(s)</dd>
                  {selectedMode === "isolated" ? (
                    <>
                      <dt className="text-slate-500">Templates</dt>
                      <dd className="text-slate-200">
                        {linesToList(argsTemplateText).length} argumento(s), {linesToEnv(envTemplateText).length}{" "}
                        variável(is) · paralelo {isolatedParallel ? "ativo" : "desativado"}
                      </dd>
                    </>
                  ) : null}
                  <dt className="text-slate-500">Conta inicial</dt>
                  <dd className="text-slate-200">
                    {profileAlias.trim() || "—"} ·{" "}
                    {captureCurrentState ? "capturar sessão atual" : "conta limpa / login"}
                  </dd>
                  <dt className="text-slate-500">Cofre</dt>
                  <dd className="break-all font-mono text-[11px] text-slate-300">{vaultPath || "—"}</dd>
                </dl>
                {selectedMode === "junction" ? (
                  <Notice tone="warning" className="mt-3" icon={<GitBranch className="h-4 w-4" />}>
                    A Junction ficará inativa até ser ativada nas Definições.
                  </Notice>
                ) : null}
                {selectedMode === "snapshot_swap" && captureCurrentState ? (
                  <Notice tone="info" className="mt-3" icon={<HardDrive className="h-4 w-4" />}>
                    A captura inicial fecha o cliente se estiver aberto, cria o snapshot e relança-o se estava em
                    execução.
                  </Notice>
                ) : null}
              </div>

              {vaultLocked ? (
                <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
                  O cofre está bloqueado. Desbloqueie-o antes de concluir a configuração.
                </Notice>
              ) : null}
            </div>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-ink-700/70 bg-ink-900/50 px-6 py-4">
          <div>
            {step > 1 ? (
              <button type="button" className="btn-secondary" onClick={() => setStep((s) => (s - 1) as 1 | 2 | 3)} disabled={submitting}>
                <ArrowLeft className="h-4 w-4" />
                Anterior
              </button>
            ) : null}
          </div>
          <div className="flex items-center gap-2">
            {step < 3 ? (
              <button
                type="button"
                className="btn-primary"
                disabled={step === 1 ? !step1Valid : !step2Valid}
                onClick={() => {
                  if (step === 1 && step1Valid) setStep(2);
                  if (step === 2 && step2Valid) setStep(3);
                }}
              >
                Seguinte
                <ArrowRight className="h-4 w-4" />
              </button>
            ) : (
              <button
                type="button"
                className="btn-primary"
                disabled={!step3Valid || submitting || !step1Valid || !step2Valid}
                onClick={() => void submit()}
              >
                <Rocket className="h-4 w-4" />
                {submitting
                  ? "A concluir…"
                  : captureCurrentState
                    ? "Concluir e capturar sessão"
                    : "Concluir configuração"}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
