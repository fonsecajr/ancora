//! Utilitários Win32 compartilhados: qualificação de janelas, monitores, caminho de exe.

use std::mem::size_of;

use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HMONITOR, HDC,
    MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_ACCESS_MASK, TokenElevation,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, GA_ROOT,
    GWL_EXSTYLE, GW_OWNER, WS_EX_TOOLWINDOW,
};

/// Monitor: handle + device name ("\.\DISPLAY1") + rect completo (px físicos).
#[derive(Clone, Debug)]
pub struct MonitorInfoLite {
    pub handle: HMONITOR,
    pub device: String,
    /// Rect completo do monitor.
    pub rect: RECT,
}

pub fn widestr(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    widestr(&buf[..n.max(0) as usize])
}

pub fn is_window(hwnd: HWND) -> bool {
    unsafe { IsWindow(Some(hwnd)).as_bool() }
}

/// Caminho completo do executável dono da janela.
pub fn exe_path_of(hwnd: HWND) -> Option<String> {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        if ok.is_ok() {
            Some(widestr(&buf[..len as usize]))
        } else {
            None
        }
    }
}

/// Lista todos os monitores com device name e rect físico.
pub fn monitors() -> Vec<MonitorInfoLite> {
    let mut out: Vec<MonitorInfoLite> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_mon_proc),
            LPARAM(std::ptr::from_mut(&mut out) as isize),
        );
    }
    out
}

unsafe extern "system" fn enum_mon_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL { unsafe {
    let out = &mut *(lparam.0 as *mut Vec<MonitorInfoLite>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
        out.push(MonitorInfoLite {
            handle: hmon,
            device: widestr(&info.szDevice),
            rect: info.monitorInfo.rcMonitor,
        });
    }
    true.into()
}}

/// Monitor por device name; None se não encontrar.
pub fn monitor_by_device(device: &str) -> Option<MonitorInfoLite> {
    monitors().into_iter().find(|m| m.device.eq_ignore_ascii_case(device))
}

/// Monitor mais próximo da janela.
pub fn monitor_of(hwnd: HWND) -> Option<MonitorInfoLite> {
    let h = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    monitors().into_iter().find(|m| m.handle == h)
}

/// O estado "cloaked" do DWM tira a janela do rastreio? O Windows marca com o
/// bit 2 (DWM_CLOAKED_SHELL) as janelas que estão em OUTRO desktop virtual: essas
/// são janelas normais e têm de ser rastreadas, senão a regra só vale para o
/// desktop que está na tela. Os outros bits (1 = oculta pelo próprio app,
/// 4 = herdado do dono) continuam fora.
pub fn cloak_hides_from_tracking(cloak: u32) -> bool {
    const DWM_CLOAKED_SHELL: u32 = 2;
    cloak & !DWM_CLOAKED_SHELL != 0
}

/// Estado "cloaked" da janela (0 = visível de verdade).
pub fn cloak_state(hwnd: HWND) -> u32 {
    let mut cloaked: u32 = 0;
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
    }
    cloaked
}

/// Janela é um "app window" elegível para ancoragem?
/// (root, visível, não-toolwindow, sem owner, não oculta pelo app, classe não-sistema;
/// janelas em outro desktop virtual contam)
pub fn qualifies(hwnd: HWND) -> bool {
    if !is_window(hwnd) || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    unsafe {
        if GetAncestor(hwnd, GA_ROOT) != hwnd {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ex & WS_EX_TOOLWINDOW.0 as isize != 0 {
            return false;
        }
        if GetWindow(hwnd, GW_OWNER).map(|h| !h.is_invalid()).unwrap_or(false) {
            return false;
        }
        if cloak_hides_from_tracking(cloak_state(hwnd)) {
            return false;
        }
    }
    let cls = class_name(hwnd);
    !matches!(cls.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        | "SysListView32" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow"
        | "ApplicationManager_ImmersiveShellWindow" | "Shell_ChromeWindow"
        | "Tooltips_class32" | "SysShadow" | "BaseBar" | "ProgmanWorker")
}

/// Título atual da janela ("" se não tiver).
pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, &mut buf) };
    widestr(&buf[..n.max(0) as usize])
}

/// Janela em primeiro plano agora.
pub fn foreground_window() -> HWND {
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
}

/// PID do processo dono da janela (0 se não der para saber).
pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Janela "sempre no topo" (widgets flutuantes, barras)?
pub fn is_topmost(hwnd: HWND) -> bool {
    const WS_EX_TOPMOST: isize = 0x0000_0008;
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST != 0 }
}

pub fn current_process_id() -> u32 {
    unsafe { GetCurrentProcessId() }
}

pub fn get_window_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut r).is_ok() {
            Some(r)
        } else {
            None
        }
    }
}

pub fn is_iconic(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) }.as_bool()
}

pub fn is_zoomed(hwnd: HWND) -> bool {
    unsafe { IsZoomed(hwnd) }.as_bool()
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token = Default::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ACCESS_MASK(TOKEN_QUERY.0), &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        );
        let _ = CloseHandle(token);
        ok.is_ok() && elev.TokenIsElevated != 0
    }
}

/// Caminho completo do exe deste processo.
pub fn self_exe_path() -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { windows::Win32::System::LibraryLoader::GetModuleFileNameW(None, &mut buf) };
    widestr(&buf[..n as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn janela_em_outro_desktop_virtual_continua_rastreavel() {
        assert!(!cloak_hides_from_tracking(0)); // visível
        assert!(!cloak_hides_from_tracking(2)); // outro desktop virtual
    }

    #[test]
    fn janela_oculta_pelo_app_ou_pelo_dono_fica_fora() {
        assert!(cloak_hides_from_tracking(1));
        assert!(cloak_hides_from_tracking(4));
        assert!(cloak_hides_from_tracking(3));
    }
}
