//! Diagnóstico ponta-a-ponta: valida ancoragem e trava sem interação manual.
//! Uso: ancora selftest  (requer serviço rodando com regra habilitada)

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, SetWindowPos, SWP_NOZORDER, SWP_NOACTIVATE,
};

#[derive(Clone)]
struct WinInfo {
    hwnd: isize,
    class: String,
    exe: Option<String>,
    rect: (i32, i32, i32, i32),
}

static OUT: std::sync::Mutex<Vec<WinInfo>> = std::sync::Mutex::new(Vec::new());

/// Lista hwnds de janelas qualificadas (para diagnóstico fora do serviço).
pub fn snapshot_for_diag() -> Vec<HWND> {
    snapshot_rules_windows().into_iter().map(|w| HWND(w.hwnd as *mut _)).collect()
}

fn snapshot_rules_windows() -> Vec<WinInfo> {
    OUT.lock().unwrap().clear();
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(0));
    }
    
    OUT.lock().unwrap().clone()
}

unsafe extern "system" fn enum_proc(hwnd: HWND, _l: LPARAM) -> windows::core::BOOL {
    if !crate::win::qualifies(hwnd) {
        return true.into();
    }
    let class = crate::win::class_name(hwnd);
    let exe = crate::win::exe_path_of(hwnd);
    let rect = crate::win::get_window_rect(hwnd)
        .map(|r| (r.left, r.top, r.right, r.bottom))
        .unwrap_or_default();
    OUT.lock().unwrap().push(WinInfo { hwnd: hwnd.0 as isize, class, exe, rect });
    true.into()
}

fn rect_of(hwnd_isize: isize) -> Option<(i32, i32, i32, i32)> {
    crate::win::get_window_rect(HWND(hwnd_isize as *mut _)).map(|r| (r.left, r.top, r.right, r.bottom))
}

/// Executa o autoteste na instância principal.
pub fn run() {
    crate::log("=== SELFTEST: início ===");
    crate::config::reload_if_changed();
    let rules = crate::config::RULES.lock().unwrap().clone();
    let rule = match rules.iter().find(|r| r.enabled) {
        Some(r) => r.clone(),
        None => {
            crate::log("SELFTEST: nenhuma regra habilitada no config");
            return;
        }
    };
    crate::log(&format!("SELFTEST: regra {}", rule.match_));

    // 1. achou janela viva que casa com a regra?
    let mut target: Option<WinInfo> = None;
    for attempt in 0..6 {
        let _ = attempt;
        for w in snapshot_rules_windows() {
            if let Some(exe) = &w.exe
                && rule.matches_exe(exe) {
                    target = Some(w);
                    break;
                }
        }
        if target.is_some() {
            break;
        }
        // lança o app pela regra e espera
        crate::log("SELFTEST: janela não encontrada, lançando app...");
        if let Err(e) = crate::launch_by_name(&rule.match_) {
            crate::log(&format!("SELFTEST: não lançou o app: {e}"));
        }
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(400));
            let found = snapshot_rules_windows().into_iter().any(|w| {
                w.exe.as_deref().map(|e| rule.matches_exe(e)).unwrap_or(false)
            });
            if found {
                break;
            }
        }
    }
    let Some(w) = target else {
        crate::log("SELFTEST: falhou — janela do app não apareceu em 5s");
        return;
    };
    crate::log(&format!("SELFTEST: janela {:p} classe={} rect={:?}", w.hwnd as *mut core::ffi::c_void, w.class, w.rect));

    // 2. espera os asserts de abertura terminarem e confere rect
    std::thread::sleep(std::time::Duration::from_millis(4500));
    let Some((l, t, r, b)) = rect_of(w.hwnd) else {
        crate::log("SELFTEST: janela morreu");
        return;
    };
    crate::log(&format!("SELFTEST: rect após ancoragem: {l},{t} {}x{}", r - l, b - t));
    let dx = (l - rule.x).abs();
    let dy = (t - rule.y).abs();
    crate::log(&format!(
        "SELFTEST: drift-ancora {} ({dx}px, {dy}px) — {}",
        if dx <= 4 && dy <= 4 { "OK" } else { "DIVERGE (verificar monitor/DPI)" },
        rule.monitor.as_deref().unwrap_or("<monitor auto>")
    ));

    // 3. força drift e confere a trava
    unsafe {
        let _ = SetWindowPos(
            HWND(w.hwnd as *mut _),
            None,
            40,
            40,
            500,
            400,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    crate::log("SELFTEST: drift forçado (40,40 500x400), aguardando trava...");
    let mut restored = false;
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(400));
        if let Some((l, t, _, _)) = rect_of(w.hwnd) {
            if (l - 40).abs() > 4 || (t - 40).abs() > 4 {
                restored = true;
                break;
            }
        } else {
            crate::log("SELFTEST: janela morreu durante o teste de trava");
            return;
        }
    }
    crate::log(&format!(
        "SELFTEST: trava {} ({}ms)",
        if restored { "OK — janela restaurada" } else { "FALHOU — não restaurou em 4s" },
        400
    ));
    crate::log("=== SELFTEST: fim ===");
}
