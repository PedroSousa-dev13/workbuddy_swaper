//! Interface de linha de comandos (headless) do WorkBuddy Harness.
//! Partilha o mesmo `Engine` e pipelines da aplicação desktop.

use crate::detect;
use crate::engine::Engine;
use crate::error::{AppError, AppResult};
use crate::junction;
use crate::models::*;
use crate::ops_helpers::format_bytes;
use crate::{ops_capture, ops_clean, ops_control, ops_isolated, ops_junction, ops_new_capture, ops_setup, ops_swap, process};
use clap::{Parser, Subcommand};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "workbuddy-harness",
    version,
    about = "WorkBuddy Harness — orquestrador nativo de troca de contas para o cliente WorkBuddy",
    long_about = "WorkBuddy Harness (CLI).\n\nSem argumentos abre a aplicação desktop. Com um subcomando executa a operação em modo headless.\nA frase-passe do cofre é lida da variável de ambiente WBH_PASSPHRASE ou pedida interativamente.",
    disable_help_subcommand = true
)]
struct Cli {
    /// Diretório de dados da aplicação (predefinição: pasta de dados do SO)
    #[arg(long, global = true, value_name = "DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Abre a aplicação desktop
    Gui,
    /// Lista as contas do alvo ativo
    List,
    /// Mostra o estado atual (conta ativa, processos, cofre)
    Status,
    /// Troca para uma conta (alias ou ID)
    Swap {
        /// Alias ou ID (ou prefixo único do ID) da conta de destino
        profile: String,
        /// Autoriza o fecho forçado do cliente se o fecho gracioso expirar
        #[arg(long)]
        force: bool,
        /// Não relança o cliente no fim da troca
        #[arg(long)]
        no_relaunch: bool,
    },
    /// Lança o cliente para uma conta (em modo Isolado usa o lançamento isolado)
    Launch {
        /// Alias ou ID da conta
        profile: String,
    },
    /// Lança uma conta em paralelo (apenas modo Isolado com paralelismo ativado)
    Parallel {
        /// Alias ou ID da conta
        profile: String,
    },
    /// Captura o estado atual para o snapshot de uma conta
    Capture {
        /// Alias ou ID da conta
        profile: String,
        #[arg(long)]
        force: bool,
    },
    /// Cria uma nova conta limpa (estado vazio) e abre o cliente para autenticação
    NewClean {
        /// Alias da nova conta
        alias: String,
        #[arg(long)]
        identifier: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        notes: Option<String>,
        #[arg(long)]
        force: bool,
    },
    /// Captura a sessão atual do cliente num novo perfil
    NewCapture {
        /// Alias da nova conta
        alias: String,
        #[arg(long)]
        identifier: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        notes: Option<String>,
        #[arg(long)]
        force: bool,
    },
    /// Fecha o cliente WorkBuddy
    Close {
        #[arg(long)]
        force: bool,
    },
    /// Fecha (se necessário) e relança o cliente com a conta ativa
    Restart {
        #[arg(long)]
        force: bool,
    },
    /// Restaura o último rollback (ou um rollback específico)
    Rollback {
        /// ID do rollback; por omissão usa o último disponível
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        no_relaunch: bool,
    },
    /// Ativa o modo Junction no alvo ativo (opt-in, com cópia de segurança)
    EnableJunction {
        #[arg(long)]
        force: bool,
    },
    /// Desfaz a Junction ativa e restaura as pastas originais
    UndoJunction {
        #[arg(long)]
        force: bool,
    },
    /// Mostra a verificação prévia do modo Junction
    JunctionPreflight,
    /// Procura instalação do cliente, processos e pastas de estado
    Detect {
        /// Termos de pesquisa separados por vírgula (predefinição: workbuddy, tencent)
        #[arg(long, value_delimiter = ',')]
        terms: Vec<String>,
    },
    /// Mostra a proposta de configuração automática (executável, dados de sessão, modo)
    AutoSetup {
        /// Termos de pesquisa separados por vírgula (predefinição: workbuddy, tencent)
        #[arg(long, value_delimiter = ',')]
        terms: Vec<String>,
    },
    /// Mostra o histórico de operações
    History {
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Diagnóstico do ambiente, configuração e cofre
    Doctor,
    /// Testa o modo Isolado com um executável e templates
    TestIsolated {
        #[arg(long)]
        executable: String,
        /// Argumento template (pode repetir), ex.: --arg "--user-data-dir={profile_dir}"
        #[arg(long = "arg", allow_hyphen_values = true)]
        args_template: Vec<String>,
        /// Variável de ambiente template K=V (pode repetir)
        #[arg(long = "env", allow_hyphen_values = true)]
        env_template: Vec<String>,
    },
    /// Ativa a encriptação do cofre (AES-256-GCM + Argon2id)
    Encrypt,
    /// Desativa a encriptação do cofre (reverte ficheiros para texto simples)
    Decrypt,
    /// Desbloqueia o cofre e valida a frase-passe
    Unlock,
}

pub fn run_cli() -> i32 {
    let cli = Cli::parse();
    if let Some(dir) = &cli.data_dir {
        std::env::set_var("WBH_DATA_DIR", dir);
    }
    let Some(command) = cli.command else {
        println!("Utilize `workbuddy-harness --help` para ver os comandos, ou execute sem argumentos para abrir a aplicação desktop.");
        return 0;
    };
    if matches!(command, Commands::Gui) {
        crate::desktop::run();
        return 0;
    }
    match run_command(command) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Erro [{}]: {}", e.code, e.message);
            if let Some(details) = &e.details {
                eprintln!("Detalhes: {details}");
            }
            if e.code == "kill_confirmation_required" {
                eprintln!("Dica: repita o comando com --force para autorizar o fecho forçado do cliente.");
            }
            if e.code == "vault_locked" {
                eprintln!("Dica: defina WBH_PASSPHRASE ou execute `workbuddy-harness unlock` interativamente.");
            }
            if e.code == "no_target" || e.code == "not_found" {
                eprintln!("Dica: conclua o assistente inicial na aplicação desktop (execute `workbuddy-harness` sem argumentos).");
            }
            1
        }
    }
}

fn open_engine() -> AppResult<std::sync::Arc<Engine>> {
    Engine::open()
}

fn active_target(engine: &Engine) -> AppResult<TargetConfig> {
    engine.config_snapshot().active_target().cloned().ok_or_else(|| {
        AppError::new(
            "no_target",
            "Nenhum alvo configurado. Execute a aplicação sem argumentos para concluir o assistente inicial.",
        )
    })
}

fn env_passphrase() -> Option<String> {
    std::env::var("WBH_PASSPHRASE")
        .ok()
        .filter(|p| !p.is_empty())
}

fn prompt_password(prompt: &str) -> AppResult<String> {
    rpassword::prompt_password(prompt)
        .map_err(|e| AppError::io("Não foi possível ler a frase-passe", e))
}

fn ensure_unlocked(engine: &Engine) -> AppResult<()> {
    if !engine.vault_locked() {
        return Ok(());
    }
    let pass = match env_passphrase() {
        Some(p) => p,
        None => prompt_password("Frase-passe do cofre: ")?,
    };
    engine.unlock_vault(&pass)
}

fn new_passphrase() -> AppResult<String> {
    if let Some(p) = env_passphrase() {
        if p.trim().is_empty() {
            return Err(AppError::invalid("A frase-passe não pode estar vazia."));
        }
        return Ok(p);
    }
    let first = prompt_password("Nova frase-passe do cofre: ")?;
    if first.trim().is_empty() {
        return Err(AppError::invalid("A frase-passe não pode estar vazia."));
    }
    let second = prompt_password("Confirme a frase-passe: ")?;
    if first != second {
        return Err(AppError::invalid("As frases-passe não coincidem."));
    }
    Ok(first)
}

fn resolve_profile(target: &TargetConfig, needle: &str) -> AppResult<Profile> {
    let n = needle.trim();
    if n.is_empty() {
        return Err(AppError::invalid("Indique o alias ou ID da conta."));
    }
    if let Some(p) = target.profiles.iter().find(|p| p.id == n) {
        return Ok(p.clone());
    }
    let lower = n.to_lowercase();
    let by_alias: Vec<&Profile> = target
        .profiles
        .iter()
        .filter(|p| p.alias.trim().to_lowercase() == lower)
        .collect();
    if by_alias.len() == 1 {
        return Ok(by_alias[0].clone());
    }
    if by_alias.len() > 1 {
        return Err(AppError::invalid(format!(
            "Existe mais do que uma conta com o alias '{}'; use o ID.",
            needle
        )));
    }
    let by_prefix: Vec<&Profile> = target
        .profiles
        .iter()
        .filter(|p| p.id.to_lowercase().starts_with(&lower))
        .collect();
    if by_prefix.len() == 1 {
        return Ok(by_prefix[0].clone());
    }
    if by_prefix.len() > 1 {
        return Err(AppError::invalid(format!(
            "O prefixo '{}' corresponde a várias contas; use o ID completo.",
            needle
        )));
    }
    Err(AppError::not_found(format!("Conta '{needle}'")))
}

fn profile_input(
    alias: String,
    identifier: Option<String>,
    tag: Option<String>,
    color: Option<String>,
    notes: Option<String>,
) -> CreateProfileInput {
    CreateProfileInput {
        alias,
        identifier: identifier.unwrap_or_default(),
        tag: tag.unwrap_or_default(),
        color: color.unwrap_or_else(|| PROFILE_COLORS[0].to_string()),
        notes: notes.unwrap_or_default(),
        extra_args: Vec::new(),
        env: Vec::new(),
    }
}

fn print_progress(p: &ProgressSnapshot, seen: &mut HashSet<String>) {
    for (idx, stage) in p.stages.iter().enumerate() {
        if stage.status == StageStatus::Pending {
            continue;
        }
        let tag = match stage.status {
            StageStatus::Running => "a correr",
            StageStatus::Done => "feito",
            StageStatus::Error => "erro",
            StageStatus::Warning => "aviso",
            StageStatus::Skipped => "ignorado",
            StageStatus::Pending => continue,
        };
        let detail = stage.detail.clone().unwrap_or_default();
        let key = format!("{}:{}:{:?}:{}", p.operation_id, idx, stage.status, detail);
        if !seen.insert(key) {
            continue;
        }
        if detail.is_empty() {
            println!("  [{tag}] {}", stage.label);
        } else {
            println!("  [{tag}] {} - {}", stage.label, detail);
        }
    }
    if p.status == ProgressStatus::Done {
        if let Some(msg) = &p.message {
            println!("=> {msg}");
        }
    }
}

macro_rules! emit_progress {
    ($seen:ident) => {
        |snapshot: ProgressSnapshot| print_progress(&snapshot, &mut $seen)
    };
}

fn process_state_label(state: &ProcessState) -> &'static str {
    match state {
        ProcessState::Running => "Em execução",
        ProcessState::Stopped => "Parado",
        ProcessState::Closing => "A fechar...",
        ProcessState::Swapping => "A trocar...",
    }
}

fn print_record(record: &OperationRecord) {
    let status = match record.status {
        OperationStatus::Success => "sucesso",
        OperationStatus::Error => "erro",
        OperationStatus::RolledBack => "revertido",
    };
    println!(
        "Operação '{}' concluída ({}): {}",
        record.title, status, record.message
    );
    if let Some(rb) = &record.rollback_id {
        println!("Rollback associado: {rb}");
    }
}

fn run_command(command: Commands) -> AppResult<i32> {
    match command {
        Commands::Gui => unreachable!("tratado em run_cli"),
        Commands::List => cmd_list(),
        Commands::Status => cmd_status(),
        Commands::Swap {
            profile,
            force,
            no_relaunch,
        } => cmd_swap(&profile, force, !no_relaunch),
        Commands::Launch { profile } => cmd_launch(&profile, false),
        Commands::Parallel { profile } => cmd_launch(&profile, true),
        Commands::Capture { profile, force } => cmd_capture(&profile, force),
        Commands::NewClean {
            alias,
            identifier,
            tag,
            color,
            notes,
            force,
        } => cmd_new(alias, identifier, tag, color, notes, force, true),
        Commands::NewCapture {
            alias,
            identifier,
            tag,
            color,
            notes,
            force,
        } => cmd_new(alias, identifier, tag, color, notes, force, false),
        Commands::Close { force } => cmd_close(force),
        Commands::Restart { force } => cmd_restart(force),
        Commands::Rollback {
            id,
            force,
            no_relaunch,
        } => cmd_rollback(id.as_deref(), force, !no_relaunch),
        Commands::EnableJunction { force } => cmd_enable_junction(force),
        Commands::UndoJunction { force } => cmd_undo_junction(force),
        Commands::JunctionPreflight => cmd_junction_preflight(),
        Commands::Detect { terms } => cmd_detect(terms),
        Commands::AutoSetup { terms } => cmd_auto_setup(terms),
        Commands::History { limit } => cmd_history(limit),
        Commands::Doctor => cmd_doctor(),
        Commands::TestIsolated {
            executable,
            args_template,
            env_template,
        } => cmd_test_isolated(executable, args_template, env_template),
        Commands::Encrypt => cmd_encrypt(),
        Commands::Decrypt => cmd_decrypt(),
        Commands::Unlock => cmd_unlock(),
    }
}

// ---------------------------------------------------------------------------
// Comandos de leitura
// ---------------------------------------------------------------------------

fn cmd_list() -> AppResult<i32> {
    let engine = open_engine()?;
    let snap = engine.snapshot()?;
    let Some(target) = snap.config.active_target() else {
        println!("Nenhum alvo configurado. Execute a aplicação sem argumentos para concluir o assistente inicial.");
        return Ok(0);
    };
    println!(
        "Alvo: {} | Modo: {} | Cofre: {}",
        target.name,
        target.mode.label_pt(),
        if snap.vault_locked { "bloqueado" } else { "pronto" }
    );
    if snap.profiles.is_empty() {
        println!("Sem contas configuradas.");
        return Ok(0);
    }
    let mut id_to_alias: HashMap<String, String> = HashMap::new();
    for pv in &snap.profiles {
        id_to_alias.insert(pv.profile.id.clone(), pv.profile.alias.clone());
    }
    println!(
        "{:<3} {:<10} {:<22} {:<14} {:<16} {:<12} {:<12} {}",
        "AT", "ID", "ALIAS", "TAG", "ESTADO", "SNAPSHOT", "VIVO", "NOTAS"
    );
    for pv in &snap.profiles {
        let p = &pv.profile;
        let mut marks = String::new();
        if pv.divergent {
            marks.push_str("ALTERAÇÕES POR GUARDAR");
        }
        if p.awaiting_auth {
            if !marks.is_empty() {
                marks.push_str(" | ");
            }
            marks.push_str("Aguarda autenticação");
        }
        if p.favorite {
            if !marks.is_empty() {
                marks.push_str(" | ");
            }
            marks.push_str("Favorito");
        }
        let tag = if p.tag.trim().is_empty() { "-" } else { p.tag.as_str() };
        println!(
            "{:<3} {:<10} {:<22} {:<14} {:<16} {:<12} {:<12} {}",
            if pv.is_active { "*" } else { "" },
            &p.id[..p.id.len().min(8)],
            p.alias,
            tag,
            pv.status_label,
            format_bytes(pv.snapshot_bytes),
            format_bytes(pv.live_bytes),
            marks
        );
    }
    if let Some(rb) = &snap.last_rollback {
        println!(
            "Último rollback: {} ({}) - {}",
            rb.id,
            rb.created_at,
            if rb.restorable { "restaurável" } else { "já restaurado" }
        );
    }
    let _ = id_to_alias;
    Ok(0)
}

fn cmd_status() -> AppResult<i32> {
    let engine = open_engine()?;
    let snap = engine.snapshot()?;
    let rt = &snap.runtime;
    println!("WorkBuddy Harness — estado");
    println!("Plataforma: {}", snap.platform);
    println!("Diretório de dados: {}", engine.config_path.parent().map(|p| p.display().to_string()).unwrap_or_default());
    println!("Cofre: {}", snap.config.vault_path);
    println!(
        "Cofre encriptado: {} | Bloqueado: {}",
        if rt.encryption_enabled { "sim" } else { "não" },
        if snap.vault_locked { "sim" } else { "não" }
    );
    println!("Tamanho do cofre: {}", format_bytes(rt.vault_size_bytes));
    match snap.config.active_target() {
        None => {
            println!("Alvo: (nenhum configurado)");
            return Ok(0);
        }
        Some(target) => {
            println!("Alvo: {} [{}]", target.name, target.mode.label_pt());
            println!("Executável: {}", if target.executable_path.trim().is_empty() { "(não definido)" } else { target.executable_path.as_str() });
            let active = target.active_profile();
            match active {
                Some(p) => println!(
                    "Conta ativa: {} [{}]{}",
                    p.alias,
                    &p.id[..p.id.len().min(8)],
                    if p.awaiting_auth { " (por autenticar)" } else { "" }
                ),
                None => println!("Conta ativa: (nenhuma)"),
            }
            println!(
                "Junction ativa: {}",
                if rt.junction_active { "sim" } else { "não" }
            );
        }
    }
    println!(
        "Processo: {}{}",
        process_state_label(&rt.process_state),
        rt.total_uptime_secs
            .map(|s| format!(" (uptime {})", format_duration(s)))
            .unwrap_or_default()
    );
    if rt.processes.is_empty() {
        println!("  (sem processos do cliente)");
    } else {
        for p in &rt.processes {
            println!(
                "  PID {} {} {} - uptime {}{}",
                p.pid,
                p.name,
                p.exe_path.as_deref().unwrap_or(""),
                format_duration(p.uptime_secs),
                if p.is_child { " (filho)" } else { "" }
            );
        }
    }
    if let Some(b) = &rt.busy {
        println!("Operação em curso: {} ({})", b.label, b.kind);
    }
    if !rt.running_profile_ids.is_empty() {
        let names: Vec<String> = rt
            .running_profile_ids
            .iter()
            .filter_map(|id| snap.profiles.iter().find(|pv| pv.profile.id == *id).map(|pv| pv.profile.alias.clone()))
            .collect();
        if !names.is_empty() {
            println!("Contas com processos ativos: {}", names.join(", "));
        }
    }
    if let Some(rb) = &snap.last_rollback {
        println!(
            "Último rollback: {} ({}) - {}",
            rb.id,
            rb.created_at,
            if rb.restorable { "restaurável" } else { "não restaurável" }
        );
    }
    Ok(0)
}

fn format_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h{m:02}m")
    } else if m > 0 {
        format!("{m}m{s:02}s")
    } else {
        format!("{s}s")
    }
}

fn cmd_detect(terms: Vec<String>) -> AppResult<i32> {
    let engine = open_engine()?;
    let terms = if terms.is_empty() || terms.iter().all(|t| t.trim().is_empty()) {
        detect::default_terms()
    } else {
        terms.into_iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
    };
    println!("Termos de pesquisa: {}", terms.join(", "));
    println!("\n== Executáveis candidatos ==");
    let report = engine.detect_installation(&terms);
    if report.executables.is_empty() {
        println!("  (nenhum executável encontrado)");
    }
    for e in &report.executables {
        println!(
            "  {} [{}] {} ({})",
            e.path,
            e.source,
            e.name,
            format_bytes(e.size_bytes)
        );
    }
    println!("\n== Processos em execução ==");
    if report.processes.is_empty() {
        println!("  (nenhum processo correspondente)");
    }
    for p in &report.processes {
        println!("  PID {} {} {}", p.pid, p.name, p.cmd);
    }
    println!("\n== Pastas de estado candidatas ==");
    let folders = engine.detect_state_folders(&terms);
    if folders.is_empty() {
        println!("  (nenhuma pasta candidata)");
    }
    for f in &folders {
        println!(
            "  {} ({}) - {} - modificado: {}{}",
            f.path,
            f.name,
            format_bytes(f.size_bytes),
            f.modified_ms
                .map(|ms| ms.to_string())
                .unwrap_or_else(|| "desconhecido".to_string()),
            if f.simulated { " [simulado]" } else { "" }
        );
    }
    if !report.notes.is_empty() {
        println!("\n== Notas ==");
        for n in &report.notes {
            println!("  - {n}");
        }
    }
    Ok(0)
}

fn cmd_auto_setup(terms: Vec<String>) -> AppResult<i32> {
    let engine = open_engine()?;
    let proposal = engine.detect_auto_setup(&terms);
    println!("Termos de pesquisa: {}", proposal.terms.join(", "));
    println!("Pronto para configurar: {}", if proposal.complete_ready { "sim" } else { "não" });
    println!(
        "Executável escolhido: {}",
        if proposal.executable_path.is_empty() {
            "(nenhum)"
        } else {
            &proposal.executable_path
        }
    );
    println!(
        "Executáveis candidatos: {}",
        proposal.executable_candidates.len()
    );
    println!("Processos do cliente em execução: {}", proposal.running_processes.len());
    for p in &proposal.running_processes {
        println!("  PID {} {} {}", p.pid, p.name, p.cmd);
    }
    println!(
        "\n== Dados de sessão propostos ({}) ==",
        proposal.state_paths.len()
    );
    for sp in &proposal.state_paths {
        let kind = match sp.kind {
            crate::models::PathKind::Dir => "pasta",
            crate::models::PathKind::File => "ficheiro",
        };
        println!("  [{}] {} -> {}", sp.label, kind, sp.path);
    }
    println!(
        "\nCaptura disponível: {} ({} ficheiro(s), {})",
        if proposal.capture_available { "sim" } else { "não" },
        proposal.capture_file_count,
        format_bytes(proposal.capture_bytes)
    );
    println!("Capturar estado atual: {}", if proposal.capture_current_state { "sim" } else { "não" });
    println!("Modo proposto: {:?}", proposal.mode);
    println!("Nomes de processo derivados: {}", proposal.process_names.join(", "));
    if !proposal.state_candidates.is_empty() {
        println!("\n== Pastas candidatas analisadas ({}) ==", proposal.state_candidates.len());
        for c in &proposal.state_candidates {
            println!("  {} ({})", c.path, format_bytes(c.size_bytes));
        }
    }
    if !proposal.warnings.is_empty() {
        println!("\n== Avisos ==");
        for w in &proposal.warnings {
            println!("  - {w}");
        }
    }
    if !proposal.notes.is_empty() {
        println!("\n== Notas ==");
        for n in &proposal.notes {
            println!("  - {n}");
        }
    }
    Ok(0)
}

fn cmd_history(limit: usize) -> AppResult<i32> {
    let engine = open_engine()?;
    let history = engine.history_snapshot();
    if history.is_empty() {
        println!("Histórico vazio.");
        return Ok(0);
    }
    let status_label = |s: &OperationStatus| match s {
        OperationStatus::Success => "sucesso",
        OperationStatus::Error => "erro",
        OperationStatus::RolledBack => "revertido",
    };
    for rec in history.iter().take(limit) {
        let route = match (&rec.from_alias, &rec.to_alias) {
            (Some(a), Some(b)) => format!("{a} -> {b}"),
            (None, Some(b)) => format!("-> {b}"),
            (Some(a), None) => format!("{a} ->"),
            _ => "-".to_string(),
        };
        println!(
            "{} | {} | {} | {} | {} | {} ms | {} | {}{}",
            rec.finished_at,
            rec.kind,
            status_label(&rec.status),
            rec.title,
            route,
            rec.duration_ms,
            format_bytes(rec.bytes_moved),
            rec.message,
            rec.error_code.as_ref().map(|c| format!(" [{}]", c)).unwrap_or_default()
        );
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// Operações
// ---------------------------------------------------------------------------

fn cmd_swap(profile_needle: &str, force: bool, relaunch: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    ensure_unlocked(&engine)?;
    let target = active_target(&engine)?;
    let profile = resolve_profile(&target, profile_needle)?;
    println!(
        "A trocar para '{}' ({} -> {}), modo {}...",
        profile.alias,
        target.active_profile().map(|p| p.alias.as_str()).unwrap_or("(nenhuma)"),
        profile.alias,
        target.mode.label_pt()
    );
    let mut seen = HashSet::new();
    let record = ops_swap::swap_now(&engine, &profile.id, force, relaunch, &mut emit_progress!(seen))?;
    print_record(&record);
    Ok(0)
}

fn cmd_launch(profile_needle: &str, parallel: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    ensure_unlocked(&engine)?;
    let target = active_target(&engine)?;
    let profile = resolve_profile(&target, profile_needle)?;
    let mut seen = HashSet::new();
    let record = if parallel {
        ops_isolated::launch_parallel(&engine, &profile.id, &mut emit_progress!(seen))?
    } else {
        ops_isolated::launch_profile(&engine, &profile.id, &mut emit_progress!(seen))?
    };
    print_record(&record);
    Ok(0)
}

fn cmd_capture(profile_needle: &str, force: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    ensure_unlocked(&engine)?;
    let target = active_target(&engine)?;
    let profile = resolve_profile(&target, profile_needle)?;
    println!("A capturar estado para '{}'...", profile.alias);
    let mut seen = HashSet::new();
    let record = ops_capture::capture_profile(&engine, &profile.id, force, &mut emit_progress!(seen))?;
    print_record(&record);
    Ok(0)
}

#[allow(clippy::too_many_arguments)]
fn cmd_new(
    alias: String,
    identifier: Option<String>,
    tag: Option<String>,
    color: Option<String>,
    notes: Option<String>,
    force: bool,
    clean: bool,
) -> AppResult<i32> {
    let engine = open_engine()?;
    ensure_unlocked(&engine)?;
    let _ = active_target(&engine)?;
    let input = profile_input(alias.clone(), identifier, tag, color, notes);
    let mut seen = HashSet::new();
    println!(
        "A criar nova conta '{}' ({})...",
        alias,
        if clean { "estado limpo" } else { "capturar sessão atual" }
    );
    let record = if clean {
        ops_clean::new_profile_clean(&engine, input, force, &mut emit_progress!(seen))?
    } else {
        ops_new_capture::new_profile_from_current(&engine, input, force, &mut emit_progress!(seen))?
    };
    print_record(&record);
    Ok(0)
}

fn cmd_close(force: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    let mut seen = HashSet::new();
    let record = ops_control::close_client(&engine, force, &mut emit_progress!(seen))?;
    print_record(&record);
    Ok(0)
}

fn cmd_restart(force: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    let mut seen = HashSet::new();
    let record = ops_control::restart_client(&engine, force, &mut emit_progress!(seen))?;
    print_record(&record);
    Ok(0)
}

fn cmd_rollback(rollback_id: Option<&str>, force: bool, relaunch: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    ensure_unlocked(&engine)?;
    let _ = active_target(&engine)?;
    let mut seen = HashSet::new();
    let record = ops_swap::restore_rollback(&engine, rollback_id, force, relaunch, &mut emit_progress!(seen))?;
    print_record(&record);
    Ok(0)
}

fn cmd_enable_junction(force: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    ensure_unlocked(&engine)?;
    let _ = active_target(&engine)?;
    let mut seen = HashSet::new();
    let record = ops_junction::enable_junction(&engine, force, &mut emit_progress!(seen))?;
    print_record(&record);
    Ok(0)
}

fn cmd_undo_junction(force: bool) -> AppResult<i32> {
    let engine = open_engine()?;
    ensure_unlocked(&engine)?;
    let _ = active_target(&engine)?;
    let mut seen = HashSet::new();
    let record = ops_junction::undo_junction(&engine, force, &mut emit_progress!(seen))?;
    print_record(&record);
    Ok(0)
}

fn cmd_junction_preflight() -> AppResult<i32> {
    let engine = open_engine()?;
    let cfg = engine.config_snapshot();
    let target = active_target(&engine)?;
    let vault = PathBuf::from(&cfg.vault_path);
    let report = junction::preflight(&target, &vault);
    println!("Verificação prévia do modo Junction (plataforma suportada: {})", if report.platform_supported { "sim" } else { "não" });
    for c in &report.checks {
        println!("  [{}] {} - {}", if c.ok { "OK" } else { "FALHA" }, c.label, c.detail);
    }
    if report.ok {
        println!("Resultado: pronto para ativar a Junction.");
        Ok(0)
    } else {
        println!("Resultado: existem verificações falhadas.");
        Ok(2)
    }
}

fn cmd_test_isolated(
    executable: String,
    args_template: Vec<String>,
    env_template: Vec<String>,
) -> AppResult<i32> {
    let engine = open_engine()?;
    let mut env_vars = Vec::new();
    for raw in &env_template {
        let Some((k, v)) = raw.split_once('=') else {
            return Err(AppError::invalid(format!(
                "Variável de ambiente inválida '{}': use K=V.",
                raw
            )));
        };
        env_vars.push(EnvVar {
            key: k.trim().to_string(),
            value: v.to_string(),
        });
    }
    let input = IsolatedTestInput {
        executable_path: executable,
        base_args: Vec::new(),
        args_template,
        env_template: env_vars,
        env: Vec::new(),
        process_names: Vec::new(),
    };
    let mut seen = HashSet::new();
    let report = ops_setup::test_isolated_mode(&engine, input, &mut emit_progress!(seen))?;
    println!();
    println!(
        "Resultado do teste: {} ({} ms, PID {:?})",
        if report.success { "SUCESSO" } else { "SEM SUCESSO" },
        report.elapsed_ms,
        report.pid
    );
    println!("{}", report.message);
    Ok(if report.success { 0 } else { 2 })
}

fn cmd_encrypt() -> AppResult<i32> {
    let engine = open_engine()?;
    if engine.encryption_enabled() {
        return Err(AppError::new("already_encrypted", "O cofre já tem encriptação ativa."));
    }
    let pass = new_passphrase()?;
    if pass.trim().len() < 4 {
        return Err(AppError::invalid("Escolha uma frase-passe com pelo menos 4 caracteres."));
    }
    println!("A ativar encriptação do cofre (AES-256-GCM + Argon2id) e a cifrar snapshots existentes...");
    engine.enable_encryption(&pass)?;
    println!("Encriptação ativada. Guarde a frase-passe em local seguro: sem ela os snapshots não podem ser recuperados.");
    Ok(0)
}

fn cmd_decrypt() -> AppResult<i32> {
    let engine = open_engine()?;
    if !engine.encryption_enabled() {
        return Err(AppError::new("not_encrypted", "O cofre não tem encriptação ativa."));
    }
    ensure_unlocked(&engine)?;
    println!("A desativar a encriptação do cofre e a converter snapshots para texto simples...");
    engine.disable_encryption()?;
    println!("Encriptação desativada.");
    Ok(0)
}

fn cmd_unlock() -> AppResult<i32> {
    let engine = open_engine()?;
    if !engine.encryption_enabled() {
        println!("O cofre não está encriptado; não é necessário desbloquear.");
        return Ok(0);
    }
    let pass = match env_passphrase() {
        Some(p) => p,
        None => prompt_password("Frase-passe do cofre: ")?,
    };
    engine.unlock_vault(&pass)?;
    println!("Frase-passe válida. O cofre foi desbloqueado nesta sessão da CLI (cada comando CLI volta a pedir a frase-passe).");
    Ok(0)
}

// ---------------------------------------------------------------------------
// Doctor
// ---------------------------------------------------------------------------

struct DoctorReport {
    errors: u32,
    warnings: u32,
}

impl DoctorReport {
    fn new() -> Self {
        Self { errors: 0, warnings: 0 }
    }
    fn ok(&self, label: &str, detail: impl AsRef<str>) {
        println!("[OK]    {} - {}", label, detail.as_ref());
    }
    fn warn(&mut self, label: &str, detail: impl AsRef<str>) {
        self.warnings += 1;
        println!("[AVISO] {} - {}", label, detail.as_ref());
    }
    fn fail(&mut self, label: &str, detail: impl AsRef<str>) {
        self.errors += 1;
        println!("[ERRO]  {} - {}", label, detail.as_ref());
    }
}

fn cmd_doctor() -> AppResult<i32> {
    let engine = open_engine()?;
    let mut rep = DoctorReport::new();
    println!("WorkBuddy Harness — diagnóstico (doctor)\n");

    // Plataforma e diretórios
    let platform = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" };
    rep.ok("Plataforma", platform);
    let data_dir = engine
        .config_path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "(desconhecido)".to_string());
    rep.ok("Diretório de dados", data_dir);
    rep.ok("Ficheiro de configuração", engine.config_path.display().to_string());
    if engine.history_path.is_file() {
        rep.ok("Histórico", engine.history_path.display().to_string());
    } else {
        rep.ok("Histórico", "será criado na primeira operação");
    }

    // Cofre
    let cfg = engine.config_snapshot();
    let vault = PathBuf::from(&cfg.vault_path);
    if vault.is_dir() {
        rep.ok("Cofre", vault.display().to_string());
    } else {
        rep.fail("Cofre", format!("pasta inexistente: {}", vault.display()));
    }
    let probe_dir = vault.join(".wbh");
    match fs::create_dir_all(&probe_dir)
        .map_err(|e| e.to_string())
        .and_then(|_| {
            let probe = probe_dir.join(format!(".doctor-{}.tmp", uuid::Uuid::new_v4()));
            fs::write(&probe, b"ok").map_err(|e| e.to_string())?;
            let _ = fs::remove_file(&probe);
            Ok(())
        }) {
        Ok(()) => rep.ok("Escrita no cofre", "permissão confirmada"),
        Err(e) => rep.fail("Escrita no cofre", format!("sem permissão de escrita: {e}")),
    }
    let encrypted = cfg.settings.encryption_enabled;
    if encrypted && engine.vault_locked() {
        rep.warn(
            "Encriptação",
            "cofre encriptado e bloqueado nesta sessão; comandos que usam snapshots exigem WBH_PASSPHRASE ou frase-passe interativa",
        );
    } else if encrypted {
        rep.ok("Encriptação", "ativa e desbloqueada");
    } else {
        rep.ok("Encriptação", "desativada (opcional)");
    }

    // Alvo
    match cfg.active_target() {
        None => rep.fail(
            "Alvo",
            "nenhum alvo configurado; execute a aplicação desktop para concluir o assistente",
        ),
        Some(target) => {
            rep.ok("Alvo", format!("{} [{}]", target.name, target.mode.label_pt()));
            let exe = target.executable_path.trim();
            if exe.is_empty() {
                rep.fail("Executável", "não configurado");
            } else if PathBuf::from(exe).is_file() {
                rep.ok("Executável", exe);
            } else {
                rep.fail("Executável", format!("não existe: {exe}"));
            }
            if target.state_paths.is_empty() {
                rep.fail("Pastas de estado", "nenhuma configurada");
            } else {
                let mut missing = Vec::new();
                for sp in &target.state_paths {
                    if !PathBuf::from(&sp.path).exists() {
                        missing.push(sp.path.clone());
                    }
                }
                if missing.is_empty() {
                    rep.ok("Pastas de estado", format!("{} configurada(s), todas existem", target.state_paths.len()));
                } else {
                    rep.warn(
                        "Pastas de estado",
                        format!("{} ainda não existe(m): {}", missing.len(), missing.join(", ")),
                    );
                }
            }
            if target.mode == SwapMode::Isolated {
                match process::isolated_templates_valid(&target.isolated) {
                    Ok(()) => rep.ok(
                        "Templates isolados",
                        format!(
                            "{} argumento(s) e {} variável(is) de ambiente com marcador {{profile_dir}}",
                            target.isolated.args_template.len(),
                            target.isolated.env_template.len()
                        ),
                    ),
                    Err(e) => rep.fail("Templates isolados", e),
                }
                if target.state_paths.len() != 1 || target.state_paths.first().map(|sp| sp.kind.clone()) != Some(PathKind::Dir) {
                    rep.fail("Modo Isolado", "exige exatamente uma pasta de estado (tipo pasta)");
                } else {
                    rep.ok("Modo Isolado", "estrutura de caminhos válida");
                }
                if target.isolated.allow_parallel {
                    rep.ok("Paralelismo", "lançamento em paralelo ativado");
                } else {
                    rep.ok("Paralelismo", "desativado");
                }
            }
            if target.mode == SwapMode::Junction {
                let report = junction::preflight(target, &vault);
                if report.ok {
                    rep.ok(
                        "Junction",
                        if target.junction.active { "ativa e pronta" } else { "verificação prévia aprovada (ainda não ativada)" },
                    );
                } else {
                    let failed: Vec<String> = report
                        .checks
                        .iter()
                        .filter(|c| !c.ok)
                        .map(|c| format!("{}: {}", c.label, c.detail))
                        .collect();
                    if target.junction.active {
                        rep.fail("Junction", format!("ativa mas com problemas: {}", failed.join(" | ")));
                    } else {
                        rep.warn("Junction", format!("verificação prévia falhou: {}", failed.join(" | ")));
                    }
                }
            }
            // Filtros
            match engine.filter_stats(None) {
                Ok(stats) => {
                    rep.ok(
                        "Filtros",
                        format!(
                            "incluídos {} de {} ({} ficheiro(s)); excluídos {} por filtros",
                            format_bytes(stats.included_bytes),
                            format_bytes(stats.total_bytes),
                            stats.files_included,
                            format_bytes(stats.excluded_by_rules_bytes)
                        ),
                    );
                }
                Err(e) => rep.warn("Filtros", e.message),
            }
            // Credenciais
            if !target.credentials.is_empty() {
                if cfg!(windows) {
                    rep.ok("Credenciais do SO", format!("{} entrada(s) associada(s) ao alvo", target.credentials.len()));
                } else {
                    rep.warn(
                        "Credenciais do SO",
                        "associações configuradas mas o Cofre de Credenciais do Windows só existe no Windows",
                    );
                }
            }
            if target.profiles.is_empty() {
                rep.warn("Contas", "nenhuma conta criada neste alvo");
            } else {
                let awaiting = target.profiles.iter().filter(|p| p.awaiting_auth).count();
                rep.ok("Contas", format!("{} conta(s), {} por autenticar", target.profiles.len(), awaiting));
            }
            let _ = &rep;
        }
    }

    // Credential store
    if cfg!(windows) {
        rep.ok("Cofre de Credenciais do Windows", "API nativa disponível (segredos nunca são mostrados)");
    } else {
        rep.warn("Cofre de Credenciais do Windows", "indisponível nesta plataforma; snapshots não incluem credenciais do SO");
    }

    // Junction
    if cfg!(windows) || cfg!(unix) {
        rep.ok(
            "Suporte a links",
            format!("{} ({})", junction::platform_kind(), if junction::platform_supported() { "suportado" } else { "indisponível" }),
        );
    }

    // Rollback
    match &engine.snapshot()?.last_rollback {
        Some(rb) if rb.restorable => rep.warn(
            "Rollback pendente",
            format!("existe um rollback restaurável ({}); use `workbuddy-harness rollback` se necessário", rb.id),
        ),
        Some(rb) => rep.ok("Rollback", format!("último rollback {} já restaurado", rb.id)),
        None => rep.ok("Rollback", "sem rollbacks registados"),
    }

    // Processo
    let rt = engine.build_runtime_status();
    if rt.processes.is_empty() {
        rep.ok("Cliente WorkBuddy", "sem processos em execução");
    } else {
        rep.ok(
            "Cliente WorkBuddy",
            format!(
                "{} processo(s) em execução ({})",
                rt.processes.len(),
                process_state_label(&rt.process_state)
            ),
        );
    }

    println!();
    if rep.errors == 0 {
        println!("Diagnóstico concluído: sem erros ({} aviso(s)).", rep.warnings);
        Ok(0)
    } else {
        println!(
            "Diagnóstico concluído: {} erro(s), {} aviso(s).",
            rep.errors, rep.warnings
        );
        Ok(1)
    }
}
