//! Testes de integração do núcleo do WorkBuddy Harness.

use std::fs;
use workbuddy_harness_lib::crypto;
use workbuddy_harness_lib::engine::Engine;
use workbuddy_harness_lib::error::AppResult;
use workbuddy_harness_lib::filter::PathFilter;
use workbuddy_harness_lib::junction;
use workbuddy_harness_lib::models::*;
use workbuddy_harness_lib::{ops_new_capture, ops_setup, ops_swap};

#[test]
fn filter_include_exclude_rules() -> AppResult<()> {
    let includes: Vec<String> = ["Cookies", "Local Storage", "Network", "auth*", "config.json", "*.db"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let excludes: Vec<String> = ["Cache", "*.log", "logs"].iter().map(|s| s.to_string()).collect();
    let filter = PathFilter::new(&includes, &excludes)?;

    assert!(filter.has_includes());
    assert!(filter.is_included("Cookies"));
    assert!(filter.is_included("Default/Cookies"));
    assert!(filter.is_included("Default/Local Storage/leveldb/000003.ldb"));
    assert!(filter.is_included("Default/Network/Cookies"));
    assert!(filter.is_included("auth.json"));
    assert!(filter.is_included("sub/dir/config.json"));
    assert!(filter.is_included("data/session.db"));
    assert!(filter.is_included("Nested/Cacheless/keep.db"));

    assert!(!filter.is_included("Cache/data_0"));
    assert!(!filter.is_included("Default/Cache/data_1"));
    assert!(!filter.is_included("Default/logs/main.txt"));
    assert!(!filter.is_included("main.log"));
    assert!(!filter.is_included("unrelated.txt"));
    assert!(!filter.is_included("sub/unrelated/config.bak"));

    let wildcard = PathFilter::new(&[], &["Cache".to_string(), "*.tmp".to_string()])?;
    assert!(!wildcard.has_includes());
    assert!(wildcard.is_included("anything/here.txt"));
    assert!(!wildcard.is_included("x/Cache/abc.bin"));
    assert!(!wildcard.is_included("a/b.tmp"));

    assert!(PathFilter::new(&["[".to_string()], &[]).is_err());
    Ok(())
}

#[test]
fn crypto_encrypt_decrypt_and_tamper_detection() -> AppResult<()> {
    let tmp = tempfile::tempdir()?;
    let vault = tmp.path().join("vault");
    fs::create_dir_all(&vault)?;
    assert!(!crypto::is_encryption_initialized(&vault));

    let (key, marker) = crypto::create_key_and_marker("frase-de-teste-forte")?;
    crypto::write_marker(&vault, &marker)?;
    assert!(crypto::is_encryption_initialized(&vault));

    let wrong = crypto::unlock(&vault, "frase-errada");
    assert!(wrong.is_err());

    let unlocked = crypto::unlock(&vault, "frase-de-teste-forte")?;
    assert_eq!(*unlocked, *key);

    let plain: Vec<u8> = b"conteudo sensivel da sessao WorkBuddy 1234567890".repeat(120);
    let mut encrypted: Vec<u8> = Vec::new();
    crypto::encrypt_reader_to_writer(&mut plain.as_slice(), &mut encrypted, &key)?;
    assert!(encrypted.starts_with(b"WBH1"));
    assert_ne!(encrypted, plain);

    let enc_path = vault.join("sample.bin");
    fs::write(&enc_path, &encrypted)?;
    assert!(crypto::is_encrypted_file(&enc_path)?);

    let mut decrypted: Vec<u8> = Vec::new();
    crypto::decrypt_reader_to_writer(&mut encrypted.as_slice(), &mut decrypted, &key, &enc_path)?;
    assert_eq!(decrypted, plain);

    // Alterar um byte do texto cifrado tem de falhar a autenticação GCM.
    let mut tampered = encrypted.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    let mut out: Vec<u8> = Vec::new();
    let res = crypto::decrypt_reader_to_writer(&mut tampered.as_slice(), &mut out, &key, &enc_path);
    assert!(res.is_err());

    crypto::remove_marker(&vault)?;
    assert!(!crypto::is_encryption_initialized(&vault));
    Ok(())
}

#[test]
fn junction_link_roundtrip() -> AppResult<()> {
    if !junction::platform_supported() {
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    let target_dir = tmp.path().join("live-data");
    fs::create_dir_all(target_dir.join("nested"))?;
    fs::write(target_dir.join("nested").join("file.txt"), b"conteudo")?;
    let link = tmp.path().join("fixed-path");

    junction::create_link(&target_dir, &link)?;
    assert!(junction::is_link(&link));
    assert!(junction::link_points_to(&link, &target_dir));
    assert_eq!(fs::read(link.join("nested").join("file.txt"))?, b"conteudo");

    junction::delete_link(&link)?;
    assert!(!junction::is_link(&link));
    // A remoção do ponto de reanálise não pode deixar uma pasta vazia no caminho.
    assert!(!link.exists(), "o caminho da ligação deve ficar livre após delete_link");
    Ok(())
}

#[test]
fn junction_repoint_and_broken_link_detection() -> AppResult<()> {
    if !junction::platform_supported() {
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    let target_a = tmp.path().join("live-a");
    let target_b = tmp.path().join("live-b");
    fs::create_dir_all(&target_a)?;
    fs::create_dir_all(&target_b)?;
    fs::write(target_a.join("marker.txt"), b"perfil A")?;
    fs::write(target_b.join("marker.txt"), b"perfil B")?;
    let link = tmp.path().join("state-root");

    // Criar, remover e recriar no mesmo caminho (reposicionamento de conta).
    junction::create_link(&target_a, &link)?;
    assert!(junction::link_points_to(&link, &target_a));
    junction::delete_link(&link)?;
    assert!(!link.exists());
    junction::create_link(&target_b, &link)?;
    assert!(junction::is_link(&link));
    assert!(junction::link_points_to(&link, &target_b));
    assert_eq!(fs::read(link.join("marker.txt"))?, b"perfil B");

    // Uma junction cujo destino desapareceu continua a ser detetada e removível.
    junction::delete_link(&link)?;
    junction::create_link(&target_a, &link)?;
    fs::remove_dir_all(&target_a)?;
    assert!(!target_a.exists());
    assert!(junction::is_link(&link), "junction quebrada deve ser reconhecida");
    assert_eq!(
        junction::link_target(&link).map(|p| p.to_string_lossy().to_lowercase()),
        Some(target_a.to_string_lossy().to_lowercase())
    );
    junction::delete_link(&link)?;
    assert!(!junction::is_link(&link));
    assert!(!link.exists());
    Ok(())
}

fn wizard_input(exe: &std::path::Path, state_dir: &std::path::Path) -> WizardCompleteInput {
    WizardCompleteInput {
        target_name: "WorkBuddy Teste".to_string(),
        executable_path: exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        state_paths: vec![StatePath {
            id: String::new(),
            label: "Dados".to_string(),
            path: state_dir.to_string_lossy().to_string(),
            kind: PathKind::Dir,
        }],
        mode: SwapMode::SnapshotSwap,
        process_names: Vec::new(),
        process_terms: Vec::new(),
        includes: Vec::new(),
        excludes: DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect(),
        env: Vec::new(),
        isolated: IsolatedConfig::default(),
        close_timeout_ms: 600,
        lock_timeout_ms: 300,
        auto_kill: false,
        relaunch_after_swap: false,
        capture_current_state: true,
        profile_alias: "Conta A".to_string(),
        profile_identifier: "a@exemplo.pt".to_string(),
        profile_tag: "trabalho".to_string(),
        profile_color: "#ffb454".to_string(),
        profile_notes: String::new(),
    }
}

#[test]
fn snapshot_swap_capture_swap_divergence_and_rollback() -> AppResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let vault = root.join("vault");
    let state = root.join("state");
    fs::create_dir_all(state.join("sub"))?;
    fs::create_dir_all(state.join("Cache"))?;
    fs::create_dir_all(state.join("logs"))?;
    fs::write(state.join("a.txt"), b"conta A")?;
    fs::write(state.join("sub").join("b.bin"), [1u8, 2, 3, 4, 5])?;
    fs::write(state.join("Cache").join("cache.bin"), b"cache excluida")?;
    fs::write(state.join("logs").join("app.log"), b"log excluido")?;
    let exe = root.join("fake-workbuddy.exe");
    fs::write(&exe, b"executavel ficticio para testes")?;

    let engine = Engine::open_at(
        root.join("config.json"),
        root.join("history.json"),
        vault.clone(),
    )?;

    let mut events: Vec<ProgressSnapshot> = Vec::new();
    let snap = {
        let mut emit = |p: ProgressSnapshot| events.push(p);
        ops_setup::wizard_complete(&engine, wizard_input(&exe, &state), false, &mut emit)?
    };
    assert!(snap.config.onboarding_complete);
    assert_eq!(snap.profiles.len(), 1);
    let profile_a = snap.profiles[0].profile.clone();
    assert!(!profile_a.awaiting_auth);
    let snap_a = profile_a.snapshot.clone().expect("snapshot inicial");
    // Apenas a.txt e sub/b.bin; Cache e logs ficam excluídos.
    assert_eq!(snap_a.file_count, 2);
    assert!(!events.is_empty());
    assert!(events.iter().any(|e| e.status == ProgressStatus::Done));

    // Alterar o estado em disco para representar a conta B e capturá-la num novo perfil.
    fs::remove_file(state.join("a.txt"))?;
    fs::remove_dir_all(state.join("sub"))?;
    fs::write(state.join("a.txt"), b"conta B actualizada")?;
    fs::write(state.join("notes.txt"), b"notas da conta B")?;

    let mut emit = |_p: ProgressSnapshot| {};
    let record_b = ops_new_capture::new_profile_from_current(
        &engine,
        CreateProfileInput {
            alias: "Conta B".to_string(),
            identifier: "b@exemplo.pt".to_string(),
            tag: "cliente".to_string(),
            color: "#5ad1e6".to_string(),
            notes: String::new(),
            extra_args: Vec::new(),
            env: Vec::new(),
        },
        false,
        &mut emit,
    )?;
    assert_eq!(record_b.status, OperationStatus::Success);
    assert_eq!(record_b.kind, "new_capture");

    let cfg_b = engine.config_snapshot();
    let target_b = cfg_b.active_target().expect("target ativo");
    assert_eq!(target_b.profiles.len(), 2);
    let profile_b = target_b
        .profiles
        .iter()
        .find(|p| p.alias == "Conta B")
        .expect("perfil B")
        .clone();
    assert_eq!(target_b.active_profile_id.as_deref(), Some(profile_b.id.as_str()));
    assert!(!profile_b.awaiting_auth);
    assert_eq!(profile_b.snapshot.as_ref().map(|s| s.file_count), Some(2));

    // Trocar de B para A (Swap Atómico): deve guardar B, criar rollback, aplicar A e verificar.
    let record_swap = ops_swap::swap_now(&engine, &profile_a.id, false, false, &mut emit)?;
    assert_eq!(record_swap.status, OperationStatus::Success);
    assert_eq!(record_swap.kind, "swap");
    assert_eq!(record_swap.rollback_id.as_deref().map(|s| !s.is_empty()), Some(true));
    assert!(record_swap.stages.iter().any(|s| s.id == "apply" && s.status == StageStatus::Done));
    assert!(record_swap.stages.iter().any(|s| s.id == "verify_hash" && s.status == StageStatus::Done));

    assert_eq!(fs::read(state.join("a.txt"))?, b"conta A");
    assert_eq!(fs::read(state.join("sub").join("b.bin"))?, [1u8, 2, 3, 4, 5]);
    assert!(!state.join("notes.txt").exists());
    // Ficheiros excluídos pelos filtros não são geridos: permanecem intactos no disco.
    assert_eq!(fs::read(state.join("Cache").join("cache.bin"))?, b"cache excluida");
    assert_eq!(fs::read(state.join("logs").join("app.log"))?, b"log excluido");
    let cfg_a = engine.config_snapshot();
    assert_eq!(cfg_a.active_target().and_then(|t| t.active_profile_id.clone()), Some(profile_a.id.clone()));

    // A conta B foi guardada automaticamente antes de ser substituída.
    let b_after = engine
        .config_snapshot()
        .active_target()
        .and_then(|t| t.profile(&profile_b.id))
        .cloned()
        .expect("perfil B");
    assert_eq!(b_after.snapshot.as_ref().map(|s| s.file_count), Some(2));
    let manifest_b = workbuddy_harness_lib::snapshot::read_manifest(&vault, &profile_b.id)?
        .expect("manifesto B");
    let rels_b: Vec<String> = manifest_b.roots[0]
        .entries
        .iter()
        .map(|e| e.rel_path.clone())
        .collect();
    assert!(rels_b.contains(&"a.txt".to_string()));
    assert!(rels_b.contains(&"notes.txt".to_string()));

    // Divergência: editar o estado ativo sem capturar.
    fs::write(state.join("a.txt"), b"conta A editada sem guardar")?;
    let views = engine.snapshot()?.profiles;
    let view_a = views
        .iter()
        .find(|v| v.profile.id == profile_a.id)
        .expect("vista A");
    assert!(view_a.divergent, "a conta ativa deve mostrar alterações por guardar");
    assert!(view_a.is_active);

    // Restaurar o último rollback (criado na troca B -> A): deve repor B e reativá-la.
    let record_rollback = ops_swap::restore_rollback(&engine, None, false, false, &mut emit)?;
    assert_eq!(record_rollback.status, OperationStatus::Success);
    assert_eq!(record_rollback.kind, "rollback");
    assert_eq!(fs::read(state.join("a.txt"))?, b"conta B actualizada");
    assert_eq!(fs::read(state.join("notes.txt"))?, b"notas da conta B");
    assert!(!state.join("sub").join("b.bin").exists());
    let cfg_after = engine.config_snapshot();
    assert_eq!(
        cfg_after.active_target().and_then(|t| t.active_profile_id.clone()),
        Some(profile_b.id.clone())
    );

    // O mesmo rollback não pode ser restaurado duas vezes.
    let rb_id = record_swap.rollback_id.clone().expect("rollback id");
    let again = ops_swap::restore_rollback(&engine, Some(&rb_id), false, false, &mut emit);
    assert!(again.is_err());

    // Histórico contém as operações registadas.
    let history = engine.history_snapshot();
    assert!(history.iter().any(|r| r.kind == "swap" && r.status == OperationStatus::Success));
    assert!(history.iter().any(|r| r.kind == "rollback" && r.status == OperationStatus::Success));
    assert!(history.iter().any(|r| r.kind == "new_capture" && r.status == OperationStatus::Success));

    Ok(())
}

#[test]
fn auto_setup_selection_prefers_session_markers_and_ignores_bulk() -> AppResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("app-state");
    fs::create_dir_all(root.join("auth"))?;
    fs::create_dir_all(root.join("storage").join("nested"))?;
    fs::create_dir_all(root.join("workspace"))?;
    fs::create_dir_all(root.join("logs"))?;
    fs::create_dir_all(root.join("cache"))?;
    fs::create_dir_all(root.join("Settings"))?;
    fs::write(root.join("auth").join("session.json"), b"{\"account\":\"a\"}")?;
    fs::write(root.join("storage").join("nested").join("state.bin"), [1u8, 2, 3, 4])?;
    fs::write(root.join("keyblob"), b"chave")?;
    fs::write(root.join("settings.json"), b"{}")?;
    fs::write(root.join("workspace").join("project.bin"), vec![0u8; 4096])?;
    fs::write(root.join("logs").join("main.log"), b"log")?;
    fs::write(root.join("cache").join("c.bin"), b"cache")?;
    fs::write(root.join("Settings").join("settings.dat"), b"pacote")?;

    let selection = workbuddy_harness_lib::detect::select_auto_state_paths(
        std::slice::from_ref(&root),
        &[],
    );
    assert!(!selection.generic_fallback);
    let names: Vec<String> = selection
        .state_paths
        .iter()
        .map(|sp| sp.path.rsplit(['\\', '/']).next().unwrap_or("").to_string())
        .collect();
    assert!(names.contains(&"auth".to_string()));
    assert!(names.contains(&"storage".to_string()));
    assert!(names.contains(&"keyblob".to_string()));
    assert!(names.contains(&"settings.json".to_string()));
    for bulk in ["workspace", "logs", "cache", "Settings"] {
        assert!(!names.contains(&bulk.to_string()), "não deve selecionar {bulk}");
    }
    assert!(selection.state_paths.iter().all(|sp| fs::metadata(&sp.path).is_ok()));
    assert_eq!(selection.selected_files, 4);
    assert!(selection.selected_bytes > 0);

    // Uma raiz excluída (ex.: cofre do harness) nunca é analisada.
    let excluded_selection = workbuddy_harness_lib::detect::select_auto_state_paths(
        std::slice::from_ref(&root),
        std::slice::from_ref(&root),
    );
    assert!(excluded_selection.state_paths.is_empty());
    assert!(excluded_selection.selected_files == 0);

    // Sem marcadores fortes: fallback para pastas candidatas pequenas, inteiras.
    let generic = tmp.path().join("plain-state");
    fs::create_dir_all(generic.join("workspace"))?;
    fs::write(generic.join("workspace").join("file.txt"), b"dados")?;
    let fallback = workbuddy_harness_lib::detect::select_auto_state_paths(
        std::slice::from_ref(&generic),
        &[],
    );
    assert!(fallback.generic_fallback);
    assert_eq!(fallback.state_paths.len(), 1);
    assert_eq!(fallback.state_paths[0].path, generic.to_string_lossy().to_string());
    assert_eq!(fallback.state_paths[0].kind, PathKind::Dir);
    Ok(())
}

#[test]
fn auto_setup_builds_working_wizard_configuration() -> AppResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let state = root.join("wb-state");
    fs::create_dir_all(state.join("auth"))?;
    fs::create_dir_all(state.join("storage"))?;
    fs::create_dir_all(state.join("workspace"))?;
    fs::write(state.join("auth").join("account.json"), b"{\"account\":\"principal\"}")?;
    fs::write(state.join("storage").join("session.bin"), [9u8, 8, 7, 6])?;
    fs::write(state.join("keyblob"), b"blob")?;
    fs::write(state.join("workspace").join("grande.bin"), vec![0u8; 8192])?;

    let selection = workbuddy_harness_lib::detect::select_auto_state_paths(
        std::slice::from_ref(&state),
        &[],
    );
    assert!(!selection.state_paths.is_empty());

    let exe = root.join("fake-workbuddy.exe");
    fs::write(&exe, b"executavel ficticio")?;

    let engine = Engine::open_at(
        root.join("config.json"),
        root.join("history.json"),
        root.join("vault"),
    )?;
    let mut input = wizard_input(&exe, &state);
    input.state_paths = selection.state_paths.clone();
    input.capture_current_state = true;
    input.profile_alias = "Conta principal".to_string();
    let mut emit = |_p: ProgressSnapshot| {};
    let snap = ops_setup::wizard_complete(&engine, input, false, &mut emit)?;
    assert!(snap.config.onboarding_complete);
    let target = snap.config.active_target().expect("alvo ativo");
    assert_eq!(target.state_paths.len(), selection.state_paths.len());
    assert_eq!(target.mode, SwapMode::SnapshotSwap);
    let profile = target.active_profile().expect("perfil inicial");
    assert!(!profile.awaiting_auth);
    // Apenas auth, storage e keyblob foram capturados; workspace ficou de fora.
    assert_eq!(profile.snapshot.as_ref().map(|s| s.file_count), Some(3));
    let manifest = workbuddy_harness_lib::snapshot::read_manifest(
        &engine.vault_path(),
        &profile.id,
    )?
    .expect("manifesto do snapshot inicial");
    let rels: Vec<String> = manifest
        .roots
        .iter()
        .flat_map(|r| r.entries.iter().map(|e| e.rel_path.clone()))
        .collect();
    assert!(rels.iter().any(|r| r.ends_with("account.json")));
    assert!(rels.iter().any(|r| r.ends_with("session.bin")));
    assert!(rels.iter().any(|r| r == "keyblob"));
    assert!(!rels.iter().any(|r| r.contains("grande.bin")));
    Ok(())
}

#[test]
fn auto_setup_executable_and_process_heuristics() {
    use workbuddy_harness_lib::detect::{choose_executable, derive_process_names};
    let terms = vec!["workbuddy".to_string(), "tencent".to_string()];
    let mk = |path: &str, source: &str| ExecutableCandidate {
        path: path.to_string(),
        name: path.rsplit(['\\', '/']).next().unwrap_or(path).to_string(),
        source: source.to_string(),
        size_bytes: 1024,
        modified_ms: None,
    };
    let install = r"C:\Apps\WorkBuddyAI";
    let candidates = vec![
        mk(&format!(r"{install}\WorkBuddyAI.exe"), "Varrimento"),
        mk(&format!(r"{install}\WorkBuddyAI-app.exe"), "Varrimento"),
        mk(&format!(r"{install}\WorkBuddyUpdateService.exe"), "Varrimento"),
        mk(&format!(r"{install}\WorkBuddyShareTarget.exe"), "Varrimento"),
        mk(r"C:\Users\demo\AppData\Local\Programs\Other\WorkBuddyAI.exe", "Processo em execução"),
    ];
    let chosen = choose_executable(&candidates, &terms);
    assert_eq!(chosen, format!(r"{install}\WorkBuddyAI.exe"));

    let names = derive_process_names(&chosen, &candidates, &terms);
    assert!(names.iter().any(|n| n == "WorkBuddyAI"));
    assert!(names.iter().any(|n| n == "WorkBuddyAI-app"));
    assert!(!names.iter().any(|n| n == "WorkBuddyUpdateService"));
    assert!(!names.iter().any(|n| n == "WorkBuddyShareTarget"));

    // Executáveis de outros termos ou o próprio harness não são escolhidos.
    let mut bad = candidates.clone();
    bad.push(mk(r"C:\work\workbuddy-harness.exe", "Processo em execução"));
    assert_ne!(choose_executable(&bad, &terms), r"C:\work\workbuddy-harness.exe");
    assert!(choose_executable(&candidates, &["outro".to_string()]).is_empty());
}

#[test]
fn engine_vault_encryption_lifecycle() -> AppResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let vault = root.join("vault");
    let state = root.join("state");
    fs::create_dir_all(&state)?;
    fs::write(state.join("dados.txt"), b"segredo de sessao")?;
    let exe = root.join("fake.exe");
    fs::write(&exe, b"fake")?;

    let engine = Engine::open_at(root.join("config.json"), root.join("history.json"), vault)?;
    let mut emit = |_p: ProgressSnapshot| {};
    ops_setup::wizard_complete(&engine, wizard_input(&exe, &state), false, &mut emit)?;
    assert!(!engine.vault_locked());
    assert!(!engine.encryption_enabled());

    engine.enable_encryption("frase-passe-muito-segura")?;
    assert!(engine.encryption_enabled());
    assert!(!engine.vault_locked());
    let cfg = engine.config_snapshot();
    let profile_id = cfg.active_target().unwrap().profiles[0].id.clone();
    let manifest = workbuddy_harness_lib::snapshot::read_manifest(&engine.vault_path(), &profile_id)?
        .expect("manifesto");
    assert!(manifest.encrypted);
    let snap_file = engine
        .vault_path()
        .join("profiles")
        .join(&profile_id)
        .join("snapshot")
        .join("roots")
        .join(&manifest.roots[0].root_id)
        .join("dados.txt");
    assert!(crypto::is_encrypted_file(&snap_file)?);

    engine.lock_vault()?;
    assert!(engine.vault_locked());
    assert!(engine.unlocked_key().is_err());
    assert!(engine.unlock_vault("frase-errada").is_err());
    assert!(engine.vault_locked());
    engine.unlock_vault("frase-passe-muito-segura")?;
    assert!(!engine.vault_locked());

    engine.disable_encryption()?;
    assert!(!engine.encryption_enabled());
    assert!(!crypto::is_encrypted_file(&snap_file)?);
    let manifest_plain = workbuddy_harness_lib::snapshot::read_manifest(&engine.vault_path(), &profile_id)?
        .expect("manifesto");
    assert!(!manifest_plain.encrypted);
    Ok(())
}

#[test]
fn snapshot_capture_and_swap_support_paths_above_max_path() -> AppResult<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    // Caminho do cofre suficientemente longo para que o snapshot (profiles/<uuid>/
    // snapshot.tmp-.../roots/.../<rel>) ultrapasse MAX_PATH no Windows.
    let vault = root.join("v".repeat(70)).join("w".repeat(70));
    let state = root.join("state");
    let nested_rel = "security/threat-database/threat-7ae513281a5e2391-7ae513281a5e-4c97aa2b-d71d-49fa-965b-8f42538e0466.db";
    let deep_file = state.join("security").join("threat-database").join(
        "threat-7ae513281a5e2391-7ae513281a5e-4c97aa2b-d71d-49fa-965b-8f42538e0466.db",
    );
    fs::create_dir_all(deep_file.parent().unwrap())?;
    fs::write(&deep_file, vec![7u8; 4096])?;
    fs::write(state.join("auth.json"), b"conta A")?;
    let exe = root.join("fake-workbuddy.exe");
    fs::write(&exe, b"executavel ficticio para testes")?;

    let engine = Engine::open_at(
        root.join("config.json"),
        root.join("history.json"),
        vault,
    )?;
    let mut emit = |_p: ProgressSnapshot| {};
    let snap = ops_setup::wizard_complete(&engine, wizard_input(&exe, &state), false, &mut emit)?;
    assert!(snap.config.onboarding_complete);
    let profile_a = snap.profiles[0].profile.clone();
    assert_eq!(profile_a.snapshot.as_ref().map(|s| s.file_count), Some(2));
    let manifest = workbuddy_harness_lib::snapshot::read_manifest(&engine.vault_path(), &profile_a.id)?
        .expect("manifesto");
    assert!(manifest
        .roots
        .iter()
        .flat_map(|r| r.entries.iter())
        .any(|e| e.rel_path == nested_rel));
    // Verifica a leitura do snapshot em caminho longo.
    workbuddy_harness_lib::snapshot::verify_snapshot(
        &engine.vault_path(),
        &profile_a.id,
        &manifest,
        None,
    )?;

    // Nova conta: captura atómica (tmp + rename) em caminho longo.
    fs::write(&deep_file, vec![9u8; 2048])?;
    fs::write(state.join("outra.txt"), b"conta B")?;
    ops_new_capture::new_profile_from_current(
        &engine,
        CreateProfileInput {
            alias: "Conta B".to_string(),
            identifier: "b@exemplo.pt".to_string(),
            tag: String::new(),
            color: "#5ad1e6".to_string(),
            notes: String::new(),
            extra_args: Vec::new(),
            env: Vec::new(),
        },
        false,
        &mut emit,
    )?;
    let cfg_b = engine.config_snapshot();
    let profile_b = cfg_b
        .active_target()
        .and_then(|t| t.active_profile())
        .cloned()
        .expect("perfil B ativo");

    // Swap de volta para A: rollback e aplicação com origens em caminho longo.
    let record = ops_swap::swap_now(&engine, &profile_a.id, false, false, &mut emit)?;
    assert_eq!(record.status, OperationStatus::Success);
    assert_eq!(fs::read(&deep_file)?, vec![7u8; 4096]);
    assert_eq!(fs::read(state.join("auth.json"))?, b"conta A");

    // Rollback para B a partir do backup de rollback em caminho longo.
    let record_rb = ops_swap::restore_rollback(&engine, None, false, false, &mut emit)?;
    assert_eq!(record_rb.status, OperationStatus::Success);
    assert_eq!(fs::read(&deep_file)?, vec![9u8; 2048]);
    assert_eq!(fs::read(state.join("outra.txt"))?, b"conta B");
    assert!(engine.config_snapshot().active_target().is_some());
    let _ = profile_b;
    Ok(())
}
