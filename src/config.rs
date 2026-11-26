//! Regras de ancoragem e persistência em TOML.
//!
//! %APPDATA%\Ancora\config.toml

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Rule {
    /// Nome do executável (ex.: "notepad.exe") ou caminho completo; case-insensitive.
    #[serde(rename = "match")]
    pub match_: String,
    /// Índice do desktop virtual (1-based).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<usize>,
    /// Nome do desktop virtual; tem prioridade sobre o índice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_name: Option<String>,
    /// Trecho que o título da janela precisa conter para esta regra valer;
    /// None = regra geral do programa. Separa janelas do mesmo programa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Monitor alvo, ex.: "\\\\.\\DISPLAY1"; None = monitor da janela.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// Posição X relativa à origem do monitor (px físicos).
    #[serde(default)]
    pub x: i32,
    /// Posição Y relativa à origem do monitor (px físicos).
    #[serde(default)]
    pub y: i32,
    /// Largura (px físicos).
    #[serde(default)]
    pub w: i32,
    /// Altura (px físicos).
    #[serde(default)]
    pub h: i32,
    /// Abrir maximizado.
    #[serde(default)]
    pub maximized: bool,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// `ancora launch` pode iniciar este app pelo serviço elevado (sem UAC).
    #[serde(default, skip_serializing_if = "is_false")]
    pub elevated: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn default_enabled() -> bool {
    true
}

impl Rule {
    pub fn new_default() -> Rule {
        Rule {
            match_: String::new(),
            desktop: Some(1),
            desktop_name: None,
            title: None,
            monitor: None,
            x: 120,
            y: 120,
            w: 1280,
            h: 800,
            maximized: false,
            enabled: true,
            elevated: false,
        }
    }

    /// O nome do exe informado confere com o caminho completo do executável da janela?
    pub fn matches_exe(&self, exe_path: &str) -> bool {
        let m = self.match_.trim().to_lowercase();
        if m.is_empty() {
            return false;
        }
        let exe = exe_path.to_lowercase();
        if m.contains('\\') || m.contains('/') {
            exe == m || exe.ends_with(&m)
        } else {
            std::path::Path::new(&exe)
                .file_name()
                .map(|f| f.to_string_lossy() == m)
                .unwrap_or(false)
        }
    }
}

/// Preferências gerais.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Settings {
    /// Dizer "Âncora" / "Desancora" ao ancorar ou soltar. Opção; começa desligado.
    #[serde(default)]
    pub sound: bool,
    /// Piscar a janela de branco ao ancorar ou soltar. É o aviso padrão.
    #[serde(default = "default_enabled")]
    pub flash: bool,
    #[serde(default)]
    pub organize_maximized: bool,
    /// Atalho global que ancora ou solta a janela ativa; "" ou "none" desliga.
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
}

fn default_hotkey() -> String {
    "Win+Alt+A".into()
}

impl Default for Settings {
    fn default() -> Self {
        Settings { sound: false, flash: true, organize_maximized: false, hotkey: default_hotkey() }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

/// Interpreta o texto do config. Erro de sintaxe é erro, nunca config vazio.
pub fn parse(text: &str) -> Result<Config, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Resultado de uma (re)carga: config novo se válido; se inválido, o estado
/// atual é mantido e o erro é devolvido para aviso.
pub fn keep_on_error(current: Config, loaded: Result<Config, String>) -> (Config, Option<String>) {
    match loaded {
        Ok(cfg) => (cfg, None),
        Err(e) => (current, Some(e)),
    }
}

/// Trecho de título exigido pela regra, normalizado (None = regra geral do programa).
fn rule_title(r: &Rule) -> Option<String> {
    r.title.as_deref().map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty())
}

/// Identidade de uma regra: programa + trecho de título. Duas regras do mesmo
/// programa com títulos diferentes são regras diferentes.
pub fn rule_key(r: &Rule) -> String {
    format!("{}\u{1f}{}", r.match_.trim().to_lowercase(), rule_title(r).unwrap_or_default())
}

/// Regra para uma janela: entre as regras ativas do programa, vence a primeira
/// cujo trecho de título aparece no título da janela; sem nenhuma, vale a regra
/// geral do programa (a que não tem título).
pub fn find_rule_for_window<'a>(rules: &'a [Rule], exe: &str, title: &str) -> Option<&'a Rule> {
    find_free_rule_for_window(rules, exe, title, |_| false)
}

/// Como `find_rule_for_window`, mas uma regra com título vale para UMA janela por
/// vez: `taken` diz se a regra (pela identidade) já está com outra janela viva.
/// Duas janelas do navegador na mesma página não vão as duas para o mesmo lugar;
/// a segunda cai na regra geral do programa, se houver, ou fica livre.
pub fn find_free_rule_for_window<'a>(
    rules: &'a [Rule],
    exe: &str,
    title: &str,
    taken: impl Fn(&str) -> bool,
) -> Option<&'a Rule> {
    let title = title.to_lowercase();
    let of_exe = || rules.iter().filter(|r| r.enabled && r.matches_exe(exe));
    of_exe()
        .find(|r| rule_title(r).is_some_and(|frag| title.contains(&frag)) && !taken(&rule_key(r)))
        .or_else(|| of_exe().find(|r| rule_title(r).is_none()))
}

/// Grava uma regra capturada: se já existe regra com a mesma identidade (mesmo
/// programa e mesmo título), ela é substituída, sem perguntar.
pub fn upsert_captured(rules: &mut Vec<Rule>, rule: Rule) {
    let key = rule_key(&rule);
    rules.retain(|r| rule_key(r) != key);
    rules.push(rule);
}

/// Apaga a regra de uma identidade (programa + título) e a devolve. As outras
/// regras do mesmo programa ficam como estão.
pub fn remove_rule(rules: &mut Vec<Rule>, key: &str) -> Option<Rule> {
    let pos = rules.iter().position(|r| rule_key(r) == key)?;
    let removed = rules.remove(pos);
    rules.retain(|r| rule_key(r) != key);
    Some(removed)
}

/// Trecho do título que identifica a janela: o que vem antes do nome do programa
/// ("Gmail - Pessoal – Microsoft Edge" -> "Gmail - Pessoal").
pub fn title_fragment(title: &str) -> String {
    let title = title.trim();
    let cut = [" - ", " \u{2013} ", " \u{2014} "].iter().filter_map(|sep| title.rfind(sep)).max();
    match cut {
        Some(i) if !title[..i].trim().is_empty() => title[..i].trim().to_string(),
        _ => title.to_string(),
    }
}

/// Primeira execução com o nome novo: copia o config da pasta antiga (WANCHOR)
/// para a nova, sem apagar a antiga e sem nunca sobrescrever um config existente.
pub fn migrate_legacy_dir(new_dir: &std::path::Path, old_dir: &std::path::Path) -> bool {
    let (new_cfg, old_cfg) = (new_dir.join("config.toml"), old_dir.join("config.toml"));
    if new_cfg.exists() || !old_cfg.is_file() {
        return false;
    }
    fs::create_dir_all(new_dir).is_ok() && fs::copy(&old_cfg, &new_cfg).is_ok()
}

/// Regra ativa pela sua identidade (o texto do `match`). É assim que uma janela
/// rastreada reencontra a regra: posição na lista muda a cada captura, exclusão
/// ou recarga do config.
pub fn find_rule_by_key<'a>(rules: &'a [Rule], key: &str) -> Option<&'a Rule> {
    rules.iter().find(|r| r.enabled && rule_key(r) == key)
}

/// Regra que autoriza `ancora launch <name>`: ativa e com `elevated = true`.
/// O nome só escolhe a regra; o executável lançado sai sempre do `match` dela.
pub fn find_launch_rule<'a>(rules: &'a [Rule], name: &str) -> Option<&'a Rule> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let with_ext = if name.to_lowercase().ends_with(".exe") { name.to_string() } else { format!("{name}.exe") };
    let is_path = name.contains('\\') || name.contains('/');
    rules.iter().find(|r| {
        let m = r.match_.trim();
        r.enabled
            && r.elevated
            && (m.eq_ignore_ascii_case(name) || m.eq_ignore_ascii_case(&with_ext) || (is_path && r.matches_exe(&with_ext)))
    })
}

/// Executável que o launch elevado inicia por esta regra. Só caminho completo:
/// resolver um nome pelo PATH ou pela pasta atual, num processo elevado, deixaria
/// qualquer um plantar um exe com o mesmo nome e ganhar elevação.
pub fn launch_target(rule: &Rule) -> Result<String, String> {
    let m = rule.match_.trim();
    if std::path::Path::new(m).is_absolute() {
        Ok(m.to_string())
    } else {
        Err(format!(
            "rule {m} needs the full exe path in match to use elevated launch"
        ))
    }
}

/// Pasta do config e do log. Nos testes aponta para uma pasta temporária:
/// teste nenhum pode ler ou gravar o config de verdade do usuário.
pub fn config_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("ancora-testes-{}", std::process::id()));
    }
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("Ancora")
}

/// Pasta de config de quando o programa se chamava WANCHOR (até a 0.3).
fn legacy_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("ancora-testes-sem-pasta-antiga");
    }
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("WANCHOR")
}

/// Som de voz ao ancorar (espelho de settings.sound).
static SOUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn sound_enabled() -> bool {
    SOUND.load(std::sync::atomic::Ordering::Relaxed)
}

/// Flash branco na janela ao ancorar ou soltar (espelho de settings.flash).
static FLASH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn flash_enabled() -> bool {
    FLASH.load(std::sync::atomic::Ordering::Relaxed)
}

/// Liga/desliga o flash e grava a preferência.
pub fn set_flash(on: bool) -> std::io::Result<()> {
    FLASH.store(on, std::sync::atomic::Ordering::Relaxed);
    save_from_static()
}

static ORGANIZE_MAXIMIZED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn organize_maximized_enabled() -> bool {
    ORGANIZE_MAXIMIZED.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_organize_maximized(enabled: bool) -> std::io::Result<()> {
    let previous = ORGANIZE_MAXIMIZED.swap(enabled, std::sync::atomic::Ordering::Relaxed);
    if let Err(error) = save_from_static() {
        ORGANIZE_MAXIMIZED.store(previous, std::sync::atomic::Ordering::Relaxed);
        return Err(error);
    }
    Ok(())
}

/// Atalho global configurado (espelho de settings.hotkey).
static HOTKEY: Mutex<String> = Mutex::new(String::new());

pub fn hotkey_spec() -> String {
    HOTKEY.lock().unwrap().clone()
}

/// Troca o atalho só em memória (quem chama registra e depois grava).
pub fn set_hotkey_in_memory(spec: &str) {
    *HOTKEY.lock().unwrap() = spec.trim().to_string();
}

/// Liga/desliga o som e grava a preferência.
pub fn set_sound(on: bool) -> std::io::Result<()> {
    SOUND.store(on, std::sync::atomic::Ordering::Relaxed);
    save_from_static()
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Traz o config da pasta antiga (WANCHOR) na primeira execução com o nome novo.
pub fn ensure_migrated() {
    if migrate_legacy_dir(&config_dir(), &legacy_dir()) {
        crate::log("config copiado da pasta antiga (WANCHOR) para a nova (Ancora)");
    }
}

/// Lê o config do disco. Arquivo ausente = config vazio; erro de leitura ou de
/// sintaxe = Err (quem chama decide o que manter).
pub fn load() -> Result<Config, String> {
    ensure_migrated();
    match fs::read_to_string(config_path()) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("could not read the config: {e}")),
    }
}

/// Grava o config de forma atômica (arquivo temporário + rename): uma queda no
/// meio da escrita não deixa o arquivo pela metade.
pub fn save(cfg: &Config) -> std::io::Result<()> {
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    let text = toml::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    let tmp = dir.join("config.toml.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, config_path())
}

/// Regras vivas da instância principal (single-threaded: thread de UI).
pub static RULES: Mutex<Vec<Rule>> = Mutex::new(Vec::new());

static LAST_MTIME: Mutex<Option<std::time::SystemTime>> = Mutex::new(None);
/// Erro da última leitura do config (None = arquivo válido).
static LOAD_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// Erro da última leitura do config, se o arquivo em disco está inválido.
pub fn load_error() -> Option<String> {
    LOAD_ERROR.lock().unwrap().clone()
}

/// Avisa na bandeja que o config em disco está inválido e foi ignorado.
pub fn warn_if_broken() {
    if load_error().is_some() {
        crate::tray::notify_from_main(
            "config.toml has a syntax error: the previous rules were kept. See the log.",
        );
    }
}

fn note_mtime() {
    let mtime = std::fs::metadata(config_path()).ok().and_then(|m| m.modified().ok());
    *LAST_MTIME.lock().unwrap() = mtime;
}

pub fn load_into_static() {
    let current = Config {
        settings: Settings { sound: sound_enabled(), flash: flash_enabled(), organize_maximized: organize_maximized_enabled(), hotkey: hotkey_spec() },
        rules: RULES.lock().unwrap().clone(),
    };
    let (cfg, err) = keep_on_error(current, load());
    if let Some(e) = &err {
        crate::log(&format!("config inválido, estado anterior mantido: {e}"));
    }
    SOUND.store(cfg.settings.sound, std::sync::atomic::Ordering::Relaxed);
    FLASH.store(cfg.settings.flash, std::sync::atomic::Ordering::Relaxed);
    ORGANIZE_MAXIMIZED.store(cfg.settings.organize_maximized, std::sync::atomic::Ordering::Relaxed);
    *HOTKEY.lock().unwrap() = cfg.settings.hotkey;
    *RULES.lock().unwrap() = cfg.rules;
    *LOAD_ERROR.lock().unwrap() = err;
    note_mtime();
}

/// Recarrega o config se o arquivo mudou desde a última leitura (mtime).
/// Barato: um stat por chamada; chamado em eventos de abertura de janela.
pub fn reload_if_changed() -> bool {
    let mtime = std::fs::metadata(config_path()).ok().and_then(|m| m.modified().ok());
    if *LAST_MTIME.lock().unwrap() == mtime {
        return false;
    }
    load_into_static();
    warn_if_broken();
    crate::hotkey::refresh();
    crate::gui::rules_changed();
    true
}

pub fn save_from_static() -> std::io::Result<()> {
    let cfg = Config {
        settings: Settings { sound: sound_enabled(), flash: flash_enabled(), organize_maximized: organize_maximized_enabled(), hotkey: hotkey_spec() },
        rules: RULES.lock().unwrap().clone(),
    };
    // o arquivo em disco está inválido: guarda uma cópia antes de substituir,
    // para o texto do usuário nunca se perder
    if LOAD_ERROR.lock().unwrap().take().is_some() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let bak = config_dir().join(format!("config.invalido-{ts}.toml"));
        match fs::copy(config_path(), &bak) {
            Ok(_) => crate::log(&format!("config inválido preservado em {bak:?}")),
            Err(e) => crate::log(&format!("falha ao preservar config inválido: {e}")),
        }
    }
    save(&cfg)?;
    note_mtime();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(m: &str) -> Rule {
        Rule { match_: m.into(), ..Rule::new_default() }
    }

    #[test]
    fn match_por_nome_ignora_maiusculas_e_pasta() {
        assert!(rule("Notepad.EXE").matches_exe(r"C:\Windows\System32\notepad.exe"));
        assert!(!rule("pad.exe").matches_exe(r"C:\Windows\System32\notepad.exe"));
    }

    #[test]
    fn match_por_caminho_exige_o_caminho() {
        assert!(rule(r"C:\Apps\x\app.exe").matches_exe(r"c:\apps\x\app.exe"));
        assert!(!rule(r"C:\Apps\y\app.exe").matches_exe(r"c:\apps\x\app.exe"));
    }

    #[test]
    fn toml_invalido_e_erro_e_nao_config_vazio() {
        assert!(parse("[[rules]\nmatch = ").is_err());
    }

    #[test]
    fn config_antigo_com_zonas_ainda_carrega() {
        // a 0.2 gravava `zone` nas regras e `[[layouts]]`; a 0.3 ignora os dois
        let cfg = parse(
            "[[rules]]\nmatch = \"a.exe\"\nzone = 2\nx = 10\n\n[[layouts]]\nmonitor = 'M1'\n[[layouts.zones]]\nx = 0.0\ny = 0.0\nw = 50.0\nh = 100.0\n",
        )
        .unwrap();
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].x, 10);
        assert!(cfg.rules[0].enabled && !cfg.rules[0].elevated);
    }

    #[test]
    fn config_invalido_mantem_o_estado_anterior() {
        let atual = Config { rules: vec![rule("a.exe"), rule("b.exe")], ..Default::default() };
        let (novo, erro) = keep_on_error(atual.clone(), parse("rules = ["));
        assert_eq!(novo.rules, atual.rules);
        assert!(erro.is_some());
    }

    #[test]
    fn config_valido_substitui_o_estado_anterior() {
        let atual = Config { rules: vec![rule("a.exe")], ..Default::default() };
        let (novo, erro) = keep_on_error(atual, parse("[[rules]]\nmatch = \"z.exe\"\n"));
        assert_eq!(novo.rules.len(), 1);
        assert_eq!(novo.rules[0].match_, "z.exe");
        assert!(erro.is_none());
    }

    #[test]
    fn primeira_regra_ativa_que_casa_com_o_exe_vence() {
        let mut off = rule("b.exe");
        off.enabled = false;
        off.x = 1;
        let mut on = rule("B.EXE");
        on.x = 2;
        let rules = vec![rule("a.exe"), off, on];
        assert_eq!(find_rule_for_window(&rules, r"C:\x\b.exe", "").map(|r| r.x), Some(2));
        assert!(find_rule_for_window(&rules, r"C:\x\c.exe", "").is_none());
    }

    #[test]
    fn regra_rastreada_nao_muda_quando_a_lista_muda_de_ordem() {
        let mut b = rule("b.exe");
        b.x = 777;
        let mut rules = vec![rule("a.exe"), b, rule("c.exe")];
        assert_eq!(find_rule_by_key(&rules, &key_of("b.exe")).map(|r| r.x), Some(777));
        // captura de a.exe: retain + push desloca os índices
        let a = rules.remove(0);
        rules.push(a);
        assert_eq!(find_rule_by_key(&rules, &key_of("B.exe")).map(|r| r.x), Some(777));
    }

    #[test]
    fn regra_removida_ou_desativada_deixa_de_valer_para_a_janela() {
        let mut rules = vec![rule("a.exe"), rule("b.exe")];
        rules[1].enabled = false;
        assert!(find_rule_by_key(&rules, &key_of("b.exe")).is_none());
        rules.remove(1);
        assert!(find_rule_by_key(&rules, &key_of("b.exe")).is_none());
    }

    #[test]
    fn launch_recusa_app_sem_regra_elevated() {
        let rules = vec![rule("notepad.exe")];
        assert!(find_launch_rule(&rules, "notepad.exe").is_none());
        assert!(find_launch_rule(&rules, "cmd.exe").is_none());
    }

    #[test]
    fn launch_aceita_regra_elevated_com_ou_sem_extensao() {
        let mut r = rule("Regedit.exe");
        r.elevated = true;
        let rules = vec![rule("notepad.exe"), r];
        assert!(find_launch_rule(&rules, "regedit").is_some());
        assert!(find_launch_rule(&rules, "REGEDIT.EXE").is_some());
        assert!(find_launch_rule(&rules, r"C:\Windows\regedit.exe").is_some());
    }

    #[test]
    fn launch_recusa_regra_elevated_desativada() {
        let mut r = rule("regedit.exe");
        r.elevated = true;
        r.enabled = false;
        assert!(find_launch_rule(&[r], "regedit.exe").is_none());
    }

    #[test]
    fn launch_elevado_exige_caminho_completo_no_match() {
        let mut por_nome = rule("regedit.exe");
        por_nome.elevated = true;
        assert!(launch_target(&por_nome).is_err());
        let mut relativo = rule(r"tools\app.exe");
        relativo.elevated = true;
        assert!(launch_target(&relativo).is_err());
        let mut completo = rule(r"C:\Windows\regedit.exe");
        completo.elevated = true;
        assert_eq!(launch_target(&completo).as_deref(), Ok(r"C:\Windows\regedit.exe"));
    }

    #[test]
    fn elevated_falso_nao_e_gravado_no_toml() {
        let cfg = Config { rules: vec![rule("a.exe")], ..Default::default() };
        assert!(!toml::to_string_pretty(&cfg).unwrap().contains("elevated"));
    }

    fn titled(m: &str, t: &str, x: i32) -> Rule {
        Rule { match_: m.into(), title: Some(t.into()), x, ..Rule::new_default() }
    }

    fn key_of(m: &str) -> String {
        rule_key(&rule(m))
    }

    const EDGE: &str = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";

    #[test]
    fn regra_com_titulo_vence_a_geral_quando_o_titulo_bate() {
        let mut geral = rule("msedge.exe");
        geral.x = 1;
        let rules = vec![geral, titled("msedge.exe", "Gmail", 2)];
        let gmail = find_rule_for_window(&rules, EDGE, "Caixa de entrada - gmail - Pessoal \u{2013} Microsoft Edge");
        assert_eq!(gmail.map(|r| r.x), Some(2));
        let outra = find_rule_for_window(&rules, EDGE, "YouTube \u{2013} Microsoft Edge");
        assert_eq!(outra.map(|r| r.x), Some(1));
    }

    #[test]
    fn regra_com_titulo_ja_ocupada_nao_puxa_uma_segunda_janela() {
        let mut geral = rule("msedge.exe");
        geral.x = 1;
        let gmail = titled("msedge.exe", "Gmail", 2);
        let ocupada = rule_key(&gmail);
        // só a regra com título: a segunda janela com o mesmo título fica livre
        let rules = vec![gmail.clone()];
        assert!(find_free_rule_for_window(&rules, EDGE, "Gmail \u{2013} Microsoft Edge", |k| k == ocupada).is_none());
        // com regra geral do programa: a segunda janela cai na geral
        let rules = vec![geral, gmail];
        let segunda = find_free_rule_for_window(&rules, EDGE, "Gmail \u{2013} Microsoft Edge", |k| k == ocupada);
        assert_eq!(segunda.map(|r| r.x), Some(1));
        // regra livre: vale como sempre
        let livre = find_free_rule_for_window(&rules, EDGE, "Gmail \u{2013} Microsoft Edge", |_| false);
        assert_eq!(livre.map(|r| r.x), Some(2));
    }

    #[test]
    fn sem_regra_geral_janela_de_outro_titulo_fica_livre() {
        let rules = vec![titled("msedge.exe", "Gmail", 2)];
        assert!(find_rule_for_window(&rules, EDGE, "YouTube \u{2013} Microsoft Edge").is_none());
    }

    #[test]
    fn regra_com_titulo_e_regra_geral_tem_identidades_diferentes() {
        let rules = vec![rule("msedge.exe"), titled("msedge.exe", "Gmail", 2)];
        assert_ne!(rule_key(&rules[0]), rule_key(&rules[1]));
        assert_eq!(find_rule_by_key(&rules, &rule_key(&rules[1])).map(|r| r.x), Some(2));
    }

    #[test]
    fn captura_sobrescreve_a_regra_do_mesmo_programa_sem_duplicar() {
        let mut rules = vec![rule("a.exe"), rule("b.exe")];
        let mut nova = rule("A.EXE");
        nova.x = 999;
        upsert_captured(&mut rules, nova);
        assert_eq!(rules.len(), 2);
        assert_eq!(find_rule_for_window(&rules, r"C:\x\a.exe", "").map(|r| r.x), Some(999));
    }

    #[test]
    fn soltar_apaga_a_regra_da_janela_e_so_ela() {
        let mut rules = vec![rule("a.exe"), rule("msedge.exe"), titled("msedge.exe", "Gmail", 2)];
        let removida = remove_rule(&mut rules, &rule_key(&titled("msedge.exe", "gmail", 0)));
        assert_eq!(removida.map(|r| r.x), Some(2));
        assert_eq!(rules.len(), 2);
        assert!(find_rule_for_window(&rules, EDGE, "Gmail").is_some(), "a regra geral do Edge continua");
        assert!(find_rule_for_window(&rules, r"C:\x\a.exe", "").is_some());
    }

    #[test]
    fn soltar_programa_sem_regra_nao_apaga_nada() {
        let mut rules = vec![rule("a.exe")];
        assert!(remove_rule(&mut rules, &key_of("b.exe")).is_none());
        assert_eq!(rules.len(), 1);
    }

    #[test]
    fn depois_de_soltar_o_programa_fica_sem_regra() {
        let mut rules = vec![rule("a.exe"), rule("b.exe")];
        remove_rule(&mut rules, &key_of("A.EXE"));
        assert!(find_rule_for_window(&rules, r"C:\x\a.exe", "").is_none());
    }

    #[test]
    fn captura_geral_nao_apaga_a_regra_com_titulo() {
        let mut rules = vec![titled("msedge.exe", "Gmail", 2)];
        upsert_captured(&mut rules, rule("msedge.exe"));
        assert_eq!(rules.len(), 2);
    }

    #[test]
    fn captura_com_titulo_sobrescreve_so_a_do_mesmo_titulo() {
        let mut rules = vec![rule("msedge.exe"), titled("msedge.exe", "Gmail", 2), titled("msedge.exe", "Agenda", 3)];
        upsert_captured(&mut rules, titled("msedge.exe", "gmail", 50));
        assert_eq!(rules.len(), 3);
        assert_eq!(find_rule_for_window(&rules, EDGE, "Gmail").map(|r| r.x), Some(50));
        assert_eq!(find_rule_for_window(&rules, EDGE, "Agenda").map(|r| r.x), Some(3));
    }

    #[test]
    fn fragmento_do_titulo_tira_o_nome_do_programa() {
        assert_eq!(title_fragment("Gmail - Pessoal \u{2013} Microsoft Edge"), "Gmail - Pessoal");
        assert_eq!(title_fragment("Sem t\u{ed}tulo - Bloco de Notas"), "Sem t\u{ed}tulo");
        assert_eq!(title_fragment("Calculadora"), "Calculadora");
        assert_eq!(title_fragment("   "), "");
    }

    #[test]
    fn config_da_pasta_antiga_e_copiado_uma_vez_sem_sobrescrever() {
        let base = std::env::temp_dir().join(format!("ancora-teste-migra-{}", std::process::id()));
        let (old, new) = (base.join("WANCHOR"), base.join("Ancora"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("config.toml"), "[[rules]]\nmatch = \"a.exe\"\n").unwrap();
        assert!(migrate_legacy_dir(&new, &old));
        assert_eq!(std::fs::read_to_string(new.join("config.toml")).unwrap(), "[[rules]]\nmatch = \"a.exe\"\n");
        assert!(old.join("config.toml").exists(), "a pasta antiga fica como estava");
        std::fs::write(new.join("config.toml"), "# editado\n").unwrap();
        assert!(!migrate_legacy_dir(&new, &old));
        assert_eq!(std::fs::read_to_string(new.join("config.toml")).unwrap(), "# editado\n");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn atalho_tem_padrao_e_pode_ser_trocado_ou_desligado_no_config() {
        assert_eq!(parse("").unwrap().settings.hotkey, "Win+Alt+A");
        assert_eq!(parse("[settings]\nsound = false\n").unwrap().settings.hotkey, "Win+Alt+A");
        assert_eq!(parse("[settings]\nhotkey = \"Ctrl+Shift+F9\"\n").unwrap().settings.hotkey, "Ctrl+Shift+F9");
        assert_eq!(parse("[settings]\nhotkey = \"\"\n").unwrap().settings.hotkey, "");
    }

    #[test]
    fn organizing_maximized_windows_defaults_to_disabled() {
        assert!(!parse("").unwrap().settings.organize_maximized);
        assert!(!parse("[settings]\nsound = true\n").unwrap().settings.organize_maximized);
        assert!(parse("[settings]\norganize_maximized = true\n").unwrap().settings.organize_maximized);
    }

    #[test]
    fn aviso_padrao_e_o_flash_e_o_som_e_opcao() {
        // o aviso padrão é o flash; o som de voz é opção e começa desligado
        assert!(!parse("").unwrap().settings.sound);
        assert!(!parse("[[rules]]\nmatch = \"a.exe\"\n").unwrap().settings.sound);
        assert!(parse("").unwrap().settings.flash);
        assert!(parse("[[rules]]\nmatch = \"a.exe\"\n").unwrap().settings.flash);
        assert!(Settings::default().flash && !Settings::default().sound);
        // quem já tinha o som ligado no config continua com ele, e ganha o flash
        let antigo = parse("[settings]\nsound = true\n").unwrap().settings;
        assert!(antigo.sound && antigo.flash);
        assert!(!parse("[settings]\nflash = false\n").unwrap().settings.flash);
        assert!(!parse("[settings]\nsound = false\n").unwrap().settings.sound);
    }

    #[test]
    fn config_gravado_e_relido_mantem_som_titulo_e_regras() {
        let cfg = Config { settings: Settings { sound: true, flash: false, organize_maximized: true, hotkey: "Ctrl+Alt+F9".into() }, rules: vec![titled("msedge.exe", "Gmail", 2)] };
        let texto = toml::to_string_pretty(&cfg).unwrap();
        let lido = parse(&texto).unwrap();
        assert_eq!(lido.rules, cfg.rules);
        assert!(lido.settings.sound);
        assert!(!lido.settings.flash);
        assert!(lido.settings.organize_maximized);
        assert_eq!(lido.settings.hotkey, "Ctrl+Alt+F9");
    }

    #[test]
    fn match_vazio_nao_casa_com_nada() {
        assert!(!rule("  ").matches_exe(r"C:\Windows\notepad.exe"));
    }
}
