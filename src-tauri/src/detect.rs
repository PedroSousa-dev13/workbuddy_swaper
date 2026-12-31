use crate::filter::{dir_size, file_count_and_bytes_for_candidate, filter_stats, modified_ms};
use crate::models::{
    AutoSetupProposal, DetectionReport, ExecutableCandidate, IsolatedConfig, PathKind, ProcessCandidate,
    StateCandidate, StatePath, SwapMode, TargetConfig, DEFAULT_EXCLUDES,
};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Limites conservadores para a seleção automática de dados de sessão.
/// Evitam que o onboarding escolha pastas de trabalho/logs gigantes por engano.
const AUTO_MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const AUTO_MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const AUTO_MAX_STATE_PATHS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkerStrength {
    Strong,
    Weak,
}

#[derive(Debug, Clone)]
pub struct AutoStateSelection {
    pub state_paths: Vec<StatePath>,
    pub selected_bytes: u64,
    pub selected_files: u64,
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
    pub generic_fallback: bool,
}

fn clean_terms(terms: &[String]) -> Vec<String> {
    terms
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

pub fn default_terms() -> Vec<String> {
    vec!["workbuddy".to_string(), "tencent".to_string()]
}

fn name_has_term(name: &str, terms: &[String]) -> bool {
    let lower = name.to_lowercase();
    terms.iter().any(|t| lower.contains(t))
}

fn norm_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn path_within(path: &Path, root: &Path) -> bool {
    let p = norm_key(path);
    let r = norm_key(root);
    if p.is_empty() || r.is_empty() {
        return false;
    }
    p == r || p.strip_prefix(&r).map(|rest| rest.starts_with('/')).unwrap_or(false)
}

fn path_excluded(path: &Path, excluded: &[PathBuf]) -> bool {
    excluded.iter().any(|root| path_within(path, root))
}

fn dedupe_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        if p.as_os_str().is_empty() {
            continue;
        }
        let key = norm_key(&p);
        if key.is_empty() {
            continue;
        }
        if seen.insert(key) {
            out.push(p);
        }
    }
    out
}

/// Pastas do próprio WorkBuddy Harness e temporárias que nunca devem ser
/// sugeridas como estado do cliente (incluir o cofre no snapshot seria perigoso).
pub fn default_excluded_roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Ok(custom) = env::var("WBH_DATA_DIR") {
        if !custom.trim().is_empty() {
            out.push(PathBuf::from(custom));
        }
    }
    if let Some(data) = dirs::data_dir() {
        out.push(data.join("pt.workbuddy.harness"));
    }
    if let Some(local) = dirs::data_local_dir() {
        out.push(local.join("pt.workbuddy.harness"));
    }
    out.push(env::temp_dir());
    dedupe_paths(out)
}

fn is_current_or_harness_exe(path: &Path) -> bool {
    let key = norm_key(path);
    if let Ok(cur) = env::current_exe() {
        if norm_key(&cur) == key {
            return true;
        }
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name.contains("workbuddy-harness")
        || name.contains("workbuddy_harness")
        || name.contains("workbuddy harness")
}

fn executable_search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Ok(v) = env::var(var) {
                if !v.trim().is_empty() {
                    roots.push(PathBuf::from(v));
                }
            }
        }
        if let Ok(v) = env::var("LOCALAPPDATA") {
            let p = PathBuf::from(v);
            roots.push(p.join("Programs"));
            roots.push(p);
        }
        if let Ok(v) = env::var("APPDATA") {
            roots.push(PathBuf::from(v));
        }
    }
    #[cfg(target_os = "macos")]
    {
        roots.push(PathBuf::from("/Applications"));
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join("Applications"));
            roots.push(home.join("Library/Application Support"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        roots.push(PathBuf::from("/usr/bin"));
        roots.push(PathBuf::from("/usr/local/bin"));
        roots.push(PathBuf::from("/opt"));
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join(".local/bin"));
            roots.push(home.join(".local/share"));
        }
    }
    if let Some(data) = dirs::data_local_dir() {
        roots.push(data);
    }
    // Remover duplicados e caminhos inexistentes.
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in roots {
        let key = norm_key(&r);
        if seen.insert(key) && r.is_dir() {
            out.push(r);
        }
    }
    out
}

fn is_executable_file(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
        return false;
    };
    #[cfg(windows)]
    {
        if !(name.ends_with(".exe") || name.ends_with(".com")) {
            return false;
        }
        // Filtra desinstaladores e atualizadores evidentes.
        let noise = ["unins", "uninstall", "update", "updater", "setup", "install", "crash", "reporter"];
        if noise.iter().any(|n| name.starts_with(n)) {
            return false;
        }
        true
    }
    #[cfg(target_os = "macos")]
    {
        // Executáveis dentro de bundles .app ou binários diretos.
        if let Ok(meta) = fs::metadata(path) {
            use std::os::unix::fs::PermissionsExt;
            return meta.is_file() && (meta.permissions().mode() & 0o111 != 0);
        }
        false
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = name;
        if let Ok(meta) = fs::metadata(path) {
            use std::os::unix::fs::PermissionsExt;
            return meta.is_file() && (meta.permissions().mode() & 0o111 != 0);
        }
        false
    }
}

fn push_unique_candidate(
    out: &mut Vec<ExecutableCandidate>,
    seen: &mut HashSet<String>,
    path: &Path,
    source: &str,
    terms: &[String],
    excluded: &[PathBuf],
) {
    if out.len() >= 40
        || !path.is_file()
        || !is_executable_file(path)
        || path_excluded(path, excluded)
        || is_current_or_harness_exe(path)
    {
        return;
    }
    let key = norm_key(path);
    if !seen.insert(key) {
        return;
    }
    let meta = fs::metadata(path).ok();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let name_score = if name_has_term(&file_name, terms) { 0 } else { 1 };
    let _ = name_score;
    out.push(ExecutableCandidate {
        path: path.to_string_lossy().to_string(),
        name: file_name,
        source: source.to_string(),
        size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
        modified_ms: modified_ms(path),
    });
}

fn scan_matched_dir(
    dir: &Path,
    source: &str,
    terms: &[String],
    out: &mut Vec<ExecutableCandidate>,
    seen: &mut HashSet<String>,
    excluded: &[PathBuf],
) {
    let mut found: Vec<(u8, usize, PathBuf)> = Vec::new();
    for entry in WalkDir::new(dir)
        .max_depth(5)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !path_excluded(e.path(), excluded))
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() || !is_executable_file(entry.path()) {
            continue;
        }
        let fname = entry
            .file_name()
            .to_string_lossy()
            .to_lowercase();
        let score = if name_has_term(&fname, terms) { 0 } else { 1 };
        let depth = entry.depth();
        found.push((score, depth, entry.into_path()));
    }
    found.sort_by(|a, b| (a.0, a.1, a.2.to_string_lossy().len()).cmp(&(b.0, b.1, b.2.to_string_lossy().len())));
    for (_, _, p) in found.into_iter().take(10) {
        push_unique_candidate(out, seen, &p, source, terms, excluded);
    }
}

fn scan_by_terms(
    terms: &[String],
    excluded: &[PathBuf],
) -> (Vec<ExecutableCandidate>, Vec<String>, Vec<String>) {
    let cleaned = clean_terms(terms);
    let roots = executable_search_roots();
    let mut scanned = Vec::new();
    let mut notes = Vec::new();
    let mut out: Vec<ExecutableCandidate> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    if cleaned.is_empty() {
        notes.push("Indique pelo menos um termo de procura (por exemplo: workbuddy, tencent).".to_string());
        return (out, scanned, notes);
    }

    for root in &roots {
        if path_excluded(root, excluded) {
            continue;
        }
        scanned.push(root.to_string_lossy().to_string());
        let source = format!("Varrimento de {}", root.display());
        let Ok(rd) = fs::read_dir(root) else { continue };
        let mut level1: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        level1.sort();
        for p in level1 {
            if path_excluded(&p, excluded) {
                continue;
            }
            let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            let matched = name_has_term(&name, &cleaned);
            let is_dir = p.is_dir();
            if is_dir && matched {
                scan_matched_dir(&p, &source, &cleaned, &mut out, &mut seen, excluded);
            } else if !is_dir && matched {
                push_unique_candidate(&mut out, &mut seen, &p, &source, &cleaned, excluded);
            } else if is_dir {
                // Um nível adicional: por exemplo %LOCALAPPDATA%\Programs\<App> ou Program Files\<Vendor>\<App>.
                if let Ok(rd2) = fs::read_dir(&p) {
                    for c in rd2.flatten() {
                        let cp = c.path();
                        if path_excluded(&cp, excluded) {
                            continue;
                        }
                        let Some(cn) = cp.file_name().map(|n| n.to_string_lossy().to_string()) else {
                            continue;
                        };
                        if name_has_term(&cn, &cleaned) {
                            if cp.is_dir() {
                                scan_matched_dir(&cp, &source, &cleaned, &mut out, &mut seen, excluded);
                            } else {
                                push_unique_candidate(&mut out, &mut seen, &cp, &source, &cleaned, excluded);
                            }
                        }
                    }
                }
            }
            if out.len() >= 40 {
                break;
            }
        }
        if out.len() >= 40 {
            break;
        }
    }

    // Ordenar: executáveis cujo nome contém um termo primeiro.
    out.sort_by(|a, b| {
        let sa = if name_has_term(&a.name, &cleaned) { 0 } else { 1 };
        let sb = if name_has_term(&b.name, &cleaned) { 0 } else { 1 };
        (sa, a.path.len()).cmp(&(sb, b.path.len()))
    });
    if out.is_empty() {
        notes.push(
            "Não foram encontrados executáveis com esses termos nos caminhos padrão. Use 'Escolher executável' para indicar o ficheiro manualmente."
                .to_string(),
        );
    }
    (out, scanned, notes)
}

fn state_search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(v) = env::var("APPDATA") {
            roots.push(PathBuf::from(v));
        }
        if let Ok(v) = env::var("LOCALAPPDATA") {
            roots.push(PathBuf::from(v));
        }
        if let Ok(v) = env::var("USERPROFILE") {
            roots.push(PathBuf::from(v));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join("Library/Application Support"));
            roots.push(home.join(".config"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(v) = dirs::config_dir() {
            roots.push(v);
        }
        if let Some(v) = dirs::data_dir() {
            roots.push(v);
        }
        if let Some(v) = dirs::data_local_dir() {
            roots.push(v);
        }
        if let Some(home) = dirs::home_dir() {
            roots.push(home);
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in roots {
        let key = norm_key(&r);
        if seen.insert(key) && r.is_dir() {
            out.push(r);
        }
    }
    out
}

/// Nomes de pastas candidatas que claramente não são estado de sessão
/// (pacotes de partilha, atualizadores, instaladores, crashes).
fn is_noise_state_candidate_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    let tokens = normalized_tokens(name);
    [
        "sharetarget",
        "updater",
        "updateservice",
        "installer",
        "uninstall",
        "uninst",
        "crashpad",
        "crashreporter",
        "websetup",
    ]
    .iter()
    .any(|noise| lower.contains(noise) || tokens.iter().any(|t| t == noise))
}

fn push_state_candidate(
    path: &Path,
    source_root: &Path,
    out: &mut Vec<StateCandidate>,
    seen: &mut HashSet<String>,
) {
    if !path.is_dir() {
        return;
    }
    let folder_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if is_noise_state_candidate_name(&folder_name) {
        return;
    }
    let key = norm_key(path);
    if !seen.insert(key) {
        return;
    }
    let (_, size_bytes) = file_count_and_bytes_for_candidate(path);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    out.push(StateCandidate {
        path: path.to_string_lossy().to_string(),
        name,
        size_bytes,
        modified_ms: modified_ms(path),
        source_root: source_root.to_string_lossy().to_string(),
        simulated: false,
    });
}

fn scan_state_folders_excluding(terms: &[String], excluded: &[PathBuf]) -> Vec<StateCandidate> {
    let cleaned = clean_terms(terms);
    if cleaned.is_empty() {
        return Vec::new();
    }
    let roots = state_search_roots();
    let mut out: Vec<StateCandidate> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let user_profile = env::var("USERPROFILE").ok().map(PathBuf::from);

    for root in &roots {
        if path_excluded(root, excluded) {
            continue;
        }
        let is_user_profile = user_profile
            .as_ref()
            .map(|u| norm_key(u) == norm_key(root))
            .unwrap_or(false);
        let Ok(rd) = fs::read_dir(root) else { continue };
        let mut children: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        children.sort();
        for child in children {
            if !child.is_dir() || path_excluded(&child, excluded) {
                continue;
            }
            let Some(name) = child.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            let child_matches = name_has_term(&name, &cleaned);
            if child_matches {
                push_state_candidate(&child, root, &mut out, &mut seen);
            }
            if is_user_profile {
                // No perfil do utilizador só interessam pastas de topo cujo nome corresponda.
                continue;
            }
            // Procurar um nível abaixo (ex.: %APPDATA%\Tencent\WorkBuddy ou ~/.config/<vendor>/<app>).
            if let Ok(rd2) = fs::read_dir(&child) {
                for grand in rd2.flatten() {
                    let gp = grand.path();
                    if !gp.is_dir() || path_excluded(&gp, excluded) {
                        continue;
                    }
                    let Some(gn) = gp.file_name().map(|n| n.to_string_lossy().to_string()) else {
                        continue;
                    };
                    if name_has_term(&gn, &cleaned) {
                        push_state_candidate(&gp, root, &mut out, &mut seen);
                    }
                }
            }
            if out.len() >= 30 {
                break;
            }
        }
    }
    out.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    out
}

fn detect_installation_excluding(terms: &[String], excluded: &[PathBuf]) -> DetectionReport {
    let effective = if terms.iter().all(|t| t.trim().is_empty()) {
        default_terms()
    } else {
        terms.to_vec()
    };
    let (mut executables, scanned_roots, notes) = scan_by_terms(&effective, excluded);
    let processes = crate::process::scan_running_by_terms(&effective);
    // Executáveis de processos em execução que correspondam aos termos entram como candidatos.
    // Só nomes que contenham um termo: evita incluir intérpretes/ferramentas cujo comando
    // menciona a pasta de trabalho do cliente (node, esbuild, etc.).
    let mut seen: HashSet<String> = executables.iter().map(|e| norm_key(Path::new(&e.path))).collect();
    for p in &processes {
        if let Some(exe) = &p.exe_path {
            let path = Path::new(exe);
            if !path.is_file()
                || !is_executable_file(path)
                || path_excluded(path, excluded)
                || is_current_or_harness_exe(path)
            {
                continue;
            }
            let fname = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if !name_has_term(&fname, &effective) {
                continue;
            }
            let key = norm_key(path);
            if seen.insert(key) {
                let meta = fs::metadata(path).ok();
                executables.push(ExecutableCandidate {
                    name: fname,
                    path: exe.clone(),
                    source: "Processo em execução".to_string(),
                    size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    modified_ms: modified_ms(path),
                });
            }
        }
    }
    executables.truncate(50);
    DetectionReport {
        executables,
        processes,
        scanned_roots,
        notes,
    }
}

pub fn detect_installation(terms: &[String]) -> DetectionReport {
    let excluded = default_excluded_roots();
    detect_installation_excluding(terms, &excluded)
}

pub fn detect_state_folders_excluding(terms: &[String], excluded: &[PathBuf]) -> Vec<StateCandidate> {
    let effective = if terms.iter().all(|t| t.trim().is_empty()) {
        default_terms()
    } else {
        terms.to_vec()
    };
    scan_state_folders_excluding(&effective, excluded)
}

pub fn detect_state_folders(terms: &[String]) -> Vec<StateCandidate> {
    let excluded = default_excluded_roots();
    detect_state_folders_excluding(terms, &excluded)
}

// ---------------------------------------------------------------------------
// Configuração automática (onboarding)
// ---------------------------------------------------------------------------

fn normalized_tokens(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            continue;
        }
        // Separa nomes compostos em CamelCase (ex.: WorkBuddyShareTarget) em tokens.
        if ch.is_ascii_uppercase()
            && cur
                .chars()
                .last()
                .map(|prev| prev.is_ascii_lowercase() || prev.is_ascii_digit())
                .unwrap_or(false)
        {
            tokens.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn is_db_like(lower_name: &str) -> bool {
    [
        ".db",
        ".db-wal",
        ".db-shm",
        ".db-journal",
        ".sqlite",
        ".sqlite-wal",
        ".sqlite-shm",
        ".sqlite3",
        ".sqlite3-wal",
        ".sqlite3-shm",
    ]
    .iter()
    .any(|ext| lower_name.ends_with(ext))
}

/// Classifica um nome de entrada (ficheiro ou pasta) pelo papel provável na sessão.
/// Strong = credenciais/sessão/contas; Weak = definições/base de dados auxiliares.
fn marker_strength(name: &str) -> Option<MarkerStrength> {
    let lower = name.to_lowercase();
    let tokens = normalized_tokens(name);
    if tokens.is_empty() {
        return None;
    }
    let stems: Vec<String> = tokens
        .iter()
        .map(|t| t.trim_end_matches('s').to_string())
        .collect();
    let has = |word: &str| stems.iter().any(|t| t == word);

    // Pastas geradas, estáticas ou de grande volume nunca são marcadores de sessão.
    let deny = [
        "marketplace", "log", "cache", "temp", "tmp", "backup", "crash", "dump", "trace", "telemetry",
        "workspace", "project", "node", "module", "model", "media", "video", "audio", "image",
        "download", "artifact", "blob", "extension", "package", "resource", "snapshot", "product",
        "editor", "sdk", "binary", "runtime", "version", "update", "updater", "share", "install",
        "installer", "uninstall", "uninst", "sample", "example", "test", "mock", "doc", "paper",
        "clipboard", "git", "skill", "task", "memory", "pending", "index", "change", "file", "tree",
        "manifest", "history", "native", "browser", "appearance",
    ];
    if deny.iter().any(|w| has(w)) {
        return None;
    }

    let strong = [
        "auth", "oauth", "login", "session", "token", "cookie", "credential", "keychain", "keyblob",
        "key", "secret", "password", "account", "security", "connector", "storage", "identity",
        "user", "network", "indexeddb", "localstorage", "localstate",
    ];
    if strong.iter().any(|w| has(w)) || (has("local") && has("state")) {
        return Some(MarkerStrength::Strong);
    }

    let weak = [
        "setting", "preference", "config", "configuration", "state", "db", "database", "device",
        "profile",
    ];
    if weak.iter().any(|w| has(w)) || is_db_like(&lower) {
        return Some(MarkerStrength::Weak);
    }
    None
}

#[derive(Debug, Clone)]
struct MarkerEntry {
    root_idx: usize,
    path: PathBuf,
    name: String,
    strength: MarkerStrength,
    kind: PathKind,
    bytes: u64,
    files: u64,
}

fn unique_state_label(used: &mut HashSet<String>, root: &Path, name: &str) -> String {
    let base = if name.trim().is_empty() {
        "Dados".to_string()
    } else {
        name.to_string()
    };
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Dados".to_string());
    let mut candidate = base.clone();
    if !used.insert(candidate.to_lowercase()) {
        candidate = format!("{root_name} · {base}");
        while !used.insert(candidate.to_lowercase()) {
            candidate.push_str(" ·");
        }
    }
    candidate
}

/// Seleciona, dentro das pastas candidatas, os dados de sessão prováveis.
/// - Só considera marcadores fortes (auth, sessão, contas, armazenamento, etc.) por pasta.
/// - Nunca seleciona a pasta candidata inteira se ela tiver marcadores (evita workspaces/logs).
/// - Aplica limites de tamanho por entrada e no total.
/// - Se não houver marcadores em lado nenhum, usa pastas candidatas pequenas como fallback.
pub fn select_auto_state_paths(
    candidate_roots: &[PathBuf],
    excluded: &[PathBuf],
) -> AutoStateSelection {
    let mut selection = AutoStateSelection {
        state_paths: Vec::new(),
        selected_bytes: 0,
        selected_files: 0,
        skipped: Vec::new(),
        notes: Vec::new(),
        generic_fallback: false,
    };
    let mut markers: Vec<MarkerEntry> = Vec::new();
    for (root_idx, root) in candidate_roots.iter().enumerate() {
        if !root.is_dir() || path_excluded(root, excluded) {
            continue;
        }
        let Ok(rd) = fs::read_dir(root) else { continue };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for entry in entries {
            if path_excluded(&entry, excluded) {
                continue;
            }
            let Some(name) = entry.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            let Some(strength) = marker_strength(&name) else {
                continue;
            };
            let is_dir = entry.is_dir();
            let is_file = entry.is_file();
            if !is_dir && !is_file {
                continue;
            }
            let (files, bytes) = file_count_and_bytes_for_candidate(&entry);
            markers.push(MarkerEntry {
                root_idx,
                path: entry,
                name,
                strength,
                kind: if is_dir { PathKind::Dir } else { PathKind::File },
                bytes,
                files,
            });
        }
    }

    let strong_roots: HashSet<usize> = markers
        .iter()
        .filter(|m| m.strength == MarkerStrength::Strong)
        .map(|m| m.root_idx)
        .collect();

    let mut used_paths: HashSet<String> = HashSet::new();
    let mut used_labels: HashSet<String> = HashSet::new();
    for m in &markers {
        if !strong_roots.contains(&m.root_idx) {
            continue;
        }
        // Pastas fracas (ex.: "Settings") não entram quando há marcadores fortes;
        // ficheiros fracos como settings.json / *.db continuam a ser incluídos.
        if m.strength == MarkerStrength::Weak && m.kind != PathKind::File {
            continue;
        }
        if m.files == 0 {
            continue;
        }
        if m.bytes > AUTO_MAX_ENTRY_BYTES {
            selection.skipped.push(format!(
                "{} ({}, acima do limite por entrada)",
                m.path.display(),
                crate::ops_helpers::format_bytes(m.bytes)
            ));
            continue;
        }
        if selection.selected_bytes.saturating_add(m.bytes) > AUTO_MAX_TOTAL_BYTES
            || selection.state_paths.len() >= AUTO_MAX_STATE_PATHS
        {
            selection.skipped.push(format!(
                "{} ({}, acima do limite total)",
                m.path.display(),
                crate::ops_helpers::format_bytes(m.bytes)
            ));
            continue;
        }
        let key = norm_key(&m.path);
        if !used_paths.insert(key) {
            continue;
        }
        let root = &candidate_roots[m.root_idx];
        let label = unique_state_label(&mut used_labels, root, &m.name);
        selection.state_paths.push(StatePath {
            id: String::new(),
            label,
            path: m.path.to_string_lossy().to_string(),
            kind: m.kind.clone(),
        });
        selection.selected_bytes = selection.selected_bytes.saturating_add(m.bytes);
        selection.selected_files = selection.selected_files.saturating_add(m.files);
    }

    if selection.state_paths.is_empty() {
        // Fallback genérico: pastas candidatas pequenas, inteiras.
        selection.generic_fallback = true;
        let mut fallback_labels: HashSet<String> = HashSet::new();
        for root in candidate_roots {
            if !root.is_dir() || path_excluded(root, excluded) {
                continue;
            }
            let (files, bytes) = file_count_and_bytes_for_candidate(root);
            if files == 0 {
                continue;
            }
            if bytes > AUTO_MAX_ENTRY_BYTES
                || selection.selected_bytes.saturating_add(bytes) > AUTO_MAX_TOTAL_BYTES
                || selection.state_paths.len() >= 8
            {
                selection.skipped.push(format!(
                    "{} ({}, fora do limite automático)",
                    root.display(),
                    crate::ops_helpers::format_bytes(bytes)
                ));
                continue;
            }
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Dados".to_string());
            let label = unique_state_label(&mut fallback_labels, root, &name);
            selection.state_paths.push(StatePath {
                id: String::new(),
                label,
                path: root.to_string_lossy().to_string(),
                kind: PathKind::Dir,
            });
            selection.selected_bytes = selection.selected_bytes.saturating_add(bytes);
            selection.selected_files = selection.selected_files.saturating_add(files);
        }
        if !selection.state_paths.is_empty() {
            selection.notes.push(
                "Não foram encontrados marcadores de sessão específicos; foram selecionadas pastas candidatas pequenas. Reveja nas Definições."
                    .to_string(),
            );
        }
    }
    selection
}

fn is_helper_executable_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    let stem = lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".com"))
        .unwrap_or(&lower);
    let tokens = normalized_tokens(name);
    let helper_words = [
        "update", "updater", "service", "share", "supervisor", "helper", "repair", "crash", "reporter",
        "uninstall", "uninst", "install", "installer", "setup", "sandbox", "daemon", "cli", "editor",
        "sdk", "cu", "node", "esbuild", "qm", "sharetarget",
    ];
    helper_words.iter().any(|w| tokens.iter().any(|t| t == w))
        || stem.ends_with("-cu")
        || stem.ends_with("_cu")
        || stem.contains("update")
}

fn is_harness_executable(path: &Path) -> bool {
    is_current_or_harness_exe(path)
}

/// Escolhe o executável principal mais provável entre os candidatos detetados.
pub fn choose_executable(candidates: &[ExecutableCandidate], terms: &[String]) -> String {
    let cleaned = clean_terms(terms);
    let mut best: Option<(i32, usize, String)> = None;
    for c in candidates {
        let path = Path::new(&c.path);
        if is_harness_executable(path) || !name_has_term(&c.name, &cleaned) {
            continue;
        }
        let mut score: i32 = 100;
        if is_helper_executable_name(&c.name) {
            score -= 90;
        }
        let lower_path = c.path.replace('\\', "/").to_lowercase();
        if ["/plugins/", "/cache/", "/binaries/", "/node_modules/", "/packages/"]
            .iter()
            .any(|s| lower_path.contains(s))
        {
            score -= 60;
        }
        if let Some(parent_name) = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_lowercase())
        {
            if name_has_term(&parent_name, &cleaned) {
                score += 30;
            }
        }
        if c.source.to_lowercase().contains("processo") {
            score -= 15;
        }
        score -= (path.components().count() as i32) * 2;
        if c.size_bytes > 0 && c.size_bytes < 5 * 1024 * 1024 {
            score += 10;
        }
        let better = match &best {
            None => true,
            Some((best_score, best_len, _)) => {
                score > *best_score || (score == *best_score && c.path.len() < *best_len)
            }
        };
        if better {
            best = Some((score, c.path.len(), c.path.clone()));
        }
    }
    best.map(|(_, _, p)| p).unwrap_or_default()
}

/// Deriva nomes de processo exatos a partir do executável e binários irmãos na instalação.
pub fn derive_process_names(
    executable_path: &str,
    candidates: &[ExecutableCandidate],
    terms: &[String],
) -> Vec<String> {
    let cleaned = clean_terms(terms);
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let exe = Path::new(executable_path);
    if let Some(stem) = exe.file_stem() {
        let trimmed = stem.to_string_lossy().trim().to_string();
        if !trimmed.is_empty() && seen.insert(trimmed.to_lowercase()) {
            out.push(trimmed);
        }
    }
    if let Some(install_dir) = exe.parent().filter(|p| !p.as_os_str().is_empty()) {
        let siblings: Vec<&ExecutableCandidate> = candidates
            .iter()
            .filter(|c| {
                let p = Path::new(&c.path);
                if !path_within(p, install_dir) {
                    return false;
                }
                let depth = p
                    .components()
                    .count()
                    .saturating_sub(install_dir.components().count());
                if depth == 0 || depth > 4 {
                    return false;
                }
                !(!name_has_term(&c.name, &cleaned) || is_helper_executable_name(&c.name))
            })
            .collect();
        for c in siblings {
            let p = Path::new(&c.path);
            if let Some(stem) = p.file_stem() {
                let trimmed = stem.to_string_lossy().trim().to_string();
                if !trimmed.is_empty() && seen.insert(trimmed.to_lowercase()) {
                    out.push(trimmed);
                }
            }
            if out.len() >= 6 {
                break;
            }
        }
    }
    out.truncate(6);
    out
}

/// Sonda completa para o onboarding automático: executável, pastas de sessão,
/// nomes de processo, disponibilidade de captura e avisos.
pub fn auto_setup_probe(terms: &[String], excluded_roots: &[PathBuf]) -> AutoSetupProposal {
    let effective = if terms.is_empty() || terms.iter().all(|t| t.trim().is_empty()) {
        default_terms()
    } else {
        terms
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect()
    };
    let excluded = dedupe_paths(excluded_roots.to_vec());
    let report = detect_installation_excluding(&effective, &excluded);
    let executable_path = choose_executable(&report.executables, &effective);

    let mut state_exclusions = excluded.clone();
    if !executable_path.is_empty() {
        if let Some(parent) = Path::new(&executable_path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
        {
            state_exclusions.push(parent.to_path_buf());
        }
    }
    let state_candidates = scan_state_folders_excluding(&effective, &state_exclusions);
    let candidate_paths: Vec<PathBuf> = state_candidates
        .iter()
        .map(|c| PathBuf::from(&c.path))
        .collect();
    let selection = select_auto_state_paths(&candidate_paths, &state_exclusions);
    let state_paths = selection.state_paths;
    let includes: Vec<String> = Vec::new();
    let excludes: Vec<String> = DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect();
    let process_names = derive_process_names(&executable_path, &report.executables, &effective);
    let process_terms: Vec<String> = Vec::new();

    let running_processes = if executable_path.is_empty() {
        Vec::new()
    } else {
        let mut probe_target = TargetConfig::new_empty("Descoberta automática");
        probe_target.executable_path = executable_path.clone();
        probe_target.process_names = process_names.clone();
        crate::process::detect_target_processes(&probe_target)
            .into_iter()
            .map(|m| ProcessCandidate {
                pid: m.detail.pid,
                name: m.detail.name,
                exe_path: m.detail.exe_path,
                cmd: m.cmd,
            })
            .collect()
    };

    let stats = filter_stats(&state_paths, &includes, &excludes).ok();
    let capture_files = stats.as_ref().map(|s| s.files_included).unwrap_or(0);
    let capture_bytes = stats.as_ref().map(|s| s.included_bytes).unwrap_or(0);
    let capture_available = capture_files > 0;
    let complete_ready = !executable_path.is_empty() && !state_paths.is_empty();

    let mut warnings: Vec<String> = Vec::new();
    let mut notes: Vec<String> = report.notes.clone();
    notes.extend(selection.notes.iter().cloned());
    if executable_path.is_empty() {
        warnings.push(
            "Não foi encontrado o executável do WorkBuddy. Use 'Rever e ajustar' para indicar o caminho ou o assistente manual."
                .to_string(),
        );
    }
    if state_paths.is_empty() {
        warnings.push(
            "Não foram encontrados dados de sessão do WorkBuddy nas pastas candidatas. Use 'Rever e ajustar' para adicionar caminhos ou o assistente manual."
                .to_string(),
        );
    }
    if selection.generic_fallback && !state_paths.is_empty() {
        warnings.push(
            "A seleção automática usou pastas candidatas genéricas (sem marcadores de sessão específicos). Confirme nas Definições."
                .to_string(),
        );
    }
    if !selection.skipped.is_empty() {
        warnings.push(format!(
            "Caminhos ignorados por excederem os limites seguros de tamanho: {}.",
            selection.skipped.join("; ")
        ));
    }
    if capture_available && !running_processes.is_empty() {
        warnings.push(format!(
            "O WorkBuddy está em execução ({} processo(s)). A captura da sessão atual irá fechá-lo e relançá-lo; se necessário será pedida confirmação para forçar o fecho.",
            running_processes.len()
        ));
    }
    for c in &state_candidates {
        if c.size_bytes > AUTO_MAX_ENTRY_BYTES {
            let selected_inside = state_paths
                .iter()
                .any(|sp| path_within(Path::new(&sp.path), Path::new(&c.path)));
            if !selected_inside {
                notes.push(format!(
                    "Pasta grande sem dados de sessão reconhecidos ignorada: {} ({}, {}).",
                    c.path,
                    c.name,
                    crate::ops_helpers::format_bytes(c.size_bytes)
                ));
            }
        }
    }
    notes.push(format!(
        "{} pasta(s) candidata(s) analisada(s); {} caminho(s) de sessão selecionado(s), {} ficheiro(s), {}.",
        state_candidates.len(),
        state_paths.len(),
        selection.selected_files,
        crate::ops_helpers::format_bytes(selection.selected_bytes)
    ));

    AutoSetupProposal {
        terms: effective,
        target_name: "WorkBuddy".to_string(),
        executable_path,
        executable_candidates: report.executables,
        state_paths,
        state_candidates,
        mode: SwapMode::SnapshotSwap,
        includes,
        excludes,
        process_names,
        process_terms,
        isolated: IsolatedConfig::default(),
        launch_args: Vec::new(),
        profile_alias: "Conta principal".to_string(),
        profile_color: "#ffb454".to_string(),
        capture_current_state: capture_available && complete_ready,
        capture_available,
        capture_file_count: capture_files,
        capture_bytes,
        running_processes,
        warnings,
        notes,
        complete_ready,
    }
}

/// Tamanho total de uma pasta candidata (para a UI).
pub fn candidate_size(path: &Path) -> u64 {
    dir_size(path)
}
