//! Instância única: mutex nomeado + encaminhamento de comandos via WM_COPYDATA.
//!
//! A instância principal (serviço) é elevada; clientes CLI podem ser não-elevados,
//! por isso o receptor permite WM_COPYDATA de IL menor (ChangeWindowMessageFilterEx).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW,
    GetMessageW, MSGFLT_ALLOW, RegisterClassW, SendMessageW, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, MSG, SW_HIDE, WM_COPYDATA, WM_TIMER, WNDCLASSW,
};

use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const MAIN_CLASS: PCWSTR = w!("Ancora_MAIN");

/// Fila de trabalho: processada FORA do handler WM_COPYDATA, pois chamadas COM
/// de saida sao proibidas durante a entrega de uma SendMessage sincrona.
const WM_RUN_WORK: u32 = WM_APP + 6;
static WORK_QUEUE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

const MUTEX_NAME: PCWSTR = w!("Local\\Ancora.Instance.Mutex");

/// Tenta criar o mutex da instância única. Some(handle) = somos a primeira.
pub fn claim_primary() -> Option<windows::Win32::Foundation::HANDLE> {
    unsafe {
        let h = CreateMutexW(None, true, MUTEX_NAME).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(h);
            None
        } else {
            Some(h)
        }
    }
}

/// Encontra a janela primária se estiver rodando.
pub fn find_primary() -> Option<HWND> {
    let h = unsafe { FindWindowW(MAIN_CLASS, None).unwrap_or_default() };
    if h.is_invalid() {
        None
    } else {
        Some(h)
    }
}

/// Envia payload (texto) para a primária; true se entregue.
pub fn forward(payload: &str) -> bool {
    let Some(target) = find_primary() else { return false };
    let mut bytes = payload.as_bytes().to_vec();
    bytes.push(0);
    let cds = COPYDATASTRUCT {
        dwData: 0,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    let ok = unsafe {
        SendMessageW(target, WM_COPYDATA, Some(WPARAM(0)), Some(LPARAM(&cds as *const _ as isize)))
    };
    ok.0 != 0
}

/// Cria a janela de mensagens da primária, roda o setup e o loop até WM_QUIT.
/// Comandos recebidos via COPYDATA vão para `crate::cli::handle_forwarded`.
pub fn run_message_loop<F: FnOnce(HWND)>(setup: F) -> i32 {
    unsafe {
        let hmod = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(main_proc),
            hInstance: hmod.into(),
            lpszClassName: MAIN_CLASS,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            MAIN_CLASS,
            w!("Ancora"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hmod.into()),
            None,
        ) else {
            return 1;
        };
        // aceitar WM_COPYDATA de processos não-elevados
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
        let _ = ShowWindow(hwnd, SW_HIDE);

        setup(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // teclado do dialog de regras (Tab, Enter, Esc) antes do despacho normal
            if crate::gui::is_dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        msg.wParam.0 as i32
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT { unsafe {
    match msg {
        WM_COPYDATA => {
            let cds = &*(lparam.0 as *const COPYDATASTRUCT);
            if !cds.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                let text = String::from_utf8_lossy(bytes).into_owned();
                let text = text.trim_end_matches('\u{0000}').trim().to_string();
                crate::log(&format!("fila <- {text:?}"));
                WORK_QUEUE.lock().unwrap().push(text);
                let posted = PostMessageW(Some(hwnd), WM_RUN_WORK, WPARAM(0), LPARAM(0));
                if posted.is_err() {
                    crate::log(&format!("PostMessageW falhou: {:?}", posted));
                }
            }
            LRESULT(1)
        }
        WM_RUN_WORK => {
            let work: Vec<String> = {
                let mut q = WORK_QUEUE.lock().unwrap();
                std::mem::take(&mut *q)
            };
            crate::log(&format!("WM_RUN_WORK: {} itens", work.len()));
            for text in work {
                crate::cli::handle_forwarded(&text);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == crate::TRIM_TIMER_ID {
                // one-shot: sem isto o trim rodaria a cada 5 s para sempre
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), crate::TRIM_TIMER_ID);
                crate::trim_working_set();
            } else {
                crate::watch::on_timer(wparam.0);
            }
            LRESULT(0)
        }
        crate::tray::WM_TRAY => crate::tray::on_tray(hwnd, lparam),
        windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY if wparam.0 == crate::hotkey::HOTKEY_ID => {
            // atalho global: ancora ou solta a janela ativa
            let msg = crate::watch::toggle_anchor(crate::watch::Source::Hotkey);
            crate::tray::notify(hwnd, "Ancora", &msg);
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_CLOSE => {
            // pedido de encerramento (CLI `quit` ou tray Sair)
            crate::tray::remove(hwnd);
            windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_DESTROY => {
            windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}}
