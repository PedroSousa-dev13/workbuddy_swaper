//! Assistente inicial, captura inicial e teste do modo Isolado.

use crate::engine::{Engine, RecordBase};
use crate::error::{AppError, AppResult};
use crate::filter::{collect_managed, PathFilter};
use crate::models::*;
use crate::ops_helpers::*;
use crate::process::{self, TemplateCtx};
use crate::progress::ProgressTracker;
use crate::snapshot::{self, CaptureRoot};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const WIZARD_CAPTURE_PLAN: &[(&str, &str)] = &[
    ("verify_process", "A verificar o cliente"),
    ("close_client", "A fechar cliente"),
    ("capture", "A capturar snapshot inicial"),
    ("verify_hash", "A verificar SHA-256"),
    ("relaunch", "A relançar cliente"),
];

fn restore_config(engine: &Engine, previous: &AppConfig) -> AppResult<()> {
    {
        let mut guard = engine.config.write();
        *guard = previous.clone();
    }
    engine.persist_config(previous)
}

/// Fecha o cliente, captura o estado atual para o perfil inicial e relança se necessário.
#[allow(clippy::too_many_arguments)]
fn wizard_capture_initial(
    engine: &Engine,
    profile_id: &str,
    target: &TargetConfig,
    vault: &Path,
    filter: &PathFilter,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<()> {
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = "Captura inicial (assistente)".to_string();
    let profile: Profile = engine
        .config_snapshot()
        .target(&target.id)
        .and_then(|t| t.profile(profile_id))
        .cloned()
        .ok_or_else(|| AppError::not_found("Perfil"))?;
    let base = RecordBase::new(&op_id, "capture", &title, target, None, Some(&profile));
    let _guard = engine.begin_op("capture", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "capture", &title, WIZARD_CAPTURE_PLAN, emit);
    tracker.initial();

    // Fase 0 — verificar
    tracker.start(0, Some("A verificar o executável, o cofre e o estado atual…".to_string()));
    let ctx_res: AppResult<(Option<crate::crypto::VaultKey>, Vec<process::MatchedProcess>)> = (|| {
        let key = engine.unlocked_key()?;
        let exe = target.executable_path.trim();
        if exe.is_empty() || !Path::new(exe).is_file() {
            return Err(AppError::new(
                "executable_missing",
                "O executável do WorkBuddy não está configurado ou não existe.",
            ));
        }
        let matched = process::detect_target_processes(target);
        Ok((key, matched))
    })();
    let (key, matched) = match ctx_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    let client_was_running = !matched.is_empty();
    if matched.is_empty() {
        if let Err(e) = process::wait_for_locks(&target.state_paths, filter, target.lock_timeout_ms) {
            return Err(fail_stage(engine, &base, &mut tracker, 0, e));
        }
        tracker.done(0, Some("Cliente fechado; pastas de estado acessíveis.".to_string()));
    } else {
        tracker.done(
            0,
            Some(format!("{} processo(s) do cliente em execução.", matched.len())),
        );
    }

    // Fase 1 — fechar cliente
    if matched.is_empty() {
        tracker.skip(1, Some("O cliente já estava fechado.".to_string()));
    } else {
        tracker.start(1, Some(format!("A fechar {} processo(s) do cliente…", matched.len())));
        match process::close_target_processes(target, force_kill) {
            Ok(out) => {
                if let Err(e) = process::wait_for_locks(&target.state_paths, filter, target.lock_timeout_ms) {
                    return Err(fail_stage(engine, &base, &mut tracker, 1, e));
                }
                tracker.done(1, Some(format!("Cliente fechado ({} processo(s)).", out.pids.len())));
            }
            Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
        }
    }

    // Fase 2 — capturar snapshot inicial
    tracker.start(2, Some("A capturar o estado atual para o novo perfil…".to_string()));
    let capture_res: AppResult<(SnapshotInfo, u64)> = (|| {
        let roots: Vec<CaptureRoot> = match target.mode {
            SwapMode::SnapshotSwap | SwapMode::Junction => original_capture_roots(target),
            SwapMode::Isolated => {
                let sp = target.state_paths.first().ok_or_else(|| {
                    AppError::invalid("O modo Isolado exige uma pasta de estado.")
                })?;
                vec![CaptureRoot {
                    root_id: "data".to_string(),
                    label: if sp.label.trim().is_empty() {
                        "data".to_string()
                    } else {
                        sp.label.clone()
                    },
                    kind: PathKind::Dir,
                    source_path: PathBuf::from(&sp.path),
                    manifest_source_path: sp.path.clone(),
                }]
            }
        };
        let mut total_files = 0u64;
        for root in &roots {
            let state = StatePath {
                id: root.root_id.clone(),
                label: root.label.clone(),
                path: root.source_path.to_string_lossy().to_string(),
                kind: root.kind.clone(),
            };
            total_files += collect_managed(&state, filter)?.len() as u64;
        }
        if total_files == 0 {
            return Err(AppError::new(
                "capture_empty",
                "Não foram encontrados dados do WorkBuddy nas pastas configuradas. Inicie sessão no cliente antes de capturar ou escolha 'Conta limpa / login'.",
            ));
        }
        let outcome = do_capture(vault, profile_id, target, roots, filter, key.as_ref(), true)?;
        store_profile_snapshot(engine, &target.id, profile_id, &outcome.info, true)?;
        Ok((outcome.info, outcome.bytes_copied))
    })();
    let (info, bytes_copied) = match capture_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 2, e)),
    };
    tracker.done(
        2,
        Some(format!(
            "Snapshot inicial capturado: {} ficheiro(s), {}.",
            info.file_count,
            format_bytes(info.total_bytes)
        )),
    );

    // Fase 3 — verificar SHA-256
    tracker.start(3, Some("A verificar a integridade SHA-256 do snapshot inicial…".to_string()));
    let verify_res: AppResult<(u64, u64)> = (|| {
        let manifest = snapshot::read_manifest(vault, profile_id)?
            .ok_or_else(|| AppError::new("snapshot_corrupt", "Manifesto do snapshot inicial em falta."))?;
        snapshot::verify_snapshot(vault, profile_id, &manifest, key.as_ref())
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

    // Fase 4 — relançar (se o cliente estava aberto)
    if !client_was_running {
        tracker.skip(4, Some("O cliente estava fechado; não é necessário relançar.".to_string()));
    } else if !target.relaunch_after_swap {
        tracker.skip(4, Some("Relançamento automático desativado nas definições do alvo.".to_string()));
    } else {
        tracker.start(4, Some("A relançar o cliente…".to_string()));
        let profile_now = engine
            .config_snapshot()
            .target(&target.id)
            .and_then(|t| t.profile(profile_id))
            .cloned();
        match spawn_for_profile(vault, target, profile_now.as_ref(), target.mode == SwapMode::Isolated) {
            Ok(pid) => tracker.done(4, Some(format!("Cliente relançado (PID {pid})."))),
            Err(e) => {
                // O snapshot e a configuração estão válidos; registar aviso sem falhar o assistente.
                tracker.warn_done(4, format!("Snapshot capturado, mas o relançamento falhou: {}", e.message));
            }
        }
    }

    let message = format!(
        "Snapshot inicial '{}' capturado: {} ficheiro(s), {}.",
        profile.alias,
        info.file_count,
        format_bytes(info.total_bytes)
    );
    tracker.finish_ok(Some(message.clone()));
    engine.finish_record(
        &base,
        &tracker,
        OperationStatus::Success,
        message,
        None,
        false,
        None,
        bytes_copied,
    );
    Ok(())
}

/// Conclui o assistente de 3 passos: cria/atualiza o alvo, cria o perfil inicial e,
/// opcionalmente, captura o estado atual do WorkBuddy.
pub fn wizard_complete(
    engine: &Engine,
    input: WizardCompleteInput,
    force_kill: bool,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<AppSnapshot> {
    if input.target_name.trim().is_empty() {
        return Err(AppError::invalid("O nome do alvo não pode estar vazio."));
    }
    if input.profile_alias.trim().is_empty() {
        return Err(AppError::invalid("O alias do perfil inicial não pode estar vazio."));
    }
    if input.state_paths.is_empty() {
        return Err(AppError::invalid("Configure pelo menos uma pasta/ficheiro de estado."));
    }
    if input.mode == SwapMode::Isolated {
        if input.state_paths.len() != 1 || input.state_paths[0].kind != PathKind::Dir {
            return Err(AppError::invalid(
                "O modo Isolado exige exatamente uma pasta de estado (tipo pasta).",
            ));
        }
        process::isolated_templates_valid(&input.isolated).map_err(AppError::invalid)?;
    }
    if let Err(msg) = PathFilter::new(&input.includes, &input.excludes) {
        return Err(msg);
    }

    let previous_cfg = engine.config_snapshot();
    let vault = PathBuf::from(&previous_cfg.vault_path);
    fs::create_dir_all(&vault)?;

    let target_id = uuid::Uuid::new_v4().to_string();
    engine.mutate_config(|cfg| {
        let mut target = TargetConfig::new_empty(input.target_name.trim());
        target.id = target_id.clone();
        cfg.targets.push(target);
        cfg.active_target_id = Some(target_id.clone());
        cfg.onboarding_complete = true;
        Ok(())
    })?;

    let target_update = TargetUpdateInput {
        id: target_id.clone(),
        name: input.target_name.clone(),
        executable_path: input.executable_path.clone(),
        launch_args: input.launch_args.clone(),
        state_paths: input.state_paths.clone(),
        mode: input.mode.clone(),
        process_names: input.process_names.clone(),
        process_terms: input.process_terms.clone(),
        includes: input.includes.clone(),
        excludes: input.excludes.clone(),
        env: input.env.clone(),
        isolated: input.isolated.clone(),
        close_timeout_ms: input.close_timeout_ms,
        lock_timeout_ms: input.lock_timeout_ms,
        auto_kill: input.auto_kill,
        relaunch_after_swap: input.relaunch_after_swap,
    };
    if let Err(e) = engine.update_target(target_update) {
        let _ = restore_config(engine, &previous_cfg);
        return Err(e);
    }

    let now = crate::engine::now_iso();
    let profile_id = uuid::Uuid::new_v4().to_string();
    let color = if input.profile_color.trim().starts_with('#') {
        input.profile_color.trim().to_string()
    } else {
        "#ffb454".to_string()
    };
    let initial_profile = Profile {
        id: profile_id.clone(),
        alias: input.profile_alias.trim().to_string(),
        identifier: input.profile_identifier.trim().to_string(),
        tag: input.profile_tag.trim().to_string(),
        color,
        notes: input.profile_notes.clone(),
        favorite: false,
        order: 0,
        extra_args: Vec::new(),
        env: Vec::new(),
        created_at: now.clone(),
        updated_at: now,
        last_used_at: None,
        awaiting_auth: true,
        snapshot: None,
    };
    let profile_for_cfg = initial_profile.clone();
    let target_id_for_cfg = target_id.clone();
    let profile_id_for_cfg = profile_id.clone();
    if let Err(e) = engine.mutate_config(move |cfg| {
        let t = cfg
            .targets
            .iter_mut()
            .find(|t| t.id == target_id_for_cfg)
            .ok_or_else(|| AppError::not_found("Target"))?;
        t.profiles.push(profile_for_cfg);
        t.active_profile_id = Some(profile_id_for_cfg.clone());
        Ok(())
    }) {
        let _ = restore_config(engine, &previous_cfg);
        return Err(e);
    }

    let target = match engine.config_snapshot().target(&target_id).cloned() {
        Some(t) => t,
        None => {
            let _ = restore_config(engine, &previous_cfg);
            return Err(AppError::not_found("Target"));
        }
    };

    if input.capture_current_state {
        let filter = match PathFilter::new(&target.includes, &target.excludes) {
            Ok(f) => f,
            Err(e) => {
                let _ = restore_config(engine, &previous_cfg);
                return Err(e);
            }
        };
        if let Err(e) = wizard_capture_initial(engine, &profile_id, &target, &vault, &filter, force_kill, emit) {
            let _ = snapshot::remove_profile_storage(&vault, &profile_id);
            let _ = restore_config(engine, &previous_cfg);
            return Err(e);
        }
    } else {
        let message = format!(
            "Assistente concluído: perfil '{}' criado em modo {} (conta limpa, por autenticar).",
            initial_profile.alias,
            target.mode.label_pt()
        );
        engine.log_simple(
            "wizard",
            "Configuração inicial concluída",
            OperationStatus::Success,
            message,
            Some(&target),
            None,
            Some(&initial_profile),
            0,
            None,
        );
    }

    engine.snapshot()
}

// ---------------------------------------------------------------------------
// Teste do modo Isolado
// ---------------------------------------------------------------------------

pub fn test_isolated_mode(
    engine: &Engine,
    input: IsolatedTestInput,
    emit: &mut dyn FnMut(ProgressSnapshot),
) -> AppResult<IsolatedTestReport> {
    let op_id = uuid::Uuid::new_v4().to_string();
    let title = "Teste do modo Isolado".to_string();
    let base = RecordBase::no_target(&op_id, "test_isolated", &title);
    let _guard = engine.begin_op("test_isolated", &title, &op_id)?;
    let mut tracker = ProgressTracker::new(&op_id, "test_isolated", &title, ISOLATED_TEST_PLAN, emit);
    tracker.initial();

    // Fase 0 — preparar pasta de teste
    tracker.start(0, Some("A validar o executável e os marcadores de isolamento…".to_string()));
    let prep_res: AppResult<(tempfile::TempDir, PathBuf, PathBuf, Vec<String>, Vec<(String, String)>)> = (|| {
        let templates = IsolatedConfig {
            allow_parallel: false,
            args_template: input.args_template.clone(),
            env_template: input.env_template.clone(),
        };
        process::isolated_templates_valid(&templates).map_err(AppError::invalid)?;
        let exe = PathBuf::from(input.executable_path.trim());
        if input.executable_path.trim().is_empty() || !exe.is_file() {
            return Err(AppError::new(
                "executable_missing",
                "O executável indicado não existe. Escolha um executável válido para o teste.",
            ));
        }
        let vault = engine.vault_path();
        let wbh_dir = vault.join(".wbh");
        fs::create_dir_all(&wbh_dir)?;
        let temp = tempfile::Builder::new()
            .prefix("isolated-test-")
            .tempdir_in(&wbh_dir)?;
        let profile_dir = temp.path().join("data");
        fs::create_dir_all(&profile_dir)?;
        let ctx = TemplateCtx {
            profile_dir: profile_dir.to_string_lossy().to_string(),
            vault: vault.to_string_lossy().to_string(),
            profile_id: "teste".to_string(),
            profile_alias: "teste".to_string(),
            target_name: "teste".to_string(),
        };
        let mut args: Vec<String> = input
            .base_args
            .iter()
            .map(|a| process::expand_template(a, &ctx))
            .collect();
        for a in &input.args_template {
            args.push(process::expand_template(a, &ctx));
        }
        let mut env: Vec<(String, String)> = input
            .env
            .iter()
            .filter(|e| !e.key.trim().is_empty())
            .map(|e| (e.key.clone(), process::expand_template(&e.value, &ctx)))
            .collect();
        for e in &input.env_template {
            if !e.key.trim().is_empty() {
                env.push((e.key.clone(), process::expand_template(&e.value, &ctx)));
            }
        }
        Ok((temp, exe, profile_dir, args, env))
    })();
    let (temp_guard, exe, profile_dir, args, env) = match prep_res {
        Ok(v) => v,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 0, e)),
    };
    tracker.done(
        0,
        Some(format!(
            "Pasta de teste criada em '{}'.",
            temp_guard.path().display()
        )),
    );

    // Fase 1 — lançar
    tracker.start(1, Some("A lançar o cliente em modo isolado para teste…".to_string()));
    let cwd = exe.parent().filter(|p| p.is_dir());
    let pid = match process::spawn_detached(&exe, &args, &env, cwd) {
        Ok(pid) => pid,
        Err(e) => return Err(fail_stage(engine, &base, &mut tracker, 1, e)),
    };
    tracker.done(1, Some(format!("Processo de teste lançado (PID {pid}).")));

    // Fase 2 — observar
    tracker.start(2, Some("A observar durante alguns segundos se o processo permanece ativo e cria dados…".to_string()));
    let start = Instant::now();
    let mut ever_alive = false;
    loop {
        let alive = process::pid_alive(pid);
        if alive {
            ever_alive = true;
        }
        if start.elapsed() >= Duration::from_millis(2600) {
            break;
        }
        if !alive {
            thread::sleep(Duration::from_millis(250));
            break;
        }
        thread::sleep(Duration::from_millis(160));
    }
    let stayed_alive = process::pid_alive(pid) && ever_alive;
    let (files_created, bytes_created) = dir_file_stats(&profile_dir);
    let elapsed_ms = start.elapsed().as_millis() as u64;
    tracker.done(
        2,
        Some(format!(
            "Processo {}, {} ficheiro(s) e {} criados na pasta de teste.",
            if stayed_alive { "permaneceu ativo" } else { "terminou cedo" },
            files_created,
            format_bytes(bytes_created)
        )),
    );

    // Fase 3 — terminar processo de teste
    tracker.start(3, Some("A terminar o processo de teste e limpar a pasta temporária…".to_string()));
    let _ = process::terminate_pid_tree(pid, Duration::from_millis(1800));
    drop(temp_guard);
    tracker.done(3, Some("Processo de teste terminado e pasta temporária removida.".to_string()));

    let success = stayed_alive && (files_created > 0 || bytes_created > 0);
    let message = if success {
        format!(
            "O cliente permaneceu ativo e criou {} ficheiro(s) ({}) dentro da pasta isolada em {} ms. O isolamento parece funcional.",
            files_created,
            format_bytes(bytes_created),
            elapsed_ms
        )
    } else if !stayed_alive {
        format!(
            "O processo terminou antes de ser observado ({} ms). Verifique se os argumentos/variáveis de ambiente do modelo estão corretos para este executável.{}",
            elapsed_ms,
            if bytes_created > 0 {
                format!(" Foram criados {} ficheiro(s) ({}) na pasta de teste.", files_created, format_bytes(bytes_created))
            } else {
                String::new()
            }
        )
    } else {
        format!(
            "O processo permaneceu ativo, mas não criou dados dentro da pasta isolada em {} ms. O cliente pode estar a usar outra localização; reveja os marcadores {{profile_dir}}.",
            elapsed_ms
        )
    };
    let report = IsolatedTestReport {
        success,
        message: message.clone(),
        elapsed_ms,
        pid: Some(pid),
        stayed_alive,
        files_created,
        bytes_created,
        exit_code: None,
    };
    tracker.finish_ok(Some(message.clone()));
    engine.finish_record(
        &base,
        &tracker,
        OperationStatus::Success,
        message,
        None,
        false,
        None,
        bytes_created,
    );
    Ok(report)
}
