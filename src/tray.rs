//! Ícone da bandeja + menu de contexto (capturar, regras, reancorar, auto-start, sair).

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, LoadIconW, SetForegroundWindow, TrackPopupMenu,
    IDI_APPLICATION, MF_CHECKED, MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_CONTEXTMENU,
};

pub const WM_TRAY: u32 = 0x8004; // WM_APP + 4 (faixa reservada a apps)

const ID_CAPTURE: u16 = 1;
const ID_RULES: u16 = 2;
const ID_APPLY: u16 = 3;
const ID_AUTOSTART: u16 = 4;
const ID_EXIT: u16 = 5;
const ID_CAPTURE_TITLE: u16 = 6;
const ID_SOUND: u16 = 7;
const ID_TOGGLE: u16 = 8;
const ID_FLASH: u16 = 9;
const ID_ORGANIZE_MAXIMIZED: u16 = 10;

static mut MSGWND: usize = 0;

/// Ícone do app (a âncora embutida no executável); sem recurso, o ícone padrão.
pub fn app_icon() -> windows::Win32::UI::WindowsAndMessaging::HICON {
    unsafe {
        let hmod = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        // o winresource grava o ícone do app com o id 1
        LoadIconW(Some(hmod.into()), windows::core::PCWSTR(std::ptr::without_provenance::<u16>(1)))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

pub fn install(hwnd: HWND) {
    unsafe { MSGWND = hwnd.0 as usize };
    let mut nid = NOTIFYICONDATAW::default();
    nid.hWnd = hwnd;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = app_icon();
    nid.uFlags = NIF_MESSAGE | windows::Win32::UI::Shell::NIF_ICON | NIF_TIP;
    set_tip_text(&mut nid, "Ancora — click to anchor or release the window in use");
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn set_tip_text(nid: &mut NOTIFYICONDATAW, text: &str) {
    let tip: Vec<u16> = text.encode_utf16().take(nid.szTip.len() - 1).collect();
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    nid.szTip[tip.len()] = 0;
}

pub fn remove(hwnd: HWND) {
    let mut nid = NOTIFYICONDATAW::default();
    nid.hWnd = hwnd;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Notificação via janela primária (usada pela GUI/CLI embutida).
pub fn notify_from_main(text: &str) {
    if let Some(h) = crate::single::find_primary() {
        notify(h, "Ancora", text);
    }
}

/// Balão de notificação na bandeja.
pub fn notify(hwnd: HWND, title: &str, text: &str) {
    let mut nid = NOTIFYICONDATAW::default();
    nid.hWnd = hwnd;
    nid.uFlags = NIF_INFO;
    let t: Vec<u16> = title.encode_utf16().take(nid.szInfoTitle.len() - 1).collect();
    nid.szInfoTitle[..t.len()].copy_from_slice(&t);
    nid.szInfoTitle[t.len()] = 0;
    let b: Vec<u16> = text.encode_utf16().take(nid.szInfo.len() - 1).collect();
    nid.szInfo[..b.len()].copy_from_slice(&b);
    nid.szInfo[b.len()] = 0;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Callback da janela principal para eventos da bandeja.
pub fn on_tray(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let ev = lparam.0 as u32;
    if is_menu_event(ev) {
        // um clique gera mais de um evento; o menu já aberto não reabre
        if !MENU_OPEN.swap(true, std::sync::atomic::Ordering::Relaxed) {
            show_menu(hwnd);
            MENU_OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    } else if ev == WM_LBUTTONUP {
        // clique no ícone: ancora ou solta a janela em uso
        let msg = crate::watch::toggle_anchor(crate::watch::Source::Tray);
        notify(hwnd, "Ancora", &msg);
    }
    LRESULT(0)
}

static MENU_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const WM_RBUTTONUP: u32 = 0x0205;
const WM_LBUTTONUP: u32 = 0x0202;

/// Evento da bandeja que abre o menu: soltar o botão direito (ou o pedido de menu
/// de contexto pelo teclado). Nunca o botão ainda apertado (0x0204): o menu abriria
/// antes de o clique terminar.
fn is_menu_event(ev: u32) -> bool {
    ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU
}

/// Onde o menu abre: na posição do cursor. Sem cursor legível, canto da tela.
fn menu_anchor(cursor: Option<(i32, i32)>) -> (i32, i32) {
    cursor.unwrap_or((0, 0))
}

fn cursor_pos() -> Option<(i32, i32)> {
    let mut pt = windows::Win32::Foundation::POINT::default();
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt).ok()?;
    }
    Some((pt.x, pt.y))
}

fn show_menu(hwnd: HWND) {
    // posição lida antes de qualquer outra coisa: é onde o usuário clicou
    let (x, y) = menu_anchor(cursor_pos());
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        let autostart = crate::autostart::enabled();
        let add = |id: u16, text: &str, checked: bool| {
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            wide.push(0);
            let mut flags = MF_STRING;
            if checked {
                flags |= MF_CHECKED;
            }
            let _ = AppendMenuW(menu, flags, id as usize, windows::core::PCWSTR(wide.as_ptr()));
        };
        let hotkey = crate::config::hotkey_spec();
        let toggle = if hotkey.trim().is_empty() || hotkey.trim().eq_ignore_ascii_case("none") {
            "Anchor or release the window in use".to_string()
        } else {
            format!("Anchor or release the window in use\t{hotkey}")
        };
        add(ID_TOGGLE, &toggle, false);
        add(ID_CAPTURE, "Capture active window as a rule", false);
        add(ID_CAPTURE_TITLE, "Capture only this window (by title)", false);
        add(ID_RULES, "Rules and settings…", false);
        add(ID_APPLY, "Re-anchor everything now", false);
        let _ = AppendMenuW(
            menu,
            windows::Win32::UI::WindowsAndMessaging::MF_SEPARATOR,
            0,
            windows::core::PCWSTR::null(),
        );
        add(ID_ORGANIZE_MAXIMIZED, "Organize maximized windows", crate::config::organize_maximized_enabled());
        add(ID_FLASH, "Flash the window on anchor", crate::config::flash_enabled());
        add(ID_SOUND, "Voice on anchor", crate::config::sound_enabled());
        add(ID_AUTOSTART, "Start with Windows", autostart);
        let _ = AppendMenuW(
            menu,
            windows::Win32::UI::WindowsAndMessaging::MF_SEPARATOR,
            0,
            windows::core::PCWSTR::null(),
        );
        add(ID_EXIT, "Exit", false);

        // necessário para o menu fechar ao clicar fora (quirk da bandeja)
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            x,
            y,
            None,
            hwnd,
            None,
        );
        // quirk documentado da bandeja: sem esta mensagem o próximo menu pode não fechar
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(hwnd),
            windows::Win32::UI::WindowsAndMessaging::WM_NULL,
            windows::Win32::Foundation::WPARAM(0),
            LPARAM(0),
        );
        let _ = DestroyMenu(menu);
        match cmd.0 as u16 {
            id @ (ID_CAPTURE | ID_CAPTURE_TITLE) => {
                let msg = crate::watch::capture_foreground(id == ID_CAPTURE_TITLE);
                notify(hwnd, "Ancora", &msg);
            }
            ID_RULES => crate::gui::open_rules_dialog(hwnd),
            ID_APPLY => crate::watch::reanchor_everything(),
            ID_TOGGLE => {
                let msg = crate::watch::toggle_anchor(crate::watch::Source::Tray);
                notify(hwnd, "Ancora", &msg);
            }
            ID_ORGANIZE_MAXIMIZED => {
                crate::config::reload_if_changed();
                let enabled = !crate::config::organize_maximized_enabled();
                match crate::config::set_organize_maximized(enabled) {
                    Ok(()) if enabled => crate::watch::apply_all(),
                    Ok(()) => {}
                    Err(error) => notify(hwnd, "Ancora", &format!("Could not save the setting: {error}")),
                }
            }
            ID_FLASH => {
                if let Err(e) = crate::config::set_flash(!crate::config::flash_enabled()) {
                    crate::log(&format!("flash: preferência não gravada: {e}"));
                }
            }
            ID_SOUND => {
                let on = !crate::config::sound_enabled();
                if let Err(e) = crate::config::set_sound(on) {
                    crate::log(&format!("som: preferência não gravada: {e}"));
                }
                if on {
                    crate::voz::say(crate::voz::Fala::Ancora);
                }
            }
            ID_AUTOSTART => {
                let target = !autostart;
                let ok = if target {
                    crate::autostart::install()
                } else {
                    crate::autostart::uninstall()
                };
                notify(
                    hwnd,
                    "Ancora",
                    if ok { "Auto-start updated." } else { "Could not update auto-start." },
                );
            }
            ID_EXIT => {
                remove(hwnd);
                windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_abre_ao_soltar_o_botao_direito_e_nao_ao_apertar() {
        assert!(is_menu_event(0x0205)); // WM_RBUTTONUP
        assert!(is_menu_event(WM_CONTEXTMENU));
        assert!(!is_menu_event(0x0204)); // WM_RBUTTONDOWN
        assert!(!is_menu_event(0x0200)); // WM_MOUSEMOVE
    }

    #[test]
    fn menu_abre_no_cursor_e_nao_no_canto_da_tela() {
        // cursor num monitor à direita, taskbar vertical: nunca (0,0)
        assert_eq!(menu_anchor(Some((3000, 1500))), (3000, 1500));
        assert_eq!(menu_anchor(Some((-1200, 40))), (-1200, 40));
    }
}
