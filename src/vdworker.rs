//! Thread worker dedicada (STA própria) para as chamadas COM internas do shell
//! (IApplicationViewCollection etc.), que podem travar se feitas durante o
//! dispatch de mensagens da thread de UI.
//!
//! A UI envia jobs sem bloquear (mpsc). Ocioso = thread bloqueada no recv = 0 CPU.
//! Mantém um cache da lista de desktops para a GUI ler sem tocar COM.

use std::sync::mpsc;
use std::sync::{LazyLock, Mutex, OnceLock};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

use crate::vd::{DesktopInfo, Vd};

/// HWND é um handle de janela (não COM): seguro enviar entre threads.
pub struct SendHwnd(pub HWND);
unsafe impl Send for SendHwnd {}

pub enum Job {
    /// Move a janela para o desktop alvo (usado pela trava e pelo movewin).
    MoveWindow(SendHwnd, windows::core::GUID, &'static str),
    /// Cria desktop virtual, opcionalmente nomeado.
    CreateDesktop(Option<String>),
    /// Remove o desktop do índice (1-based).
    RemoveDesktop(usize),
    /// Torna visível o desktop do índice (1-based).
    SwitchDesktop(usize),
    /// Renomeia o desktop do índice (1-based). Pronto na worker; o comando da
    /// CLI que o usa (`rename-desktop`) é a função F4, ainda não feita.
    #[allow(dead_code)]
    RenameDesktop(usize, String),
}

static JOBS_TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
/// Cache da lista de desktops (atualizado pela worker; leitura livre na UI/GUI).
pub static DESKTOP_CACHE: LazyLock<Mutex<Vec<DesktopInfo>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Inicia a worker (chamar uma vez no boot do serviço, antes de qualquer job).
pub fn start() {
    let (tx, rx) = mpsc::channel::<Job>();
    let _ = JOBS_TX.set(tx);
    std::thread::Builder::new()
        .name("ancora-vd".into())
        .spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let vd = match Vd::init() {
                Ok(v) => v,
                Err(e) => {
                    crate::log(&format!("worker: falha COM: {e}"));
                    return;
                }
            };
            refresh_cache(&vd);
            crate::log("worker: pronta");
            for job in rx {
                run_job(&vd, job);
            }
        })
        .expect("spawn worker");
}

/// Enfileira um job sem bloquear.
pub fn send(job: Job) {
    if let Some(tx) = JOBS_TX.get() {
        let _ = tx.send(job);
    } else {
        crate::log("worker: não iniciada — job descartado");
    }
}

fn refresh_cache(vd: &Vd) {
    if let Ok(list) = vd.desktops() {
        *DESKTOP_CACHE.lock().unwrap() = list;
    }
}

fn notify(title: &str, text: &str) {
    if let Some(h) = crate::single::find_primary() {
        crate::tray::notify(h, title, text);
    }
}

fn run_job(vd: &Vd, job: Job) {
    match job {
        Job::MoveWindow(h, target, motivo) => {
            let hwnd = h.0;
            if motivo == "trava-desktop" && crate::watch::skips_maximized_window(hwnd) {
                return;
            }
            match vd.window_desktop_id(hwnd) {
                Some(cur) if cur == target => {}
                cur => {
                    if vd.move_window_to_desktop(hwnd, target).is_ok() {
                        crate::log(&format!("worker: janela movida ({motivo}) {cur:?} -> {target:?}"));
                    } else {
                        crate::log(&format!("worker: falha ao mover janela ({motivo})"));
                    }
                }
            }
        }
        Job::CreateDesktop(name) => {
            let r = vd.create_desktop(name.as_deref());
            refresh_cache(vd);
            match r {
                Ok(d) => notify("Ancora", &format!("Desktop {} created{}.", d.index + 1, name.map(|n| format!(" ({n})")).unwrap_or_default())),
                Err(e) => notify("Ancora — error", &format!("Could not create the desktop: {e}")),
            }
        }
        Job::SwitchDesktop(index) => {
            if let Err(e) = vd.switch_desktop(index) {
                crate::log(&format!("worker: switch falhou: {e}"));
            }
        }
        Job::RemoveDesktop(index) => {
            let r = vd.remove_desktop(index);
            refresh_cache(vd);
            let msg = if r.is_ok() { format!("Desktop {index} removed.") } else { "Could not remove the desktop.".to_string() };
            notify("Ancora", &msg);
        }
        Job::RenameDesktop(index, name) => {
            let r = vd.set_desktop_name(index, &name);
            refresh_cache(vd);
            let msg = if r.is_ok() { format!("Desktop {index} renamed to {name}.") } else { "Could not rename the desktop.".to_string() };
            notify("Ancora", &msg);
        }
    }
}
