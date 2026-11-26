//! Ancora — ancorador de janelas (desktop virtual + posição) para Windows 11.
//!
//! Um executável, uma thread de UI. Ocioso: bloqueado no GetMessage (0% CPU),
//! working set reduzido após rajadas de atividade.

#![windows_subsystem = "windows"]
// Structs do Win32 pedem `Default::default()` seguido de `cbSize` e dos campos:
// é o padrão da API, não descuido.
#![allow(clippy::field_reassign_with_default)]

mod autostart;
mod cli;
mod config;
mod flash;
mod gui;
mod hotkey;
mod launch;
mod selftest;
mod single;
mod tray;
mod vd;
mod vdworker;
mod voz;
mod watch;
mod win;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Memory::SetProcessWorkingSetSizeEx;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// ID reservado do timer de trim de working set (fora da sequência do watch).
pub const TRIM_TIMER_ID: usize = 0xFFFF_0001;
static TRIM_ARMED: AtomicBool = AtomicBool::new(false);
static MSGWND: AtomicUsize = AtomicUsize::new(0);

/// Log de diagnóstico leve em %APPDATA%\Ancora\log.txt (append, thread-safe).
pub fn log(msg: &str) {
    use std::io::Write;
    static LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOG_LOCK.lock();
    let path = config::config_dir().join("log.txt");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

pub fn schedule_trim() {
    if TRIM_ARMED.swap(true, Ordering::Relaxed) {
        return;
    }
    let wnd = MSGWND.load(Ordering::Relaxed);
    if wnd != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                Some(HWND(wnd as *mut _)),
                TRIM_TIMER_ID,
                5_000,
                None,
            );
        }
    }
}

/// Reduz o working set do processo após a rajada de atividade.
pub fn trim_working_set() {
    TRIM_ARMED.store(false, Ordering::Relaxed);
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            windows::Win32::System::Memory::SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

fn main() {
    // todo panic vira evidência no log (release usa panic=abort)
    std::panic::set_hook(std::boxed::Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        crate::log(&format!("PANIC em {loc}: {info}"));
    }));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = cli::parse(&args);
    match cmd {
        cli::Cmd::Service => run_service(),
        cli::Cmd::TestMove(exe, n) => std::process::exit(cli::test_move_local(&exe, n)),
        cli::Cmd::Desktops
        | cli::Cmd::Rules
        | cli::Cmd::Help
        | cli::Cmd::Speak
        | cli::Cmd::Invalid(_) => {
            std::process::exit(cli::run_local(&cmd));
        }
        _ => std::process::exit(cli::client(&cmd)),
    }
}

/// Instância principal (serviço em bandeja).
fn run_service() {
    // sem elevação: relança a si elevado (UM prompt de UAC) e sai. Isto vem ANTES
    // de pegar o mutex: se este processo o segurasse, o filho elevado poderia
    // encontrá-lo ocupado e encerrar, deixando o sistema sem serviço.
    if !win::is_elevated() {
        if single::find_primary().is_none() {
            let _ = relaunch_elevated("service");
        }
        std::process::exit(0);
    }

    // segunda instância só existe para encaminhar comandos (feita no cliente); sai aqui
    let Some(_mutex) = single::claim_primary() else {
        std::process::exit(0);
    };

    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            // já inicializado em outro modo; seguimos
        }
    }

    // camada COM de desktops virtuais — probe de GUIDs por build
    let vd = match vd::Vd::init() {
        Ok(v) => std::boxed::Box::leak(Box::new(v)),
        Err(e) => {
            let msg = format!(
                "Could not initialise virtual desktops on this Windows build:\n{e}\n\n\
                 Ancora will exit."
            );
            let _ = message_box_text(&msg);
            std::process::exit(1);
        }
    };

    config::load_into_static();
    vdworker::start();
    voz::start();

    crate::log(&format!(
        "serviço iniciado (pid={}, elevado={})",
        std::process::id(),
        win::is_elevated()
    ));
    let code = single::run_message_loop(|hwnd| {
        MSGWND.store(hwnd.0 as usize, Ordering::Relaxed);
        watch::install(hwnd, vd);
        tray::install(hwnd);
        config::warn_if_broken();
        hotkey::report(hwnd, hotkey::register(hwnd));
        // ancora janelas que já estão abertas no boot/início
        watch::apply_all();
        schedule_trim();
    });
    std::process::exit(code);
}

/// MessageBox para erros de inicialização (texto dinâmico).
fn message_box_text(text: &str) -> windows::core::Result<()> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut title: Vec<u16> = "Ancora".encode_utf16().collect();
    title.push(0);
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
            None,
            windows::core::PCWSTR(wide.as_ptr()),
            windows::core::PCWSTR(title.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR
                | windows::Win32::UI::WindowsAndMessaging::MB_SETFOREGROUND,
        );
    }
    Ok(())
}

/// Lança este mesmo exe elevado (prompt UAC único) e sai.
pub fn relaunch_elevated(args: &str) -> bool {
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    let exe = win::self_exe_path();
    let mut file: Vec<u16> = exe.encode_utf16().collect();
    file.push(0);
    let mut params: Vec<u16> = args.encode_utf16().collect();
    params.push(0);
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    unsafe {
        let mut sei = SHELLEXECUTEINFOW::default();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = windows::core::PCWSTR(verb.as_ptr());
        sei.lpFile = windows::core::PCWSTR(file.as_ptr());
        sei.lpParameters = windows::core::PCWSTR(params.as_ptr());
        sei.nShow = windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL.0;
        ShellExecuteExW(&mut sei).is_ok()
    }
}

/// Lança este mesmo exe destacado (já elevado) para virar o serviço.
pub fn spawn_self_detached(args: &str) -> bool {
    use windows::Win32::System::Threading::{
        CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
    };
    let exe = win::self_exe_path();
    let mut cmdline: Vec<u16> = format!("\"{exe}\" {args}").encode_utf16().collect();
    cmdline.push(0);
    unsafe {
        let mut si = STARTUPINFOW::default();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi = PROCESS_INFORMATION::default();
        if CreateProcessW(
            None,
            Some(windows::core::PWSTR(cmdline.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            None,
            &si,
            &mut pi,
        )
        .is_err()
        {
            return false;
        }
        let _ = windows::Win32::Foundation::CloseHandle(pi.hThread);
        let _ = windows::Win32::Foundation::CloseHandle(pi.hProcess);
    }
    true
}

/// Inicia um app pelo serviço elevado, se houver regra que autorize.
pub fn launch_by_name(name: &str) -> Result<(), String> {
    // O serviço é elevado e aceita comandos de processos sem privilégio: só lança
    // o que tem regra ativa com `elevated = true`, e o exe sai da regra, não do pedido.
    let rule = {
        let rules = config::RULES.lock().unwrap();
        config::find_launch_rule(&rules, name).cloned()
    };
    let Some(rule) = rule else {
        return Err(format!(
            "refused: {name} has no enabled rule with elevated = true in config.toml"
        ));
    };
    let exe = config::launch_target(&rule)?;
    if !std::path::Path::new(&exe).is_file() {
        return Err(format!("exe not found: {exe}"));
    }
    crate::log(&format!("spawn: {exe}"));
    launch::spawn(&exe).map_err(|e| {
        crate::log(&format!("spawn falhou: {exe}: {e}"));
        e.to_string()
    })
}
