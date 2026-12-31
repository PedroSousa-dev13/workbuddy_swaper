use crate::error::{AppError, AppResult};
use crate::filter::{collect_managed, PathFilter};
use crate::models::{PathKind, ProcessCandidate, ProcessDetail, StatePath, TargetConfig};
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, Signal, System};

#[derive(Debug, Clone)]
pub struct RawProcess {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    pub exe_path: Option<String>,
    pub cmd: String,
    pub run_time_secs: u64,
}

#[derive(Debug, Clone)]
pub struct MatchedProcess {
    pub detail: ProcessDetail,
    pub cmd: String,
}

#[derive(Debug, Clone, Default)]
pub struct CloseOutcome {
    pub was_running: bool,
    pub forced: bool,
    pub pids: Vec<u32>,
}

pub struct TemplateCtx {
    pub profile_dir: String,
    pub vault: String,
    pub profile_id: String,
    pub profile_alias: String,
    pub target_name: String,
}

pub fn expand_template(input: &str, ctx: &TemplateCtx) -> String {
    input
        .replace("{profile_dir}", &ctx.profile_dir)
        .replace("{profile_data}", &ctx.profile_dir)
        .replace("{vault}", &ctx.vault)
        .replace("{profile_id}", &ctx.profile_id)
        .replace("{profile_alias}", &ctx.profile_alias)
        .replace("{target_name}", &ctx.target_name)
}

fn norm_path_string(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn same_path(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let na = a.replace('\\', "/");
    let nb = b.replace('\\', "/");
    if cfg!(windows) {
        na.eq_ignore_ascii_case(&nb)
    } else {
        na == nb
    }
}

fn harness_exe_strings() -> (Option<String>, Vec<String>) {
    let current = std::env::current_exe()
        .ok()
        .map(|p| norm_path_string(&p));
    let markers = vec![
        "workbuddy-harness".to_string(),
        "workbuddy_harness".to_string(),
        "workbuddy harness".to_string(),
    ];
    (current, markers)
}

fn is_harness_process(p: &RawProcess) -> bool {
    if p.pid == std::process::id() {
        return true;
    }
    let (cur_exe, markers) = harness_exe_strings();
    if let (Some(cur), Some(exe)) = (&cur_exe, &p.exe_path) {
        if norm_path_string(Path::new(exe)) == *cur {
            return true;
        }
    }
    let name = p.name.to_lowercase();
    if markers.iter().any(|m| name.contains(m)) {
        return true;
    }
    if let Some(exe) = &p.exe_path {
        let exe_l = exe.to_lowercase();
        if markers.iter().any(|m| exe_l.contains(m)) {
            return true;
        }
    }
    false
}

pub fn list_processes() -> Vec<RawProcess> {
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    let mut out = Vec::new();
    for (pid, proc_) in system.processes() {
        let parent = proc_.parent().map(|p| p.as_u32());
        let name = proc_.name().to_string_lossy().to_string();
        let exe_path = proc_.exe().map(|p| p.to_string_lossy().to_string());
        let cmd = proc_
            .cmd()
            .iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let run_time_secs = proc_.run_time();
        let raw = RawProcess {
            pid: pid.as_u32(),
            parent,
            name,
            exe_path,
            cmd,
            run_time_secs,
        };
        if !is_harness_process(&raw) {
            out.push(raw);
        }
    }
    out.sort_by_key(|p| p.pid);
    out
}

fn stripped_name(name: &str) -> String {
    let lower = name.to_lowercase();
    lower
        .strip_suffix(".exe")
        .unwrap_or(&lower)
        .to_string()
}

/// Encontra processos do target (e respetivos filhos) segundo executável, nomes e termos configurados.
pub fn detect_target_processes(target: &TargetConfig) -> Vec<MatchedProcess> {
    let entries = list_processes();
    let by_pid: HashMap<u32, &RawProcess> = entries.iter().map(|p| (p.pid, p)).collect();
    let configured_exe = if target.executable_path.trim().is_empty() {
        None
    } else {
        Some(target.executable_path.trim().to_string())
    };
    let mut roots: HashSet<u32> = HashSet::new();

    for p in &entries {
        if is_harness_process(p) {
            continue;
        }
        let mut matched = false;
        if let (Some(cfg_exe), Some(exe)) = (&configured_exe, &p.exe_path) {
            if same_path(cfg_exe, exe) {
                matched = true;
            }
        }
        if !matched && !target.process_names.is_empty() {
            let p_name = stripped_name(&p.name);
            let p_exe_stem = p
                .exe_path
                .as_deref()
                .and_then(|e| Path::new(e).file_stem())
                .map(|s| s.to_string_lossy().to_lowercase());
            for name in &target.process_names {
                let n = stripped_name(name.trim());
                if !n.is_empty() && (n == p_name || p_exe_stem.as_deref() == Some(n.as_str())) {
                    matched = true;
                    break;
                }
            }
        }
        if !matched && !target.process_terms.is_empty() {
            let hay_cmd = p.cmd.to_lowercase();
            let hay_exe = p.exe_path.as_deref().unwrap_or("").to_lowercase();
            for term in &target.process_terms {
                let t = term.trim().to_lowercase();
                if t.len() >= 3 && (hay_cmd.contains(&t) || hay_exe.contains(&t)) {
                    matched = true;
                    break;
                }
            }
        }
        if matched {
            roots.insert(p.pid);
        }
    }

    // Incluir descendentes (processos-filho, netos, etc.).
    let mut all_ids = roots.clone();
    loop {
        let mut added = false;
        for p in &entries {
            if let Some(parent) = p.parent {
                if all_ids.contains(&parent) && !all_ids.contains(&p.pid) {
                    all_ids.insert(p.pid);
                    added = true;
                }
            }
        }
        if !added {
            break;
        }
    }

    let mut out: Vec<MatchedProcess> = all_ids
        .iter()
        .filter_map(|pid| by_pid.get(pid).map(|p| (*pid, *p)))
        .map(|(pid, p)| MatchedProcess {
            detail: ProcessDetail {
                pid,
                name: p.name.clone(),
                exe_path: p.exe_path.clone(),
                uptime_secs: p.run_time_secs,
                is_child: !roots.contains(&pid),
            },
            cmd: p.cmd.clone(),
        })
        .collect();
    out.sort_by_key(|m| (m.detail.is_child, m.detail.pid));
    out
}

pub fn scan_running_by_terms(terms: &[String]) -> Vec<ProcessCandidate> {
    let cleaned: Vec<String> = terms
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if cleaned.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for p in list_processes() {
        let hay_name = p.name.to_lowercase();
        let hay_exe = p.exe_path.as_deref().unwrap_or("").to_lowercase();
        let hay_cmd = p.cmd.to_lowercase();
        if cleaned
            .iter()
            .any(|t| hay_name.contains(t) || hay_exe.contains(t) || hay_cmd.contains(t))
        {
            out.push(ProcessCandidate {
                pid: p.pid,
                name: p.name,
                exe_path: p.exe_path,
                cmd: if p.cmd.len() > 500 {
                    format!("{}…", &p.cmd[..500])
                } else {
                    p.cmd
                },
            });
            if out.len() >= 30 {
                break;
            }
        }
    }
    out
}

pub fn pid_alive(pid: u32) -> bool {
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    system.process(Pid::from_u32(pid)).is_some()
}

pub fn process_descendants(root_pid: u32) -> Vec<u32> {
    let entries = list_processes();
    let mut ids: HashSet<u32> = HashSet::new();
    ids.insert(root_pid);
    loop {
        let mut added = false;
        for p in &entries {
            if let Some(parent) = p.parent {
                if ids.contains(&parent) && !ids.contains(&p.pid) {
                    ids.insert(p.pid);
                    added = true;
                }
            }
        }
        if !added {
            break;
        }
    }
    ids.into_iter().collect()
}

#[cfg(windows)]
fn send_graceful_close_pids(pids: &[u32]) {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    if pids.is_empty() {
        return;
    }
    let set: HashSet<u32> = pids.iter().copied().collect();
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let pids = &*(lparam.0 as *const HashSet<u32>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pids.contains(&pid) {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        BOOL(1)
    }
    let ptr = &set as *const HashSet<u32> as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(ptr));
    }
}

#[cfg(not(windows))]
fn send_graceful_close_pids(pids: &[u32]) {
    for pid in pids {
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn force_kill_pids(pids: &[u32]) {
    if pids.is_empty() {
        return;
    }
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    for pid in pids {
        if let Some(proc_) = system.process(Pid::from_u32(*pid)) {
            let _ = proc_.kill_with(Signal::Kill);
        }
    }
}

/// Fecho seguro de um conjunto de PIDs: gracioso, espera timeout, e só força se permitido.
pub fn close_pids(
    target: &TargetConfig,
    initial_pids: Vec<u32>,
    force_kill: bool,
) -> AppResult<CloseOutcome> {
    if initial_pids.is_empty() {
        return Ok(CloseOutcome::default());
    }
    send_graceful_close_pids(&initial_pids);
    let timeout = Duration::from_millis(target.close_timeout_ms.max(500));
    let deadline = Instant::now() + timeout;
    loop {
        let alive: Vec<u32> = initial_pids
            .iter()
            .copied()
            .filter(|pid| pid_alive(*pid))
            .collect();
        if alive.is_empty() {
            return Ok(CloseOutcome {
                was_running: true,
                forced: false,
                pids: initial_pids,
            });
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(150));
    }

    if !(force_kill || target.auto_kill) {
        return Err(AppError::new(
            "kill_confirmation_required",
            format!(
                "O WorkBuddy não fechou dentro de {} ms. Confirme para forçar o fecho do processo.",
                target.close_timeout_ms
            ),
        ));
    }

    // Recalcular descendentes vivos antes de forçar.
    let entries = list_processes();
    let pid_set: HashSet<u32> = initial_pids.iter().copied().collect();
    let mut to_kill: HashSet<u32> = initial_pids.iter().copied().collect();
    loop {
        let mut added = false;
        for p in &entries {
            if let Some(parent) = p.parent {
                if to_kill.contains(&parent) && !to_kill.contains(&p.pid) {
                    to_kill.insert(p.pid);
                    added = true;
                }
            }
        }
        if !added {
            break;
        }
    }
    let _ = pid_set;
    let kill_list: Vec<u32> = to_kill.into_iter().collect();
    force_kill_pids(&kill_list);

    let kill_deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let alive: Vec<u32> = kill_list
            .iter()
            .copied()
            .filter(|pid| pid_alive(*pid))
            .collect();
        if alive.is_empty() {
            break;
        }
        if Instant::now() >= kill_deadline {
            return Err(AppError::new(
                "kill_failed",
                format!(
                    "Não foi possível terminar os processos do WorkBuddy: {}",
                    alive
                        .iter()
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        force_kill_pids(&alive);
        thread::sleep(Duration::from_millis(200));
    }
    Ok(CloseOutcome {
        was_running: true,
        forced: true,
        pids: initial_pids,
    })
}

/// Fecha todos os processos do target (incluindo filhos). Devolve erro
/// `kill_confirmation_required` se o fecho gracioso expirar sem autorização para forçar.
pub fn close_target_processes(target: &TargetConfig, force_kill: bool) -> AppResult<CloseOutcome> {
    let matched = detect_target_processes(target);
    let pids: Vec<u32> = matched.iter().map(|m| m.detail.pid).collect();
    close_pids(target, pids, force_kill)
}

/// Usado pelo teste do modo isolado e por limpezas de processos lançados pelo harness.
pub fn terminate_pid_tree(root_pid: u32, close_timeout: Duration) -> AppResult<()> {
    let pids = process_descendants(root_pid);
    if pids.is_empty() {
        return Ok(());
    }
    send_graceful_close_pids(&pids);
    let deadline = Instant::now() + close_timeout;
    loop {
        let alive: Vec<u32> = pids.iter().copied().filter(|p| pid_alive(*p)).collect();
        if alive.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(120));
    }
    let remaining: Vec<u32> = pids.iter().copied().filter(|p| pid_alive(*p)).collect();
    let mut kill_all: HashSet<u32> = remaining.into_iter().collect();
    for p in process_descendants(root_pid) {
        kill_all.insert(p);
    }
    let killed: Vec<u32> = kill_all.into_iter().collect();
    force_kill_pids(&killed);
    Ok(())
}

fn is_file_locked(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        match OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
        {
            Ok(_) => false,
            Err(e) => matches!(e.raw_os_error(), Some(32) | Some(33)),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

fn dir_writable_probe(dir: &Path) -> bool {
    if !dir.is_dir() {
        return true;
    }
    let probe = dir.join(format!(".wbh-probe-{}", uuid::Uuid::new_v4().simple()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Espera até que os ficheiros geridos das raízes deixem de estar bloqueados por outros processos.
pub fn wait_for_locks(
    roots: &[StatePath],
    filter: &PathFilter,
    timeout_ms: u64,
) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(300));
    loop {
        let mut locked: Option<String> = None;
        'roots: for root in roots {
            let root_path = Path::new(&root.path);
            if matches!(root.kind, PathKind::Dir) {
                if root_path.is_dir() && !dir_writable_probe(root_path) {
                    locked = Some(root.path.clone());
                    break 'roots;
                }
            }
            if let Ok(files) = collect_managed(root, filter) {
                for f in files {
                    if is_file_locked(&f.abs) {
                        locked = Some(f.abs.to_string_lossy().to_string());
                        break 'roots;
                    }
                }
            }
        }
        match locked {
            None => return Ok(()),
            Some(path) => {
                if Instant::now() >= deadline {
                    return Err(AppError::new(
                        "files_locked",
                        format!(
                            "O ficheiro '{}' continua bloqueado após {} ms. Feche qualquer processo que o esteja a usar e tente novamente.",
                            path, timeout_ms
                        ),
                    ));
                }
                thread::sleep(Duration::from_millis(160));
            }
        }
    }
}

pub fn isolated_templates_valid(isolated: &crate::models::IsolatedConfig) -> Result<(), String> {
    let has_arg = isolated
        .args_template
        .iter()
        .any(|a| a.contains("{profile_dir}") || a.contains("{profile_data}"));
    let has_env = isolated
        .env_template
        .iter()
        .any(|e| e.key.trim().is_empty() == false && (e.value.contains("{profile_dir}") || e.value.contains("{profile_data}")));
    if !has_arg && !has_env {
        return Err(
            "O modo Isolado exige pelo menos um argumento ou variável de ambiente com o marcador {profile_dir} (por exemplo, --user-data-dir={profile_dir} ou USERPROFILE={profile_dir})."
                .to_string(),
        );
    }
    Ok(())
}

/// Lança o executável de forma destacada (o processo filho continua após a app fechar).
pub fn spawn_detached(
    executable: &Path,
    args: &[String],
    env: &[(String, String)],
    cwd: Option<&Path>,
) -> AppResult<u32> {
    if !executable.is_file() {
        return Err(AppError::new(
            "executable_missing",
            format!("Executável não encontrado: {}", executable.display()),
        ));
    }
    let mut cmd = Command::new(executable);
    cmd.args(args);
    for (k, v) in env {
        if !k.trim().is_empty() {
            cmd.env(k, v);
        }
    }
    if let Some(dir) = cwd {
        if dir.is_dir() {
            cmd.current_dir(dir);
        }
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    let child = cmd.spawn().map_err(|e| {
        AppError::new(
            "launch_failed",
            format!("Não foi possível lançar '{}': {e}", executable.display()),
        )
    })?;
    Ok(child.id())
}

/// Procura em processos ativos se algum pertence ao perfil isolado (pelo caminho em argumentos).
pub fn profile_running_pids(matched: &[MatchedProcess], data_dir: &Path) -> Vec<u32> {
    let needle = norm_path_string(data_dir);
    let needle_alt = needle.replace('/', "\\");
    matched
        .iter()
        .filter(|m| {
            let cmd = m.cmd.replace('\\', "/");
            let cmd_cmp = if cfg!(windows) {
                cmd.to_lowercase()
            } else {
                cmd
            };
            cmd_cmp.contains(&needle) || cmd_cmp.contains(&needle_alt)
        })
        .map(|m| m.detail.pid)
        .collect()
}
