//! Camada desktop Tauri v2: comandos, eventos, bandeja de sistema, atalho global e janelas.

use crate::engine::Engine;
use crate::error::{AppError, AppResult};
use crate::models::*;
use crate::{junction, ops_capture, ops_clean, ops_control, ops_isolated, ops_junction, ops_new_capture, ops_setup, ops_swap};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

pub const TRAY_ID: &str = "main-tray";
const QUICK_LABEL: &str = "quick";
const MAIN_LABEL: &str = "main";

pub struct AppState {
    pub engine: Arc<Engine>,
}

type CmdResult<T> = Result<T, AppError>;

fn notify(app: &AppHandle) {
    let _ = app.emit("state-changed", ());
}

async fn blocking<T, F>(f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::new("internal_error", format!("A operação falhou inesperadamente: {e}")))?
}

/// Executa uma operação longa numa thread de trabalho, emitindo eventos `swap-progress`
/// e, no fim (com sucesso ou erro), `state-changed`.
async fn run_with_progress<T, F>(app: AppHandle, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut dyn FnMut(ProgressSnapshot)) -> AppResult<T> + Send + 'static,
{
    let worker_app = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let outcome = {
            let mut emit = |snapshot: ProgressSnapshot| {
                let _ = worker_app.emit("swap-progress", &snapshot);
            };
            f(&mut emit)
        };
        let _ = worker_app.emit("state-changed", ());
        outcome
    })
    .await
    .map_err(|e| AppError::new("internal_error", format!("A operação falhou inesperadamente: {e}")))?;
    result
}

// ---------------------------------------------------------------------------
// Janelas
// ---------------------------------------------------------------------------

fn show_main_window_handle(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_LABEL) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn show_quick_window_handle(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(QUICK_LABEL) {
        let _ = w.center();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = app.emit("quick-open", ());
    }
}

fn hide_quick_window_handle(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(QUICK_LABEL) {
        let _ = w.hide();
    }
}

fn toggle_quick_window_handle(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(QUICK_LABEL) {
        let visible = w.is_visible().unwrap_or(false);
        if visible {
            let _ = w.hide();
        } else {
            let _ = w.center();
            let _ = w.show();
            let _ = w.set_focus();
            let _ = app.emit("quick-open", ());
        }
    }
}

#[tauri::command]
fn show_quick_window(app: AppHandle) -> CmdResult<()> {
    show_quick_window_handle(&app);
    Ok(())
}

#[tauri::command]
fn hide_quick_window(app: AppHandle) -> CmdResult<()> {
    hide_quick_window_handle(&app);
    Ok(())
}

#[tauri::command]
fn show_main_window(app: AppHandle) -> CmdResult<()> {
    show_main_window_handle(&app);
    Ok(())
}

#[tauri::command]
fn hide_main_window(app: AppHandle) -> CmdResult<()> {
    if let Some(w) = app.get_webview_window(MAIN_LABEL) {
        let _ = w.hide();
    }
    Ok(())
}

#[tauri::command]
fn quit_app(app: AppHandle) -> CmdResult<()> {
    app.exit(0);
    Ok(())
}

// ---------------------------------------------------------------------------
// Atalho global e bandeja
// ---------------------------------------------------------------------------

fn register_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        return Err("O atalho global está vazio.".to_string());
    }
    gs.register(trimmed)
        .map_err(|e| format!("Não foi possível registar o atalho '{trimmed}': {e}"))
}

fn unregister_shortcuts(app: &AppHandle) {
    let _ = app.global_shortcut().unregister_all();
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Abrir WorkBuddy Harness", true, None::<&str>)?;
    let quick = MenuItem::with_id(app, "quick", "Troca rápida", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quick, &separator, &quit])?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("WorkBuddy Harness");
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window_handle(app),
            "quick" => show_quick_window_handle(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Estado / leitura
// ---------------------------------------------------------------------------

#[tauri::command]
async fn get_state(state: State<'_, AppState>) -> CmdResult<AppSnapshot> {
    let engine = state.engine.clone();
    blocking(move || engine.snapshot()).await
}

#[tauri::command]
async fn get_runtime(state: State<'_, AppState>) -> CmdResult<RuntimeStatus> {
    let engine = state.engine.clone();
    blocking(move || Ok(engine.build_runtime_status())).await
}

// ---------------------------------------------------------------------------
// Operações de troca / captura / lançamento
// ---------------------------------------------------------------------------

#[tauri::command]
async fn complete_wizard(
    app: AppHandle,
    state: State<'_, AppState>,
    input: WizardCompleteInput,
    force_kill: bool,
) -> CmdResult<AppSnapshot> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_setup::wizard_complete(&engine, input, force_kill, emit)
    })
    .await
}

#[tauri::command]
async fn test_isolated(
    app: AppHandle,
    state: State<'_, AppState>,
    input: IsolatedTestInput,
) -> CmdResult<IsolatedTestReport> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_setup::test_isolated_mode(&engine, input, emit)
    })
    .await
}

#[tauri::command]
async fn swap_now(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    force_kill: bool,
    relaunch: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_swap::swap_now(&engine, &profile_id, force_kill, relaunch, emit)
    })
    .await
}

#[tauri::command]
async fn launch_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_isolated::launch_profile(&engine, &profile_id, emit)
    })
    .await
}

#[tauri::command]
async fn launch_parallel(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_isolated::launch_parallel(&engine, &profile_id, emit)
    })
    .await
}

#[tauri::command]
async fn capture_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    force_kill: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_capture::capture_profile(&engine, &profile_id, force_kill, emit)
    })
    .await
}

#[tauri::command]
async fn new_clean_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    input: CreateProfileInput,
    force_kill: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_clean::new_profile_clean(&engine, input, force_kill, emit)
    })
    .await
}

#[tauri::command]
async fn new_capture_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    input: CreateProfileInput,
    force_kill: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_new_capture::new_profile_from_current(&engine, input, force_kill, emit)
    })
    .await
}

#[tauri::command]
async fn close_client(
    app: AppHandle,
    state: State<'_, AppState>,
    force_kill: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_control::close_client(&engine, force_kill, emit)
    })
    .await
}

#[tauri::command]
async fn restart_client(
    app: AppHandle,
    state: State<'_, AppState>,
    force_kill: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_control::restart_client(&engine, force_kill, emit)
    })
    .await
}

// ---------------------------------------------------------------------------
// Junction
// ---------------------------------------------------------------------------

#[tauri::command]
async fn junction_preflight(state: State<'_, AppState>) -> CmdResult<JunctionPreflightReport> {
    let engine = state.engine.clone();
    blocking(move || {
        let cfg = engine.config_snapshot();
        let target = cfg
            .active_target()
            .ok_or_else(|| AppError::not_found("Target ativo"))?;
        let vault = std::path::PathBuf::from(&cfg.vault_path);
        Ok(junction::preflight(target, &vault))
    })
    .await
}

#[tauri::command]
async fn enable_junction(
    app: AppHandle,
    state: State<'_, AppState>,
    force_kill: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_junction::enable_junction(&engine, force_kill, emit)
    })
    .await
}

#[tauri::command]
async fn undo_junction(
    app: AppHandle,
    state: State<'_, AppState>,
    force_kill: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_junction::undo_junction(&engine, force_kill, emit)
    })
    .await
}

#[tauri::command]
async fn restore_rollback(
    app: AppHandle,
    state: State<'_, AppState>,
    rollback_id: Option<String>,
    force_kill: bool,
    relaunch: bool,
) -> CmdResult<OperationRecord> {
    let engine = state.engine.clone();
    run_with_progress(app, move |emit| {
        ops_swap::restore_rollback(&engine, rollback_id.as_deref(), force_kill, relaunch, emit)
    })
    .await
}

// ---------------------------------------------------------------------------
// Perfis
// ---------------------------------------------------------------------------

#[tauri::command]
async fn update_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    input: ProfileUpdateInput,
) -> CmdResult<Profile> {
    let engine = state.engine.clone();
    let profile = blocking(move || engine.update_profile(&profile_id, input)).await?;
    notify(&app);
    Ok(profile)
}

#[tauri::command]
async fn toggle_favorite(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> CmdResult<Profile> {
    let engine = state.engine.clone();
    let profile = blocking(move || engine.toggle_favorite(&profile_id)).await?;
    notify(&app);
    Ok(profile)
}

#[tauri::command]
async fn reorder_profiles(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> CmdResult<Vec<Profile>> {
    let engine = state.engine.clone();
    let profiles = blocking(move || engine.reorder_profiles(&ids)).await?;
    notify(&app);
    Ok(profiles)
}

#[tauri::command]
async fn delete_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    delete_backup: bool,
) -> CmdResult<DeleteProfileResult> {
    let engine = state.engine.clone();
    let result = blocking(move || engine.delete_profile(&profile_id, delete_backup)).await?;
    notify(&app);
    Ok(result)
}

// ---------------------------------------------------------------------------
// Configuração / definições / credenciais
// ---------------------------------------------------------------------------

#[tauri::command]
async fn update_target(
    app: AppHandle,
    state: State<'_, AppState>,
    input: TargetUpdateInput,
) -> CmdResult<AppConfig> {
    let engine = state.engine.clone();
    let cfg = blocking(move || engine.update_target(input)).await?;
    notify(&app);
    Ok(cfg)
}

#[tauri::command]
async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    input: SettingsUpdateInput,
) -> CmdResult<UpdateSettingsResult> {
    let engine = state.engine.clone();
    let engine_work = engine.clone();
    let settings = blocking(move || engine_work.update_settings(input)).await?;
    let shortcut_error = if settings.global_shortcut_enabled {
        match register_shortcut(&app, &settings.global_shortcut) {
            Ok(()) => None,
            Err(e) => {
                unregister_shortcuts(&app);
                Some(e)
            }
        }
    } else {
        unregister_shortcuts(&app);
        None
    };
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_visible(settings.tray_enabled);
    }
    notify(&app);
    Ok(UpdateSettingsResult {
        config: engine.config_snapshot(),
        shortcut_error,
    })
}

#[tauri::command]
async fn set_active_target(
    app: AppHandle,
    state: State<'_, AppState>,
    target_id: String,
) -> CmdResult<AppSnapshot> {
    let engine = state.engine.clone();
    let engine_work = engine.clone();
    let target_id_cfg = target_id.clone();
    blocking(move || {
        if engine_work.busy_info().is_some() {
            return Err(AppError::busy());
        }
        let current = engine_work.config_snapshot();
        let Some(cur_target) = current.active_target() else {
            return Err(AppError::not_found("Target ativo"));
        };
        if current.active_target_id.as_deref() == Some(target_id_cfg.as_str()) {
            return Ok(());
        }
        if cur_target.junction.active {
            return Err(AppError::new(
                "junction_active",
                "Existe uma Junction ativa no alvo atual. Desfaça-a antes de mudar de alvo.",
            ));
        }
        if cur_target.mode != SwapMode::Isolated
            && !crate::process::detect_target_processes(cur_target).is_empty()
        {
            return Err(AppError::new(
                "client_running",
                "Feche o cliente do alvo atual antes de mudar de alvo.",
            ));
        }
        engine_work.mutate_config(move |cfg| {
            if !cfg.targets.iter().any(|t| t.id == target_id_cfg) {
                return Err(AppError::not_found("Target"));
            }
            cfg.active_target_id = Some(target_id_cfg.clone());
            Ok(())
        })
    })
    .await?;
    let snapshot = blocking(move || engine.snapshot()).await?;
    notify(&app);
    Ok(snapshot)
}

#[tauri::command]
async fn set_credential_bindings(
    app: AppHandle,
    state: State<'_, AppState>,
    target_id: String,
    bindings: Vec<CredentialBindingInput>,
) -> CmdResult<TargetConfig> {
    let engine = state.engine.clone();
    let target = blocking(move || engine.set_credential_bindings(&target_id, bindings)).await?;
    notify(&app);
    Ok(target)
}

#[tauri::command]
async fn list_credentials(
    state: State<'_, AppState>,
    filter: String,
) -> CmdResult<Vec<CredentialSummary>> {
    let engine = state.engine.clone();
    blocking(move || engine.list_os_credentials(&filter)).await
}

#[tauri::command]
async fn filter_stats(
    state: State<'_, AppState>,
    target_id: Option<String>,
) -> CmdResult<FilterStats> {
    let engine = state.engine.clone();
    blocking(move || engine.filter_stats(target_id.as_deref())).await
}

#[tauri::command]
async fn detect_installation(
    state: State<'_, AppState>,
    terms: Vec<String>,
) -> CmdResult<DetectionReport> {
    let engine = state.engine.clone();
    blocking(move || Ok(engine.detect_installation(&terms))).await
}

#[tauri::command]
async fn detect_state_folders(
    state: State<'_, AppState>,
    terms: Vec<String>,
) -> CmdResult<Vec<StateCandidate>> {
    let engine = state.engine.clone();
    blocking(move || Ok(engine.detect_state_folders(&terms))).await
}

#[tauri::command]
async fn detect_auto_setup(
    state: State<'_, AppState>,
    terms: Vec<String>,
) -> CmdResult<AutoSetupProposal> {
    let engine = state.engine.clone();
    blocking(move || Ok(engine.detect_auto_setup(&terms))).await
}

// ---------------------------------------------------------------------------
// Cofre: encriptação e localização
// ---------------------------------------------------------------------------

#[tauri::command]
async fn unlock_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    passphrase: String,
) -> CmdResult<AppSnapshot> {
    let engine = state.engine.clone();
    blocking(move || engine.unlock_vault(&passphrase)).await?;
    notify(&app);
    let engine = state.engine.clone();
    blocking(move || engine.snapshot()).await
}

#[tauri::command]
async fn lock_vault(app: AppHandle, state: State<'_, AppState>) -> CmdResult<AppSnapshot> {
    let engine = state.engine.clone();
    blocking(move || engine.lock_vault()).await?;
    notify(&app);
    let engine = state.engine.clone();
    blocking(move || engine.snapshot()).await
}

#[tauri::command]
async fn enable_encryption(
    app: AppHandle,
    state: State<'_, AppState>,
    passphrase: String,
) -> CmdResult<AppSnapshot> {
    if passphrase.trim().is_empty() {
        return Err(AppError::invalid("A frase-passe não pode estar vazia."));
    }
    let engine = state.engine.clone();
    blocking(move || engine.enable_encryption(&passphrase)).await?;
    notify(&app);
    let engine = state.engine.clone();
    blocking(move || engine.snapshot()).await
}

#[tauri::command]
async fn disable_encryption(app: AppHandle, state: State<'_, AppState>) -> CmdResult<AppSnapshot> {
    let engine = state.engine.clone();
    blocking(move || engine.disable_encryption()).await?;
    notify(&app);
    let engine = state.engine.clone();
    blocking(move || engine.snapshot()).await
}

#[tauri::command]
async fn change_vault_path(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> CmdResult<AppSnapshot> {
    let engine = state.engine.clone();
    blocking(move || engine.change_vault_path(&path)).await?;
    notify(&app);
    let engine = state.engine.clone();
    blocking(move || engine.snapshot()).await
}

// ---------------------------------------------------------------------------
// Arranque
// ---------------------------------------------------------------------------

pub fn run() {
    let engine = match Engine::open() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Erro fatal ao abrir o WorkBuddy Harness: {}", e.message);
            std::process::exit(1);
        }
    };
    let app_state = AppState { engine };

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window_handle(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_quick_window_handle(app);
                    }
                })
                .build(),
        )
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            get_state,
            get_runtime,
            complete_wizard,
            test_isolated,
            swap_now,
            launch_profile,
            launch_parallel,
            capture_profile,
            new_clean_profile,
            new_capture_profile,
            close_client,
            restart_client,
            junction_preflight,
            enable_junction,
            undo_junction,
            restore_rollback,
            update_profile,
            toggle_favorite,
            reorder_profiles,
            delete_profile,
            update_target,
            update_settings,
            set_active_target,
            set_credential_bindings,
            list_credentials,
            filter_stats,
            detect_installation,
            detect_state_folders,
            detect_auto_setup,
            unlock_vault,
            lock_vault,
            enable_encryption,
            disable_encryption,
            change_vault_path,
            show_quick_window,
            hide_quick_window,
            show_main_window,
            hide_main_window,
            quit_app,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            if let Err(e) = setup_tray(&handle) {
                eprintln!("Aviso: não foi possível criar o ícone da bandeja: {e}");
            }
            let engine = app.state::<AppState>().engine.clone();
            let cfg = engine.config_snapshot();
            if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                let _ = tray.set_visible(cfg.settings.tray_enabled);
            }
            if cfg.settings.global_shortcut_enabled && !cfg.settings.global_shortcut.trim().is_empty() {
                if let Err(e) = register_shortcut(&handle, &cfg.settings.global_shortcut) {
                    eprintln!("Aviso: {e}");
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let label = window.label().to_string();
                let app = window.app_handle().clone();
                if label == QUICK_LABEL {
                    api.prevent_close();
                    let _ = window.hide();
                    return;
                }
                if label == MAIN_LABEL {
                    let settings = app.state::<AppState>().engine.config_snapshot().settings;
                    if settings.minimize_to_tray && settings.tray_enabled {
                        api.prevent_close();
                        let _ = window.hide();
                    } else {
                        app.exit(0);
                    }
                }
            }
        });

    builder
        .run(tauri::generate_context!())
        .expect("erro ao executar a aplicação WorkBuddy Harness");
}
