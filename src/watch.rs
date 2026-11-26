//! Watcher de janelas: SetWinEventHook + ancoragem na abertura + trava total.
//!
//! Event-driven: os callbacks só disparam em eventos de janela; ocioso = 0 CPU
//! (thread bloqueada no GetMessage). Timers são todos one-shot e só existem
//! durante o curto período de assert após a abertura.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MOVESIZEEND,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_FOCUS,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, OBJID_WINDOW, KillTimer, ShowWindow, SetTimer,
    SetWindowPos, WINEVENT_OUTOFCONTEXT, SW_MAXIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SWP_NOZORDER,
};

use crate::config::{Rule, RULES};
use crate::win;
use crate::vd::Vd;

/// Janela rastreada com regra associada.
struct Track {
    /// Identidade da regra (o texto do `match`). Nunca o índice: a lista muda
    /// a cada captura, exclusão ou recarga do config.
    rule_key: String,
    /// Asserts de posição restantes após a abertura (decai a 0 = só eventos).
    asserts: u32,
    /// Ancorada pelo usuário (atalho, clique ou captura): a âncora é DESTA janela
    /// e não acompanha o título. Um navegador troca de título a cada aba.
    pinned: bool,
}

static TRACKED: LazyLock<Mutex<HashMap<isize, Track>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Timers pendentes one-shot: id -> (hwnd, ação).
#[derive(Clone, Copy, PartialEq)]
enum TimerKind {
    Anchor,   // primeira ancoragem após o SHOW
    Reanchor, // re-assert durante a janela de estabilização
    Enforce,  // confere a trava de novo quando o cooldown acabar
}
static TIMERS: LazyLock<Mutex<HashMap<u32, (isize, TimerKind)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static TIMER_SEQ: AtomicU32 = AtomicU32::new(1);

/// Pontoeiro para a instância de Vd (thread de UI apenas).
static VD: Mutex<usize> = Mutex::new(0);
/// HWND da janela de mensagens principal (dona dos timers).
static MSGWND: Mutex<usize> = Mutex::new(0);

const TOL: i32 = 2; // tolerância px entre rect atual e alvo
/// Anti-guerra: apps que re-impõem a própria geometria não são restaurados
/// mais rápido do que isto (ms). Sem isso, Ancora e o app brigam sem parar.
const RESTORE_COOLDOWN_MS: u64 = 600;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Quanto falta para poder restaurar de novo esta janela. None = pode restaurar
/// agora. O cooldown evita guerra com apps que reimpõem a própria geometria; quem
/// recebe Some PRECISA reagendar a restauração, senão a janela fica onde foi solta.
fn cooldown_remaining(now_ms: u64, last_restore_ms: u64) -> Option<u64> {
    let elapsed = now_ms.saturating_sub(last_restore_ms);
    if elapsed < RESTORE_COOLDOWN_MS {
        Some(RESTORE_COOLDOWN_MS - elapsed)
    } else {
        None
    }
}

static LAST_RESTORE: LazyLock<Mutex<HashMap<isize, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn install(msg_hwnd: HWND, vd: &'static Vd) {
    *VD.lock().unwrap() = vd as *const Vd as usize;
    *MSGWND.lock().unwrap() = msg_hwnd.0 as usize;
    unsafe {
        // callback in-proc: hmod deve ser None
        let hook = |event: u32| {
            let h = SetWinEventHook(event, event, None, Some(winevent_proc), 0, 0, WINEVENT_OUTOFCONTEXT);
            if h.is_invalid() {
                crate::log(&format!("hook event {event:#x}: FALHOU"));
            }
        };
        hook(EVENT_SYSTEM_FOREGROUND);
        hook(EVENT_OBJECT_SHOW);
        hook(EVENT_OBJECT_DESTROY);
        hook(EVENT_OBJECT_FOCUS);
        hook(EVENT_OBJECT_LOCATIONCHANGE);
        hook(EVENT_SYSTEM_MINIMIZEEND);
        // fim do arraste/redimensionamento pelo usuário: confere a trava na posição final
        hook(EVENT_SYSTEM_MOVESIZEEND);
    }
}

fn vd() -> Option<&'static Vd> {
    let p = *VD.lock().unwrap();
    if p == 0 {
        None
    } else {
        Some(unsafe { &*(p as *const Vd) })
    }
}

/// Acesso da GUI/capture à instância de desktops virtuais.
pub fn vd_global() -> Option<&'static Vd> {
    vd()
}


unsafe extern "system" fn winevent_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_invalid() {
        return;
    }
    match event {
        EVENT_OBJECT_SHOW if id_object == OBJID_WINDOW.0 => on_show(hwnd),
        EVENT_OBJECT_DESTROY if id_object == OBJID_WINDOW.0 => {
            TRACKED.lock().unwrap().remove(&(hwnd.0 as isize));
            LAST_RESTORE.lock().unwrap().remove(&(hwnd.0 as isize));
            RELEASED.lock().unwrap().remove(&(hwnd.0 as isize));
        }
        EVENT_OBJECT_LOCATIONCHANGE if id_object == OBJID_WINDOW.0 => on_locchange(hwnd),
        EVENT_OBJECT_FOCUS if id_object == OBJID_WINDOW.0 => on_focus(hwnd),
        EVENT_SYSTEM_FOREGROUND => {
            note_foreground(hwnd);
            on_focus(hwnd)
        }
        EVENT_SYSTEM_MINIMIZEEND | EVENT_SYSTEM_MOVESIZEEND => on_locchange(hwnd),
        _ => {}
    }
}

// --- eventos ---------------------------------------------------------------

fn on_show(hwnd: HWND) {
    if !win::qualifies(hwnd) {
        return;
    }
    if tracked(hwnd.0 as isize) {
        // janela rastreada reapareceu (troca de desktop, restauro etc.)
        schedule(hwnd.0 as isize, TimerKind::Reanchor, 150);
        return;
    }
    match_and_track(hwnd);
}

fn on_locchange(hwnd: HWND) {
    // Callback mais barulhento do sistema: sai na hora se não é rastreada.
    if !tracked(hwnd.0 as isize) {
        return;
    }
    enforce(hwnd);
}

fn on_focus(hwnd: HWND) {
    if !tracked(hwnd.0 as isize) {
        // fallback: apps empacotados podem não disparar SHOW capturável;
        // a ativação em primeiro plano é um segundo gatilho confiável
        if win::qualifies(hwnd) {
            match_and_track(hwnd);
        }
        return;
    }
    enforce_desktop(hwnd);
}

/// Tenta casar a janela com uma regra e começa a rastrear.
fn match_and_track(hwnd: HWND) {
    if released(hwnd.0 as isize) {
        return; // solta pelo usuário: fica livre até ele ancorar de novo
    }
    // recarrega config se editado fora
    crate::config::reload_if_changed();
    let Some(exe) = win::exe_path_of(hwnd) else {
        crate::log(&format!("sem exe para {:p} cls={}", hwnd.0, win::class_name(hwnd)));
        return;
    };
    let Some((key, label)) = resolve_rule(hwnd, &exe) else { return };
    crate::log(&format!("janela nova casa com regra {label}: {exe}"));
    // pequena espera: apps costumam restaurar geometria após o primeiro show
    track(hwnd, key);
    // primeira ancoragem desta janela
    crate::voz::say(crate::voz::Fala::Ancora);
    schedule(hwnd.0 as isize, TimerKind::Anchor, 300);
}

// --- tracking --------------------------------------------------------------

/// Nome da regra para log e avisos: programa, e o trecho de título se houver.
fn rule_label(r: &Rule) -> String {
    match r.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("{} [{t}]", r.match_),
        None => r.match_.clone(),
    }
}

/// Regra que vale para a janela agora (pelo exe e pelo título atual): (identidade, nome).
fn resolve_rule(hwnd: HWND, exe: &str) -> Option<(String, String)> {
    let title = win::window_title(hwnd);
    let held = held_keys(&TRACKED.lock().unwrap(), hwnd.0 as isize, |h| win::is_window(HWND(h as *mut _)));
    let rules = RULES.lock().unwrap();
    crate::config::find_free_rule_for_window(&rules, exe, &title, |k| held.iter().any(|h| h == k))
        .map(|r| (crate::config::rule_key(r), rule_log_label(r)))
}

/// Durante a estabilização o título ainda pode estar chegando (o navegador abre
/// como "Nova guia" e só depois ganha o título da página): reavalia qual regra
/// do programa vale. Passada a estabilização, a janela mantém a regra que tem,
/// mesmo que o título mude (troca de aba).
fn retarget(hwnd: HWND) {
    let Some(exe) = win::exe_path_of(hwnd) else { return };
    let Some((key, label)) = resolve_rule(hwnd, &exe) else { return };
    let mut tracked = TRACKED.lock().unwrap();
    if let Some(tr) = tracked.get_mut(&(hwnd.0 as isize))
        && let Some(new_key) = retarget_key(tr, &key)
    {
        crate::log(&format!("janela {:p} passa para a regra {label} (título definido)", hwnd.0));
        tr.rule_key = new_key;
    }
}

fn track(hwnd: HWND, rule_key: String) {
    track_in(&mut TRACKED.lock().unwrap(), hwnd.0 as isize, rule_key, false);
}

/// Liga a janela a uma regra. Uma janela ancorada pelo usuário (`pinned`) só
/// troca de regra por outro pedido do usuário: o casamento por título (janela
/// que reaparece, "reancorar tudo") renova a estabilização e mais nada.
fn track_in(map: &mut HashMap<isize, Track>, h: isize, rule_key: String, pinned: bool) {
    match map.get_mut(&h) {
        Some(tr) if tr.pinned && !pinned => tr.asserts = 4,
        _ => {
            map.insert(h, Track { rule_key, asserts: 4, pinned });
        }
    }
}

/// Nome da regra para o LOG: o programa e, no máximo, a marca de que a regra tem
/// título. O título em si não vai para o log (nome de documento, página, pessoa).
fn rule_log_label(r: &Rule) -> String {
    match r.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(_) => format!("{} [por título]", r.match_),
        None => r.match_.clone(),
    }
}

/// Título que a regra guarda ao ancorar: sempre o da janela. Se ela já teve um
/// nome (regra anterior da mesma janela) e esse nome continua no título, ele é
/// mantido — é o caso da janela nomeada no navegador, cujo nome vale em qualquer aba.
fn anchor_title(remembered: Option<&str>, current_title: &str) -> Option<String> {
    let kept = remembered
        .map(str::trim)
        .filter(|r| !r.is_empty() && current_title.to_lowercase().contains(&r.to_lowercase()));
    match kept {
        Some(r) => Some(r.to_string()),
        None => Some(crate::config::title_fragment(current_title)).filter(|f| !f.is_empty()),
    }
}

/// Regra que a janela tem agora. Vale primeiro a ligação da própria janela (a
/// aba ativa pode ter mudado o título); sem ligação, ou com a regra apagada, o título.
fn current_rule(rules: &[Rule], bound_key: Option<&str>, exe: &str, title: &str) -> Option<Rule> {
    bound_key
        .and_then(|k| crate::config::find_rule_by_key(rules, k))
        .or_else(|| crate::config::find_rule_for_window(rules, exe, title))
        .cloned()
}

/// Identidades das regras que estão com OUTRAS janelas vivas.
fn held_keys(tracked: &HashMap<isize, Track>, me: isize, alive: impl Fn(isize) -> bool) -> Vec<String> {
    tracked
        .iter()
        .filter(|(h, _)| **h != me && alive(**h))
        .map(|(_, tr)| tr.rule_key.clone())
        .collect()
}

/// Nova regra para a janela quando o título muda durante a estabilização.
/// Janela ancorada pelo usuário não acompanha o título.
fn retarget_key(tr: &Track, resolved: &str) -> Option<String> {
    (!tr.pinned && tr.rule_key != resolved).then(|| resolved.to_string())
}

fn bound_key(h: isize) -> Option<String> {
    TRACKED.lock().unwrap().get(&h).map(|tr| tr.rule_key.clone())
}

fn tracked(h: isize) -> bool {
    TRACKED.lock().unwrap().contains_key(&h)
}

fn untrack(hwnd: HWND) {
    TRACKED.lock().unwrap().remove(&(hwnd.0 as isize));
}

fn rule_of(hwnd: HWND) -> Option<Rule> {
    let key = TRACKED.lock().unwrap().get(&(hwnd.0 as isize))?.rule_key.clone();
    let rules = RULES.lock().unwrap();
    crate::config::find_rule_by_key(&rules, &key).cloned()
}

/// Janelas com uma conferência da trava já agendada (uma por janela).
static RETRY_PENDING: LazyLock<Mutex<std::collections::HashSet<isize>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

fn schedule_retry(hwnd_isize: isize, delay_ms: u32) {
    if RETRY_PENDING.lock().unwrap().insert(hwnd_isize) {
        schedule(hwnd_isize, TimerKind::Enforce, delay_ms);
    }
}

fn schedule(hwnd_isize: isize, kind: TimerKind, delay_ms: u32) {
    let id = TIMER_SEQ.fetch_add(1, Ordering::Relaxed);
    TIMERS.lock().unwrap().insert(id, (hwnd_isize, kind));
    unsafe {
        let wnd = *MSGWND.lock().unwrap();
        SetTimer(Some(HWND(wnd as *mut _)), id as usize, delay_ms, None);
    }
}

/// Chamado pela janela principal quando um WM_TIMER dispara.
pub fn on_timer(id: usize) {
    // SetTimer é periódico: sem KillTimer o "one-shot" dispararia para sempre
    unsafe {
        let wnd = *MSGWND.lock().unwrap();
        let _ = KillTimer(Some(HWND(wnd as *mut _)), id);
    }
    let Some((hwnd_isize, kind)) = TIMERS.lock().unwrap().remove(&(id as u32)) else { return };
    let hwnd = HWND(hwnd_isize as *mut _);
    match kind {
        TimerKind::Anchor => {
            anchor_window(hwnd);
            // pisca depois de a janela chegar ao lugar dela
            if tracked(hwnd_isize) {
                crate::flash::flash(hwnd, crate::flash::Kind::Anchor);
            }
        }
        TimerKind::Enforce => {
            RETRY_PENDING.lock().unwrap().remove(&hwnd_isize);
            if tracked(hwnd_isize) {
                enforce(hwnd);
            }
        }
        TimerKind::Reanchor => {
            // consome um slot do período de estabilização e reagenda se ainda houver
            let more = {
                let mut t = TRACKED.lock().unwrap();
                if let Some(tr) = t.get_mut(&hwnd_isize) {
                    if tr.asserts > 0 {
                        tr.asserts -= 1;
                    }
                    tr.asserts
                } else {
                    0
                }
            };
            if win::is_window(hwnd) {
                let _ = hwnd;
                anchor_window_inner(hwnd);
            }
            if more > 0 {
                schedule(hwnd_isize, TimerKind::Reanchor, if more > 2 { 500 } else { 1200 });
            }
        }
    }
}

// --- ancoragem -------------------------------------------------------------

/// Ancora a janela conforme a regra (desktop + posição/tamanho + maximizado).
/// Idempotente: só age quando há drift.
pub fn anchor_window(hwnd: HWND) {
    if !win::is_window(hwnd) {
        return;
    }
    if !win::qualifies(hwnd) {
        untrack(hwnd);
        return;
    }
    if rule_of(hwnd).is_none() {
        untrack(hwnd);
        return;
    }
    anchor_window_inner(hwnd);
}

fn anchor_window_inner(hwnd: HWND) {
    retarget(hwnd);
    let Some(rule) = rule_of(hwnd) else { return };
    let Some(vd) = vd() else { return };
    crate::log(&format!(
        "ancora {:p}: {} desktop={:?}/{:?} rect={}x{}@{},{}",
        hwnd.0, rule.match_, rule.desktop, rule.desktop_name, rule.w, rule.h, rule.x, rule.y
    ));
    enforce_desktop_with(hwnd, &rule, vd);
    enforce_rect_with(hwnd, &rule, false);
    crate::schedule_trim();
}

/// Trava: restaura desktop se a janela migrar.
fn enforce_desktop(hwnd: HWND) {
    let Some(rule) = rule_of(hwnd) else { return };
    let Some(vd) = vd() else { return };
    enforce_desktop_with(hwnd, &rule, vd);
}

fn enforce_desktop_with(hwnd: HWND, rule: &Rule, vd: &Vd) {
    if skips_maximized_window(hwnd) {
        return;
    }
    let Some(target) = vd.resolve_desktop(rule.desktop_name.as_deref(), rule.desktop) else {
        return;
    };
    match vd.window_desktop_id(hwnd) {
        Some(cur) if cur == target || Vd::is_pinned_id(cur) => {}
        cur => {
            // fora do desktop alvo → traz de volta (na worker STA) e reafirma geometria
            crate::log(&format!("desktop drift ({cur:?} -> {target:?}), movendo"));
            crate::vdworker::send(crate::vdworker::Job::MoveWindow(
                crate::vdworker::SendHwnd(hwnd),
                target,
                "trava-desktop",
            ));
            schedule(hwnd.0 as isize, TimerKind::Reanchor, 400);
        }
    }
}

/// Trava: restaura posição/tamanho se a janela driftar.
fn enforce(hwnd: HWND) {
    let Some(rule) = rule_of(hwnd) else { return };
    enforce_rect_with(hwnd, &rule, false);
}

fn can_organize_geometry(minimized: bool, maximized: bool, organize_maximized: bool) -> bool {
    !minimized && (!maximized || organize_maximized)
}

pub(crate) fn skips_maximized_window(hwnd: HWND) -> bool {
    !can_organize_geometry(false, win::is_zoomed(hwnd), crate::config::organize_maximized_enabled())
}

fn enforce_rect_with(hwnd: HWND, rule: &Rule, after_desktop_move: bool) {
    if !win::is_window(hwnd)
        || !can_organize_geometry(
            win::is_iconic(hwnd),
            win::is_zoomed(hwnd),
            crate::config::organize_maximized_enabled(),
        )
    {
        return; // minimizada: aplica ao restaurar (MINIMIZEEND)
    }
    let Some(target) = target_rect(hwnd, rule) else { return };

    if win::is_zoomed(hwnd) {
        if rule.maximized {
            return; // já está como a regra pede
        }
        // usuário maximizou e a regra não pede: volta ao retângulo da regra
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }

    let cur = win::get_window_rect(hwnd).unwrap_or_default();
    let same = (cur.left - target.left).abs() <= TOL
        && (cur.top - target.top).abs() <= TOL
        && (cur.right - target.right).abs() <= TOL
        && (cur.bottom - target.bottom).abs() <= TOL;
    if same && !after_desktop_move {
        return;
    }
    // cooldown anti-guerra; a restauração final é garantida pelo reagendamento abaixo
    {
        let ms = now_ms();
        let mut last = LAST_RESTORE.lock().unwrap();
        let prev = last.get(&(hwnd.0 as isize)).copied().unwrap_or(0);
        if !after_desktop_move
            && let Some(wait) = cooldown_remaining(ms, prev)
        {
            drop(last);
            // fora do lugar, mas dentro do cooldown: volta a conferir quando ele acabar
            schedule_retry(hwnd.0 as isize, wait as u32 + 30);
            return;
        }
        last.insert(hwnd.0 as isize, ms);
    }
    unsafe {
        let moved = SetWindowPos(
            hwnd,
            None,
            target.left,
            target.top,
            target.right - target.left,
            target.bottom - target.top,
            SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
        );
        if moved.is_err() {
            crate::log(&format!("SetWindowPos falhou {:p}: {:?}", hwnd.0, moved.err()));
        } else if let Some(r) = win::get_window_rect(hwnd) {
            crate::log(&format!("SetWindowPos ok {:p}: agora {}x{} @{},{}", hwnd.0, r.right - r.left, r.bottom - r.top, r.left, r.top));
        }
        if rule.maximized && !win::is_zoomed(hwnd) {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
}

/// Rect alvo (px físicos absolutos): monitor da regra (ou o da janela) com
/// x/y/w/h relativos à origem do monitor.
fn target_rect(hwnd: HWND, rule: &Rule) -> Option<RECT> {
    let mon = match &rule.monitor {
        Some(dev) => win::monitor_by_device(dev).or_else(|| win::monitor_of(hwnd))?,
        None => win::monitor_of(hwnd)?,
    };
    Some(rect_on_monitor(mon.rect, rule))
}

fn rect_on_monitor(monitor: RECT, rule: &Rule) -> RECT {
    let w = rule.w.max(120);
    let h = rule.h.max(60);
    let left = monitor.left + rule.x;
    let top = monitor.top + rule.y;
    let captured = RECT { left, top, right: left + w, bottom: top + h };
    // Preserve the captured geometry, including borders that cross a monitor edge.
    if captured.left < monitor.right && captured.right > monitor.left
        && captured.top < monitor.bottom && captured.bottom > monitor.top
    {
        return captured;
    }

    // Recover a window whose saved position is completely off this monitor.
    let max_left = monitor.right - w.min(monitor.right - monitor.left);
    let max_top = monitor.bottom - h.min(monitor.bottom - monitor.top);
    let left = (monitor.left + rule.x).clamp(monitor.left, max_left);
    let top = (monitor.top + rule.y).clamp(monitor.top, max_top);
    RECT { left, top, right: left + w, bottom: top + h }
}

// --- aplicar a todas as janelas existentes ----------------------------------

/// Reancora agora todas as janelas que casam com regras.
pub fn apply_all() {
    crate::config::reload_if_changed();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(enum_proc), LPARAM(0));
    }
    crate::schedule_trim();
}

unsafe extern "system" fn enum_proc(hwnd: HWND, _l: LPARAM) -> windows::core::BOOL {
    if !win::qualifies(hwnd) || released(hwnd.0 as isize) {
        return true.into();
    }
    let Some(exe) = win::exe_path_of(hwnd) else {
        crate::log(&format!("apply: sem exe {:p} cls={}", hwnd.0, win::class_name(hwnd)));
        return true.into();
    };
    // janela ancorada pelo usuário: vale a ligação dela, seja qual for o título agora
    let is_pinned = TRACKED.lock().unwrap().get(&(hwnd.0 as isize)).is_some_and(|tr| tr.pinned);
    let pinned = if is_pinned { rule_of(hwnd) } else { None }
        .map(|r| (crate::config::rule_key(&r), rule_log_label(&r)));
    if let Some((key, label)) = pinned.or_else(|| resolve_rule(hwnd, &exe)) {
        crate::log(&format!("apply: casa regra {label}: {exe} hwnd={:p}", hwnd.0));
        track(hwnd, key);
        anchor_window(hwnd);
        // janela existente também entra no regime de estabilização
        schedule(hwnd.0 as isize, TimerKind::Reanchor, 500);
    }
    true.into()
}

// --- utilitários de diagnóstico/ação sobre janelas ---------------------------

/// Filtro fraco para janelas em desktops não-ativos (cloaked): só exige raiz.
fn is_root_window(hwnd: HWND) -> bool {
    crate::win::is_window(hwnd)
        && unsafe { windows::Win32::UI::WindowsAndMessaging::GetAncestor(hwnd, windows::Win32::UI::WindowsAndMessaging::GA_ROOT) } == hwnd
}

/// Move todas as janelas vivas que casam com `exe` para o desktop `index` (1-based).
pub fn move_windows_of(exe: &str, index: usize) {
    let Some(vd) = vd() else { return };
    let Some(target) = vd.resolve_desktop(None, Some(index)) else { return };
    // guarda alvo para o callback via static
    *MOVE_TARGET.lock().unwrap() = (exe.to_string(), target);
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(move_enum_proc), LPARAM(0));
    }
}

static MOVE_TARGET: Mutex<(String, windows::core::GUID)> =
    Mutex::new((String::new(), windows::core::GUID::from_values(0, 0, 0, [0; 8])));

unsafe extern "system" fn move_enum_proc(hwnd: HWND, _l: LPARAM) -> windows::core::BOOL { unsafe {
    let (exe, target) = MOVE_TARGET.lock().unwrap().clone();
    if exe.is_empty() {
        return true.into();
    }
    let Some(path) = crate::win::exe_path_of(hwnd) else { return true.into() };
    let matches = crate::config::Rule {
        match_: exe.clone(),
        desktop: None,
        desktop_name: None,
        title: None,
        monitor: None,
        x: 0,
        y: 0,
        w: 0,
        h: 0,
        maximized: false,
        enabled: true,
        elevated: false,
    }
    .matches_exe(&path);
    if matches && is_root_window(hwnd) {
        let id = vd().and_then(|v| v.window_desktop_id(hwnd));
        crate::log(&format!("movewin {exe}: hwnd={:p} desktop atual={id:?}", hwnd.0));
        crate::vdworker::send(crate::vdworker::Job::MoveWindow(
            crate::vdworker::SendHwnd(hwnd),
            target,
            "movewin",
        ));
        // ativa a janela (como um clique do usuário) para o FOCUS acionar a trava
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
    }
    true.into()
}}

/// Registra no log o desktop atual de todas as janelas de `exe`.
pub fn log_windows_of(exe: &str) {
    let list = crate::vdworker::DESKTOP_CACHE.lock().unwrap().clone();
    // alvo definido ANTES da enumeração (o callback lê o static)
    *CHECK_TARGET.lock().unwrap() = (exe.to_string(), list);
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(check_enum_proc), LPARAM(0));
    }
}

static CHECK_TARGET: Mutex<(String, Vec<crate::vd::DesktopInfo>)> =
    Mutex::new((String::new(), Vec::new()));

unsafe extern "system" fn check_enum_proc(hwnd: HWND, _l: LPARAM) -> windows::core::BOOL {
    let (exe, list) = CHECK_TARGET.lock().unwrap().clone();
    if exe.is_empty() {
        return true.into();
    }
    let Some(path) = crate::win::exe_path_of(hwnd) else { return true.into() };
    let m = crate::config::Rule {
        match_: exe.clone(),
        desktop: None,
        desktop_name: None,
        title: None,
        monitor: None,
        x: 0,
        y: 0,
        w: 0,
        h: 0,
        maximized: false,
        enabled: true,
        elevated: false,
    }
    .matches_exe(&path);
    if m && is_root_window(hwnd) {
        let id = vd().and_then(|v| v.window_desktop_id(hwnd));
        let nome = list
            .iter()
            .find(|d| Some(d.id) == id)
            .map(|d| format!("desktop {} ({})", d.index + 1, if d.name.is_empty() { "?" } else { &d.name }))
            .unwrap_or_else(|| format!("{id:?}"));
        crate::log(&format!("checkwin {exe}: hwnd={:p} em {nome}", hwnd.0));
    }
    true.into()
}

// --- captura ----------------------------------------------------------------

/// Janela que a captura pode usar: um app de verdade e que não seja do próprio
/// Ancora (menu, dialog de regras, editor).
fn is_capture_candidate(qualifies: bool, window_pid: u32, own_pid: u32) -> bool {
    qualifies && window_pid != 0 && window_pid != own_pid
}

/// Regra pronta a partir da geometria de uma janela: posição relativa à origem
/// do monitor, tamanho atual, desktop atual. Maximizada = monitor inteiro.
fn rule_from_window(
    exe: &str,
    device: &str,
    mon: RECT,
    win: RECT,
    zoomed: bool,
    desktop: Option<(usize, String)>,
) -> Rule {
    let mut rule = Rule::new_default();
    rule.match_ = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_string();
    rule.monitor = Some(device.to_string());
    rule.maximized = zoomed;
    if zoomed {
        rule.x = 0;
        rule.y = 0;
        rule.w = mon.right - mon.left;
        rule.h = mon.bottom - mon.top;
    } else {
        rule.x = win.left - mon.left;
        rule.y = win.top - mon.top;
        rule.w = win.right - win.left;
        rule.h = win.bottom - win.top;
    }
    match desktop {
        Some((idx, name)) => {
            rule.desktop = Some(idx);
            rule.desktop_name = if name.is_empty() { None } else { Some(name) };
        }
        None => {
            rule.desktop = None;
            rule.desktop_name = None;
        }
    }
    rule
}

/// Última janela de app que esteve em primeiro plano (0 = nenhuma ainda).
static LAST_APP: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn capture_candidate(hwnd: HWND) -> bool {
    // a captura só vale para janela que está na tela (não em outro desktop virtual)
    is_capture_candidate(
        win::qualifies(hwnd) && win::cloak_state(hwnd) == 0,
        win::pid_of(hwnd),
        win::current_process_id(),
    )
}

/// Chamado a cada troca de janela em primeiro plano: lembra o último app do usuário.
fn note_foreground(hwnd: HWND) {
    if capture_candidate(hwnd) {
        LAST_APP.store(hwnd.0 as isize, Ordering::Relaxed);
    }
}

unsafe extern "system" fn first_app_enum_proc(hwnd: HWND, l: LPARAM) -> windows::core::BOOL {
    if capture_candidate(hwnd) && !win::is_topmost(hwnd) {
        unsafe { *(l.0 as *mut isize) = hwnd.0 as isize };
        return false.into();
    }
    true.into()
}

/// Janela que a captura usa. Não pode ser "a janela em primeiro plano agora":
/// quando o usuário clica na bandeja, o primeiro plano já é a barra de tarefas
/// ou o próprio menu do Ancora. Por isso vale o último app que esteve em
/// primeiro plano; sem registro (serviço recém-iniciado), o app mais à frente.
fn capture_target() -> Option<HWND> {
    let last = HWND(LAST_APP.load(Ordering::Relaxed) as *mut _);
    if !last.is_invalid() && capture_candidate(last) {
        return Some(last);
    }
    let mut found: isize = 0;
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(first_app_enum_proc),
            LPARAM(&mut found as *mut isize as isize),
        );
    }
    if found != 0 { Some(HWND(found as *mut _)) } else { None }
}

/// De onde veio o pedido de ancorar/soltar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    /// Atalho de teclado: o usuário está com a janela ativa na frente.
    Hotkey,
    /// Clique na bandeja, menu ou CLI: o primeiro plano já não é a janela dele.
    Tray,
}

/// Janela alvo. Pelo teclado é a janela ativa NAQUELE instante; a "última janela
/// que esteve em primeiro plano" só serve de reserva (e é a regra para a bandeja,
/// onde o clique já tirou o primeiro plano do app do usuário).
fn pick_target(source: Source, foreground: Option<isize>, last_app: Option<isize>) -> Option<isize> {
    match source {
        Source::Hotkey => foreground.or(last_app),
        Source::Tray => last_app,
    }
}

/// O que o clique no ícone faz com a janela em uso.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Toggle {
    Anchor,
    Release,
}

/// Janela ancorada (tem regra e não foi solta) -> solta. Janela solta ou sem
/// regra -> ancora onde está.
fn toggle_action(has_rule: bool, released: bool) -> Toggle {
    if has_rule && !released { Toggle::Release } else { Toggle::Anchor }
}

/// O que se guarda de uma regra apagada ao soltar: (título, permissão de launch).
type ReleasedRule = (Option<String>, bool);

/// Janelas soltas pelo usuário (clique no ícone ou atalho). Soltar APAGA a regra
/// da janela: ancorada = tem regra, solta = não tem. Guardamos, por janela, o
/// título e a permissão de launch que a regra tinha, para devolvê-los se a mesma
/// janela for ancorada de novo; e a janela fica fora do rastreio enquanto viver,
/// para não cair na regra geral do programa logo depois de ser solta.
static RELEASED: LazyLock<Mutex<HashMap<isize, ReleasedRule>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn released(h: isize) -> bool {
    RELEASED.lock().unwrap().contains_key(&h)
}

/// Clique no ícone ou atalho: solta a janela se ela está ancorada (a regra é
/// apagada); ancora na posição atual se está solta ou ainda não tem regra.
pub fn toggle_anchor(source: Source) -> String {
    let foreground = Some(win::foreground_window()).filter(|h| capture_candidate(*h)).map(|h| h.0 as isize);
    let last_app = capture_target().map(|h| h.0 as isize);
    let Some(target) = pick_target(source, foreground, last_app) else {
        crate::log(&format!("alternar ({source:?}): nenhuma janela de app"));
        return "No application window in use.".into();
    };
    let hwnd = HWND(target as *mut _);
    // no log vai o programa, nunca o título: título de janela pode trazer nome de
    // documento, de página ou de pessoa
    let exe_name = win::exe_path_of(hwnd)
        .map(|p| p.rsplit(['\\', '/']).next().unwrap_or("").to_string())
        .unwrap_or_default();
    crate::log(&format!("alternar ({source:?}): janela {:p} {exe_name}", hwnd.0));
    let Some(exe) = win::exe_path_of(hwnd) else {
        return "Could not identify the window's executable.".into();
    };
    let h = hwnd.0 as isize;
    let window_title = win::window_title(hwnd);
    let current = {
        let bound = bound_key(h);
        let rules = RULES.lock().unwrap();
        current_rule(&rules, bound.as_deref(), &exe, &window_title)
    };
    match toggle_action(current.is_some(), released(h)) {
        Toggle::Release => {
            let Some(rule) = current else {
                return "No application window in use.".into();
            };
            let name = rule_label(&rule);
            let log_name = rule_log_label(&rule);
            {
                let mut rules = RULES.lock().unwrap();
                crate::config::remove_rule(&mut rules, &crate::config::rule_key(&rule));
            }
            RELEASED.lock().unwrap().insert(h, (rule.title.clone(), rule.elevated));
            untrack(hwnd);
            if let Err(e) = crate::config::save_from_static() {
                crate::log(&format!("solta {:p}: {log_name} — regra apagada só em memória: {e}", hwnd.0));
                return format!("Released: {name}, but the config was not saved: {e}");
            }
            crate::log(&format!("solta {:p}: {log_name} (regra apagada)", hwnd.0));
            crate::voz::say(crate::voz::Fala::Desancora);
            crate::flash::flash(hwnd, crate::flash::Kind::Release);
            crate::gui::rules_changed();
            format!("Released: {name}. Its rule was removed.")
        }
        Toggle::Anchor => {
            // a regra guarda SEMPRE o título da janela: sem ele, valeria para todas as
            // janelas do programa. Reancorar a mesma janela devolve o nome e a
            // permissão de launch que a regra dela tinha.
            let remembered = RELEASED.lock().unwrap().get(&h).cloned();
            let (old_title, elevated) =
                remembered.or_else(|| current.map(|r| (r.title, r.elevated))).unwrap_or((None, false));
            capture_window(hwnd, anchor_title(old_title.as_deref(), &window_title), elevated)
        }
    }
}

/// "Re-anchor everything now": inclui as janelas que estavam soltas.
pub fn reanchor_everything() {
    RELEASED.lock().unwrap().clear();
    apply_all();
}

/// Cria uma regra a partir da janela do app em uso (tray → Capturar).
/// `with_title`: a regra vale só para janelas com este título (separa janelas do
/// mesmo programa); sem isso, é a regra geral do programa. Regra de mesma
/// identidade já existente é sobrescrita, sem perguntar.
pub fn capture_foreground(with_title: bool) -> String {
    let Some(hwnd) = capture_target() else {
        crate::log("captura: nenhuma janela de app encontrada");
        return "No application window to capture.".into();
    };
    let title = if with_title {
        let frag = crate::config::title_fragment(&win::window_title(hwnd));
        if frag.is_empty() {
            return "The window has no title to identify it by.".into();
        }
        Some(frag)
    } else {
        None
    };
    capture_window(hwnd, title, false)
}

/// Grava a regra da janela na posição em que ela está e passa a travá-la ali.
fn capture_window(hwnd: HWND, title: Option<String>, elevated: bool) -> String {
    let Some(exe) = win::exe_path_of(hwnd) else {
        crate::log(&format!("captura: sem exe para {:p}", hwnd.0));
        return "Could not identify the window's executable.".into();
    };
    let zoomed = win::is_zoomed(hwnd);
    let Some(mon) = win::monitor_of(hwnd) else {
        return "Could not identify the window's monitor.".into();
    };
    let rect = win::get_window_rect(hwnd).unwrap_or_default();

    // desktop da janela via manager documentado + cache da worker (sem COM interno na UI)
    let desktop = vd().and_then(|vd| {
        let id = vd.window_desktop_id(hwnd)?;
        let list = crate::vdworker::DESKTOP_CACHE.lock().unwrap().clone();
        list.iter().find(|d| d.id == id).map(|d| (d.index + 1, d.name.clone()))
    });

    let mut rule = rule_from_window(&exe, &mon.device, mon.rect, rect, zoomed, desktop);
    rule.title = title;
    rule.elevated = elevated;
    let name = rule_label(&rule);
    let log_name = rule_log_label(&rule);
    let key = crate::config::rule_key(&rule);
    let resumo = format!(
        "{}x{} at {},{} ({}){}",
        rule.w,
        rule.h,
        rule.x,
        rule.y,
        mon.device,
        match (&rule.desktop_name, rule.desktop) {
            (Some(n), _) => format!(", desktop {n}"),
            (None, Some(i)) => format!(", desktop {i}"),
            (None, None) => String::new(),
        }
    );
    {
        let mut rules = RULES.lock().unwrap();
        // sobrescrever a posição não tira a permissão de launch que a regra já tinha
        rule.elevated |= rules.iter().any(|r| crate::config::rule_key(r) == key && r.elevated);
        crate::config::upsert_captured(&mut rules, rule);
    }
    // a âncora é desta janela: fica ligada a ela mesmo que o título mude (troca de aba)
    track_in(&mut TRACKED.lock().unwrap(), hwnd.0 as isize, key, true);
    if let Err(e) = crate::config::save_from_static() {
        crate::log(&format!("captura: regra de {log_name} NÃO foi gravada: {e}"));
        return format!("Rule for {name} created, but not saved to the config: {e}");
    }
    crate::log(&format!("captura: regra criada — {log_name}: {resumo}"));
    RELEASED.lock().unwrap().remove(&(hwnd.0 as isize));
    crate::voz::say(crate::voz::Fala::Ancora);
    crate::flash::flash(hwnd, crate::flash::Kind::Anchor);
    crate::gui::rules_changed();
    // a regra passa a valer já, sem precisar reabrir o app
    apply_all();
    format!("Anchored — {name}: {resumo}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn maximized_windows_are_only_organized_when_enabled() {
        assert!(!can_organize_geometry(false, true, false));
        assert!(can_organize_geometry(false, true, true));
        assert!(can_organize_geometry(false, false, false));
        assert!(!can_organize_geometry(true, false, true));
    }

    #[test]
    fn preserves_captured_position_with_edge_beyond_monitor() {
        let monitor = RECT { left: 0, top: 0, right: 3840, bottom: 2160 };
        let rule = Rule { x: 51, y: 1081, w: 1906, h: 1090, ..Rule::new_default() };
        let rect = rect_on_monitor(monitor, &rule);
        assert_eq!((rect.left, rect.top, rect.right, rect.bottom), (51, 1081, 1957, 2171));
    }

    #[test]
    fn brings_fully_offscreen_position_back_to_monitor() {
        let monitor = RECT { left: 0, top: 0, right: 3840, bottom: 2160 };
        let rule = Rule { x: 51, y: 3000, w: 1906, h: 1090, ..Rule::new_default() };
        assert_eq!(rect_on_monitor(monitor, &rule).top, 1070);
    }

    use super::*;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, PeekMessageW, HWND_MESSAGE, MSG, PM_REMOVE, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_TIMER,
    };

    fn rc(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn captura_ignora_janelas_do_proprio_ancora() {
        assert!(is_capture_candidate(true, 500, 100));
        assert!(!is_capture_candidate(true, 100, 100)); // menu, dialog, editor
        assert!(!is_capture_candidate(false, 500, 100)); // taskbar, janela oculta
        assert!(!is_capture_candidate(true, 0, 100));
    }

    #[test]
    fn regra_capturada_guarda_posicao_relativa_ao_monitor() {
        let r = rule_from_window(
            r"C:\Apps\Editor\editor.exe",
            r"\\.\DISPLAY2",
            rc(1920, 0, 3840, 1080),
            rc(2100, 300, 2900, 900),
            false,
            Some((2, "Trabalho".into())),
        );
        assert_eq!(r.match_, "editor.exe");
        assert_eq!((r.x, r.y, r.w, r.h), (180, 300, 800, 600));
        assert_eq!(r.monitor.as_deref(), Some(r"\\.\DISPLAY2"));
        assert_eq!((r.desktop, r.desktop_name.as_deref()), (Some(2), Some("Trabalho")));
        assert!(r.enabled && !r.maximized);
    }

    #[test]
    fn regra_capturada_de_janela_maximizada_ocupa_o_monitor() {
        let r = rule_from_window(
            "app.exe",
            "M",
            rc(1920, 0, 3840, 1080),
            rc(1912, -8, 3848, 1088),
            true,
            None,
        );
        assert!(r.maximized);
        assert_eq!((r.x, r.y, r.w, r.h), (0, 0, 1920, 1080));
        assert_eq!(r.desktop, None);
    }

    #[test]
    fn dentro_do_cooldown_diz_quanto_falta_para_restaurar() {
        assert_eq!(cooldown_remaining(10_100, 10_000), Some(500));
        assert_eq!(cooldown_remaining(10_599, 10_000), Some(1));
    }

    #[test]
    fn fora_do_cooldown_pode_restaurar_ja() {
        assert_eq!(cooldown_remaining(10_600, 10_000), None);
        assert_eq!(cooldown_remaining(99_000, 0), None); // nunca restaurada
    }

    #[test]
    fn atalho_age_na_janela_ativa_e_nao_na_ultima_lembrada() {
        assert_eq!(pick_target(Source::Hotkey, Some(10), Some(20)), Some(10));
    }

    #[test]
    fn atalho_sem_janela_ativa_valida_usa_a_ultima_lembrada() {
        assert_eq!(pick_target(Source::Hotkey, None, Some(20)), Some(20));
        assert_eq!(pick_target(Source::Hotkey, None, None), None);
    }

    #[test]
    fn clique_na_bandeja_usa_a_ultima_janela_lembrada() {
        // no clique o primeiro plano é a barra de tarefas ou o menu do próprio Ancora
        assert_eq!(pick_target(Source::Tray, Some(10), Some(20)), Some(20));
    }

    #[test]
    fn clique_solta_a_janela_ancorada() {
        assert_eq!(toggle_action(true, false), Toggle::Release);
    }

    #[test]
    fn clique_ancora_a_janela_solta_ou_sem_regra() {
        assert_eq!(toggle_action(true, true), Toggle::Anchor);
        assert_eq!(toggle_action(false, false), Toggle::Anchor);
        assert_eq!(toggle_action(false, true), Toggle::Anchor);
    }

    fn titled(m: &str, t: &str) -> Rule {
        Rule { match_: m.into(), title: Some(t.into()), ..Rule::new_default() }
    }

    fn tr(key: &str, pinned: bool) -> Track {
        Track { rule_key: key.into(), asserts: 0, pinned }
    }

    #[test]
    fn ancorar_grava_sempre_o_titulo_da_janela() {
        assert_eq!(
            anchor_title(None, "Gmail - Pessoal \u{2014} Microsoft Edge").as_deref(),
            Some("Gmail - Pessoal")
        );
        assert_eq!(anchor_title(None, "Calculadora").as_deref(), Some("Calculadora"));
    }

    #[test]
    fn ancorar_de_novo_mantem_o_nome_que_ainda_esta_no_titulo() {
        // janela nomeada no navegador: o nome fica no título em qualquer aba
        assert_eq!(
            anchor_title(Some("Trabalho"), "trabalho - YouTube \u{2014} Microsoft Edge").as_deref(),
            Some("Trabalho")
        );
        // o nome antigo saiu do título (outra aba): vale o título de agora
        assert_eq!(
            anchor_title(Some("Gmail"), "YouTube \u{2014} Microsoft Edge").as_deref(),
            Some("YouTube")
        );
    }

    #[test]
    fn janela_sem_titulo_ancora_sem_titulo() {
        assert_eq!(anchor_title(None, "   "), None);
        assert_eq!(anchor_title(Some(" "), ""), None);
    }

    #[test]
    fn janela_ancorada_continua_com_a_regra_ao_trocar_de_aba() {
        let gmail = titled("msedge.exe", "Gmail");
        let rules = vec![gmail.clone()];
        let key = crate::config::rule_key(&gmail);
        // a aba ativa agora é outra: o título não casa mais, a ligação da janela sim
        let found = current_rule(&rules, Some(&key), r"C:\x\msedge.exe", "YouTube \u{2014} Microsoft Edge");
        assert_eq!(found.and_then(|r| r.title).as_deref(), Some("Gmail"));
        // janela sem ligação: só o título decide
        assert!(current_rule(&rules, None, r"C:\x\msedge.exe", "YouTube \u{2014} Microsoft Edge").is_none());
        // ligação com regra que já foi apagada: volta a valer o título
        let other = current_rule(&rules, Some("msedge.exe\u{1f}sumiu"), r"C:\x\msedge.exe", "Gmail - Caixa");
        assert_eq!(other.and_then(|r| r.title).as_deref(), Some("Gmail"));
    }

    #[test]
    fn regras_seguradas_por_outras_janelas_vivas() {
        let mut map = HashMap::new();
        map.insert(1, tr("a", true));
        map.insert(2, tr("b", false));
        map.insert(3, tr("c", true));
        let mut held = held_keys(&map, 1, |h| h != 3);
        held.sort();
        // a própria janela (1) e a que já morreu (3) não seguram regra nenhuma
        assert_eq!(held, vec!["b".to_string()]);
    }

    #[test]
    fn janela_ancorada_pelo_usuario_nao_troca_de_regra_sozinha() {
        let mut map = HashMap::new();
        track_in(&mut map, 7, "gmail".into(), true);
        // reancorar tudo / janela reaparece: o casamento por título não desfaz a âncora
        track_in(&mut map, 7, "geral".into(), false);
        assert_eq!(map[&7].rule_key, "gmail");
        assert!(map[&7].pinned);
        // o usuário ancora a mesma janela de novo: aí sim troca
        track_in(&mut map, 7, "agenda".into(), true);
        assert_eq!(map[&7].rule_key, "agenda");
    }

    #[test]
    fn titulo_que_chega_depois_so_muda_a_regra_de_janela_nao_ancorada_a_mao() {
        assert_eq!(retarget_key(&tr("geral", false), "gmail").as_deref(), Some("gmail"));
        assert_eq!(retarget_key(&tr("geral", false), "geral"), None);
        assert_eq!(retarget_key(&tr("gmail", true), "geral"), None);
    }

    #[test]
    fn nome_da_regra_no_log_nao_leva_o_titulo() {
        let label = rule_log_label(&titled("msedge.exe", "Extrato Fulano"));
        assert!(label.starts_with("msedge.exe"));
        assert!(!label.contains("Extrato") && !label.contains("Fulano"));
        assert_eq!(rule_log_label(&Rule { match_: "a.exe".into(), ..Rule::new_default() }), "a.exe");
    }

    #[test]
    fn timer_agendado_dispara_uma_unica_vez() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .expect("janela de mensagens para o teste");
            *MSGWND.lock().unwrap() = hwnd.0 as usize;
            schedule(0, TimerKind::Reanchor, 10);

            let start = std::time::Instant::now();
            let mut fired = 0;
            let mut msg = MSG::default();
            while start.elapsed() < std::time::Duration::from_millis(300) {
                while PeekMessageW(&mut msg, Some(hwnd), WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                    fired += 1;
                    on_timer(msg.wParam.0);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let _ = DestroyWindow(hwnd);
            assert_eq!(fired, 1, "um timer one-shot disparou {fired} vezes em 300 ms");
        }
    }
}
