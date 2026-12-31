#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn attach_parent_console() {
    use windows::Win32::System::Console::{AttachConsole, SetConsoleOutputCP, ATTACH_PARENT_PROCESS};
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_ok() {
            let _ = SetConsoleOutputCP(65001);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() <= 1 {
        // Sem argumentos: aplicação desktop.
        workbuddy_harness_lib::desktop::run();
        return;
    }
    #[cfg(windows)]
    attach_parent_console();
    let code = workbuddy_harness_lib::cli::run_cli();
    std::process::exit(code);
}
