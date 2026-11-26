//! Dialog de regras: Win32 puro com a cara do Windows 11 — estilos visuais
//! (comctl32 v6, pelo manifest), fonte Segoe UI, medidas escaladas pelo DPI do
//! monitor e tema claro ou escuro conforme a preferência do sistema.

use std::sync::Mutex;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DeleteObject, FillRect, SetBkColor, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, HBRUSH, HDC, HFONT, HGDIOBJ, LOGFONTW, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::{SetWindowTheme, BST_CHECKED, BST_UNCHECKED};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos,
    GetDlgItem, GetWindowTextLengthW, GetWindowTextW, IsDialogMessageW, IsWindow, RegisterClassW,
    SendMessageW, SetForegroundWindow, ShowWindow, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX,
    BS_DEFPUSHBUTTON, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL,
    ES_AUTOHSCROLL, ES_NUMBER, LBN_SELCHANGE, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LB_ADDSTRING,
    LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL, MSG, SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_ERASEBKGND, WM_SETFONT, WM_SETICON, WM_SETTEXT, WNDCLASSW, WS_CAPTION, WS_CHILD,
    WS_BORDER, WS_EX_CLIENTEDGE, WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::config::{Rule, RULES};

// IDs dos controles
const LST_RULES: i32 = 1000;
const BTN_NEW: i32 = 1001;
const BTN_DEL: i32 = 1002;
const BTN_SAVE: i32 = 1003;
const BTN_CLOSE: i32 = 1004;
const ED_MATCH: i32 = 1010;
const BTN_BROWSE: i32 = 1011;
const CB_DESKTOP: i32 = 1012;
const CB_MONITOR: i32 = 1013;
const ED_X: i32 = 1014;
const ED_Y: i32 = 1015;
const ED_W: i32 = 1016;
const ED_H: i32 = 1017;
const CHK_MAX: i32 = 1018;
const CHK_ON: i32 = 1019;
const CHK_ELEV: i32 = 1021;
const ED_TITLE: i32 = 1022;
const LBL_STATUS: i32 = 1023;
// atalho global (configurações)
const CHK_HK_WIN: i32 = 1030;
const CHK_HK_CTRL: i32 = 1031;
const CHK_HK_ALT: i32 = 1032;
const CHK_HK_SHIFT: i32 = 1033;
const CB_HK_KEY: i32 = 1034;
const BTN_HK_APPLY: i32 = 1035;
const LBL_HK_STATUS: i32 = 1036;
/// Caixas de marcar do dialog (o rótulo clicável de cada uma é id + CHECK_LABEL).
const CHECKS: [i32; 7] = [CHK_MAX, CHK_ON, CHK_ELEV, CHK_HK_WIN, CHK_HK_CTRL, CHK_HK_ALT, CHK_HK_SHIFT];
/// Rótulo clicável de uma caixa de marcar = id da caixa + este deslocamento.
const CHECK_LABEL: i32 = 500;

/// Tamanho da área de trabalho do dialog, em unidades de 96 dpi.
const CLIENT_W: i32 = 760;
const CLIENT_H: i32 = 590;

const SS_NOTIFY: i32 = 0x0100;

/// Cores de um tema (COLORREF é 0x00BBGGRR).
#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    field: u32,
    text: u32,
    dim: u32,
}

const LIGHT: Palette = Palette { bg: 0x00F3F3F3, field: 0x00FFFFFF, text: 0x001A1A1A, dim: 0x00606060 };
const DARK: Palette = Palette { bg: 0x00202020, field: 0x002D2D2D, text: 0x00F2F2F2, dim: 0x00A8A8A8 };

#[derive(Clone, Copy)]
struct DlgState {
    hwnd: usize,
    /// índice da regra em edição; -1 = nenhuma/nova
    editing: isize,
    dpi: u32,
    dark: bool,
    font: isize,
    bg_brush: isize,
    field_brush: isize,
}

const CLOSED: DlgState =
    DlgState { hwnd: 0, editing: -1, dpi: 96, dark: false, font: 0, bg_brush: 0, field_brush: 0 };
static DLG: Mutex<DlgState> = Mutex::new(CLOSED);

fn state() -> DlgState {
    *DLG.lock().unwrap()
}

fn palette() -> Palette {
    if state().dark { DARK } else { LIGHT }
}

/// Converte uma medida de 96 dpi para o DPI do dialog.
fn scale(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

/// O Windows está com os apps em modo escuro?
fn system_dark_mode() -> bool {
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    ok.is_ok() && value == 0
}

/// Mensagens de teclado do dialog (Tab, Enter, atalhos): chamado pelo laço de
/// mensagens antes do despacho normal. true = a mensagem já foi tratada.
pub fn is_dialog_message(msg: &MSG) -> bool {
    let hwnd = state().hwnd;
    if hwnd == 0 {
        return false;
    }
    unsafe { IsDialogMessageW(HWND(hwnd as _), msg).as_bool() }
}

/// As regras mudaram por fora do dialog (clique no ícone, atalho, captura ou
/// edição do config.toml): se ele está aberto, a lista é refeita. Os campos são
/// limpos porque os índices das regras podem ter mudado.
pub fn rules_changed() {
    let hwnd = state().hwnd;
    if hwnd == 0 {
        return;
    }
    let hwnd = HWND(hwnd as _);
    refresh_list(hwnd);
    fill_fields(hwnd, -1);
    fill_hotkey(hwnd);
    set_text(hwnd, LBL_STATUS, "Rules updated.");
}

/// Abre (ou traz à frente) o dialog de regras. Deve rodar na thread de UI.
pub fn open_rules_dialog(_owner: HWND) {
    create_rules_dialog(true);
}

/// Cria o dialog. `show = false` existe para os testes: a janela é montada
/// inteira, mas não aparece na tela nem toma o foco.
fn create_rules_dialog(show: bool) {
    let st = state();
    unsafe {
        if st.hwnd != 0 && IsWindow(Some(HWND(st.hwnd as _))).as_bool() {
            let hwnd = HWND(st.hwnd as _);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            return;
        }
        let hmod = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("ANCORA_RULES_DLG");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dlg_proc),
            hInstance: hmod.into(),
            hIcon: crate::tray::app_icon(),
            hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                None,
                windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
            )
            .unwrap_or_default(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);

        // tamanho da janela a partir da área de trabalho desejada, no DPI do sistema
        let dpi = GetDpiForSystem().max(96);
        let style = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);
        let mut rc = RECT { left: 0, top: 0, right: scale(CLIENT_W, dpi), bottom: scale(CLIENT_H, dpi) };
        let _ = AdjustWindowRectEx(&mut rc, style, false, WINDOW_EX_STYLE(0));
        let (ww, wh) = (rc.right - rc.left, rc.bottom - rc.top);
        // abre no monitor onde está o cursor (o da bandeja), centrado
        let mut pt = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut pt);
        let (x, y) = open_position(pt.x, pt.y, ww, wh);

        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("Ancora — Rules and settings"),
            style,
            x,
            y,
            ww,
            wh,
            None,
            None,
            Some(hmod.into()),
            None,
        ) else {
            crate::log(&format!(
                "regras: CreateWindowExW falhou: {:?}",
                windows::Win32::Foundation::GetLastError()
            ));
            return;
        };

        let dpi = GetDpiForWindow(hwnd).max(96);
        let dark = system_dark_mode();
        let pal = if dark { DARK } else { LIGHT };
        *DLG.lock().unwrap() = DlgState {
            hwnd: hwnd.0 as usize,
            editing: -1,
            dpi,
            dark,
            font: make_font(dpi).0 as isize,
            bg_brush: CreateSolidBrush(COLORREF(pal.bg)).0 as isize,
            field_brush: CreateSolidBrush(COLORREF(pal.field)).0 as isize,
        };
        if dark {
            let on: u32 = 1;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&on as *const u32).cast(), 4);
        }
        let icon = crate::tray::app_icon();
        SendMessageW(hwnd, WM_SETICON, Some(WPARAM(0)), Some(LPARAM(icon.0 as isize)));
        SendMessageW(hwnd, WM_SETICON, Some(WPARAM(1)), Some(LPARAM(icon.0 as isize)));

        build_controls(hwnd);
        if show {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

/// Canto superior esquerdo para abrir a janela: centrada no monitor do cursor.
fn open_position(cx: i32, cy: i32, ww: i32, wh: i32) -> (i32, i32) {
    let mon = crate::win::monitors().into_iter().find(|m| {
        cx >= m.rect.left && cx < m.rect.right && cy >= m.rect.top && cy < m.rect.bottom
    });
    match mon {
        Some(m) => (
            m.rect.left + ((m.rect.right - m.rect.left) - ww) / 2,
            m.rect.top + ((m.rect.bottom - m.rect.top) - wh) / 2,
        ),
        None => (120, 120),
    }
}

fn make_font(dpi: u32) -> HFONT {
    let mut lf = LOGFONTW { lfHeight: -scale(12, dpi), lfWeight: 400, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
    for (i, c) in "Segoe UI".encode_utf16().enumerate() {
        lf.lfFaceName[i] = c;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

// --- construção dos controles ----------------------------------------------

/// Cria um controle filho com medidas em unidades de 96 dpi.
#[allow(clippy::too_many_arguments)] // espelha os parâmetros do CreateWindowExW
fn ctrl(parent: HWND, class: PCWSTR, text: &str, style: i32, ex: u32, x: i32, y: i32, w: i32, h: i32, id: i32) -> HWND {
    let st = state();
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(ex),
            class,
            PCWSTR(wide.as_ptr()),
            WINDOW_STYLE((WS_CHILD.0 | WS_VISIBLE.0) | style as u32),
            scale(x, st.dpi),
            scale(y, st.dpi),
            scale(w, st.dpi),
            scale(h, st.dpi),
            Some(parent),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(id as *mut _)),
            None,
            None,
        ) else {
            return HWND::default();
        };
        SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(st.font as usize)), Some(LPARAM(1)));
        if st.dark {
            // temas escuros do próprio Windows para os controles comuns
            let theme = if class == w!("EDIT") || class == w!("COMBOBOX") { w!("DarkMode_CFD") } else { w!("DarkMode_Explorer") };
            let _ = SetWindowTheme(hwnd, theme, PCWSTR::null());
        }
        hwnd
    }
}

fn label(parent: HWND, text: &str, x: i32, y: i32, w: i32) {
    ctrl(parent, w!("STATIC"), text, 0, 0, x, y, w, 18, 0);
}

fn edit(parent: HWND, x: i32, y: i32, w: i32, id: i32, extra: i32) {
    ctrl(parent, w!("EDIT"), "", ES_AUTOHSCROLL | WS_TABSTOP.0 as i32 | extra, WS_EX_CLIENTEDGE.0, x, y, w, 26, id);
}

fn button(parent: HWND, text: &str, x: i32, y: i32, w: i32, id: i32, default: bool) {
    let style = WS_TABSTOP.0 as i32 | if default { BS_DEFPUSHBUTTON } else { 0 };
    ctrl(parent, w!("BUTTON"), text, style, 0, x, y, w, 32, id);
}

/// Caixa de marcar + rótulo separado: o texto de um checkbox com tema não aceita
/// cor, e no modo escuro ficaria preto sobre fundo escuro. Clicar no rótulo marca.
fn check(parent: HWND, text: &str, x: i32, y: i32, w: i32, id: i32) {
    ctrl(parent, w!("BUTTON"), "", BS_AUTOCHECKBOX | WS_TABSTOP.0 as i32, 0, x, y + 1, 18, 18, id);
    ctrl(parent, w!("STATIC"), text, SS_NOTIFY, 0, x + 24, y, w - 24, 20, id + CHECK_LABEL);
}

fn build_controls(parent: HWND) {
    // coluna esquerda: lista de regras
    label(parent, "Rules", 16, 14, 250);
    ctrl(
        parent,
        w!("LISTBOX"),
        "",
        LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | WS_VSCROLL.0 as i32 | WS_TABSTOP.0 as i32 | WS_BORDER.0 as i32,
        0,
        16,
        38,
        250,
        400,
        LST_RULES,
    );
    button(parent, "New", 16, 452, 120, BTN_NEW, false);
    button(parent, "Delete", 146, 452, 120, BTN_DEL, false);

    // coluna direita: a regra
    const X: i32 = 290;
    label(parent, "Program (executable)", X, 14, 340);
    edit(parent, X, 38, 340, ED_MATCH, 0);
    button(parent, "Browse…", 640, 35, 104, BTN_BROWSE, false);

    label(parent, "Window title contains (optional)", X, 76, 454);
    edit(parent, X, 100, 454, ED_TITLE, 0);
    ctrl(parent, w!("STATIC"), "Tells windows of the same program apart. Empty = applies to all.", 0, 0, X, 130, 454, 18, LBL_STATUS + 1);

    label(parent, "Virtual desktop", X, 162, 220);
    ctrl(parent, w!("COMBOBOX"), "", CBS_DROPDOWNLIST | WS_VSCROLL.0 as i32 | WS_TABSTOP.0 as i32, 0, X, 186, 220, 300, CB_DESKTOP);
    label(parent, "Monitor", 524, 162, 220);
    ctrl(parent, w!("COMBOBOX"), "", CBS_DROPDOWNLIST | WS_VSCROLL.0 as i32 | WS_TABSTOP.0 as i32, 0, 524, 186, 220, 300, CB_MONITOR);

    for (i, (text, id)) in [("X", ED_X), ("Y", ED_Y), ("Width", ED_W), ("Height", ED_H)].iter().enumerate() {
        let x = X + i as i32 * 116;
        label(parent, text, x, 232, 106);
        // X e Y aceitam negativo (monitor à esquerda); largura e altura, só dígitos
        edit(parent, x, 256, 106, *id, if i >= 2 { ES_NUMBER } else { 0 });
    }

    check(parent, "Open maximized", X, 304, 200, CHK_MAX);
    check(parent, "Rule enabled", 524, 304, 220, CHK_ON);
    check(parent, "Allow elevated launch (needs the full program path)", X, 336, 454, CHK_ELEV);

    ctrl(parent, w!("STATIC"), "Tip: place the window where you want it, then click the tray icon to anchor it.", 0, 0, X, 384, 454, 18, LBL_STATUS + 2);
    ctrl(parent, w!("STATIC"), "", 0, 0, X, 418, 454, 20, LBL_STATUS);

    button(parent, "Save rule", X, 452, 150, BTN_SAVE, true);
    button(parent, "Close", 644, 452, 100, BTN_CLOSE, false);

    // configurações: atalho global que ancora ou solta a janela ativa
    label(parent, "Hotkey — anchor or release the active window", 16, 500, 728);
    check(parent, "Win", 16, 530, 70, CHK_HK_WIN);
    check(parent, "Ctrl", 92, 530, 70, CHK_HK_CTRL);
    check(parent, "Alt", 168, 530, 70, CHK_HK_ALT);
    check(parent, "Shift", 244, 530, 80, CHK_HK_SHIFT);
    ctrl(parent, w!("COMBOBOX"), "", CBS_DROPDOWNLIST | WS_VSCROLL.0 as i32 | WS_TABSTOP.0 as i32, 0, 330, 526, 110, 400, CB_HK_KEY);
    button(parent, "Apply hotkey", 452, 523, 130, BTN_HK_APPLY, false);
    ctrl(parent, w!("STATIC"), "", 0, 0, 16, 562, 728, 20, LBL_HK_STATUS);

    refresh_combos(parent);
    refresh_list(parent);
    fill_fields(parent, -1);
    fill_hotkey(parent);
}

/// Preenche os controles do atalho com o atalho em vigor.
fn fill_hotkey(parent: HWND) {
    let kcb = dlg_item(parent, CB_HK_KEY);
    unsafe {
        SendMessageW(kcb, CB_RESETCONTENT, None, None);
    }
    add_string(kcb, CB_ADDSTRING, "(none)");
    let keys = crate::hotkey::key_names();
    for k in &keys {
        add_string(kcb, CB_ADDSTRING, k);
    }
    let (mods, key) = crate::hotkey::current_parts();
    set_checked(parent, CHK_HK_WIN, mods & crate::hotkey::MOD_WIN != 0);
    set_checked(parent, CHK_HK_CTRL, mods & crate::hotkey::MOD_CONTROL != 0);
    set_checked(parent, CHK_HK_ALT, mods & crate::hotkey::MOD_ALT != 0);
    set_checked(parent, CHK_HK_SHIFT, mods & crate::hotkey::MOD_SHIFT != 0);
    let sel = keys.iter().position(|k| *k == key).map(|p| p as isize + 1).unwrap_or(0);
    set_combo_sel(parent, CB_HK_KEY, sel);
    let spec = crate::config::hotkey_spec();
    set_text(parent, LBL_HK_STATUS, &if key.is_empty() { "Current: none".to_string() } else { format!("Current: {spec}") });
}

/// Lê os controles e troca o atalho; devolve a mensagem para a tela.
fn apply_hotkey(parent: HWND) -> String {
    let mut mods = 0;
    for (id, flag) in [
        (CHK_HK_WIN, crate::hotkey::MOD_WIN),
        (CHK_HK_CTRL, crate::hotkey::MOD_CONTROL),
        (CHK_HK_ALT, crate::hotkey::MOD_ALT),
        (CHK_HK_SHIFT, crate::hotkey::MOD_SHIFT),
    ] {
        if get_checked(parent, id) {
            mods |= flag;
        }
    }
    let keys = crate::hotkey::key_names();
    let key = match combo_sel(parent, CB_HK_KEY) {
        Some(s) if s > 0 => keys.get((s - 1) as usize).cloned().unwrap_or_default(),
        _ => String::new(),
    };
    let spec = crate::hotkey::format(mods, &key);
    let Some(main) = crate::single::find_primary() else {
        return "The Ancora service is not running.".into();
    };
    match crate::hotkey::change(main, &spec) {
        Ok(()) if spec.is_empty() => "Hotkey disabled.".into(),
        Ok(()) => format!("Hotkey is now {spec}."),
        Err(e) => {
            fill_hotkey(parent);
            e
        }
    }
}

fn dlg_item(parent: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(Some(parent), id).unwrap_or_default() }
}

fn add_string(ctl: HWND, msg: u32, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        SendMessageW(ctl, msg, None, Some(LPARAM(wide.as_ptr() as isize)));
    }
}

fn refresh_combos(parent: HWND) {
    let dcb = dlg_item(parent, CB_DESKTOP);
    unsafe {
        SendMessageW(dcb, CB_RESETCONTENT, None, None);
    }
    if let Some(vd) = crate::watch::vd_global()
        && let Ok(list) = vd.desktops()
    {
        for d in &list {
            let name = if d.name.is_empty() { format!("Desktop {}", d.index + 1) } else { d.name.clone() };
            add_string(dcb, CB_ADDSTRING, &format!("{} — {name}", d.index + 1));
        }
    }
    let mcb = dlg_item(parent, CB_MONITOR);
    unsafe {
        SendMessageW(mcb, CB_RESETCONTENT, None, None);
    }
    add_string(mcb, CB_ADDSTRING, "Automatic (the window's monitor)");
    for m in crate::win::monitors() {
        add_string(mcb, CB_ADDSTRING, &m.device);
    }
}

/// Texto de uma regra na lista: programa, título (se houver) e estado.
fn list_label(i: usize, r: &Rule) -> String {
    let title = r.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
    format!(
        "{}. {}{}{}",
        i + 1,
        r.match_,
        title.map(|t| format!("  [{t}]")).unwrap_or_default(),
        if r.enabled { "" } else { "  (disabled)" }
    )
}

fn refresh_list(parent: HWND) {
    let lst = dlg_item(parent, LST_RULES);
    unsafe {
        SendMessageW(lst, LB_RESETCONTENT, None, None);
    }
    let rules = RULES.lock().unwrap().clone();
    for (i, r) in rules.iter().enumerate() {
        add_string(lst, LB_ADDSTRING, &list_label(i, r));
    }
}

// --- leitura/escrita dos campos --------------------------------------------

fn get_text(parent: HWND, id: i32) -> String {
    unsafe {
        let h = dlg_item(parent, id);
        let len = GetWindowTextLengthW(h);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        GetWindowTextW(h, &mut buf);
        crate::win::widestr(&buf)
    }
}

fn set_text(parent: HWND, id: i32, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        SendMessageW(dlg_item(parent, id), WM_SETTEXT, None, Some(LPARAM(wide.as_ptr() as isize)));
    }
}

fn get_checked(parent: HWND, id: i32) -> bool {
    unsafe { SendMessageW(dlg_item(parent, id), BM_GETCHECK, None, None).0 as u32 == BST_CHECKED.0 }
}

fn set_checked(parent: HWND, id: i32, on: bool) {
    let state = if on { BST_CHECKED } else { BST_UNCHECKED };
    unsafe {
        SendMessageW(dlg_item(parent, id), BM_SETCHECK, Some(WPARAM(state.0 as usize)), None);
    }
}

fn combo_sel(parent: HWND, id: i32) -> Option<isize> {
    let sel = unsafe { SendMessageW(dlg_item(parent, id), CB_GETCURSEL, None, None).0 };
    if sel < 0 { None } else { Some(sel) }
}

fn set_combo_sel(parent: HWND, id: i32, sel: isize) {
    unsafe {
        SendMessageW(dlg_item(parent, id), CB_SETCURSEL, Some(WPARAM(sel.max(-1) as usize)), None);
    }
}

fn parse_num(s: &str) -> i32 {
    s.trim().parse().unwrap_or(0)
}

fn set_editing(idx: isize) {
    DLG.lock().unwrap().editing = idx;
}

/// Preenche campos a partir da regra `idx` (-1 = nova/nenhum).
fn fill_fields(parent: HWND, idx: isize) {
    set_editing(idx);
    let rule = if idx >= 0 { RULES.lock().unwrap().get(idx as usize).cloned() } else { None };
    let r = rule.unwrap_or_else(Rule::new_default);
    set_text(parent, ED_MATCH, &r.match_);
    set_text(parent, ED_TITLE, r.title.as_deref().unwrap_or(""));
    set_text(parent, ED_X, &r.x.to_string());
    set_text(parent, ED_Y, &r.y.to_string());
    set_text(parent, ED_W, &r.w.to_string());
    set_text(parent, ED_H, &r.h.to_string());
    set_checked(parent, CHK_MAX, r.maximized);
    set_checked(parent, CHK_ON, r.enabled);
    set_checked(parent, CHK_ELEV, r.elevated);
    set_text(parent, LBL_STATUS, "");
    // desktop: nome tem prioridade
    let mut sel = -1;
    if let Some(vd) = crate::watch::vd_global()
        && let Ok(list) = vd.desktops()
    {
        if let Some(n) = &r.desktop_name {
            sel = list.iter().position(|d| d.name.eq_ignore_ascii_case(n)).map(|p| p as isize).unwrap_or(-1);
        }
        if sel < 0
            && let Some(i) = r.desktop
        {
            sel = (i as isize) - 1;
            if sel >= list.len() as isize {
                sel = -1;
            }
        }
    }
    set_combo_sel(parent, CB_DESKTOP, sel);
    let msel = match &r.monitor {
        None => 0,
        Some(dev) => crate::win::monitors()
            .iter()
            .position(|m| m.device.eq_ignore_ascii_case(dev))
            .map(|p| (p + 1) as isize)
            .unwrap_or(0),
    };
    set_combo_sel(parent, CB_MONITOR, msel);
}

/// Salva os campos na regra em edição (ou cria nova).
fn save_fields(parent: HWND) -> String {
    let m = get_text(parent, ED_MATCH).trim().to_string();
    if m.is_empty() {
        return "Enter the program (executable).".into();
    }
    let editing = state().editing;
    let editing = {
        let rules = RULES.lock().unwrap();
        if editing >= 0 && (editing as usize) < rules.len() { editing } else { -1 }
    };
    let mut r = if editing >= 0 {
        RULES.lock().unwrap().get(editing as usize).cloned().unwrap_or_else(Rule::new_default)
    } else {
        Rule::new_default()
    };
    r.match_ = m;
    let title = get_text(parent, ED_TITLE).trim().to_string();
    r.title = if title.is_empty() { None } else { Some(title) };
    r.x = parse_num(&get_text(parent, ED_X));
    r.y = parse_num(&get_text(parent, ED_Y));
    r.w = parse_num(&get_text(parent, ED_W)).max(120);
    r.h = parse_num(&get_text(parent, ED_H)).max(60);
    r.maximized = get_checked(parent, CHK_MAX);
    r.enabled = get_checked(parent, CHK_ON);
    r.elevated = get_checked(parent, CHK_ELEV);

    if let Some(sel) = combo_sel(parent, CB_DESKTOP) {
        r.desktop = Some(sel as usize + 1);
        if let Some(vd) = crate::watch::vd_global()
            && let Ok(list) = vd.desktops()
            && let Some(d) = list.get(sel as usize)
        {
            r.desktop_name = if d.name.is_empty() { None } else { Some(d.name.clone()) };
        }
    } else {
        r.desktop = None;
        r.desktop_name = None;
    }
    r.monitor = match combo_sel(parent, CB_MONITOR) {
        Some(s) if s > 0 => crate::win::monitors().get((s - 1) as usize).map(|m| m.device.clone()),
        _ => None,
    };

    let saved_idx = {
        let mut rules = RULES.lock().unwrap();
        if editing >= 0 && (editing as usize) < rules.len() {
            rules[editing as usize] = r;
            editing
        } else {
            rules.push(r);
            rules.len() as isize - 1
        }
    };
    set_editing(saved_idx);
    if let Err(e) = crate::config::save_from_static() {
        return format!("Rule not saved: {e}");
    }
    refresh_list(parent);
    unsafe {
        SendMessageW(dlg_item(parent, LST_RULES), LB_SETCURSEL, Some(WPARAM(saved_idx as usize)), None);
    }
    crate::watch::apply_all();
    "Rule saved and applied.".into()
}

// --- procedimento do dialog --------------------------------------------------

unsafe extern "system" fn dlg_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(HDC(wparam.0 as *mut _), &rc, HBRUSH(state().bg_brush as *mut _));
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let (st, pal) = (state(), palette());
                let hdc = HDC(wparam.0 as *mut _);
                let id = windows::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(HWND(lparam.0 as *mut _));
                let dim = id == LBL_STATUS + 1 || id == LBL_STATUS + 2;
                SetTextColor(hdc, COLORREF(if dim { pal.dim } else { pal.text }));
                SetBkMode(hdc, TRANSPARENT);
                LRESULT(st.bg_brush)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let (st, pal) = (state(), palette());
                let hdc = HDC(wparam.0 as *mut _);
                SetTextColor(hdc, COLORREF(pal.text));
                SetBkColor(hdc, COLORREF(pal.field));
                LRESULT(st.field_brush)
            }
            WM_COMMAND => {
                let id = (wparam.0 as u32 & 0xFFFF) as i32;
                let notify = (wparam.0 as u32 >> 16) & 0xFFFF;
                // botões: só o clique (BN_CLICKED = 0) conta; outras notificações não agem
                match (id, notify) {
                    (LST_RULES, LBN_SELCHANGE) => {
                        let sel = SendMessageW(dlg_item(hwnd, LST_RULES), LB_GETCURSEL, None, None).0;
                        if sel >= 0 {
                            fill_fields(hwnd, sel);
                        }
                    }
                    (BTN_NEW, 0) => {
                        refresh_combos(hwnd);
                        fill_fields(hwnd, -1);
                        SendMessageW(dlg_item(hwnd, LST_RULES), LB_SETCURSEL, Some(WPARAM(usize::MAX)), None);
                    }
                    (BTN_DEL, 0) => {
                        let editing = state().editing;
                        // o config pode ter sido recarregado por trás: valida o índice ANTES de remover
                        let valid = {
                            let rules = RULES.lock().unwrap();
                            editing >= 0 && (editing as usize) < rules.len()
                        };
                        if valid {
                            RULES.lock().unwrap().remove(editing as usize);
                            let _ = crate::config::save_from_static();
                            refresh_list(hwnd);
                            fill_fields(hwnd, -1);
                            set_text(hwnd, LBL_STATUS, "Rule deleted.");
                        }
                    }
                    // Enter = botão padrão (IDOK = 1)
                    (BTN_SAVE, 0) | (1, 0) => {
                        let msg = save_fields(hwnd);
                        set_text(hwnd, LBL_STATUS, &msg);
                    }
                    // Esc (IDCANCEL = 2) fecha
                    (BTN_CLOSE, 0) | (2, 0) => {
                        let _ = DestroyWindow(hwnd);
                    }
                    (BTN_BROWSE, 0) => browse_exe(hwnd),
                    (BTN_HK_APPLY, 0) => {
                        let msg = apply_hotkey(hwnd);
                        set_text(hwnd, LBL_HK_STATUS, &msg);
                    }
                    // clique no rótulo de uma caixa de marcar
                    (lbl, 0) if CHECKS.contains(&(lbl - CHECK_LABEL)) => {
                        let chk = lbl - CHECK_LABEL;
                        set_checked(hwnd, chk, !get_checked(hwnd, chk));
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let st = std::mem::replace(&mut *DLG.lock().unwrap(), CLOSED);
                for obj in [st.font, st.bg_brush, st.field_brush] {
                    if obj != 0 {
                        let _ = DeleteObject(HGDIOBJ(obj as *mut _));
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Diálogo de seleção de executável (comdlg32).
fn browse_exe(parent: HWND) {
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OPENFILENAMEW,
    };
    unsafe {
        let mut buf = [0u16; 1024];
        let filter: Vec<u16> = "Executables\0*.exe\0All files\0*.*\0\0".encode_utf16().collect();
        let title: Vec<u16> = "Choose the executable\0".encode_utf16().collect();
        let mut ofn = OPENFILENAMEW::default();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = parent;
        ofn.lpstrFilter = PCWSTR(filter.as_ptr());
        ofn.lpstrFile = windows::core::PWSTR(buf.as_mut_ptr());
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = PCWSTR(title.as_ptr());
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_HIDEREADONLY;
        if GetOpenFileNameW(&mut ofn).as_bool() {
            set_text(parent, ED_MATCH, &crate::win::widestr(&buf));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medidas_escalam_com_o_dpi_do_monitor() {
        assert_eq!(scale(100, 96), 100);
        assert_eq!(scale(100, 120), 125);
        assert_eq!(scale(100, 144), 150);
        assert_eq!(scale(26, 192), 52);
    }

    #[test]
    fn lista_mostra_titulo_e_estado_da_regra() {
        let mut r = Rule { match_: "msedge.exe".into(), ..Rule::new_default() };
        assert_eq!(list_label(0, &r), "1. msedge.exe");
        r.title = Some("Gmail".into());
        r.enabled = false;
        assert_eq!(list_label(2, &r), "3. msedge.exe  [Gmail]  (disabled)");
    }

    #[test]
    fn lista_do_dialog_aberto_acompanha_as_regras_mudadas_por_fora() {
        use windows::Win32::UI::WindowsAndMessaging::LB_GETCOUNT;
        let count = |hwnd: HWND| unsafe { SendMessageW(dlg_item(hwnd, LST_RULES), LB_GETCOUNT, None, None).0 };
        *RULES.lock().unwrap() = vec![Rule { match_: "a.exe".into(), ..Rule::new_default() }];
        create_rules_dialog(false);
        let hwnd = HWND(state().hwnd as _);
        assert_eq!(count(hwnd), 1);

        // atalho/clique no ícone ancora outra janela enquanto o dialog está aberto
        RULES.lock().unwrap().push(Rule { match_: "b.exe".into(), ..Rule::new_default() });
        rules_changed();
        assert_eq!(count(hwnd), 2, "a lista não acompanhou a regra nova");

        // ... e depois a solta
        RULES.lock().unwrap().clear();
        rules_changed();
        assert_eq!(count(hwnd), 0, "a lista não acompanhou a regra apagada");

        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        RULES.lock().unwrap().clear();
    }

    /// Reprodução manual: abre o dialog de regras neste processo (sem elevação)
    /// com três regras de exemplo em memória, por 30 s. Nada é gravado.
    /// `cargo test -- --ignored harness_dialog_de_regras`
    #[test]
    #[ignore = "manual: abre o dialog de regras na tela por 30 s"]
    fn harness_dialog_de_regras() {
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, PM_REMOVE};
        let mut edge = Rule { match_: "msedge.exe".into(), title: Some("Gmail".into()), ..Rule::new_default() };
        edge.monitor = crate::win::monitors().first().map(|m| m.device.clone());
        *RULES.lock().unwrap() = vec![
            Rule { match_: "ChatGPT.exe".into(), w: 1260, h: 2160, x: 2580, y: 0, ..Rule::new_default() },
            edge,
            Rule { match_: "notepad.exe".into(), enabled: false, ..Rule::new_default() },
        ];
        crate::config::set_hotkey_in_memory("Win+Alt+A");
        open_rules_dialog(HWND::default());
        fill_fields(HWND(state().hwnd as _), 1);
        unsafe {
            SendMessageW(dlg_item(HWND(state().hwnd as _), LST_RULES), LB_SETCURSEL, Some(WPARAM(1)), None);
            let start = std::time::Instant::now();
            let mut msg = MSG::default();
            while start.elapsed() < std::time::Duration::from_secs(30) && state().hwnd != 0 {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if !is_dialog_message(&msg) {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if state().hwnd != 0 {
                let _ = DestroyWindow(HWND(state().hwnd as _));
            }
        }
    }
}
