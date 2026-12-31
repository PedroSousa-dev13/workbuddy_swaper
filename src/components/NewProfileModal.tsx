import { useState } from "react";
import { Camera, Eraser, Plus } from "lucide-react";
import { api } from "../api";
import { cls } from "../lib/format";
import { useApp } from "../store";
import { PROFILE_COLORS } from "../types";
import { Modal } from "./ui";

interface NewProfileModalProps {
  onClose: () => void;
}

type CreationKind = "clean" | "capture";

export function NewProfileModal({ onClose }: NewProfileModalProps) {
  const startPipeline = useApp((s) => s.startPipeline);
  const snapshot = useApp((s) => s.snapshot);
  const [kind, setKind] = useState<CreationKind>("clean");
  const [alias, setAlias] = useState("");
  const [identifier, setIdentifier] = useState("");
  const [tag, setTag] = useState("");
  const [color, setColor] = useState(PROFILE_COLORS[0]);
  const [notes, setNotes] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const target = snapshot?.config.targets.find((t) => t.id === snapshot.config.activeTargetId) ?? null;
  const aliasMissing = alias.trim().length === 0;
  const junctionBlocked = target?.mode === "junction" && !target.junction.active;

  const submit = async () => {
    if (aliasMissing || submitting || !target || junctionBlocked) return;
    setSubmitting(true);
    const input = {
      alias: alias.trim(),
      identifier: identifier.trim(),
      tag: tag.trim(),
      color,
      notes,
      extraArgs: [],
      env: [],
    };
    const title =
      kind === "clean" ? `Criar conta limpa — ${input.alias}` : `Capturar sessão atual — ${input.alias}`;
    const result = await startPipeline(
      title,
      (forceKill) =>
        kind === "clean" ? api.newCleanProfile(input, forceKill) : api.newCaptureProfile(input, forceKill),
      () => {
        onClose();
      },
    );
    if (!result) setSubmitting(false);
  };

  return (
    <Modal
      title="Nova Conta"
      subtitle="Escolha como quer criar a conta. Os dados de sessão ficam guardados no cofre local."
      icon={<Plus className="h-5 w-5" />}
      size="lg"
      onClose={onClose}
      dismissible={!submitting}
      footer={
        <>
          <button type="button" className="btn-ghost" onClick={onClose} disabled={submitting}>
            Cancelar
          </button>
          <button
            type="button"
            className="btn-primary"
            onClick={() => void submit()}
            disabled={aliasMissing || submitting || junctionBlocked || snapshot?.vaultLocked}
          >
            {submitting ? "A preparar…" : kind === "clean" ? "Criar conta limpa" : "Capturar sessão atual"}
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <div className="grid gap-3 sm:grid-cols-2">
          <button
            type="button"
            className={cls("radio-card text-left", kind === "clean" && "radio-card-active")}
            onClick={() => setKind("clean")}
          >
            <div className="flex items-center gap-2">
              <span className="flex h-8 w-8 items-center justify-center rounded-lg border border-signal-cyan/40 bg-signal-cyan/10 text-signal-cyan">
                <Eraser className="h-4 w-4" />
              </span>
              <span className="text-sm font-bold text-slate-100">Nova conta limpa (login)</span>
            </div>
            <p className="mt-2 text-xs leading-relaxed text-slate-400">
              Guarda a conta ativa, prepara um estado vazio para a nova conta e abre o cliente WorkBuddy para
              iniciar sessão do zero. Ideal para adicionar uma conta diferente.
            </p>
          </button>
          <button
            type="button"
            className={cls("radio-card text-left", kind === "capture" && "radio-card-active")}
            onClick={() => setKind("capture")}
          >
            <div className="flex items-center gap-2">
              <span className="flex h-8 w-8 items-center justify-center rounded-lg border border-signal-amber/40 bg-signal-amber/10 text-signal-amber">
                <Camera className="h-4 w-4" />
              </span>
              <span className="text-sm font-bold text-slate-100">Capturar sessão atual</span>
            </div>
            <p className="mt-2 text-xs leading-relaxed text-slate-400">
              Guarda o estado do cliente WorkBuddy que está aberto nesta máquina como uma nova conta do cofre.
              Use quando a sessão que quer guardar já está iniciada no cliente.
            </p>
          </button>
        </div>

        <div className="grid gap-4 sm:grid-cols-2">
          <div>
            <label className="label" htmlFor="np-alias">
              Alias *
            </label>
            <input
              id="np-alias"
              className="input"
              value={alias}
              onChange={(e) => setAlias(e.target.value)}
              placeholder="Ex.: Trabalho, Pessoal, Cliente X"
              autoFocus
            />
          </div>
          <div>
            <label className="label" htmlFor="np-identifier">
              Identificador / e-mail (opcional)
            </label>
            <input
              id="np-identifier"
              className="input"
              value={identifier}
              onChange={(e) => setIdentifier(e.target.value)}
              placeholder="Ex.: conta@empresa.pt"
            />
          </div>
          <div>
            <label className="label" htmlFor="np-tag">
              Tag (opcional)
            </label>
            <input
              id="np-tag"
              className="input"
              value={tag}
              onChange={(e) => setTag(e.target.value)}
              placeholder="Ex.: trabalho, cliente"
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
                    color.toLowerCase() === c.toLowerCase()
                      ? "scale-110 border-white shadow-glow"
                      : "border-transparent hover:scale-105",
                  )}
                  style={{ backgroundColor: c }}
                  onClick={() => setColor(c)}
                  title={c}
                  aria-label={`Selecionar cor ${c}`}
                />
              ))}
            </div>
          </div>
          <div className="sm:col-span-2">
            <label className="label" htmlFor="np-notes">
              Notas (opcional)
            </label>
            <textarea
              id="np-notes"
              className="input min-h-[60px] resize-y"
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
              placeholder="Notas sobre a conta (guardadas apenas no cofre local)."
            />
          </div>
        </div>

        {kind === "capture" ? (
          <div className="rounded-xl border border-ink-700 bg-ink-900/50 px-3.5 py-3 text-xs leading-relaxed text-slate-400">
            A captura fecha o cliente se estiver aberto, copia o estado atual para o snapshot da nova conta e
            volta a lançá-lo. No modo Swap Atómico a conta ativa anterior é guardada automaticamente antes.
          </div>
        ) : null}
        {junctionBlocked ? (
          <div className="rounded-xl border border-signal-red/35 bg-signal-red/[0.08] px-3.5 py-3 text-xs leading-relaxed text-red-100">
            O modo Junction está selecionado mas não está ativado. Ative-o nas Definições antes de criar contas.
          </div>
        ) : null}
      </div>
    </Modal>
  );
}
