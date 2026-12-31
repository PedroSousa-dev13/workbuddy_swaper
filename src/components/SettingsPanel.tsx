import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Database,
  Filter,
  FolderOpen,
  GitBranch,
  Info,
  KeyRound,
  Layers,
  Lock,
  Play,
  Plus,
  RefreshCw,
  Save,
  Settings,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  Unlock,
  UserCog,
  XCircle,
} from "lucide-react";
import { api, pickExecutable, pickFile, pickFolder } from "../api";
import {
  cls,
  envToLines,
  formatBytes,
  formatDateTime,
  linesToEnv,
  linesToList,
  listToCommas,
  listToLines,
  normalizeError,
  statePathToInput,
} from "../lib/format";
import { useApp } from "../store";
import {
  DEFAULT_SHORTCUT,
  swapModeLabel,
  type AppSnapshot,
  type FilterStats,
  type IsolatedTestReport,
  type JunctionPreflightReport,
  type PathKind,
  type StatePath,
  type SwapMode,
  type TargetConfig,
  type TargetUpdateInput,
} from "../types";
import { Modal, Notice, Spinner } from "./ui";
import { Wizard } from "./Wizard";

interface SettingsPanelProps {
  snapshot: AppSnapshot;
}

export function SettingsPanel({ snapshot }: SettingsPanelProps) {
  const runSimple = useApp((s) => s.runSimple);
  const config = snapshot.config;
  const activeTarget = config.targets.find((t) => t.id === config.activeTargetId) ?? config.targets[0] ?? null;
  const [showWizard, setShowWizard] = useState(false);

  const switchTarget = async (id: string) => {
    if (id === config.activeTargetId) return;
    await runSimple(() => api.setActiveTarget(id), { successMessage: "Alvo ativo alterado." });
  };

  return (
    <div className="flex flex-col gap-5 pb-8">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="flex items-center gap-2 text-base font-bold text-slate-100">
            <Settings className="h-4 w-4 text-signal-amber" />
            Definições
          </h2>
          <p className="mt-0.5 text-xs text-slate-400">
            Tudo o que o Harness usa para orquestrar o WorkBuddy é configurável aqui. Nada é assumido nem fixo.
          </p>
        </div>
        <button type="button" className="btn-secondary btn-xs" onClick={() => setShowWizard(true)}>
          <Plus className="h-3.5 w-3.5" />
          Adicionar novo alvo (assistente)
        </button>
      </div>

      {config.targets.length > 1 ? (
        <div className="panel-soft flex flex-wrap items-center gap-2 px-4 py-3">
          <span className="label !mb-0 mr-1">Alvos configurados</span>
          {config.targets.map((t) => (
            <button
              key={t.id}
              type="button"
              className={cls(
                "badge cursor-pointer px-2.5 py-1",
                t.id === config.activeTargetId ? "badge-amber" : "badge-neutral hover:border-ink-500",
              )}
              onClick={() => void switchTarget(t.id)}
            >
              {t.name}
              {t.id === config.activeTargetId ? " · ativo" : ""}
            </button>
          ))}
        </div>
      ) : null}

      {activeTarget ? (
        <TargetEditor key={activeTarget.id} snapshot={snapshot} target={activeTarget} />
      ) : (
        <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
          Nenhum alvo configurado. Use o assistente para adicionar um.
        </Notice>
      )}

      <GlobalSettingsForm snapshot={snapshot} />
      <VaultSection snapshot={snapshot} />

      <section className="panel px-5 py-4">
        <p className="section-title mb-3 flex items-center gap-2">
          <Info className="h-4 w-4 text-signal-cyan" />
          Limitações conhecidas e privacidade
        </p>
        <ul className="grid gap-2 text-xs leading-relaxed text-slate-400 md:grid-cols-2">
          <li className="flex gap-2">
            <span className="text-signal-cyan">•</span>
            <span>
              <span className="font-semibold text-slate-200">Zero telemetria.</span> Toda a configuração,
              snapshots, histórico e credenciais ficam apenas neste computador. Nada é enviado para a rede.
            </span>
          </li>
          <li className="flex gap-2">
            <span className="text-signal-cyan">•</span>
            <span>
              <span className="font-semibold text-slate-200">Sem contornos.</span> O Harness não resolve CAPTCHA,
              não contorna MFA, limites de tentativas nem mecanismos anti-alteração do cliente.
            </span>
          </li>
          <li className="flex gap-2">
            <span className="text-signal-cyan">•</span>
            <span>
              <span className="font-semibold text-slate-200">Cofre de Credenciais do Windows.</span> A integração
              com o Cofre de Credenciais e a proteção DPAPI só existem no Windows; noutras plataformas as
              credenciais do SO não são geridas.
            </span>
          </li>
          <li className="flex gap-2">
            <span className="text-signal-cyan">•</span>
            <span>
              <span className="font-semibold text-slate-200">Junction fora do Windows.</span> Em macOS/Linux são
              usadas ligações simbólicas; podem exigir permissões adicionais e o comportamento varia com o sistema
              de ficheiros.
            </span>
          </li>
        </ul>
      </section>

      {showWizard ? (
        <Wizard mode="new-target" onCancel={() => setShowWizard(false)} onFinished={() => setShowWizard(false)} />
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Editor do alvo ativo
// ---------------------------------------------------------------------------

interface TargetEditorProps {
  snapshot: AppSnapshot;
  target: TargetConfig;
}

function commaLinesToList(text: string): string[] {
  // Aceita uma lista por linhas ou separada por vírgulas (para processos e termos).
  return text
    .split(/[\n,]/)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

function TargetEditor({ snapshot, target }: TargetEditorProps) {
  const runSimple = useApp((s) => s.runSimple);
  const busy = (useApp((s) => s.runtime) ?? snapshot.runtime).busy !== null;

  const [name, setName] = useState(target.name);
  const [executablePath, setExecutablePath] = useState(target.executablePath);
  const [launchArgsText, setLaunchArgsText] = useState(listToLines(target.launchArgs));
  const [statePaths, setStatePaths] = useState<StatePath[]>(target.statePaths.map(statePathToInput));
  const [mode, setMode] = useState<SwapMode>(target.mode);
  const [processNamesText, setProcessNamesText] = useState(listToCommas(target.processNames));
  const [processTermsText, setProcessTermsText] = useState(listToCommas(target.processTerms));
  const [includesText, setIncludesText] = useState(listToLines(target.includes));
  const [excludesText, setExcludesText] = useState(listToLines(target.excludes));
  const [envText, setEnvText] = useState(envToLines(target.env));
  const [isolatedParallel, setIsolatedParallel] = useState(target.isolated.allowParallel);
  const [argsTemplateText, setArgsTemplateText] = useState(listToLines(target.isolated.argsTemplate));
  const [envTemplateText, setEnvTemplateText] = useState(envToLines(target.isolated.envTemplate));
  const [closeTimeoutMs, setCloseTimeoutMs] = useState(target.closeTimeoutMs);
  const [lockTimeoutMs, setLockTimeoutMs] = useState(target.lockTimeoutMs);
  const [autoKill, setAutoKill] = useState(target.autoKill);
  const [relaunchAfterSwap, setRelaunchAfterSwap] = useState(target.relaunchAfterSwap);
  const [saving, setSaving] = useState(false);

  const [stats, setStats] = useState<FilterStats | null>(null);
  const [statsLoading, setStatsLoading] = useState(false);
  const [statsError, setStatsError] = useState<string | null>(null);

  const [testing, setTesting] = useState(false);
  const [testReport, setTestReport] = useState<IsolatedTestReport | null>(null);
  const [testError, setTestError] = useState<string | null>(null);

  const loadStats = useCallback(async () => {
    setStatsLoading(true);
    setStatsError(null);
    try {
      const s = await api.filterStats(target.id);
      setStats(s);
    } catch (err) {
      setStats(null);
      setStatsError(normalizeError(err).message);
    } finally {
      setStatsLoading(false);
    }
  }, [target.id]);

  useEffect(() => {
    void loadStats();
  }, [loadStats]);

  const hasProfileDirMarker =
    argsTemplateText.includes("{profile_dir}") ||
    argsTemplateText.includes("{profile_data}") ||
    envTemplateText.includes("{profile_dir}") ||
    envTemplateText.includes("{profile_data}");

  const isolatedProblem =
    mode === "isolated"
      ? statePaths.length !== 1 || statePaths[0]?.kind !== "dir"
        ? "O modo Isolado exige exatamente uma pasta de estado (tipo pasta)."
        : !hasProfileDirMarker
          ? "Indique pelo menos um argumento ou variável de ambiente com o marcador {profile_dir} (ou {profile_data})."
          : null
      : null;

  const emptyPath = statePaths.some((sp) => sp.path.trim().length === 0);
  const canSave =
    !saving && !busy && name.trim().length > 0 && statePaths.length > 0 && !emptyPath && isolatedProblem === null;

  const buildInput = (): TargetUpdateInput => ({
    id: target.id,
    name: name.trim(),
    executablePath: executablePath.trim(),
    launchArgs: linesToList(launchArgsText),
    statePaths: statePaths.map((sp) => statePathToInput({ ...sp, label: sp.label.trim(), path: sp.path.trim() })),
    mode,
    processNames: commaLinesToList(processNamesText),
    processTerms: commaLinesToList(processTermsText),
    includes: linesToList(includesText),
    excludes: linesToList(excludesText),
    env: linesToEnv(envText),
    isolated: {
      allowParallel: isolatedParallel,
      argsTemplate: linesToList(argsTemplateText),
      envTemplate: linesToEnv(envTemplateText),
    },
    closeTimeoutMs: Math.max(500, Math.round(closeTimeoutMs) || 8000),
    lockTimeoutMs: Math.max(300, Math.round(lockTimeoutMs) || 6000),
    autoKill,
    relaunchAfterSwap,
  });

  const save = async () => {
    if (!canSave) return;
    setSaving(true);
    const saved = await runSimple(() => api.updateTarget(buildInput()), {
      successMessage: "Alterações do alvo guardadas.",
      errorPrefix: "Não foi possível guardar o alvo",
    });
    setSaving(false);
    if (saved) {
      await loadStats();
    }
  };

  const updatePath = (index: number, patch: Partial<StatePath>) => {
    setStatePaths((prev) => prev.map((sp, i) => (i === index ? { ...sp, ...patch } : sp)));
  };
  const addPath = (kind: PathKind) => {
    setStatePaths((prev) => [
      ...prev,
      { id: "", label: kind === "dir" ? "Dados" : "Ficheiro", path: "", kind },
    ]);
  };
  const removePath = (index: number) => setStatePaths((prev) => prev.filter((_, i) => i !== index));
  const browsePath = async (index: number) => {
    const sp = statePaths[index];
    const picked =
      sp.kind === "dir"
        ? await pickFolder("Selecionar pasta de estado do WorkBuddy")
        : await pickFile("Selecionar ficheiro de estado do WorkBuddy");
    if (picked) updatePath(index, { path: picked });
  };

  const testIsolated = async () => {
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
        processNames: commaLinesToList(processNamesText),
      });
      setTestReport(report);
    } catch (err) {
      const e = normalizeError(err);
      setTestError(e.details ? `${e.message} (${e.details})` : e.message);
    } finally {
      setTesting(false);
    }
  };

  const savingPct =
    stats && stats.totalBytes > 0 ? Math.round(((stats.totalBytes - stats.includedBytes) / stats.totalBytes) * 100) : 0;

  const junctionLiveActive = target.mode === "junction";

  return (
    <div className="flex flex-col gap-4">
      <section className="panel px-5 py-4">
        <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
          <div>
            <p className="section-title flex items-center gap-2">
              <SlidersHorizontal className="h-4 w-4 text-signal-amber" />
              Alvo ativo: {target.name}
            </p>
            <p className="mt-0.5 text-[11px] text-slate-500">
              ID {target.id.slice(0, 8)} · modo guardado: {swapModeLabel(target.mode)}
            </p>
          </div>
          <button type="button" className="btn-primary" disabled={!canSave} onClick={() => void save()}>
            <Save className="h-4 w-4" />
            {saving ? "A guardar…" : "Guardar alterações do alvo"}
          </button>
        </div>

        <div className="grid gap-4 lg:grid-cols-2">
          <div>
            <label className="label" htmlFor="se-name">
              Nome do alvo *
            </label>
            <input id="se-name" className="input" value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <div>
            <label className="label" htmlFor="se-exe">
              Executável do WorkBuddy
            </label>
            <div className="flex gap-2">
              <input
                id="se-exe"
                className="input-mono flex-1"
                value={executablePath}
                onChange={(e) => setExecutablePath(e.target.value)}
                placeholder="Caminho completo do executável"
              />
              <button
                type="button"
                className="btn-secondary shrink-0"
                onClick={async () => {
                  const picked = await pickExecutable();
                  if (picked) setExecutablePath(picked);
                }}
              >
                <FolderOpen className="h-4 w-4" />
                Escolher…
              </button>
            </div>
          </div>
        </div>

        <div className="mt-4">
          <p className="section-title mb-2">Modo de troca</p>
          <div className="grid gap-2 sm:grid-cols-3">
            {(
              [
                ["snapshot_swap", "Swap Atómico", ShieldCheck, "text-signal-amber"],
                ["isolated", "Isolado", Layers, "text-signal-cyan"],
                ["junction", "Junction", GitBranch, "text-signal-violet"],
              ] as const
            ).map(([id, label, Icon, accent]) => {
              const selected = mode === id;
              const blockedByActiveJunction = target.junction.active && id !== "junction";
              return (
                <button
                  key={id}
                  type="button"
                  disabled={blockedByActiveJunction}
                  className={cls(
                    "radio-card flex items-center gap-2.5 text-left",
                    selected && "radio-card-active",
                    blockedByActiveJunction && "cursor-not-allowed opacity-50",
                  )}
                  onClick={() => setMode(id)}
                  title={
                    blockedByActiveJunction
                      ? "Desfaça a Junction ativa antes de mudar de modo"
                      : undefined
                  }
                >
                  <Icon className={cls("h-4 w-4", accent)} />
                  <span className="text-sm font-semibold text-slate-100">{label}</span>
                  {selected ? <CheckCircle2 className="ml-auto h-4 w-4 text-signal-amber" /> : null}
                </button>
              );
            })}
          </div>
          {mode !== target.mode ? (
            <p className="hint mt-1.5">
              Modo alterado no formulário (guardado: {swapModeLabel(target.mode)}). Guarde as alterações para
              aplicar.
            </p>
          ) : null}
          {target.junction.active ? (
            <Notice tone="warning" className="mt-2" icon={<GitBranch className="h-4 w-4" />}>
              Existe uma Junction ativa neste alvo. Para mudar para outro modo, use primeiro "Desfazer Junction e
              restaurar pasta original".
            </Notice>
          ) : null}
        </div>

        <div className="mt-5">
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
            <p className="section-title">Pastas de estado</p>
            <div className="flex gap-2">
              <button type="button" className="btn-secondary btn-xs" onClick={() => addPath("dir")}>
                <Plus className="h-3.5 w-3.5" /> Pasta
              </button>
              <button type="button" className="btn-secondary btn-xs" onClick={() => addPath("file")}>
                <Plus className="h-3.5 w-3.5" /> Ficheiro
              </button>
            </div>
          </div>
          <div className="flex flex-col gap-2">
            {statePaths.map((sp, idx) => (
              <div
                key={idx}
                className="grid gap-2 rounded-lg border border-ink-700/70 bg-ink-900/50 p-2.5 sm:grid-cols-[140px_92px_1fr_auto]"
              >
                <input
                  className="input !py-1.5 !text-xs"
                  value={sp.label}
                  onChange={(e) => updatePath(idx, { label: e.target.value })}
                  placeholder="Etiqueta"
                  aria-label="Etiqueta"
                />
                <select
                  className="input !py-1.5 !text-xs"
                  value={sp.kind}
                  onChange={(e) => updatePath(idx, { kind: e.target.value as PathKind })}
                  aria-label="Tipo"
                >
                  <option value="dir">Pasta</option>
                  <option value="file">Ficheiro</option>
                </select>
                <input
                  className="input-mono !py-1.5"
                  value={sp.path}
                  onChange={(e) => updatePath(idx, { path: e.target.value })}
                  placeholder="Caminho completo"
                  aria-label="Caminho"
                />
                <div className="flex items-center gap-1">
                  <button
                    type="button"
                    className="btn-ghost btn-xs"
                    onClick={() => void browsePath(idx)}
                    title="Escolher caminho"
                    aria-label="Escolher caminho"
                  >
                    <FolderOpen className="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    className="btn-ghost btn-xs text-signal-red/80 hover:bg-signal-red/10 hover:text-signal-red"
                    onClick={() => removePath(idx)}
                    title="Remover"
                    aria-label="Remover"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
          {emptyPath ? (
            <p className="mt-2 text-xs text-signal-amber">Preencha o caminho de todas as pastas/ficheiros.</p>
          ) : null}
          {isolatedProblem ? (
            <p className="mt-2 text-xs text-signal-amber">{isolatedProblem}</p>
          ) : null}
        </div>

        {mode === "isolated" ? (
          <div className="mt-5 rounded-xl border border-signal-cyan/25 bg-signal-cyan/[0.04] p-3.5">
            <p className="text-xs font-semibold text-slate-100">Configuração do modo Isolado</p>
            <p className="hint mt-1">
              Marcadores: <span className="font-mono text-signal-cyan">{"{profile_dir}"}</span>,{" "}
              <span className="font-mono">{"{profile_data}"}</span>, <span className="font-mono">{"{vault}"}</span>,{" "}
              <span className="font-mono">{"{profile_id}"}</span>, <span className="font-mono">{"{profile_alias}"}</span>,{" "}
              <span className="font-mono">{"{target_name}"}</span>.
            </p>
            <div className="mt-3 grid gap-3 lg:grid-cols-2">
              <div>
                <label className="label" htmlFor="se-args-tpl">
                  Argumentos template (um por linha)
                </label>
                <textarea
                  id="se-args-tpl"
                  className="input-mono min-h-[72px] resize-y"
                  value={argsTemplateText}
                  onChange={(e) => setArgsTemplateText(e.target.value)}
                  placeholder="--user-data-dir={profile_dir}"
                />
              </div>
              <div>
                <label className="label" htmlFor="se-env-tpl">
                  Variáveis de ambiente template (KEY=VALOR)
                </label>
                <textarea
                  id="se-env-tpl"
                  className="input-mono min-h-[72px] resize-y"
                  value={envTemplateText}
                  onChange={(e) => setEnvTemplateText(e.target.value)}
                  placeholder="WORKBUDDY_DATA_DIR={profile_dir}"
                />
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
                  Mostra "Lançar em paralelo" nos cartões das contas.
                </span>
              </span>
            </label>
            <div className="mt-3 flex flex-wrap items-center gap-2">
              <button
                type="button"
                className="btn-secondary btn-xs"
                onClick={() => void testIsolated()}
                disabled={testing || executablePath.trim().length === 0 || busy}
              >
                {testing ? <Spinner className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
                {testing ? "A testar…" : "Testar modo Isolado"}
              </button>
              <span className="text-[11px] text-slate-500">
                Usa os valores atuais do formulário, mesmo antes de guardar.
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

        {junctionLiveActive ? (
          <JunctionSection target={target} />
        ) : mode === "junction" ? (
          <Notice tone="info" className="mt-5" icon={<GitBranch className="h-4 w-4" />}>
            Guarde as alterações do alvo para aplicar o modo Junction. Depois poderá verificar os pré-requisitos e
            ativar a Junction aqui.
          </Notice>
        ) : null}
      </section>

      <section className="panel px-5 py-4">
        <p className="section-title mb-3 flex items-center gap-2">
          <Filter className="h-4 w-4 text-signal-cyan" />
          Filtros e poupança de espaço
        </p>
        <div className="grid gap-4 lg:grid-cols-2">
          <div>
            <label className="label" htmlFor="se-inc">
              Incluir (um padrão por linha; vazio = todos)
            </label>
            <textarea
              id="se-inc"
              className="input-mono min-h-[120px] resize-y"
              value={includesText}
              onChange={(e) => setIncludesText(e.target.value)}
              placeholder="Ex.: Cookies&#10;Local Storage&#10;auth*&#10;*.db"
            />
          </div>
          <div>
            <label className="label" htmlFor="se-exc">
              Excluir (um padrão por linha)
            </label>
            <textarea
              id="se-exc"
              className="input-mono min-h-[120px] resize-y"
              value={excludesText}
              onChange={(e) => setExcludesText(e.target.value)}
            />
          </div>
        </div>
        <p className="hint mt-2">
          Padrões sem barra (ex.: <span className="font-mono">Cache</span> ou <span className="font-mono">*.log</span>)
          aplicam-se a qualquer pasta; padrões com barra são relativos à raiz de cada pasta de estado.
        </p>

        <div className="mt-4 rounded-xl border border-ink-700/70 bg-ink-900/40 p-4">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <p className="text-xs font-semibold uppercase tracking-wider text-slate-300">
              Estatísticas da configuração guardada
            </p>
            <button
              type="button"
              className="btn-ghost btn-xs"
              onClick={() => void loadStats()}
              disabled={statsLoading || busy}
            >
              <RefreshCw className={cls("h-3.5 w-3.5", statsLoading && "animate-spin")} />
              Recalcular
            </button>
          </div>
          {statsError ? (
            <p className="text-xs text-signal-red">Não foi possível calcular: {statsError}</p>
          ) : stats ? (
            <>
              <div className="grid grid-cols-2 gap-2.5 lg:grid-cols-4">
                <div className="rounded-lg border border-ink-700 bg-ink-850/70 px-3 py-2.5">
                  <p className="text-[10px] uppercase tracking-wider text-slate-500">Tamanho total</p>
                  <p className="mt-0.5 font-mono text-sm font-semibold text-slate-100">{formatBytes(stats.totalBytes)}</p>
                  <p className="text-[10px] text-slate-500">{stats.filesTotal} ficheiro(s)</p>
                </div>
                <div className="rounded-lg border border-signal-green/25 bg-signal-green/[0.05] px-3 py-2.5">
                  <p className="text-[10px] uppercase tracking-wider text-slate-500">Incluído no snapshot</p>
                  <p className="mt-0.5 font-mono text-sm font-semibold text-emerald-200">
                    {formatBytes(stats.includedBytes)}
                  </p>
                  <p className="text-[10px] text-slate-500">{stats.filesIncluded} ficheiro(s)</p>
                </div>
                <div className="rounded-lg border border-signal-amber/25 bg-signal-amber/[0.05] px-3 py-2.5">
                  <p className="text-[10px] uppercase tracking-wider text-slate-500">Excluído por filtros</p>
                  <p className="mt-0.5 font-mono text-sm font-semibold text-amber-200">
                    {formatBytes(stats.excludedByRulesBytes)}
                  </p>
                  <p className="text-[10px] text-slate-500">{savingPct}% de poupança</p>
                </div>
                <div className="rounded-lg border border-ink-700 bg-ink-850/70 px-3 py-2.5">
                  <p className="text-[10px] uppercase tracking-wider text-slate-500">Não incluído (total)</p>
                  <p className="mt-0.5 font-mono text-sm font-semibold text-slate-200">
                    {formatBytes(stats.excludedBytes)}
                  </p>
                  <p className="text-[10px] text-slate-500">inclui filtros e caminhos fora das raízes</p>
                </div>
              </div>
              {stats.roots.length > 0 ? (
                <ul className="mt-3 flex flex-col gap-2">
                  {stats.roots.map((r) => {
                    const pct = r.totalBytes > 0 ? Math.round((r.includedBytes / r.totalBytes) * 100) : 0;
                    return (
                      <li key={r.rootId} className="rounded-lg border border-ink-700/60 bg-ink-850/50 px-3 py-2">
                        <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                          <span className="truncate font-semibold text-slate-200" title={r.path}>
                            {r.label || r.rootId}
                            <span className="ml-2 font-mono text-[10px] font-normal text-slate-500">{r.path}</span>
                          </span>
                          <span className="font-mono text-[11px] text-slate-400">
                            {formatBytes(r.includedBytes)} / {formatBytes(r.totalBytes)} · {r.filesIncluded}/
                            {r.filesTotal} ficheiros
                          </span>
                        </div>
                        <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-ink-700">
                          <div className="h-full rounded-full bg-signal-green" style={{ width: `${pct}%` }} />
                        </div>
                      </li>
                    );
                  })}
                </ul>
              ) : null}
              <p className="mt-2 text-[11px] text-slate-500">
                As estatísticas refletem o que está guardado. Depois de editar filtros, guarde o alvo para recalcular.
              </p>
            </>
          ) : (
            <p className="text-xs text-slate-500">A calcular estatísticas…</p>
          )}
        </div>
      </section>

      <section className="panel px-5 py-4">
        <p className="section-title mb-3 flex items-center gap-2">
          <UserCog className="h-4 w-4 text-signal-violet" />
          Lançamento, processos e tempos-limite
        </p>
        <div className="grid gap-4 lg:grid-cols-2">
          <div>
            <label className="label" htmlFor="se-launch-args">
              Argumentos de lançamento (um por linha)
            </label>
            <textarea
              id="se-launch-args"
              className="input-mono min-h-[68px] resize-y"
              value={launchArgsText}
              onChange={(e) => setLaunchArgsText(e.target.value)}
              placeholder="Argumentos fixos passados ao executável"
            />
          </div>
          <div>
            <label className="label" htmlFor="se-env">
              Variáveis de ambiente (KEY=VALOR por linha)
            </label>
            <textarea
              id="se-env"
              className="input-mono min-h-[68px] resize-y"
              value={envText}
              onChange={(e) => setEnvText(e.target.value)}
              placeholder="NOME=valor"
            />
          </div>
          <div>
            <label className="label" htmlFor="se-pnames">
              Nomes de processo (separados por vírgula ou linha)
            </label>
            <textarea
              id="se-pnames"
              className="input-mono min-h-[56px] resize-y"
              value={processNamesText}
              onChange={(e) => setProcessNamesText(e.target.value)}
              placeholder="Ex.: WorkBuddy.exe (vazio = nome do executável)"
            />
          </div>
          <div>
            <label className="label" htmlFor="se-pterms">
              Termos de processo (separados por vírgula ou linha)
            </label>
            <textarea
              id="se-pterms"
              className="input-mono min-h-[56px] resize-y"
              value={processTermsText}
              onChange={(e) => setProcessTermsText(e.target.value)}
              placeholder="Substrings para localizar processos do cliente"
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className="label" htmlFor="se-close-timeout">
                Tempo-limite de fecho (ms)
              </label>
              <input
                id="se-close-timeout"
                type="number"
                min={500}
                step={100}
                className="input"
                value={closeTimeoutMs}
                onChange={(e) => setCloseTimeoutMs(Number(e.target.value))}
              />
            </div>
            <div>
              <label className="label" htmlFor="se-lock-timeout">
                Tempo-limite de bloqueio (ms)
              </label>
              <input
                id="se-lock-timeout"
                type="number"
                min={300}
                step={100}
                className="input"
                value={lockTimeoutMs}
                onChange={(e) => setLockTimeoutMs(Number(e.target.value))}
              />
            </div>
          </div>
          <div className="flex flex-col justify-center gap-1">
            <label className="check-row">
              <input
                type="checkbox"
                className="mt-0.5 h-4 w-4 accent-amber-450"
                checked={autoKill}
                onChange={(e) => setAutoKill(e.target.checked)}
              />
              <span>
                <span className="font-semibold text-slate-100">Fecho forçado automático</span>
                <span className="block text-xs text-slate-400">
                  Se o fecho gracioso expirar, termina os processos sem pedir confirmação.
                </span>
              </span>
            </label>
            <label className="check-row">
              <input
                type="checkbox"
                className="mt-0.5 h-4 w-4 accent-amber-450"
                checked={relaunchAfterSwap}
                onChange={(e) => setRelaunchAfterSwap(e.target.checked)}
              />
              <span>
                <span className="font-semibold text-slate-100">Relançar o cliente após trocar</span>
                <span className="block text-xs text-slate-400">
                  Aplica-se às trocas e ao restauro de rollback quando pedido com relançamento.
                </span>
              </span>
            </label>
          </div>
        </div>
        <p className="hint mt-2">
          Se o fecho gracioso não terminar dentro do tempo-limite, a operação para e pede autorização para forçar o
          fecho (ou força automaticamente se "Fecho forçado automático" estiver ativo).
        </p>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Secção Junction (para o alvo guardado em modo Junction)
// ---------------------------------------------------------------------------

function JunctionSection({ target }: { target: TargetConfig }) {
  const startPipeline = useApp((s) => s.startPipeline);
  const busy = (useApp((s) => s.runtime)?.busy ?? null) !== null;
  const [preflight, setPreflight] = useState<JunctionPreflightReport | null>(null);
  const [loadingPreflight, setLoadingPreflight] = useState(false);
  const [preflightError, setPreflightError] = useState<string | null>(null);
  const [confirmEnable, setConfirmEnable] = useState(false);
  const [confirmUndo, setConfirmUndo] = useState(false);

  const isActive = target.junction.active;

  const loadPreflight = useCallback(async () => {
    setLoadingPreflight(true);
    setPreflightError(null);
    try {
      const report = await api.junctionPreflight();
      setPreflight(report);
    } catch (err) {
      setPreflightError(normalizeError(err).message);
      setPreflight(null);
    } finally {
      setLoadingPreflight(false);
    }
  }, []);

  useEffect(() => {
    if (!isActive) void loadPreflight();
  }, [isActive, loadPreflight]);

  const enable = async () => {
    setConfirmEnable(false);
    await startPipeline("Ativar modo Junction", (forceKill) => api.enableJunction(forceKill));
  };

  const undo = async () => {
    setConfirmUndo(false);
    await startPipeline("Desfazer Junction e restaurar pasta original", (forceKill) =>
      api.undoJunction(forceKill),
    );
  };

  return (
    <div className="mt-5 rounded-xl border border-signal-violet/30 bg-signal-violet/[0.05] p-3.5">
      <p className="flex items-center gap-2 text-xs font-semibold text-slate-100">
        <GitBranch className="h-4 w-4 text-signal-violet" />
        Modo Junction
      </p>

      {isActive ? (
        <div className="mt-2 flex flex-col gap-3">
          <p className="text-xs leading-relaxed text-slate-300">
            Junction ativa{target.junction.startedAt ? ` desde ${formatDateTime(target.junction.startedAt)}` : ""}.
            As pastas originais são ligações para os dados do perfil ativo. As trocas apenas reapontam as ligações
            depois de guardar a conta ativa.
          </p>
          {target.junction.originalBackups.length > 0 ? (
            <div className="rounded-lg border border-ink-700/70 bg-ink-900/40 p-3">
              <p className="mb-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-400">
                Cópias de segurança das pastas originais
              </p>
              <ul className="space-y-1.5">
                {target.junction.originalBackups.map((b) => (
                  <li key={b.rootId} className="text-[11px] leading-relaxed text-slate-400">
                    <p className="truncate font-mono text-slate-300" title={b.originalPath}>
                      {b.originalPath}
                    </p>
                    <p className="break-all font-mono text-[10px]">
                      Cópia: {b.backupPath ?? "(sem cópia — pasta original não existia)"} · {formatDateTime(b.createdAt)}
                    </p>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
          <div className="flex flex-wrap items-center gap-2">
            <button type="button" className="btn-danger btn-xs" disabled={busy} onClick={() => setConfirmUndo(true)}>
              <GitBranch className="h-3.5 w-3.5" />
              Desfazer Junction e restaurar pasta original
            </button>
            <span className="text-[11px] text-slate-500">
              Fecha o cliente, guarda a conta ativa e copia os dados de volta para as pastas originais.
            </span>
          </div>
        </div>
      ) : (
        <div className="mt-2 flex flex-col gap-3">
          <p className="text-xs leading-relaxed text-slate-300">
            O modo Junction está selecionado mas inativo. A ativação exige uma verificação prévia e substitui as
            pastas originais por ligações, depois de criar uma cópia de segurança. Enquanto não ativar, as trocas
            de conta ficam bloqueadas.
          </p>
          {preflightError ? (
            <p className="text-xs text-signal-red">Falha na verificação prévia: {preflightError}</p>
          ) : null}
          {preflight ? (
            <div
              className={cls(
                "rounded-lg border p-3",
                preflight.ok
                  ? "border-signal-green/35 bg-signal-green/[0.06]"
                  : "border-signal-red/35 bg-signal-red/[0.07]",
              )}
            >
              <p className="mb-2 flex items-center gap-2 text-xs font-semibold">
                {preflight.ok ? (
                  <>
                    <CheckCircle2 className="h-4 w-4 text-signal-green" />
                    <span className="text-emerald-100">Pré-requisitos verificados com sucesso</span>
                  </>
                ) : (
                  <>
                    <XCircle className="h-4 w-4 text-signal-red" />
                    <span className="text-red-100">Existem verificações falhadas</span>
                  </>
                )}
                <span className="ml-auto font-mono text-[10px] font-normal text-slate-500">
                  plataforma {preflight.platformSupported ? "suportada" : "não suportada"}
                </span>
              </p>
              <ul className="space-y-1.5">
                {preflight.checks.map((c, i) => (
                  <li key={i} className="flex gap-2 text-[11px] leading-relaxed">
                    {c.ok ? (
                      <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0 text-signal-green" />
                    ) : (
                      <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-signal-red" />
                    )}
                    <span className={c.ok ? "text-slate-300" : "text-red-100"}>
                      <span className="font-semibold">{c.label}:</span> {c.detail}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          ) : loadingPreflight ? (
            <div className="flex items-center gap-2 text-xs text-slate-400">
              <Spinner className="h-3.5 w-3.5" /> A verificar pré-requisitos…
            </div>
          ) : null}
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              className="btn-secondary btn-xs"
              disabled={loadingPreflight || busy}
              onClick={() => void loadPreflight()}
            >
              <RefreshCw className={cls("h-3.5 w-3.5", loadingPreflight && "animate-spin")} />
              Verificar pré-requisitos
            </button>
            <button
              type="button"
              className="btn-primary btn-xs"
              disabled={!preflight?.ok || busy}
              onClick={() => setConfirmEnable(true)}
              title={!preflight?.ok ? "Resolva primeiro as verificações falhadas" : "Ativar o modo Junction"}
            >
              <GitBranch className="h-3.5 w-3.5" />
              Ativar modo Junction
            </button>
          </div>
        </div>
      )}

      {confirmEnable ? (
        <Modal
          title="Ativar modo Junction"
          subtitle="Opt-in: as pastas originais serão substituídas por ligações"
          icon={<GitBranch className="h-5 w-5" />}
          tone="warning"
          size="sm"
          onClose={() => setConfirmEnable(false)}
          footer={
            <>
              <button type="button" className="btn-ghost" onClick={() => setConfirmEnable(false)}>
                Cancelar
              </button>
              <button type="button" className="btn-primary" onClick={() => void enable()}>
                Ativar Junction
              </button>
            </>
          }
        >
          <div className="flex flex-col gap-3 text-sm leading-relaxed text-slate-200">
            <p>
              O Harness vai fechar o cliente, guardar a conta ativa, copiar cada pasta de estado original para uma
              cópia de segurança dentro do cofre e substituir a pasta original por uma ligação para os dados do
              perfil ativo.
            </p>
            <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
              Não mova nem apague a pasta do cofre enquanto a Junction estiver ativa. Pode desfazê-la a qualquer
              momento com "Desfazer Junction e restaurar pasta original".
            </Notice>
          </div>
        </Modal>
      ) : null}

      {confirmUndo ? (
        <Modal
          title="Desfazer Junction e restaurar pasta original"
          subtitle="As ligações são removidas e as pastas originais restauradas"
          icon={<ShieldAlert className="h-5 w-5" />}
          tone="danger"
          size="sm"
          onClose={() => setConfirmUndo(false)}
          footer={
            <>
              <button type="button" className="btn-ghost" onClick={() => setConfirmUndo(false)}>
                Cancelar
              </button>
              <button type="button" className="btn-danger-solid" onClick={() => void undo()}>
                Desfazer Junction
              </button>
            </>
          }
        >
          <div className="flex flex-col gap-3 text-sm leading-relaxed text-slate-200">
            <p>
              O cliente é fechado, a conta ativa é guardada e os dados vivos do perfil ativo são copiados de volta
              para as pastas de estado originais. As ligações são removidas e o modo Junction fica inativo até ser
              reativado.
            </p>
            <p className="text-xs text-slate-400">
              A configuração do alvo mantém o modo Junction selecionado. As operações de troca ficam bloqueadas até
              reativar a Junction ou mudar de modo.
            </p>
          </div>
        </Modal>
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Definições globais
// ---------------------------------------------------------------------------

function GlobalSettingsForm({ snapshot }: { snapshot: AppSnapshot }) {
  const runSimple = useApp((s) => s.runSimple);
  const toast = useApp((s) => s.toast);
  const s = snapshot.config.settings;
  const [shortcut, setShortcut] = useState(s.globalShortcut || DEFAULT_SHORTCUT);
  const [shortcutEnabled, setShortcutEnabled] = useState(s.globalShortcutEnabled);
  const [trayEnabled, setTrayEnabled] = useState(s.trayEnabled);
  const [minimizeToTray, setMinimizeToTray] = useState(s.minimizeToTray);
  const [relaunchAfterRollback, setRelaunchAfterRollback] = useState(s.relaunchAfterRollback);
  const [maxRollbacks, setMaxRollbacks] = useState(s.maxRollbacks);
  const [historyLimit, setHistoryLimit] = useState(s.historyLimit);
  const [saving, setSaving] = useState(false);

  const valid =
    historyLimit >= 20 && historyLimit <= 5000 && maxRollbacks >= 1 && maxRollbacks <= 100 &&
    (!shortcutEnabled || shortcut.trim().length > 0);

  const save = async () => {
    if (!valid || saving) return;
    setSaving(true);
    const result = await runSimple(() =>
      api.updateSettings({
        globalShortcut: shortcut.trim(),
        globalShortcutEnabled: shortcutEnabled,
        trayEnabled,
        minimizeToTray,
        relaunchAfterRollback,
        maxRollbacks: Math.round(maxRollbacks),
        historyLimit: Math.round(historyLimit),
      }),
    );
    setSaving(false);
    if (result) {
      if (result.shortcutError) {
        toast("warning", `Definições guardadas, mas o atalho global não foi registado: ${result.shortcutError}`);
      } else {
        toast("success", "Definições globais guardadas.");
      }
    }
  };

  return (
    <section className="panel px-5 py-4">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
        <p className="section-title flex items-center gap-2">
          <Settings className="h-4 w-4 text-signal-amber" />
          Atalho global, bandeja e retenção
        </p>
        <button type="button" className="btn-primary btn-xs" disabled={!valid || saving} onClick={() => void save()}>
          <Save className="h-3.5 w-3.5" />
          {saving ? "A guardar…" : "Guardar definições"}
        </button>
      </div>

      <div className="grid gap-4 lg:grid-cols-2">
        <div>
          <label className="label" htmlFor="gs-shortcut">
            Atalho global para a troca rápida
          </label>
          <input
            id="gs-shortcut"
            className="input-mono"
            value={shortcut}
            onChange={(e) => setShortcut(e.target.value)}
            placeholder={DEFAULT_SHORTCUT}
            disabled={!shortcutEnabled}
          />
          <p className="hint mt-1">
            Formato do plugin de atalhos (ex.: <span className="font-mono">CommandOrControl+Shift+Space</span>).
            Alterações são registadas imediatamente ao guardar.
          </p>
        </div>
        <div className="flex flex-col gap-1 pt-1">
          <label className="check-row">
            <input
              type="checkbox"
              className="mt-0.5 h-4 w-4 accent-amber-450"
              checked={shortcutEnabled}
              onChange={(e) => setShortcutEnabled(e.target.checked)}
            />
            <span>
              <span className="font-semibold text-slate-100">Ativar atalho global</span>
              <span className="block text-xs text-slate-400">
                Mostra/oculta a janela flutuante de troca rápida a partir de qualquer aplicação.
              </span>
            </span>
          </label>
          <label className="check-row">
            <input
              type="checkbox"
              className="mt-0.5 h-4 w-4 accent-amber-450"
              checked={trayEnabled}
              onChange={(e) => setTrayEnabled(e.target.checked)}
            />
            <span>
              <span className="font-semibold text-slate-100">Ícone na bandeja de sistema</span>
              <span className="block text-xs text-slate-400">
                Menu com "Abrir WorkBuddy Harness", "Troca rápida" e "Sair".
              </span>
            </span>
          </label>
          <label className="check-row">
            <input
              type="checkbox"
              className="mt-0.5 h-4 w-4 accent-amber-450"
              checked={minimizeToTray}
              onChange={(e) => setMinimizeToTray(e.target.checked)}
            />
            <span>
              <span className="font-semibold text-slate-100">Minimizar para a bandeja ao fechar</span>
              <span className="block text-xs text-slate-400">
                Só tem efeito quando a bandeja está ativa; caso contrário fechar a janela sai da aplicação.
              </span>
            </span>
          </label>
        </div>

        <div className="lg:col-span-2">
          <div className="grid gap-4 sm:grid-cols-3">
            <div>
              <label className="label" htmlFor="gs-max-rollbacks">
                Rollbacks a reter (1–100)
              </label>
              <input
                id="gs-max-rollbacks"
                type="number"
                min={1}
                max={100}
                className="input"
                value={maxRollbacks}
                onChange={(e) => setMaxRollbacks(Number(e.target.value))}
              />
            </div>
            <div>
              <label className="label" htmlFor="gs-history-limit">
                Limite do histórico (20–5000)
              </label>
              <input
                id="gs-history-limit"
                type="number"
                min={20}
                max={5000}
                className="input"
                value={historyLimit}
                onChange={(e) => setHistoryLimit(Number(e.target.value))}
              />
            </div>
            <div className="flex items-end pb-1">
              <label className="check-row w-full">
                <input
                  type="checkbox"
                  className="mt-0.5 h-4 w-4 accent-amber-450"
                  checked={relaunchAfterRollback}
                  onChange={(e) => setRelaunchAfterRollback(e.target.checked)}
                />
                <span>
                  <span className="font-semibold text-slate-100">Relançar após rollback</span>
                  <span className="block text-xs text-slate-400">Aplicar ao restaurar rollbacks.</span>
                </span>
              </label>
            </div>
          </div>
          {!valid ? (
            <p className="mt-2 text-xs text-signal-amber">
              Corrija os valores: retenção entre 1 e 100, histórico entre 20 e 5000 e atalho não vazio quando ativo.
            </p>
          ) : null}
        </div>
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------
// Cofre: localização e encriptação
// ---------------------------------------------------------------------------

function VaultSection({ snapshot }: { snapshot: AppSnapshot }) {
  const runSimple = useApp((s) => s.runSimple);
  const toast = useApp((s) => s.toast);
  const vaultPath = snapshot.config.vaultPath;
  const encrypted = snapshot.runtime.encryptionEnabled;
  const locked = snapshot.vaultLocked;

  const [newPath, setNewPath] = useState("");
  const [confirmPath, setConfirmPath] = useState(false);
  const [moving, setMoving] = useState(false);

  const [pass, setPass] = useState("");
  const [pass2, setPass2] = useState("");
  const [encrypting, setEncrypting] = useState(false);
  const [confirmDisable, setConfirmDisable] = useState(false);
  const [disabling, setDisabling] = useState(false);
  const [locking, setLocking] = useState(false);

  const passOk = pass.trim().length >= 8 && pass === pass2;

  const browseNewPath = async () => {
    const picked = await pickFolder("Selecionar nova localização do cofre");
    if (picked) setNewPath(picked);
  };

  const changePath = async () => {
    setConfirmPath(false);
    setMoving(true);
    const res = await runSimple(() => api.changeVaultPath(newPath.trim()), {
      errorPrefix: "Não foi possível alterar a localização do cofre",
    });
    setMoving(false);
    if (res) {
      toast("success", "Conteúdo do cofre copiado para a nova localização.");
      setNewPath("");
    }
  };

  const enableEncryption = async () => {
    if (!passOk || encrypting) return;
    setEncrypting(true);
    const res = await runSimple(() => api.enableEncryption(pass), {
      errorPrefix: "Não foi possível ativar a encriptação",
    });
    setEncrypting(false);
    if (res) {
      toast(
        "success",
        "Encriptação ativada (AES-256-GCM + Argon2id). Guarde a frase-passe em local seguro: sem ela os snapshots não são recuperáveis.",
      );
      setPass("");
      setPass2("");
    }
  };

  const disableEncryption = async () => {
    setConfirmDisable(false);
    setDisabling(true);
    const res = await runSimple(() => api.disableEncryption(), {
      errorPrefix: "Não foi possível desativar a encriptação",
    });
    setDisabling(false);
    if (res) toast("success", "Encriptação desativada; snapshots convertidos para texto simples.");
  };

  const lockNow = async () => {
    setLocking(true);
    const res = await runSimple(() => api.lockVault(), { errorPrefix: "Não foi possível bloquear o cofre" });
    setLocking(false);
    if (res) toast("info", "Cofre bloqueado.");
  };

  const busyVault = moving || encrypting || disabling || locking;

  return (
    <section className="panel px-5 py-4">
      <p className="section-title mb-4 flex items-center gap-2">
        <Database className="h-4 w-4 text-signal-cyan" />
        Cofre: localização e segurança
      </p>

      <div className="grid gap-4 lg:grid-cols-2">
        <div className="rounded-xl border border-ink-700/70 bg-ink-900/40 p-4">
          <p className="mb-2 flex items-center gap-2 text-xs font-semibold text-slate-200">
            <FolderOpen className="h-3.5 w-3.5 text-signal-cyan" />
            Localização do cofre
          </p>
          <p className="break-all rounded-lg border border-ink-700 bg-ink-850/80 px-3 py-2 font-mono text-[11px] text-slate-300">
            {vaultPath}
          </p>
          <div className="mt-2 flex gap-2">
            <input
              className="input-mono flex-1"
              value={newPath}
              onChange={(e) => setNewPath(e.target.value)}
              placeholder="Nova pasta (deve não existir ou estar vazia)"
              aria-label="Nova localização do cofre"
            />
            <button type="button" className="btn-secondary shrink-0" onClick={() => void browseNewPath()} disabled={busyVault}>
              <FolderOpen className="h-4 w-4" />
              Escolher…
            </button>
          </div>
          <button
            type="button"
            className="btn-secondary btn-xs mt-2"
            disabled={!newPath.trim() || busyVault || newPath.trim() === vaultPath}
            onClick={() => setConfirmPath(true)}
          >
            {moving ? <Spinner className="h-3.5 w-3.5" /> : <Database className="h-3.5 w-3.5" />}
            Alterar localização do cofre
          </button>
          <p className="hint mt-2">
            O conteúdo atual é copiado para a nova pasta e a configuração passa a apontar para lá. A pasta antiga
            não é apagada. Se o novo cofre estiver encriptado, fica bloqueado até introduzir a frase-passe.
          </p>
        </div>

        <div className="rounded-xl border border-ink-700/70 bg-ink-900/40 p-4">
          <p className="mb-2 flex items-center gap-2 text-xs font-semibold text-slate-200">
            {encrypted ? (
              <Lock className="h-3.5 w-3.5 text-signal-green" />
            ) : (
              <Unlock className="h-3.5 w-3.5 text-slate-400" />
            )}
            Encriptação em repouso
          </p>

          {!encrypted ? (
            <>
              <p className="text-xs leading-relaxed text-slate-400">
                Sem encriptação, os snapshots ficam em texto simples dentro do cofre. Pode ativar AES-256-GCM com
                chave derivada por Argon2id (m=19456 KiB, t=2, p=1). A operação cifra todos os snapshots e rollbacks
                existentes e não pode ser recuperada sem a frase-passe.
              </p>
              <div className="mt-3 grid gap-2 sm:grid-cols-2">
                <div>
                  <label className="label" htmlFor="vs-pass">
                    Frase-passe (mín. 8 caracteres)
                  </label>
                  <input
                    id="vs-pass"
                    type="password"
                    className="input"
                    value={pass}
                    onChange={(e) => setPass(e.target.value)}
                    autoComplete="new-password"
                  />
                </div>
                <div>
                  <label className="label" htmlFor="vs-pass2">
                    Confirmar frase-passe
                  </label>
                  <input
                    id="vs-pass2"
                    type="password"
                    className="input"
                    value={pass2}
                    onChange={(e) => setPass2(e.target.value)}
                    autoComplete="new-password"
                  />
                </div>
              </div>
              {pass.length > 0 && pass.trim().length < 8 ? (
                <p className="mt-1.5 text-xs text-signal-amber">Use pelo menos 8 caracteres.</p>
              ) : pass.length > 0 && pass2.length > 0 && pass !== pass2 ? (
                <p className="mt-1.5 text-xs text-signal-red">As frases-passe não coincidem.</p>
              ) : null}
              <button
                type="button"
                className="btn-primary btn-xs mt-3"
                disabled={!passOk || busyVault || locked}
                onClick={() => void enableEncryption()}
              >
                {encrypting ? <Spinner className="h-3.5 w-3.5" /> : <KeyRound className="h-3.5 w-3.5" />}
                {encrypting ? "A cifrar snapshots…" : "Ativar encriptação"}
              </button>
              <Notice tone="warning" className="mt-3" icon={<ShieldAlert className="h-4 w-4" />}>
                Guarde a frase-passe num gestor de palavras-passe. Se a perder, os snapshots encriptados não podem
                ser recuperados. Para a CLI, forneça-a em <span className="font-mono">WBH_PASSPHRASE</span>.
              </Notice>
            </>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <span className={cls("badge", locked ? "badge-amber" : "badge-green")}>
                  <Lock className="h-3 w-3" />
                  {locked ? "Bloqueado" : "Ativo e desbloqueado"}
                </span>
                <span className="badge-neutral">AES-256-GCM · Argon2id</span>
              </div>
              <p className="mt-2 text-xs leading-relaxed text-slate-400">
                {locked
                  ? "O cofre está bloqueado nesta sessão. Introduza a frase-passe no ecrã de desbloqueio para voltar a usar snapshots e trocas."
                  : "Os snapshots e rollbacks estão cifrados em fluxo por blocos de 1 MiB com autenticação GCM. A chave só existe em memória enquanto o cofre estiver desbloqueado."}
              </p>
              <div className="mt-3 flex flex-wrap gap-2">
                <button
                  type="button"
                  className="btn-secondary btn-xs"
                  disabled={busyVault || locked}
                  onClick={() => void lockNow()}
                >
                  {locking ? <Spinner className="h-3.5 w-3.5" /> : <Lock className="h-3.5 w-3.5" />}
                  Bloquear cofre agora
                </button>
                <button
                  type="button"
                  className="btn-danger btn-xs"
                  disabled={busyVault || locked}
                  onClick={() => setConfirmDisable(true)}
                >
                  {disabling ? <Spinner className="h-3.5 w-3.5" /> : <Unlock className="h-3.5 w-3.5" />}
                  Desativar encriptação
                </button>
              </div>
              <p className="hint mt-2">
                Desativar converte todos os snapshots e rollbacks para texto simples e remove o marcador de
                encriptação do cofre.
              </p>
            </>
          )}
        </div>
      </div>

      {confirmPath ? (
        <Modal
          title="Alterar localização do cofre"
          subtitle={newPath}
          icon={<Database className="h-5 w-5" />}
          size="sm"
          onClose={() => setConfirmPath(false)}
          footer={
            <>
              <button type="button" className="btn-ghost" onClick={() => setConfirmPath(false)}>
                Cancelar
              </button>
              <button type="button" className="btn-primary" onClick={() => void changePath()}>
                Copiar cofre para este local
              </button>
            </>
          }
        >
          <div className="flex flex-col gap-3 text-sm leading-relaxed text-slate-200">
            <p>
              Todo o conteúdo do cofre atual será copiado para a nova pasta. A pasta de destino tem de não existir
              ou estar vazia. A pasta antiga permanece intacta e não é apagada.
            </p>
            <p className="text-xs text-slate-400">
              A cópia pode demorar alguns segundos se o cofre for grande. Não feche a aplicação durante o processo.
            </p>
          </div>
        </Modal>
      ) : null}

      {confirmDisable ? (
        <Modal
          title="Desativar encriptação do cofre"
          subtitle="Os snapshots e rollbacks passam a ficar em texto simples"
          icon={<ShieldAlert className="h-5 w-5" />}
          tone="danger"
          size="sm"
          onClose={() => setConfirmDisable(false)}
          footer={
            <>
              <button type="button" className="btn-ghost" onClick={() => setConfirmDisable(false)}>
                Cancelar
              </button>
              <button type="button" className="btn-danger-solid" onClick={() => void disableEncryption()}>
                Desativar encriptação
              </button>
            </>
          }
        >
          <div className="flex flex-col gap-3 text-sm leading-relaxed text-slate-200">
            <p>
              Todos os ficheiros de snapshot e rollback são decifrados e gravados em texto simples; o marcador de
              encriptação é removido do cofre. A frase-passe deixa de ser necessária.
            </p>
            <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
              Só deve fazer isto se o disco estiver protegido por outros meios (BitLocker, disco cifrado). Os dados
              de sessão das contas ficam legíveis por qualquer processo com acesso ao cofre.
            </Notice>
          </div>
        </Modal>
      ) : null}
    </section>
  );
}
