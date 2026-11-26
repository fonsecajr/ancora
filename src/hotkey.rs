//! Atalho de teclado global: ancora ou solta a janela ativa (o mesmo que clicar
//! no ícone da bandeja). Configurável em `[settings] hotkey`; vazio ou "none"
//! desliga. O Windows entrega o atalho como WM_HOTKEY à janela principal: não
//! há gancho de teclado nem custo enquanto ninguém aperta.

use std::sync::Mutex;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS};

/// Identificador do atalho na janela principal.
pub const HOTKEY_ID: usize = 0xA11C;

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
/// Segurar a tecla não repete o atalho.
const MOD_NOREPEAT: u32 = 0x4000;

/// Atalho registrado no momento ("" = nenhum).
static REGISTERED: Mutex<String> = Mutex::new(String::new());

/// Interpreta um atalho como "Win+Alt+A": (modificadores, tecla virtual).
/// Ok(None) = atalho desligado. Exige ao menos um modificador e exatamente uma
/// tecla (letra, dígito ou F1 a F24).
pub fn parse(spec: &str) -> Result<Option<(u32, u32)>, String> {
    let spec = spec.trim();
    if spec.is_empty() || spec.eq_ignore_ascii_case("none") || spec.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let (mut mods, mut key) = (0u32, None);
    for token in spec.split('+').map(|t| t.trim().to_ascii_lowercase()) {
        match token.as_str() {
            "win" | "windows" => mods |= MOD_WIN,
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            other => {
                if key.is_some() {
                    return Err("use one key only".into());
                }
                key = Some(virtual_key(other).ok_or_else(|| format!("unknown key \"{other}\""))?);
            }
        }
    }
    match (mods, key) {
        (0, _) => Err("add a modifier (Win, Alt, Ctrl or Shift)".into()),
        (_, None) => Err("add a key (a letter, a digit or F1-F24)".into()),
        (mods, Some(vk)) => Ok(Some((mods, vk))),
    }
}

/// Tecla virtual de uma letra, um dígito ou F1 a F24.
fn virtual_key(token: &str) -> Option<u32> {
    let bytes = token.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_alphanumeric() {
        return Some(bytes[0].to_ascii_uppercase() as u32);
    }
    let n: u32 = token.strip_prefix('f')?.parse().ok()?;
    (1..=24).contains(&n).then_some(0x70 + n - 1)
}

/// Monta o texto do atalho a partir dos modificadores e do nome da tecla, na
/// ordem Win, Ctrl, Alt, Shift. Sem tecla = atalho desligado ("").
pub fn format(mods: u32, key: &str) -> String {
    let key = key.trim();
    if key.is_empty() {
        return String::new();
    }
    let mut parts: Vec<&str> = Vec::new();
    for (flag, name) in [(MOD_WIN, "Win"), (MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")] {
        if mods & flag != 0 {
            parts.push(name);
        }
    }
    parts.push(key);
    parts.join("+")
}

/// Teclas oferecidas na tela de configuração: A-Z, 0-9 e F1-F12.
pub fn key_names() -> Vec<String> {
    let letters = (b'A'..=b'Z').map(|c| (c as char).to_string());
    let digits = (b'0'..=b'9').map(|c| (c as char).to_string());
    let functions = (1..=12).map(|n| format!("F{n}"));
    letters.chain(digits).chain(functions).collect()
}

/// Troca o atalho: registra o novo e só então grava no config. Se o novo for
/// inválido ou já estiver em uso, o anterior volta a valer e o erro é devolvido.
pub fn change(hwnd: HWND, spec: &str) -> Result<(), String> {
    let previous = crate::config::hotkey_spec();
    crate::config::set_hotkey_in_memory(spec);
    if let Err(e) = register(hwnd) {
        crate::config::set_hotkey_in_memory(&previous);
        let _ = register(hwnd);
        return Err(e);
    }
    crate::config::save_from_static().map_err(|e| format!("Hotkey changed, but not saved: {e}"))?;
    crate::log(&format!("atalho global trocado: {previous:?} -> {spec:?}"));
    Ok(())
}

/// Modificadores e tecla do atalho configurado, para preencher a tela.
pub fn current_parts() -> (u32, String) {
    let spec = crate::config::hotkey_spec();
    match parse(&spec) {
        Ok(Some((mods, vk))) => {
            let key = key_names().into_iter().find(|k| virtual_key(&k.to_ascii_lowercase()) == Some(vk));
            (mods, key.unwrap_or_default())
        }
        _ => (0, String::new()),
    }
}

/// Registra o atalho do config na janela principal. Devolve a mensagem de erro
/// para o usuário se o atalho for inválido ou já estiver em uso.
pub fn register(hwnd: HWND) -> Result<(), String> {
    let spec = crate::config::hotkey_spec();
    let mut current = REGISTERED.lock().unwrap();
    unsafe {
        if !current.is_empty() {
            let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID as i32);
            current.clear();
        }
        let Some((mods, vk)) = parse(&spec).map_err(|e| format!("Hotkey \"{spec}\" is not valid: {e}"))? else {
            return Ok(());
        };
        RegisterHotKey(Some(hwnd), HOTKEY_ID as i32, HOT_KEY_MODIFIERS(mods | MOD_NOREPEAT), vk)
            .map_err(|_| format!("Hotkey {spec} is already in use by another program."))?;
        *current = spec;
    }
    Ok(())
}

/// O config mudou: troca o atalho se o texto for outro.
pub fn refresh() {
    if *REGISTERED.lock().unwrap() == crate::config::hotkey_spec() {
        return;
    }
    if let Some(hwnd) = crate::single::find_primary() {
        report(hwnd, register(hwnd));
    }
}

/// Registra no log e avisa na bandeja o resultado do registro.
pub fn report(hwnd: HWND, result: Result<(), String>) {
    match result {
        Ok(()) => crate::log(&format!("atalho global: {:?}", REGISTERED.lock().unwrap())),
        Err(e) => {
            crate::log(&format!("atalho global não registrado: {e}"));
            crate::tray::notify(hwnd, "Ancora", &e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atalho_e_montado_na_ordem_win_ctrl_alt_shift() {
        assert_eq!(format(MOD_ALT | MOD_WIN, "A"), "Win+Alt+A");
        assert_eq!(format(MOD_SHIFT | MOD_CONTROL, "F9"), "Ctrl+Shift+F9");
    }

    #[test]
    fn sem_tecla_o_atalho_fica_desligado() {
        assert_eq!(format(MOD_WIN | MOD_ALT, ""), "");
        assert_eq!(parse(&format(MOD_WIN, " ")), Ok(None));
    }

    #[test]
    fn toda_tecla_oferecida_na_tela_vira_um_atalho_valido() {
        let keys = key_names();
        assert_eq!(keys.len(), 26 + 10 + 12);
        for k in keys {
            let spec = format(MOD_WIN | MOD_ALT, &k);
            assert!(matches!(parse(&spec), Ok(Some((m, _))) if m == MOD_WIN | MOD_ALT), "{spec}");
        }
    }

    #[test]
    fn atalho_padrao_e_win_alt_a() {
        assert_eq!(parse("Win+Alt+A"), Ok(Some((MOD_WIN | MOD_ALT, 0x41))));
    }

    #[test]
    fn maiusculas_e_espacos_nao_importam() {
        assert_eq!(parse(" ctrl + shift + f9 "), Ok(Some((MOD_CONTROL | MOD_SHIFT, 0x78))));
        assert_eq!(parse("CONTROL+ALT+7"), Ok(Some((MOD_CONTROL | MOD_ALT, 0x37))));
    }

    #[test]
    fn vazio_ou_none_desliga_o_atalho() {
        assert_eq!(parse(""), Ok(None));
        assert_eq!(parse("none"), Ok(None));
        assert_eq!(parse("  OFF "), Ok(None));
    }

    #[test]
    fn atalho_sem_modificador_ou_sem_tecla_e_recusado() {
        assert!(parse("A").is_err(), "uma letra sozinha tomaria a tecla de todo programa");
        assert!(parse("Win+Alt").is_err());
        assert!(parse("Win+Alt+A+B").is_err());
        assert!(parse("Win+Alt+Banana").is_err());
    }
}
