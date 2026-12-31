import { useState } from "react";
import { AlertTriangle, Archive, Trash2 } from "lucide-react";
import { api } from "../api";
import { cls, formatBytes } from "../lib/format";
import { useApp } from "../store";
import type { Profile } from "../types";
import { Modal, Notice } from "./ui";

interface DeleteProfileModalProps {
  profile: Profile;
  onClose: () => void;
}

export function DeleteProfileModal({ profile, onClose }: DeleteProfileModalProps) {
  const snapshot = useApp((s) => s.snapshot);
  const runSimple = useApp((s) => s.runSimple);
  const toast = useApp((s) => s.toast);
  const [step, setStep] = useState<1 | 2>(1);
  const [deleteBackup, setDeleteBackup] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [working, setWorking] = useState(false);

  const view = snapshot?.profiles.find((pv) => pv.profile.id === profile.id) ?? null;
  const isActive = view?.isActive ?? false;
  const isJunctionActive = snapshot?.runtime.junctionActive ?? false;

  const performDelete = async () => {
    setWorking(true);
    const result = await runSimple(() => api.deleteProfile(profile.id, deleteBackup));
    setWorking(false);
    if (result) {
      if (result.movedToBackup) {
        toast(
          "success",
          `Conta '${profile.alias}' eliminada. Cópia de segurança mantida em ${result.backupPath ?? "deleted_backups"}.`,
        );
      } else {
        toast(
          "success",
          `Conta '${profile.alias}' eliminada definitivamente (${formatBytes(result.bytesRemoved)} removidos).`,
        );
      }
      onClose();
    }
  };

  if (step === 1) {
    return (
      <Modal
        title="Eliminar conta"
        subtitle={`${profile.alias}${profile.identifier ? ` · ${profile.identifier}` : ""}`}
        icon={<Trash2 className="h-5 w-5" />}
        tone="danger"
        onClose={onClose}
        dismissible={!working}
        footer={
          <>
            <button type="button" className="btn-ghost" onClick={onClose} disabled={working}>
              Cancelar
            </button>
            <button
              type="button"
              className="btn-danger"
              disabled={!confirmed || working}
              onClick={() => setStep(2)}
            >
              Continuar para confirmação final
            </button>
          </>
        }
      >
        <div className="flex flex-col gap-3.5">
          <Notice tone="danger" icon={<AlertTriangle className="h-4 w-4" />} title="O que acontece ao eliminar">
            A conta é removida da lista e o seu snapshot deixa de estar disponível para troca. Os dados do
            cliente WorkBuddy que estejam nas pastas de estado não são alterados por esta ação.
            {isActive ? " Esta é a conta ativa: feche o cliente WorkBuddy antes de eliminar." : ""}
            {isJunctionActive ? " Com uma Junction ativa não é possível eliminar a conta ligada." : ""}
          </Notice>

          <div>
            <span className="label">Cópia de segurança dos dados do perfil</span>
            <div className="flex flex-col gap-2">
              <label className={cls("radio-card flex items-start gap-3", !deleteBackup && "radio-card-active")}>
                <input
                  type="radio"
                  name="backup-mode"
                  className="mt-1 h-4 w-4 accent-amber-450"
                  checked={!deleteBackup}
                  onChange={() => setDeleteBackup(false)}
                />
                <span>
                  <span className="flex items-center gap-1.5 text-sm font-semibold text-slate-100">
                    <Archive className="h-3.5 w-3.5 text-signal-cyan" /> Manter cópia de segurança (recomendado)
                  </span>
                  <span className="mt-1 block text-xs leading-relaxed text-slate-400">
                    A pasta do perfil é movida para <span className="font-mono">deleted_backups</span> dentro do
                    cofre. Pode recuperá-la manualmente mais tarde.
                  </span>
                </span>
              </label>
              <label className={cls("radio-card flex items-start gap-3", deleteBackup && "radio-card-active")}>
                <input
                  type="radio"
                  name="backup-mode"
                  className="mt-1 h-4 w-4 accent-amber-450"
                  checked={deleteBackup}
                  onChange={() => setDeleteBackup(true)}
                />
                <span>
                  <span className="flex items-center gap-1.5 text-sm font-semibold text-signal-red">
                    <Trash2 className="h-3.5 w-3.5" /> Apagar tudo definitivamente
                  </span>
                  <span className="mt-1 block text-xs leading-relaxed text-slate-400">
                    Remove permanentemente o snapshot, os ficheiros do perfil e as credenciais guardadas desta
                    conta. Não é possível recuperar.
                  </span>
                </span>
              </label>
            </div>
          </div>

          <label className="check-row rounded-lg border border-ink-700 bg-ink-900/50">
            <input
              type="checkbox"
              className="mt-0.5 h-4 w-4 accent-red-500"
              checked={confirmed}
              onChange={(e) => setConfirmed(e.target.checked)}
            />
            <span className="text-sm text-slate-200">
              Confirmo que quero eliminar a conta <span className="font-semibold text-slate-100">{profile.alias}</span>.
            </span>
          </label>
        </div>
      </Modal>
    );
  }

  return (
    <Modal
      title="Confirmação final"
      subtitle="Esta ação não pode ser anulada depois de executada."
      icon={<AlertTriangle className="h-5 w-5" />}
      tone="danger"
      size="sm"
      onClose={onClose}
      dismissible={!working}
      footer={
        <>
          <button type="button" className="btn-ghost" onClick={() => setStep(1)} disabled={working}>
            Voltar
          </button>
          <button
            type="button"
            className="btn-danger-solid"
            onClick={() => void performDelete()}
            disabled={working}
          >
            {working ? "A eliminar…" : deleteBackup ? "Eliminar definitivamente" : "Eliminar e manter cópia"}
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm leading-relaxed text-slate-200">
        <p>
          Vai eliminar a conta <span className="font-semibold text-slate-100">{profile.alias}</span>.
          {deleteBackup
            ? " Todos os dados do perfil no cofre serão apagados permanentemente."
            : " Os dados do perfil serão movidos para a pasta de cópias de segurança (deleted_backups)."}
        </p>
        {view && view.snapshotBytes > 0 ? (
          <p className="text-xs text-slate-400">
            Tamanho do snapshot: <span className="font-mono text-slate-200">{formatBytes(view.snapshotBytes)}</span>
          </p>
        ) : null}
        {isActive ? (
          <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
            Confirme que o cliente WorkBuddy está fechado; caso contrário a eliminação falha.
          </Notice>
        ) : null}
        {isJunctionActive ? (
          <Notice tone="warning" icon={<AlertTriangle className="h-4 w-4" />}>
            Existe uma Junction ativa. Se esta for a conta ligada, desfaça primeiro a Junction nas Definições.
          </Notice>
        ) : null}
      </div>
    </Modal>
  );
}
