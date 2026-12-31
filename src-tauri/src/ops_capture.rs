//! Captura explícita de uma conta (atualiza o snapshot de um perfil existente).

use crate::crypto::VaultKey;
use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::collect_managed;
use crate::models::*;
use crate::ops_helpers::*;
use crate::process;
use crate::progress::ProgressTracker;
use crate::snapshot;
use std::path::PathBuf;

struct CaptureCtx {
    key: Option<VaultKey>,
    matched: Vec<process::MatchedProcess>,
    isolated_pids: Vec<u32>,
}

pub fn capture_profile(
    engine: &Engine,
    profile_id: &str,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let target = cfg
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let profile = Engine::profile_from_target(&target, profile_id)?;
    let vault = PathBuf::from(&cfg.vault_path);
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = format!("Capturar {}", profile.alias);
    let base = RecordBase::new(&op_id, "capture", &title, &target, target.active_profile(), Some(&profile));
    let _guard = engine.begin_op("capture", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "capture", &title, CAPTURE_PLAN, emit);
    tracker.initial();

    let filter = match parse_filter(&target) {
        Ok(f) => f,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };

    // Fase 0 — A verificar processo e pré-condições
    tracker.start(0, Some("A verificar pré-condições da captura…".to_string()));
    let ctx_res: AppResult<CaptureCtx> = (|| {
        let key = engine.unlocked_key()?;
        match target.mode {
            SwapMode::SnapshotSwap => {
                if target.active_profile_id.as_deref() != Some(profile_id) {
                    return Err(AppError::new(
                        "capture_not_active",
                        "No modo Swap Atómico só é possível capturar a conta ativa. Troque para a conta antes de capturar.",
                    ));
                }
            }
            SwapMode::Junction => {
                if !target.junction.active {
                    return Err(AppError::new(
                        "junction_not_active",
                        "O modo Junction está selecionado mas não está ativado. Ative-o ou mude para outro modo antes de capturar.",
                    ));
                }
            }
            SwapMode::Isolated => {}
        }
        let matched = process::detect_target_processes(&target);
        let isolated_pids = if target.mode == SwapMode::Isolated {
            let data_dir = snapshot::isolated_data_dir(&vault, profile_id);
            process::profile_running_pids(&matched, &data_dir)
        } else {
            Vec::new()
        };
        Ok(CaptureCtx { key, matched, isolated_pids })
    })();
    let CaptureCtx { key, matched, isolated_pids } = match ctx_res {
        Ok(c) => c,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    let scope_detail = match target.mode {
        SwapMode::Isolated => {
            if isolated_pids.is_empty() {
                "Nenhum processo do cliente está a usar os dados deste perfil.".to_string()
            } else {
                format!(
                    "{} processo(s) do cliente usam a pasta isolada deste perfil.",
                    isolated_pids.len()
                )
            }
        }
        _ => {
            if matched.is_empty() {
                "O cliente já estava fechado.".to_string()
            } else {
                format!("{} processo(s) do cliente em execução.", matched.len())
            }
        }
    };
    tracker.done(0, Some(scope_detail));

    // Fase 1 — A fechar cliente (âmbito depende do modo)
    if target.mode == SwapMode::Isolated {
        if isolated_pids.is_empty() {
            tracker.skip(1, Some("Nenhum processo usa este perfil isolado; nada a fechar.".to_string()));
        } else {
            tracker.start(
                1,
                Some(format!("A fechar {} processo(s) que usam este perfil…", isolated_pids.len())),
            );
            match process::close_pids(&target, isolated_pids.clone(), force_kill) {
                Ok(out) => {
                    if let Err(e) =
                        process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms)
                    {
                        // Os caminhos originais podem não ser os usados pelo perfil isolado;
                        // só falhamos se algum processo do perfil continuar vivo.
                        let still = process::detect_target_processes(&target);
                        let data_dir = snapshot::isolated_data_dir(&vault, profile_id);
                        if !process::profile_running_pids(&still, &data_dir).is_empty() {
                            return Err(fail_stage(engine, &base, &mut tracker, 1, e));
                        }
                    }
                    let detail = if out.forced {
                        format!("Processo(s) do perfil fechado(s) à força ({}).", out.pids.len())
                    } else {
                        format!("Processo(s) do perfil fechado(s) ({}).", out.pids.len())
                    };
                    tracker.done(1, Some(detail));
                }
                Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
            }
        }
    } else if matched.is_empty() {
        if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
            return Err(fail_stage(engine, &base, &mut tracker, 1, e));
        }
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(&target, force_kill) {
            Ok(out) => {
                if let Err(e) = process::wait_for_locks(&target.state_paths, &filter, target.lock_timeout_ms) {
                    return Err(fail_stage(engine, &base, &mut tracker, 1, e));
                }
                let detail = if out.forced {
                    format!("Cliente fechado à força ({} processo(s)).", out.pids.len())
                } else {
                    format!("Cliente fechado ({} processo(s)).", out.pids.len())
                };
                tracker.done(1, Some(detail));
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
        }
    }

    // Fase 2 — A capturar snapshot
    tracker.start(2, Some("A capturar os dados do perfil para o cofre…".to_string()));
    let rebuild_credentials = match target.mode {
        SwapMode::SnapshotSwap => true,
        SwapMode::Isolated | SwapMode::Junction => {
            target.active_profile_id.as_deref() == Some(profile_id)
        }
    };
    let capture_res: AppResult<(SnapshotInfo, u64)> = (|| {
        let live_sources = live_sources_for_mode(&vault, &target, profile_id, &target.mode);
        let mut managed_total = 0u64;
        for s in &live_sources {
            managed_total += collect_managed(s, &filter)?.len() as u64;
        }
        if managed_total == 0 {
            return Err(AppError::new(
                "capture_empty",
                format!(
                    "Não existem dados geridos para capturar no perfil '{}'. Inicie sessão no cliente e tente novamente.",
                    profile.alias
                ),
            ));
        }
        let roots = build_capture_roots(&vault, &target, profile_id, &target.mode);
        let outcome = do_capture(
            &vault,
            profile_id,
            &target,
            roots,
            &filter,
            key.as_ref(),
            rebuild_credentials,
        )?;
        store_profile_snapshot(engine, &target.id, profile_id, &outcome.info, true)?;
        Ok((outcome.info, outcome.bytes_copied))
    })();
    let (info, bytes_copied) = match capture_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
    };
    let cred_detail = if rebuild_credentials {
        format!(" {} credencial(is) do sistema incluída(s).", info.credential_count)
    } else if info.credential_count > 0 {
        format!(
            " Credenciais existentes preservadas ({}); o perfil não está ativo.",
            info.credential_count
        )
    } else {
        " Credenciais existentes preservadas.".to_string()
    };
    tracker.done(
        2,
        Some(format!(
            "Snapshot capturado: {} ficheiro(s), {}.{}",
            info.file_count,
            format_bytes(info.total_bytes),
            cred_detail
        )),
    );

    // Fase 3 — A verificar SHA-256
    tracker.start(3, Some("A verificar a integridade SHA-256 do snapshot capturado…".to_string()));
    let verify_res: AppResult<(u64, u64)> = (|| {
        let manifest = snapshot::read_manifest(&vault, profile_id)?
            .ok_or_else(|| AppError::new("snapshot_corrupt", "Manifesto do snapshot em falta após a captura."))?;
        snapshot::verify_snapshot(&vault, profile_id, &manifest, key.as_ref())
    })();
    let (files, bytes) = match verify_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 3, e)),
    };
    tracker.done(
        3,
        Some(format!(
            "Integridade confirmada: {} ficheiro(s), {}.",
            files,
            format_bytes(bytes)
        )),
    );

    let message = format!(
        "Conta '{}' capturada: {} ficheiro(s), {}.",
        profile.alias,
        info.file_count,
        format_bytes(info.total_bytes)
    );
    tracker.finish_ok(Some(message.clone()));
    let record = engine.finish_record(
        &base,
        &tracker,
        OperationStatus::Success,
        message,
        None,
        false,
        None,
        bytes_copied,
    );
    Ok(record)
}
