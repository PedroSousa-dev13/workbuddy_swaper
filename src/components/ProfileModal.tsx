import { useState } from "react";
import { Pencil, Save } from "lucide-react";
import { api } from "../api";
import { cls, envToLines, linesToEnv, linesToList, listToLines } from "../lib/format";
import { useApp } from "../store";
import { PROFILE_COLORS, type Profile } from "../types";
import { Modal } from "./ui";

interface ProfileModalProps {
  profile: Profile;
  onClose: () => void;
}

export function ProfileModal({ profile, onClose }: ProfileModalProps) {
  const runSimple = useApp((s) => s.runSimple);
  const [alias, setAlias] = useState(profile.alias);
  const [identifier, setIdentifier] = useState(profile.identifier);
  const [tag, setTag] = useState(profile.tag);
  const [color, setColor] = useState(profile.color || PROFILE_COLORS[0]);
  const [notes, setNotes] = useState(profile.notes);
  const [extraArgsText, setExtraArgsText] = useState(listToLines(profile.extraArgs));
  const [envText, setEnvText] = useState(envToLines(profile.env));
  const [awaitingAuth, setAwaitingAuth] = useState(profile.awaitingAuth);
  const [saving, setSaving] = useState(false);

  const aliasMissing = alias.trim().length === 0;

  const save = async () => {
    if (aliasMissing) return;
    setSaving(true);
    const result = await runSimple(
      () =>
        api.updateProfile(profile.id, {
          alias: alias.trim(),
          identifier: identifier.trim(),
          tag: tag.trim(),
          color,
          notes,
          extraArgs: linesToList(extraArgsText),
          env: linesToEnv(envText),
          awaitingAuth,
        }),
      { successMessage: `Conta '${alias.trim()}' atualizada.` },
    );
    setSaving(false);
    if (result) onClose();
  };

  return (
    <Modal
      title="Editar conta"
      subtitle={`Perfil ${profile.alias} · ID ${profile.id.slice(0, 8)}`}
      icon={<Pencil className="h-5 w-5" />}
      size="lg"
      onClose={onClose}
      dismissible={!saving}
      footer={
        <>
          <button type="button" className="btn-ghost" onClick={onClose} disabled={saving}>
            Cancelar
          </button>
          <button type="button" className="btn-primary" onClick={() => void save()} disabled={saving || aliasMissing}>
            <Save className="h-4 w-4" />
            {saving ? "A guardar…" : "Guardar alterações"}
          </button>
        </>
      }
    >
      <div className="grid gap-4 sm:grid-cols-2">
        <div>
          <label className="label" htmlFor="pm-alias">
            Alias *
          </label>
          <input
            id="pm-alias"
            className="input"
            value={alias}
            onChange={(e) => setAlias(e.target.value)}
            placeholder="Ex.: Conta pessoal"
            autoFocus
          />
        </div>
        <div>
          <label className="label" htmlFor="pm-identifier">
            Identificador / e-mail
          </label>
          <input
            id="pm-identifier"
            className="input"
            value={identifier}
            onChange={(e) => setIdentifier(e.target.value)}
            placeholder="Nome ou e-mail associado (opcional)"
          />
        </div>
        <div>
          <label className="label" htmlFor="pm-tag">
            Tag
          </label>
          <input
            id="pm-tag"
            className="input"
            value={tag}
            onChange={(e) => setTag(e.target.value)}
            placeholder="Ex.: trabalho, cliente, pessoal"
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
            <input
              type="color"
              className="h-7 w-9 cursor-pointer rounded border border-ink-600 bg-transparent"
              value={color}
              onChange={(e) => setColor(e.target.value)}
              title="Cor personalizada"
            />
          </div>
        </div>
        <div className="sm:col-span-2">
          <label className="label" htmlFor="pm-notes">
            Notas
          </label>
          <textarea
            id="pm-notes"
            className="input min-h-[70px] resize-y"
            value={notes}
            onChange={(e) => setNotes(e.target.value)}
            placeholder="Notas livres sobre esta conta (visíveis apenas localmente)."
          />
        </div>
        <div>
          <label className="label" htmlFor="pm-args">
            Argumentos adicionais (um por linha)
          </label>
          <textarea
            id="pm-args"
            className="input-mono min-h-[80px] resize-y"
            value={extraArgsText}
            onChange={(e) => setExtraArgsText(e.target.value)}
            placeholder="Argumentos extra passados ao cliente apenas ao lançar esta conta"
          />
          <p className="hint mt-1">Aplicados ao lançar esta conta em modo Isolado.</p>
        </div>
        <div>
          <label className="label" htmlFor="pm-env">
            Variáveis de ambiente (KEY=VALOR por linha)
          </label>
          <textarea
            id="pm-env"
            className="input-mono min-h-[80px] resize-y"
            value={envText}
            onChange={(e) => setEnvText(e.target.value)}
            placeholder="NOME=valor"
          />
        </div>
        <label className="check-row sm:col-span-2">
          <input
            type="checkbox"
            className="mt-0.5 h-4 w-4 accent-amber-450"
            checked={awaitingAuth}
            onChange={(e) => setAwaitingAuth(e.target.checked)}
          />
          <span>
            <span className="font-semibold text-slate-100">Conta por autenticar</span>
            <span className="block text-xs text-slate-400">
              Marque enquanto a sessão ainda não tiver sido iniciada no cliente. Uma captura explícita
              (Sync / Capturar) limpa automaticamente esta marca.
            </span>
          </span>
        </label>
      </div>
    </Modal>
  );
}
