//! Voz: diz "Âncora" quando uma janela é ancorada pela primeira vez.
//!
//! Usa o sintetizador do Windows (SAPI) na hora, sem áudio embutido. A fala roda
//! numa thread própria para nunca atrasar a thread de UI nem a worker dos
//! desktops; ociosa, a thread fica bloqueada no canal (0% de CPU).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Media::Speech::{ISpVoice, SpVoice};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED};

/// O que é falado. A marcação pede uma voz em português do Brasil (langid 416);
/// sem voz pt-BR instalada, o Windows usa a voz padrão. Começa com uma pausa:
/// a saída de som leva um instante para abrir e, sem ela, o início da palavra
/// some (ouvia-se só "ncora").
const FRASE_XML: &str = "<silence msec=\"450\"/><lang langid=\"416\">\u{c2}ncora</lang>";

/// O que dizer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fala {
    /// A janela foi ancorada.
    Ancora,
    /// A janela foi solta.
    Desancora,
}

const FRASE_DESANCORA_XML: &str = "<silence msec=\"450\"/><lang langid=\"416\">Desancora</lang>";

/// Texto (com a marcação do SAPI) de cada fala.
fn frase(fala: Fala) -> &'static str {
    match fala {
        Fala::Ancora => FRASE_XML,
        Fala::Desancora => FRASE_DESANCORA_XML,
    }
}
/// SPF_IS_XML: o texto traz marcação do SAPI.
const SPF_IS_XML: u32 = 8;
/// Várias janelas abrindo juntas dizem "Âncora" uma vez só.
const INTERVALO_MIN_MS: u64 = 1500;

static TX: OnceLock<mpsc::Sender<Fala>> = OnceLock::new();
/// Última vez que cada fala saiu (o intervalo mínimo é por fala: soltar logo
/// depois de ancorar ainda fala).
static LAST_MS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Fala agora? Só com o som ligado e passado o intervalo mínimo desde a última fala.
fn should_speak(enabled: bool, now_ms: u64, last_ms: u64) -> bool {
    enabled && now_ms.saturating_sub(last_ms) >= INTERVALO_MIN_MS
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn create_voice() -> Result<ISpVoice, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&SpVoice, None, CLSCTX_ALL).map_err(|e| format!("speech synthesizer unavailable: {e}"))
    }
}

fn speak(voice: &ISpVoice, fala: Fala) -> Result<(), String> {
    let wide: Vec<u16> = frase(fala).encode_utf16().chain([0]).collect();
    unsafe { voice.Speak(PCWSTR(wide.as_ptr()), SPF_IS_XML, None) }.map_err(|e| format!("could not speak: {e}"))
}

/// Inicia a thread da voz (uma vez, no boot do serviço).
pub fn start() {
    let (tx, rx) = mpsc::channel::<Fala>();
    if TX.set(tx).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new().name("ancora-voz".into()).spawn(move || {
        let voice = match create_voice() {
            Ok(v) => v,
            Err(e) => {
                crate::log(&format!("voz: {e}"));
                return;
            }
        };
        for fala in rx {
            if let Err(e) = speak(&voice, fala) {
                crate::log(&format!("voz: {e}"));
            }
        }
    });
    if let Err(e) = spawned {
        crate::log(&format!("voz: thread não iniciou: {e}"));
    }
}

/// Pede para falar (não bloqueia). Respeita a opção de som e o intervalo mínimo.
pub fn say(fala: Fala) {
    let now = now_ms();
    let last = &LAST_MS[fala as usize];
    if !should_speak(crate::config::sound_enabled(), now, last.load(Ordering::Relaxed)) {
        return;
    }
    last.store(now, Ordering::Relaxed);
    if let Some(tx) = TX.get() {
        let _ = tx.send(fala);
    }
}

/// Fala agora e espera terminar (comando `ancora falar`, para testar a voz).
pub fn say_blocking() -> Result<(), String> {
    let voice = create_voice()?;
    speak(&voice, Fala::Ancora)?;
    speak(&voice, Fala::Desancora)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fala_comeca_com_silencio_para_o_audio_acordar() {
        // sem a pausa, a saída de som ainda está abrindo e engole o começo da palavra
        assert!(FRASE_XML.starts_with("<silence msec=\""));
        assert!(FRASE_XML.contains("\u{c2}ncora"));
    }

    #[test]
    fn ao_soltar_a_fala_e_desancora() {
        let f = frase(Fala::Desancora);
        assert!(f.contains("Desancora"), "{f}");
        assert!(f.starts_with("<silence msec=\""), "a pausa inicial vale para as duas falas");
    }

    #[test]
    fn ao_ancorar_a_fala_continua_ancora() {
        assert!(frase(Fala::Ancora).contains("\u{c2}ncora"));
        assert!(!frase(Fala::Ancora).contains("Desancora"));
    }

    #[test]
    fn com_o_som_desligado_nao_fala() {
        assert!(!should_speak(false, 100_000, 0));
    }

    #[test]
    fn varias_janelas_juntas_falam_uma_vez_so() {
        assert!(should_speak(true, 100_000, 0));
        assert!(!should_speak(true, 100_400, 100_000));
        assert!(should_speak(true, 101_500, 100_000));
    }
}
