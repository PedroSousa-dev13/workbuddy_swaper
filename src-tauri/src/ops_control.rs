//! Operações de controlo direto do processo: fechar e reiniciar o cliente.

use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::ops_helpers::*;
use crate::process;
use crate::progress::ProgressTracker;
use std::path::Path;

pub const CLOSE_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("close_client", "A fechar cliente"),
];

pub const RESTART_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar processo"),
    ("close_client", "A fechar cliente"),
    ("launch", "A lançar cliente"),
];

/// Fecha todos os processos do cliente WorkBuddy (gracioso, com confirmação de kill).
pub fn close_client(
    engine: &Engine,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let target = cfg
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let active = target.active_profile().cloned();
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = "Fechar WorkBuddy".to_string();
    let base = RecordBase::new(&op_id, "close", &title, &target, active.as_ref(), None);
    let _guard = engine.begin_op("close", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "close", &title, CLOSE_PLAN, emit);
    tracker.initial();

    // Fase 0 — verificar processos
    tracker.start(0, Some("A procurar processos do WorkBuddy…".to_string()));
    let matched = process::detect_target_processes(&target);
    if matched.is_empty() {
        tracker.done(0, Some("Nenhum processo do WorkBuddy em execução.".to_string()));
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
        let message = "O cliente WorkBuddy já estava fechado.".to_string();
        tracker.finish_ok(Some(message.clone()));
        return Ok(engine.finish_record(
            &base,
            &tracker,
            OperationStatus::Success,
            message,
            None,
            false,
            None,
            0,
        ));
    }
    tracker.done(
        0,
        Some(format!("{} processo(s) do WorkBuddy em execução.", matched.len())),
    );

    // Fase 1 — fechar
    tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
    match process::close_target_processes(&target, force_kill) {
        Ok(out) => {
            let detail = if out.forced {
                format!("Cliente fechado à força ({} processo(s)).", out.pids.len())
            } else {
                format!("Cliente fechado ({} processo(s)).", out.pids.len())
            };
            tracker.done(1, Some(detail.clone()));
            let message = format!("WorkBuddy fechado: {detail}");
            tracker.finish_ok(Some(message.clone()));
            Ok(engine.finish_record(
                &base,
                &tracker,
                OperationStatus::Success,
                message,
                None,
                false,
                None,
                0,
            ))
        }
        Err(e) => Err(fail_stage(engine, &base, &mut tracker, 1, e)),
    }
}

/// Fecha (se necessário) e relança o cliente com a conta ativa.
pub fn restart_client(
    engine: &Engine,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<OperationRecord> {
    let cfg = engine.config_snapshot();
    let target = cfg
        .active_target()
        .cloned()
        .ok_or_else(|| AppError::not_found("Target ativo"))?;
    let active = target.active_profile().cloned();
    let vault = std::path::PathBuf::from(&cfg.vault_path);
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = "Reiniciar WorkBuddy".to_string();
    let base = RecordBase::new(&op_id, "restart", &title, &target, active.as_ref(), active.as_ref());
    let _guard = engine.begin_op("restart", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "restart", &title, RESTART_PLAN, emit);
    tracker.initial();

    // Fase 0 — verificar
    tracker.start(0, Some("A verificar pré-condições do reinício…".to_string()));
    let verify_res: AppResult<Vec<process::MatchedProcess>> = (|| {
        let profile = active.as_ref().ok_or_else(|| {
            AppError::new(
                "no_active_profile",
                "Não existe conta ativa. Crie ou ative uma conta antes de lançar o cliente.",
            )
        })?;
        if target.mode == SwapMode::Junction && !target.junction.active {
            return Err(AppError::new(
                "junction_not_active",
                "O modo Junction está selecionado mas não está ativado. Ative-o ou mude para outro modo.",
            ));
        }
        let exe = target.executable_path.trim();
        if exe.is_empty() || !Path::new(exe).is_file() {
            return Err(AppError::new(
                "executable_missing",
                "O executável do WorkBuddy não está configurado ou não existe. Defina-o nas Definições.",
            ));
        }
        let _ = profile;
        if target.mode == SwapMode::Isolated {
            process::isolated_templates_valid(&target.isolated).map_err(AppError::invalid)?;
        }
        Ok(process::detect_target_processes(&target))
    })();
    let matched = match verify_res {
        Ok(m) => m,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    if matched.is_empty() {
        tracker.done(0, Some("Pré-condições verificadas; cliente fechado.".to_string()));
    } else {
        tracker.done(
            0,
            Some(format!("Pré-condições verificadas; {} processo(s) em execução.", matched.len())),
        );
    }

    // Fase 1 — fechar (se necessário)
    if matched.is_empty() {
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(&target, force_kill) {
            Ok(out) => {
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

    // Fase 2 — lançar
    tracker.start(2, Some("A lançar o cliente WorkBuddy…".to_string()));
    let isolated = target.mode == SwapMode::Isolated;
    let pid = match spawn_for_profile(&vault, &target, active.as_ref(), isolated) {
        Ok(pid) => pid,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
    };
    let target_id = target.id.clone();
    let active_id = active.as_ref().map(|p| p.id.clone());
    let fin = engine.mutate_config(move |cfg| {
        if let (Some(t), Some(pid)) = (cfg.targets.iter_mut().find(|t| t.id == target_id), active_id) {
            if let Some(p) = t.profile_mut(&pid) {
                p.last_used_at = Some(crate::engine::now_iso());
                p.updated_at = crate::engine::now_iso();
            }
        }
        Ok(())
    });
    if let Err(e) = fin {
        let _ = process::terminate_pid_tree(pid, std::time::Duration::from_millis(1500));
        return Err(fail_stage(engine, &base, &mut tracker, 2, e));
    }
    tracker.done(2, Some(format!("Cliente lançado (PID {pid}).")));

    let message = format!(
        "WorkBuddy reiniciado para a conta '{}' (PID {}).",
        active.as_ref().map(|p| p.alias.as_str()).unwrap_or("?"),
        pid
    );
    tracker.finish_ok(Some(message.clone()));
    Ok(engine.finish_record(
        &base,
        &tracker,
        OperationStatus::Success,
        message,
        None,
        false,
        None,
        0,
    ))
}
