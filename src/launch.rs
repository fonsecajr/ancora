//! Lançamento de processos pela instância principal (elevada) — filhos herdam
//! a elevação, então apps admin abrem sem prompt de UAC.

use std::mem::zeroed;

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, WaitForSingleObject, PROCESS_CREATION_FLAGS,
    PROCESS_INFORMATION, STARTUPINFOW,
};

/// Cria o processo; retorna true se criado.
pub fn spawn(exe: &str) -> windows::core::Result<()> {
    let mut cmdline: Vec<u16> = format!("\"{exe}\"").encode_utf16().collect();
    cmdline.push(0);
    unsafe {
        let mut si: STARTUPINFOW = zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = zeroed();
        CreateProcessW(
            None,
            Some(PWSTR(cmdline.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            None,
            &si,
            &mut pi,
        )?;
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Ok(())
}

/// Executa um comando e espera, retornando exit code (para schtasks).
pub fn run_wait(cmdline: &str, timeout_ms: u32) -> windows::core::Result<u32> {
    let mut cmdline_w: Vec<u16> = cmdline.encode_utf16().collect();
    cmdline_w.push(0);
    unsafe {
        let mut si: STARTUPINFOW = zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = zeroed();
        CreateProcessW(
            None,
            Some(PWSTR(cmdline_w.as_mut_ptr())),
            None,
            None,
            false,
            // comando auxiliar (PowerShell do auto-start): sem janela de console
            windows::Win32::System::Threading::CREATE_NO_WINDOW,
            None,
            None,
            &si,
            &mut pi,
        )?;
        let _ = CloseHandle(pi.hThread);
        let code = if WaitForSingleObject(pi.hProcess, timeout_ms) == WAIT_OBJECT_0 {
            let mut code = 0u32;
            let _ = GetExitCodeProcess(pi.hProcess, &mut code);
            code
        } else {
            0xFFFF_FFFF
        };
        let _ = CloseHandle(pi.hProcess);
        Ok(code)
    }
}

/// Espaço de busca padrão do SearchPathW + retorno do exit code do processo.
#[allow(unused)]
const _: () = ();
