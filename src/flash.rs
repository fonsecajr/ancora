//! Flash: a janela pisca de branco quando é ancorada ou solta.
//!
//! É o aviso padrão (o som de voz virou opção). Uma janela própria, branca e
//! translúcida, cobre a janela do app por uma fração de segundo e some. Ela não
//! recebe foco nem cliques (o mouse passa por ela) e não aparece na barra de
//! tarefas. Um timer próprio faz o esmaecer; terminado, a janela se destrói.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{GetStockObject, HBRUSH, WHITE_BRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, RegisterClassW, SetLayeredWindowAttributes,
    SetTimer, ShowWindow, LWA_ALPHA, SW_SHOWNOACTIVATE, WM_NCDESTROY, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// O que o flash avisa.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// A janela foi ancorada: um clarão que esmaece.
    Anchor,
    /// A janela foi solta: duas piscadas curtas.
    Release,
}

/// Opacidade no auge do clarão (0 a 255). Translúcido: dá para ver a janela por baixo.
const PEAK: u8 = 150;
/// Duração do clarão de ancorar.
const ANCHOR_MS: u64 = 320;
/// Soltar: duas piscadas de BLINK_MS com GAP_MS apagado entre elas.
const BLINK_MS: u64 = 130;
const GAP_MS: u64 = 90;
const TIMER_ID: usize = 1;
const FRAME_MS: u32 = 16;

/// Opacidade do flash `elapsed_ms` depois de começar; None = acabou.
fn alpha_at(kind: Kind, elapsed_ms: u64) -> Option<u8> {
    // de PEAK a zero, em linha reta, ao longo de `total`
    let fade = |t: u64, total: u64| (PEAK as u64 * (total - t) / total) as u8;
    match kind {
        Kind::Anchor => (elapsed_ms < ANCHOR_MS).then(|| fade(elapsed_ms, ANCHOR_MS)),
        Kind::Release => {
            let second = BLINK_MS + GAP_MS;
            if elapsed_ms < BLINK_MS {
                Some(fade(elapsed_ms, BLINK_MS))
            } else if elapsed_ms < second {
                Some(0)
            } else if elapsed_ms < second + BLINK_MS {
                Some(fade(elapsed_ms - second, BLINK_MS))
            } else {
                None
            }
        }
    }
}

/// Flashes em andamento: janela do flash -> (tipo, início).
static ACTIVE: LazyLock<Mutex<HashMap<isize, (Kind, Instant)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Pisca a janela, se o flash está ligado e ela está na tela.
pub fn flash(hwnd: HWND, kind: Kind) {
    if !crate::config::flash_enabled() {
        return;
    }
    // em outro desktop virtual ou minimizada: não há o que piscar na tela
    if !crate::win::is_window(hwnd) || crate::win::is_iconic(hwnd) || crate::win::cloak_state(hwnd) != 0 {
        return;
    }
    if let Some(rect) = frame_rect(hwnd) {
        let _ = show(rect, kind);
    }
}

/// Retângulo visível da janela. O GetWindowRect inclui uma borda invisível de
/// alguns pixels; o DWM informa a moldura que de fato aparece.
fn frame_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut r as *mut RECT).cast(), size_of::<RECT>() as u32)
    };
    if ok.is_ok() && r.right > r.left && r.bottom > r.top { Some(r) } else { crate::win::get_window_rect(hwnd) }
}

/// Cria a janela do flash sobre `rect` e inicia o esmaecer.
fn show(rect: RECT, kind: Kind) -> Option<HWND> {
    static CLASS: OnceLock<bool> = OnceLock::new();
    let class_name = w!("ANCORA_FLASH");
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let registered = *CLASS.get_or_init(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class_name,
                hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
                ..Default::default()
            };
            RegisterClassW(&wc) != 0
        });
        if !registered {
            return None;
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            w!(""),
            WS_POPUP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .ok()?;
        ACTIVE.lock().unwrap().insert(hwnd.0 as isize, (kind, Instant::now()));
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha_at(kind, 0).unwrap_or(0), LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(Some(hwnd), TIMER_ID, FRAME_MS, None);
        Some(hwnd)
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_ID => {
            let state = ACTIVE.lock().unwrap().get(&(hwnd.0 as isize)).copied();
            let alpha = state.and_then(|(kind, start)| alpha_at(kind, start.elapsed().as_millis() as u64));
            unsafe {
                match alpha {
                    Some(a) => {
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), a, LWA_ALPHA);
                    }
                    None => {
                        let _ = KillTimer(Some(hwnd), TIMER_ID);
                        let _ = DestroyWindow(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            ACTIVE.lock().unwrap().remove(&(hwnd.0 as isize));
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetWindowLongW, IsWindow, PeekMessageW, GWL_EXSTYLE, MSG, PM_REMOVE,
    };

    #[test]
    fn flash_de_ancorar_comeca_forte_e_esmaece_ate_sumir() {
        let inicio = alpha_at(Kind::Anchor, 0).expect("começa visível");
        assert_eq!(inicio, PEAK);
        let meio = alpha_at(Kind::Anchor, ANCHOR_MS / 2).expect("ainda visível no meio");
        assert!(meio < inicio && meio > 0, "meio = {meio}");
        let fim = alpha_at(Kind::Anchor, ANCHOR_MS - 1).expect("último quadro");
        assert!(fim < meio);
        assert_eq!(alpha_at(Kind::Anchor, ANCHOR_MS), None);
    }

    #[test]
    fn flash_de_soltar_pisca_duas_vezes() {
        assert_eq!(alpha_at(Kind::Release, 0), Some(PEAK));
        // entre as duas piscadas fica apagado, mas ainda não acabou
        assert_eq!(alpha_at(Kind::Release, BLINK_MS + GAP_MS / 2), Some(0));
        // a segunda piscada volta ao auge
        assert_eq!(alpha_at(Kind::Release, BLINK_MS + GAP_MS), Some(PEAK));
        assert_eq!(alpha_at(Kind::Release, 2 * BLINK_MS + GAP_MS), None);
    }

    /// Conferência manual: o flash aparece mesmo na tela? Lê um pixel da tela
    /// antes e durante o flash. Precisa de sessão com tela (não roda na suíte).
    #[test]
    #[ignore]
    fn harness_flash_clareia_a_tela() {
        use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
        let pixel = || unsafe {
            let dc = GetDC(None);
            let c = GetPixel(dc, 300, 300).0;
            ReleaseDC(None, dc);
            (c & 0xff) + ((c >> 8) & 0xff) + ((c >> 16) & 0xff)
        };
        let antes = pixel();
        let hwnd = show(RECT { left: 100, top: 100, right: 500, bottom: 500 }, Kind::Anchor).expect("flash");
        let mut msg = MSG::default();
        let mut durante = 0;
        let start = Instant::now();
        while unsafe { IsWindow(Some(hwnd)) }.as_bool() && start.elapsed().as_millis() < 900 {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            if start.elapsed().as_millis() > 40 && durante == 0 {
                durante = pixel();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let depois = pixel();
        println!("brilho do pixel (0 a 765): antes={antes} durante={durante} depois={depois}");
        assert!(antes >= 740 || durante > antes, "o flash não clareou a tela");
        assert!(depois.abs_diff(antes) <= 6, "a tela não voltou ao que era");
    }

    #[test]
    fn janela_do_flash_cobre_o_alvo_nao_toma_foco_e_se_destroi() {
        let alvo = RECT { left: 40, top: 60, right: 440, bottom: 360 };
        let hwnd = show(alvo, Kind::Anchor).expect("janela do flash criada");
        assert_eq!(crate::win::get_window_rect(hwnd), Some(alvo));
        let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        for (bit, nome) in [
            (WS_EX_LAYERED.0, "translúcida"),
            (WS_EX_TRANSPARENT.0, "o mouse passa por ela"),
            (WS_EX_NOACTIVATE.0, "não toma o foco"),
            (WS_EX_TOOLWINDOW.0, "fora da barra de tarefas"),
            (WS_EX_TOPMOST.0, "por cima da janela"),
        ] {
            assert!(ex & bit != 0, "falta o estilo: {nome}");
        }
        // o timer dela mesma faz o esmaecer e a destrói
        let start = Instant::now();
        let mut msg = MSG::default();
        while start.elapsed().as_millis() < 900 && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool(), "a janela do flash ficou na tela");
        assert!(ACTIVE.lock().unwrap().get(&(hwnd.0 as isize)).is_none());
    }
}
