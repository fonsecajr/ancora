//! CLI: parse de comandos, execução local (leitura) e cliente que encaminha
//! comandos à instância principal via WM_COPYDATA.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::WindowsAndMessaging::MessageBoxW;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_SETFOREGROUND};

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Service,
    Launch(String),
    Desktops,
    Rules,
    Apply,
    Capture,
    /// Ancora ou solta a janela em uso (o mesmo que clicar no ícone).
    Toggle,
    /// Abre a janela Rules and settings.
    Settings,
    /// Captura valendo só para janelas com o título atual.
    CaptureTitle,
    /// Diz "Âncora" agora (teste da voz; roda local).
    Speak,
    InstallTask,
    UninstallTask,
    Quit,
    Selftest,
    NewDesktop(Option<String>),
    RmDesktop(usize),
    GoDesktop(usize),
    MoveWin(String, usize),
    CheckWin(String),
    TestMove(String, usize),
    Help,
    /// Linha de comando inválida: a mensagem diz o que faltou.
    Invalid(String),
}

pub fn parse(args: &[String]) -> Cmd {
    let first = args.first().map(|s| s.to_lowercase());
    match first.as_deref() {
        None => Cmd::Service,
        Some("service") => Cmd::Service,
        Some("launch") => match args.get(1).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            Some(exe) => Cmd::Launch(exe.to_string()),
            None => Cmd::Invalid("launch: give the executable.".into()),
        },
        Some("desktops") | Some("list-desktops") => Cmd::Desktops,
        Some("rules") => Cmd::Rules,
        Some("apply") | Some("reanchor") => Cmd::Apply,
        Some("capture") => Cmd::Capture,
        Some("capture-title") => Cmd::CaptureTitle,
        Some("toggle") => Cmd::Toggle,
        Some("settings") => Cmd::Settings,
        Some("say") | Some("falar") => Cmd::Speak,
        Some("install-task") | Some("autostart") => Cmd::InstallTask,
        Some("uninstall-task") | Some("no-autostart") => Cmd::UninstallTask,
        Some("quit") | Some("exit") | Some("stop") => Cmd::Quit,
        Some("selftest") => Cmd::Selftest,
        Some("new-desktop") => Cmd::NewDesktop(args.get(1).cloned()),
        Some("rm-desktop") => match desktop_index(args.get(1).map(String::as_str)) {
            Some(n) => Cmd::RmDesktop(n),
            None => Cmd::Invalid("rm-desktop: give the desktop number (1 or more).".into()),
        },
        Some("go-desktop") => match desktop_index(args.get(1).map(String::as_str)) {
            Some(n) => Cmd::GoDesktop(n),
            None => Cmd::Invalid("go-desktop: give the desktop number (1 or more).".into()),
        },
        Some("movewin") => match exe_and_desktop(args) {
            Some((exe, n)) => Cmd::MoveWin(exe, n),
            None => Cmd::Invalid("movewin: give the executable and the desktop number (1 or more).".into()),
        },
        Some("checkwin") => Cmd::CheckWin(args.get(1).cloned().unwrap_or_default()),
        // diagnóstico: roda LOCALMENTE (processo próprio, thread limpa) o caminho GetViewForHwnd+Move
        Some("testmove") => match exe_and_desktop(args) {
            Some((exe, n)) => Cmd::TestMove(exe, n),
            None => Cmd::Invalid("testmove: give the executable and the desktop number (1 or more).".into()),
        },
        Some("help") | Some("-h") | Some("--help") | Some("/?") => Cmd::Help,
        Some(other) => Cmd::Invalid(format!("unknown command: {other}")),
    }
}

/// Índice de desktop vindo do usuário: 1-based, nunca 0.
fn desktop_index(arg: Option<&str>) -> Option<usize> {
    arg.and_then(|a| a.trim().parse::<usize>().ok()).filter(|n| *n >= 1)
}

/// `<exe> <n>` dos comandos movewin/testmove.
fn exe_and_desktop(args: &[String]) -> Option<(String, usize)> {
    let exe = args.get(1).map(|s| s.trim()).filter(|s| !s.is_empty())?;
    let n = desktop_index(args.get(2).map(String::as_str))?;
    Some((exe.to_string(), n))
}

fn encode(cmd: &Cmd) -> String {
    const SEP: char = '\u{1f}';
    match cmd {
        Cmd::Launch(s) => format!("launch{SEP}{s}"),
        Cmd::Apply => "apply".into(),
        Cmd::Capture => "capture".into(),
        Cmd::CaptureTitle => "capture-title".into(),
        Cmd::Toggle => "toggle".into(),
        Cmd::Settings => "settings".into(),
        Cmd::InstallTask => "install-task".into(),
        Cmd::UninstallTask => "uninstall-task".into(),
        Cmd::Quit => "quit".into(),
        Cmd::Selftest => "selftest".into(),
        Cmd::NewDesktop(name) => format!("new-desktop{SEP}{}", name.as_deref().unwrap_or("")),
        Cmd::RmDesktop(n) => format!("rm-desktop{SEP}{n}"),
        Cmd::GoDesktop(n) => format!("go-desktop{SEP}{n}"),
        Cmd::MoveWin(exe, n) => format!("movewin{SEP}{exe}{SEP}{n}"),
        Cmd::CheckWin(exe) => format!("checkwin{SEP}{exe}"),
        _ => String::new(),
    }
}

pub fn decode(text: &str) -> Option<Cmd> {
    let parts: Vec<&str> = text.split('\x1f').collect();
    match parts[0] {
        "launch" => Some(Cmd::Launch(parts.get(1).filter(|s| !s.is_empty())?.to_string())),
        "apply" => Some(Cmd::Apply),
        "capture" => Some(Cmd::Capture),
        "capture-title" => Some(Cmd::CaptureTitle),
        "toggle" => Some(Cmd::Toggle),
        "settings" => Some(Cmd::Settings),
        "install-task" => Some(Cmd::InstallTask),
        "uninstall-task" => Some(Cmd::UninstallTask),
        "quit" => Some(Cmd::Quit),
        "selftest" => Some(Cmd::Selftest),
        "new-desktop" => Some(Cmd::NewDesktop(parts.get(1).filter(|s| !s.is_empty()).map(|s| s.to_string()))),
        "rm-desktop" => Some(Cmd::RmDesktop(desktop_index(parts.get(1).copied())?)),
        "go-desktop" => Some(Cmd::GoDesktop(desktop_index(parts.get(1).copied())?)),
        "movewin" => Some(Cmd::MoveWin(
            parts.get(1).filter(|s| !s.is_empty())?.to_string(),
            desktop_index(parts.get(2).copied())?,
        )),
        "checkwin" => Some(Cmd::CheckWin(parts.get(1).map(|s| s.to_string()).unwrap_or_default())),
        _ => None,
    }
}

/// Comandos executados pela própria instância primária (chamado no WM_COPYDATA
/// ou direto pelo tray/CLI quando já somos a primária).
pub fn handle_forwarded(text: &str) {
    crate::log(&format!("recebido: {text:?}"));
    let Some(cmd) = decode(text) else { return };
    execute_in_primary(&cmd);
}

pub fn execute_in_primary(cmd: &Cmd) {
    match cmd {
        Cmd::Launch(name) => {
            crate::log(&format!("launch: {name}"));
            match crate::launch_by_name(name) {
                Ok(()) => crate::log(&format!("launch ok: {name}")),
                Err(e) => {
                    crate::log(&format!("launch falhou: {name}: {e}"));
                    notify_main("Ancora — error", &format!("Could not start {name}: {e}"));
                }
            }
        }
        Cmd::Apply => crate::watch::reanchor_everything(),
        Cmd::Settings => {
            if let Some(h) = crate::single::find_primary() {
                crate::gui::open_rules_dialog(h);
            }
        }
        Cmd::Toggle => {
            let msg = crate::watch::toggle_anchor(crate::watch::Source::Tray);
            notify_main("Ancora", &msg);
        }
        Cmd::Capture | Cmd::CaptureTitle => {
            let msg = crate::watch::capture_foreground(matches!(cmd, Cmd::CaptureTitle));
            notify_main("Ancora", &msg);
        }
        Cmd::InstallTask => {
            let ok = crate::autostart::install();
            notify_main("Ancora", if ok { "Auto-start with Windows enabled." } else { "Could not create the scheduled task." });
        }
        Cmd::UninstallTask => {
            let ok = crate::autostart::uninstall();
            notify_main("Ancora", if ok { "Auto-start with Windows disabled." } else { "Could not remove the scheduled task." });
        }
        // selftest em thread própria: a thread de UI precisa bombeiar eventos
        // para o enforce (trava) agir durante o teste
        Cmd::Selftest => {
            std::thread::spawn(crate::selftest::run);
        }
        Cmd::NewDesktop(name) => {
            crate::vdworker::send(crate::vdworker::Job::CreateDesktop(name.clone()));
        }
        Cmd::MoveWin(exe, n) => {
            // simula o usuário arrastando a janela para outro desktop; a worker faz o COM
            crate::watch::move_windows_of(exe, *n);
        }
        Cmd::CheckWin(exe) => {
            crate::watch::log_windows_of(exe);
        }
        Cmd::RmDesktop(n) => {
            crate::vdworker::send(crate::vdworker::Job::RemoveDesktop(*n));
        }
        Cmd::GoDesktop(n) => {
            crate::vdworker::send(crate::vdworker::Job::SwitchDesktop(*n));
        }
        Cmd::Quit => {
            let Some(h) = crate::single::find_primary() else { return };
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(h),
                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
        _ => {}
    }
}

fn notify_main(title: &str, text: &str) {
    let Some(h) = crate::single::find_primary() else { return };
    crate::tray::notify(h, title, text);
}

/// Comandos de leitura: rodam no processo do usuário, sem serviço.
pub fn run_local(cmd: &Cmd) -> i32 {
    let attached = attach_console();
    let text = match cmd {
        Cmd::Invalid(msg) => {
            report_error(&format!("{msg}

{}", help_text()), attached);
            return 2;
        }
        Cmd::Help => help_text(),
        Cmd::Speak => match crate::voz::say_blocking() {
            Ok(()) => "voice: ok".to_string(),
            Err(e) => return report_error(&e, attached),
        },
        Cmd::Desktops => match desktops_text() {
            Ok(t) => t,
            Err(e) => return report_error(&e, attached),
        },
        Cmd::Rules => rules_text(),
        _ => String::new(),
    };
    if attached {
        println!("{text}");
    } else {
        message_box(&text, MB_ICONINFORMATION);
    }
    0
}

fn report_error(e: &str, attached: bool) -> i32 {
    if attached {
        eprintln!("{e}");
    } else {
        message_box(e, MB_ICONERROR);
    }
    1
}

fn attach_console() -> bool {
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() }
}

fn help_text() -> String {
    "\
Ancora — window anchor (virtual desktop + position)

Usage:
  ancora                     start the service (tray icon)
  ancora toggle              anchor or release the window in use (same as clicking the icon)
  ancora capture             save the rule for the program in use (overwrites an existing one)
  ancora capture-title       same, but only for windows with the current title
  ancora apply               re-anchor every open window now
  ancora rules               list the rules in config.toml
  ancora settings            open the Rules and settings window
  ancora desktops            list virtual desktops (name + number)
  ancora say                 say both voice lines now (voice test)
  ancora launch <exe>        start an app through the elevated instance (admin apps, no UAC)
  ancora install-task        create the elevated logon task (auto-start, no UAC)
  ancora uninstall-task      remove the logon task
  ancora quit                stop the running service
  ancora new-desktop [name]  create a virtual desktop (optionally named)
  ancora rm-desktop <n>      remove desktop n
  ancora go-desktop <n>      switch to desktop n
  ancora movewin <exe> <n>   move the exe's windows to desktop n
  ancora checkwin <exe>      log the current desktop of the exe's windows
  ancora selftest            anchor + lock self-test (diagnostics)

Hotkey: Win+Alt+A anchors or releases the active window (change it in [settings] hotkey).
Config: %APPDATA%\\Ancora\\config.toml".into()
}

fn desktops_text() -> Result<String, String> {
    match crate::vd::Vd::init() {
        Ok(vd) => match vd.desktops() {
            Ok(list) => {
                let mut out = format!("Active interface: {}\nVirtual desktops:\n", vd.set_name());
                for d in &list {
                    out.push_str(&format!("  {}. {}\n", d.index + 1, if d.name.is_empty() { format!("Desktop {}", d.index + 1) } else { d.name.clone() }));
                }
                Ok(out)
            }
            Err(e) => Err(format!("Could not list the desktops: {e}")),
        },
        Err(e) => Err(format!(
            "Virtual desktop COM is unavailable on this build ({e}).\n\
             Update the GUID set in src/vd.rs (GUID_SETS)."
        )),
    }
}

fn rules_text() -> String {
    crate::config::ensure_migrated();
    let path = crate::config::config_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return format!("could not read the config at {path:?}: {e}"),
    };
    let cfg: crate::config::Config = match toml::from_str(&text) {
        Ok(c) => c,
        Err(e) => {
            return format!("PARSE ERROR in {path:?}:\n{e}\n\ncurrent contents:\n{text}");
        }
    };
    if cfg.rules.is_empty() {
        return format!(
            "No rules (valid, empty config) at {path:?}.\nClick the tray icon to anchor a window, or edit the file."
        );
    }
    let mut out = String::from("Rules:\n");
    for (i, r) in cfg.rules.iter().enumerate() {
        let desk = r.desktop_name.clone().unwrap_or_else(|| format!("desktop {}", r.desktop.unwrap_or(0)));
        let mon = r.monitor.clone().unwrap_or_else(|| "automatic".into());
        out.push_str(&format!(
            "  {}. {} → {} @ {},{} {}x{} [{}] {}{}\n",
            i + 1,
            r.match_,
            desk,
            r.x,
            r.y,
            r.w,
            r.h,
            mon,
            if r.maximized { "(max)" } else { "" },
            if r.enabled { "" } else { " [disabled]" },
        ));
        if r.elevated {
            out.pop();
            out.push_str(" [elevated launch]\n");
        }
    }
    out
}

/// Diagnóstico: GetViewForHwnd + MoveViewToDesktop num processo limpo.
pub fn test_move_local(exe: &str, desktop: usize) -> i32 {
    crate::log("testmove inicio");
    let attached = attach_console();
    if crate::win::current_process_id() == 0 {
        return 1;
    }
    // janela alvo
    let mut alvo: Option<isize> = None;
    for w in crate::selftest::snapshot_for_diag() {
        if let Some(path) = crate::win::exe_path_of(w) {
            let r = crate::config::Rule {
                match_: exe.to_string(), desktop: None, desktop_name: None, title: None,
                monitor: None, x: 0, y: 0, w: 0, h: 0, maximized: false, enabled: true, elevated: false,
            };
            if r.matches_exe(&path) {
                alvo = Some(w.0 as isize);
                crate::log(&format!("testmove alvo: {path} hwnd={:p}", w.0));
            }
        }
    }
    let Some(h) = alvo else {
        if attached { eprintln!("window not found"); }
        return 2;
    };
    let hwnd = HWND(h as *mut _);
    let _ = attach_console();
    match crate::vd::Vd::init() {
        Ok(vd) => {
            crate::log(&format!("testmove vd ok, interface: {}", vd.set_name()));
            let Some(target) = vd.resolve_desktop(None, Some(desktop)) else {
                if attached { eprintln!("desktop {desktop} not found"); }
                return 3;
            };
            crate::log(&format!("testmove {}", vd.views_diag()));
            crate::log(&format!("testmove movendo hwnd={:p} para {target:?}...", hwnd.0));
            let r = vd.move_window_to_desktop(hwnd, target);
            let msg = match &r {
                Ok(()) => "ok".to_string(),
                Err(e) => e.to_string(),
            };
            crate::log(&format!("testmove resultado: {msg}"));
            if attached { println!("result: {msg}"); }
            0
        }
        Err(e) => {
            crate::log(&format!("testmove vd init falhou: {e}"));
            1
        }
    }
}

/// Cliente: garante serviço rodando e encaminha o comando. Retorna exit code.
pub fn client(cmd: &Cmd) -> i32 {
    let payload = encode(cmd);
    if payload.is_empty() {
        return 1;
    }
    if crate::single::forward(&payload) {
        return 0;
    }
    // serviço não está rodando: iniciá-lo
    let ok = if crate::win::is_elevated() {
        crate::spawn_self_detached("service")
    } else {
        crate::relaunch_elevated("service")
    };
    if !ok {
        let msg = "Could not start the Ancora service (elevated).";
        if attach_console() {
            eprintln!("{msg}");
        } else {
            message_box(msg, MB_ICONERROR);
        }
        return 1;
    }
    // espera a janela primária aparecer
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if crate::single::forward(&payload) {
            return 0;
        }
    }
    let msg = "The Ancora service did not answer the command.";
    if attach_console() {
        eprintln!("{msg}");
    } else {
        message_box(msg, MB_ICONERROR);
    }
    1
}

fn message_box(text: &str, flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut title: Vec<u16> = "Ancora".encode_utf16().collect();
    title.push(0);
    unsafe {
        let _ = MessageBoxW(
            None,
            windows::core::PCWSTR(wide.as_ptr()),
            windows::core::PCWSTR(title.as_ptr()),
            flags | MB_SETFOREGROUND,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn rm_desktop_sem_numero_nao_vira_remocao() {
        assert!(!matches!(parse(&args(&["rm-desktop"])), Cmd::RmDesktop(_)));
    }

    #[test]
    fn rm_desktop_zero_ou_texto_nao_vira_remocao() {
        assert!(!matches!(parse(&args(&["rm-desktop", "0"])), Cmd::RmDesktop(_)));
        assert!(!matches!(parse(&args(&["rm-desktop", "abc"])), Cmd::RmDesktop(_)));
    }

    #[test]
    fn rm_desktop_com_numero_valido_e_aceito() {
        assert_eq!(parse(&args(&["rm-desktop", "2"])), Cmd::RmDesktop(2));
    }

    #[test]
    fn go_desktop_e_movewin_exigem_numero_valido() {
        assert!(!matches!(parse(&args(&["go-desktop"])), Cmd::GoDesktop(_)));
        assert!(!matches!(parse(&args(&["movewin", "notepad.exe"])), Cmd::MoveWin(_, _)));
        assert_eq!(parse(&args(&["movewin", "notepad.exe", "3"])), Cmd::MoveWin("notepad.exe".into(), 3));
    }

    #[test]
    fn decode_recusa_indice_zero_de_desktop() {
        assert_eq!(decode("rm-desktop\u{1f}0"), None);
        assert_eq!(decode("rm-desktop"), None);
        assert_eq!(decode("go-desktop\u{1f}0"), None);
    }

    #[test]
    fn comando_desconhecido_nao_vira_launch() {
        assert!(!matches!(parse(&args(&["aply"])), Cmd::Launch(_)));
    }

    #[test]
    fn launch_sem_exe_nao_e_aceito() {
        assert!(!matches!(parse(&args(&["launch"])), Cmd::Launch(_)));
    }

    #[test]
    fn todo_comando_encaminhavel_sobrevive_a_encode_decode() {
        let cmds = [
            Cmd::Launch("notepad.exe".into()),
            Cmd::Apply,
            Cmd::Capture,
            Cmd::CaptureTitle,
            Cmd::Toggle,
            Cmd::Settings,
            Cmd::InstallTask,
            Cmd::UninstallTask,
            Cmd::Quit,
            Cmd::Selftest,
            Cmd::NewDesktop(None),
            Cmd::NewDesktop(Some("Trabalho".into())),
            Cmd::RmDesktop(2),
            Cmd::GoDesktop(3),
            Cmd::MoveWin("a.exe".into(), 2),
            Cmd::CheckWin("a.exe".into()),
        ];
        for c in cmds {
            let payload = encode(&c);
            assert!(!payload.is_empty(), "sem encode para {c:?}");
            assert_eq!(decode(&payload), Some(c));
        }
    }
}
