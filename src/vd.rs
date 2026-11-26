//! Camada COM dos desktops virtuais do Windows.
//!
//! As interfaces internas (IVirtualDesktopManagerInternal, IApplicationViewCollection,
//! IVirtualDesktop) não são documentadas: o IID muda entre builds do Windows. Trabalhamos
//! com uma tabela de conjuntos de GUIDs por build, validada em runtime por probe
//! (QueryService + GetCount). Layout de vtable "Win11 22H2..25H2" conforme
//! MScholtes/VirtualDesktop v1.21. Todas as chamadas COM devem ocorrer na thread de UI
//! (mesma do CoInitializeEx).
//!
//! Vtables acessadas por índice de slot (IUnknown = 0,1,2) para não depender de
//! estruturas geradas.

use core::ffi::c_void;
use core::ptr::null_mut;

use windows::core::{GUID, HRESULT, Interface, Result, Error};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IServiceProvider, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::IVirtualDesktopManager;

// Leitura de HSTRING alocado pelo callee (API de combase não exposta pelo crate).
#[link(name = "combase", kind = "raw-dylib")]
unsafe extern "system" {
    fn WindowsGetStringRawBuffer(hstring: *const c_void, plen: *mut u32) -> *const u16;
    fn WindowsDeleteString(hstring: *const c_void) -> i32;
    fn WindowsCreateString(src: *const u16, len: u32, out: *mut *mut c_void) -> i32;
}

/// Cria HSTRING nativo (handle) a partir de &str; deve ser liberado com WindowsDeleteString.
unsafe fn hstring_new(s: &str) -> *mut c_void {
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut out: *mut c_void = null_mut();
    unsafe {
        if WindowsCreateString(wide.as_ptr(), wide.len() as u32, &mut out) != 0 {
            null_mut()
        } else {
            out
        }
    }
}

/// Converte HSTRING cru (propriedade transferida) em String; libera o handle.
unsafe fn hstring_to_string(hs: *mut c_void) -> String {
    unsafe {
        if hs.is_null() {
            return String::new();
        }
        let mut len: u32 = 0;
        let buf = WindowsGetStringRawBuffer(hs, &mut len);
        let s = if buf.is_null() {
            String::new()
        } else {
            String::from_utf16_lossy(std::slice::from_raw_parts(buf, len as usize))
        };
        WindowsDeleteString(hs);
        s
    }
}

// ---------------------------------------------------------------------------
// GUIDs (CLSID estáveis entre builds; IIDs variam — ver GUID_SETS)
// ---------------------------------------------------------------------------

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID {
    GUID { data1: d1, data2: d2, data3: d3, data4: d4 }
}

/// CLSID do ImmersiveShell (IServiceProvider raiz do shell).
const CLSID_IMMERSIVE_SHELL: GUID =
    guid(0xC2F03A33, 0x21F5, 0x47FA, [0xB4, 0xBB, 0x15, 0x63, 0x62, 0xA2, 0xF2, 0x39]);
/// CLSID do serviço VirtualDesktopManagerInternal.
const CLSID_VD_MGR_INTERNAL: GUID =
    guid(0xC5E0CDCA, 0x7B6E, 0x41B2, [0x9F, 0xC4, 0xD9, 0x39, 0x75, 0xCC, 0x46, 0x7B]);
/// CLSID do IVirtualDesktopManager (API documentada — leitura barata).
const CLSID_VD_MANAGER: GUID =
    guid(0xAA509086, 0x5CA9, 0x4C25, [0x8F, 0x95, 0x58, 0x9D, 0x3C, 0x07, 0xB4, 0x8A]);

/// GUIDs sintéticos que significam "em todos os desktops" (janela/app fixado).
pub const DESKTOP_ID_ALL_WINDOWS: GUID =
    guid(0xC2DDEA68, 0x66F2, 0x4CF9, [0x82, 0x64, 0x1B, 0xFD, 0x00, 0xFB, 0xBB, 0xAC]);
pub const DESKTOP_ID_ALL_APPS: GUID =
    guid(0xBB64D5B7, 0x4DE3, 0x4AB2, [0xA8, 0x7C, 0xDB, 0x76, 0x01, 0xAE, 0xA7, 0xDC]);

/// Conjunto de IIDs de um build do Windows. A ordem na lista é a ordem do probe.
/// Slots usados deste layout (referência VirtualDesktop11-24H2.cs):
/// IVDMInternal: GetCount=3, MoveViewToDesktop=4, GetDesktops=7.
/// IVirtualDesktop: GetId=4, GetName=5 (IUnknown na 24H2+, sem IInspectable).
struct GuidSet {
    name: &'static str,
    /// IVirtualDesktopManagerInternal (Win11, vtable "22H2..25H2")
    internal: GUID,
    /// IVirtualDesktop (IInspectable: +3 slots antes dos métodos próprios)
    desktop: GUID,
    /// IApplicationViewCollection
    views: GUID,
}

#[rustfmt::skip]
const GUID_SETS: &[GuidSet] = &[
    // Windows 11 22H2 / 23H2 / 24H2 / 25H2 (22000+ usa esta a partir de 22621; 24H2/25H2 mantêm os mesmos IIDs)
    GuidSet {
        name: "win11-22h2..25h2",
        internal: guid(0x53F5CA0B, 0x158F, 0x4124, [0x90, 0x0C, 0x05, 0x71, 0x58, 0x06, 0x0B, 0x27]),
        desktop:  guid(0x3F07F4BE, 0xB107, 0x441A, [0xAF, 0x0F, 0x39, 0xD8, 0x25, 0x29, 0x07, 0x2C]),
        views:    guid(0x1841C6D7, 0x4F9D, 0x42C0, [0xAF, 0x41, 0x87, 0x47, 0x53, 0x8F, 0x10, 0xE5]),
    },
    // Windows 11 21H2 (build 22000): IVDMInternal com vtable antiga (sem MoveDesktop).
    // GetCount é o slot 3 em todas as variantes, então o probe é seguro.
    GuidSet {
        name: "win11-21h2",
        internal: guid(0xA3175F2D, 0x239C, 0x4BD2, [0x8A, 0x21, 0x38, 0x30, 0xC3, 0x97, 0x9B, 0x88]),
        desktop:  guid(0x3F07F4BE, 0xB107, 0x441A, [0xAF, 0x0F, 0x39, 0xD8, 0x25, 0x29, 0x07, 0x2C]),
        views:    guid(0x1841C6D7, 0x4F9D, 0x42C0, [0xAF, 0x41, 0x87, 0x47, 0x53, 0x8F, 0x10, 0xE5]),
    },
];

// ---------------------------------------------------------------------------
// Wrappers COM de baixo nível (chamada por slot de vtable)
// ---------------------------------------------------------------------------

/// RAII mínimo para ponteiro COM cru (Release no slot 2).
struct ComPtr(*mut c_void);
impl ComPtr {
    fn ptr(&self) -> *mut c_void {
        self.0
    }
}
impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { release(self.0) };
        }
    }
}

/// Lê o ponteiro de função do slot N da vtable do objeto COM.
/// Duas etapas: deref do objeto -> ptr da vtable; depois índice na vtable.
unsafe fn slot(ptr: *mut c_void, n: usize) -> *mut c_void {
    unsafe {
        let vtbl = *(ptr as *mut *mut c_void) as *mut *mut c_void;
        *vtbl.add(n)
    }
}

unsafe fn release(ptr: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = core::mem::transmute(slot(ptr, 2));
        f(ptr);
    }
}

unsafe fn query_service(
    provider: *mut c_void,
    service: &GUID,
    iid: &GUID,
) -> windows::core::Result<*mut c_void> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *const GUID, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(slot(provider, 3)); // IServiceProvider::QueryService
        let mut out: *mut c_void = null_mut();
        f(provider, service, iid, &mut out).ok()?;
        Ok(out)
    }
}

/// IVirtualDesktopManagerInternal::GetCount — slot 3 em todas as variantes.
unsafe fn internal_get_count(ptr: *mut c_void) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT =
            core::mem::transmute(slot(ptr, 3));
        let mut n: i32 = 0;
        f(ptr, &mut n)
    }
}

/// Slots da IVirtualDesktopManagerInternal — layout 24H2/25H2 (referência
/// VirtualDesktop11-24H2.cs: GetCount=3, MoveViewToDesktop=4, GetDesktops=7,
/// SwitchDesktop=9, CreateDesktop=11, RemoveDesktop=13, SetDesktopName=16).
const VDMI_GET_DESKTOPS: usize = 7;
const VDMI_MOVE_VIEW_TO_DESKTOP: usize = 4;
const VDMI_SWITCH_DESKTOP: usize = 9;
const VDMI_CREATE_DESKTOP: usize = 11;
const VDMI_REMOVE_DESKTOP: usize = 13;
const VDMI_SET_DESKTOP_NAME: usize = 16;

unsafe fn internal_create_desktop(ptr: *mut c_void) -> windows::core::Result<*mut c_void> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, VDMI_CREATE_DESKTOP));
        let mut out: *mut c_void = null_mut();
        f(ptr, &mut out).ok()?;
        Ok(out)
    }
}

unsafe fn internal_remove_desktop(ptr: *mut c_void, desktop: *mut c_void, fallback: *mut c_void) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, VDMI_REMOVE_DESKTOP));
        f(ptr, desktop, fallback)
    }
}

unsafe fn internal_set_desktop_name(ptr: *mut c_void, desktop: *mut c_void, name: *mut c_void) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, VDMI_SET_DESKTOP_NAME));
        f(ptr, desktop, name)
    }
}

unsafe fn internal_get_desktops(ptr: *mut c_void) -> windows::core::Result<*mut c_void> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, VDMI_GET_DESKTOPS));
        let mut out: *mut c_void = null_mut();
        f(ptr, &mut out).ok()?;
        Ok(out)
    }
}

unsafe fn internal_move_view_to_desktop(ptr: *mut c_void, view: *mut c_void, desktop: *mut c_void) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, VDMI_MOVE_VIEW_TO_DESKTOP));
        f(ptr, view, desktop)
    }
}

/// IVirtualDesktop — layout 24H2/25H2 (IUnknown, sem IInspectable):
/// IsViewVisible(3), GetId(4), GetName(5), GetWallpaperPath(6), IsRemote(7).
const VD_GET_ID_SLOT: usize = 4;
const VD_GET_NAME_SLOT: usize = 5;

unsafe fn vd_get_id(ptr: *mut c_void) -> windows::core::Result<GUID> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT =
            core::mem::transmute(slot(ptr, VD_GET_ID_SLOT));
        let mut id = guid_zeroed();
        f(ptr, &mut id).ok()?;
        Ok(id)
    }
}

unsafe fn vd_get_name(ptr: *mut c_void) -> windows::core::Result<String> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, VD_GET_NAME_SLOT));
        let mut hs: *mut c_void = null_mut();
        f(ptr, &mut hs).ok()?;
        Ok(hstring_to_string(hs))
    }
}

/// IObjectArray: GetCount = 3, GetAt = 4.
unsafe fn objarray_get_count(ptr: *mut c_void) -> windows::core::Result<i32> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT =
            core::mem::transmute(slot(ptr, 3));
        let mut n: i32 = 0;
        f(ptr, &mut n).ok()?;
        Ok(n)
    }
}

unsafe fn objarray_get_at(ptr: *mut c_void, index: i32, iid: &GUID) -> windows::core::Result<*mut c_void> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, i32, *const GUID, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, 4));
        let mut out: *mut c_void = null_mut();
        f(ptr, index, iid, &mut out).ok()?;
        Ok(out)
    }
}

/// IApplicationViewCollection::GetViewForHwnd — slot 6.
/// ATENÇÃO: NÃO recebe riid — a assinatura nativa é (this, hwnd, out view).
unsafe fn views_get_view_for_hwnd(ptr: *mut c_void, hwnd: HWND) -> windows::core::Result<*mut c_void> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(slot(ptr, 6));
        let mut out: *mut c_void = null_mut();
        f(ptr, hwnd.0, &mut out).ok()?;
        Ok(out)
    }
}

/// IVirtualDesktopManager (documentada): GetWindowDesktopId = slot 4.
unsafe fn mgr_get_window_desktop(ptr: *mut c_void, hwnd: HWND) -> windows::core::Result<GUID> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut GUID) -> HRESULT =
            core::mem::transmute(slot(ptr, 4));
        let mut id = guid_zeroed();
        f(ptr, hwnd.0, &mut id).ok()?;
        Ok(id)
    }
}

// ---------------------------------------------------------------------------
// API pública
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct DesktopInfo {
    /// Índice 0-based na enumeração do sistema.
    pub index: usize,
    pub id: GUID,
    pub name: String,
}

pub struct Vd {
    _shell: ComPtr,
    internal: ComPtr,
    views: ComPtr,
    manager: ComPtr,
    set: &'static GuidSet,
}

// Acessado apenas na thread de UI (a única thread com bombeamento de mensagens).
unsafe impl Sync for Vd {}

impl Vd {
    /// Inicializa COM do shell e faz o probe dos conjuntos de GUIDs.
    pub fn init() -> Result<Vd> {
        unsafe {
            // S_OK ou já inicializado (RPC_E_CHANGED_MODE etc.) — seguimos em ambos.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

            let clsctx = CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER;
            // CoCreateInstance<P1, T> já faz QI para T — pedimos a interface direta.
            let sp: IServiceProvider = CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, clsctx)?;
            let shell = ComPtr(sp.into_raw());
            let mgr: IVirtualDesktopManager = CoCreateInstance(&CLSID_VD_MANAGER, None, clsctx)?;
            let manager = ComPtr(mgr.into_raw());

            let mut first_err: Option<Error> = None;
            for set in GUID_SETS {
                let internal = match query_service(shell.ptr(), &CLSID_VD_MGR_INTERNAL, &set.internal) {
                    Ok(p) => ComPtr(p),
                    Err(e) => {
                        first_err.get_or_insert(e);
                        continue;
                    }
                };
                // Probe seguro: GetCount é o slot 3 em qualquer variante de vtable.
                match internal_get_count(internal.ptr()) {
                    hr if hr.is_ok() => {
                        let views = ComPtr(query_service(
                            shell.ptr(),
                            &set.views,
                            &set.views,
                        )?);
                        return Ok(Vd { _shell: shell, internal, views, manager, set });
                    }
                    hr => {
                        first_err.get_or_insert(Error::from_hresult(hr));
                    }
                }
            }
            Err(first_err.unwrap_or_else(|| Error::new(
                HRESULT(-2147467259), // E_FAIL
                "no virtual desktop GUID set worked on this build",
            )))
        }
    }

    pub fn set_name(&self) -> &'static str {
        self.set.name
    }

    /// Enumera os desktops virtuais (índice, GUID e nome).
    pub fn desktops(&self) -> Result<Vec<DesktopInfo>> {
        unsafe {
            let array = ComPtr(internal_get_desktops(self.internal.ptr())?);
            let count = objarray_get_count(array.ptr())?;
            let mut out = Vec::with_capacity(count.max(0) as usize);
            for i in 0..count {
                let d = match objarray_get_at(array.ptr(), i, &self.set.desktop) {
                    Ok(p) => ComPtr(p),
                    Err(_) => continue,
                };
                let id = vd_get_id(d.ptr()).unwrap_or_default();
                let name = vd_get_name(d.ptr()).unwrap_or_default();
                out.push(DesktopInfo { index: i as usize, id, name });
            }
            Ok(out)
        }
    }

    /// GUID do desktop atualmente visível (GetCurrentDesktop, slot 6).
    pub fn current_desktop_id(&self) -> Option<GUID> {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(slot(self.internal.ptr(), 6));
            let mut out: *mut c_void = null_mut();
            if f(self.internal.ptr(), &mut out).is_err() {
                return None;
            }
            let d = ComPtr(out);
            vd_get_id(d.ptr()).ok()
        }
    }

    /// Resolve uma regra para o GUID do desktop: nome tem prioridade, depois índice (1-based).
    /// Desktops inexistentes caem para o primeiro.
    pub fn resolve_desktop(&self, name: Option<&str>, index: Option<usize>) -> Option<GUID> {
        let list = self.desktops().ok()?;
        if list.is_empty() {
            return None;
        }
        if let Some(n) = name {
            let n = n.trim().to_lowercase();
            if !n.is_empty() {
                if let Some(d) = list.iter().find(|d| d.name.to_lowercase() == n) {
                    return Some(d.id);
                }
                // nome "Desktop N" gerado também é aceito
                if let Some(rest) = n.strip_prefix("desktop ")
                    && let Ok(i) = rest.trim().parse::<usize>()
                        && i >= 1 && i <= list.len() {
                            return Some(list[i - 1].id);
                        }
            }
        }
        if let Some(i) = index
            && i >= 1 && i <= list.len() {
                return Some(list[i - 1].id);
            }
        Some(list[0].id)
    }

    /// Desktop atual de uma janela (leitura barata, API documentada).
    /// None se não souber; Some(id) com id sintético se a janela está em todos os desktops.
    pub fn window_desktop_id(&self, hwnd: HWND) -> Option<GUID> {
        unsafe { mgr_get_window_desktop(self.manager.ptr(), hwnd).ok() }
    }

    /// Move a janela de outro processo para o desktop indicado.
    /// Exige processo elevado para janelas elevadas (UIPI).
    pub fn move_window_to_desktop(&self, hwnd: HWND, id: GUID) -> Result<()> {
        crate::log(&format!("move: inicio hwnd={:p} alvo={id:?}", hwnd.0));
        unsafe {
            let view = match views_get_view_for_hwnd(self.views.ptr(), hwnd) {
                Ok(v) => ComPtr(v),
                Err(e) => {
                    crate::log(&format!("move: GetViewForHwnd falhou: {e}"));
                    return Err(e);
                }
            };
            // Desktop alvo: busca o ponteiro IVirtualDesktop pelo GUID.
            let array = match internal_get_desktops(self.internal.ptr()) {
                Ok(a) => ComPtr(a),
                Err(e) => {
                    crate::log(&format!("move: GetDesktops falhou: {e}"));
                    return Err(e);
                }
            };
            let count = objarray_get_count(array.ptr())?;
            for i in 0..count {
                let d = match objarray_get_at(array.ptr(), i, &self.set.desktop) {
                    Ok(p) => ComPtr(p),
                    Err(_) => continue,
                };
                let did = vd_get_id(d.ptr()).unwrap_or_default();
                if did == id {
                    let hr = internal_move_view_to_desktop(self.internal.ptr(), view.ptr(), d.ptr());
                    if hr.is_err() {
                        crate::log(&format!("move: MoveViewToDesktop hr={:08x}", hr.0));
                    }
                    return hr.ok();
                }
            }
            crate::log(&format!("move: desktop {id:?} não está na lista de {count}"));
            Err(Error::new(
                HRESULT(-2147467259),
                "target desktop not found",
            ))
        }
    }

    /// Cria um novo desktop virtual (opcionalmente nomeado) e o devolve.
    pub fn create_desktop(&self, name: Option<&str>) -> Result<DesktopInfo> {
        unsafe {
            let d = ComPtr(internal_create_desktop(self.internal.ptr())?);
            let id = vd_get_id(d.ptr()).unwrap_or_default();
            if let Some(n) = name
                && !n.is_empty() {
                    let hs = hstring_new(n);
                    if !hs.is_null() {
                        let _ = internal_set_desktop_name(self.internal.ptr(), d.ptr(), hs);
                        WindowsDeleteString(hs);
                    }
                }
            let count = self.desktops().map(|l| l.len()).unwrap_or(1);
            Ok(DesktopInfo { index: count.saturating_sub(1), id, name: name.unwrap_or("").to_string() })
        }
    }

    /// Renomeia o desktop do índice (1-based).
    pub fn set_desktop_name(&self, index: usize, name: &str) -> Result<()> {
        unsafe {
            let target = self.desktops()?;
            let Some(d) = index.checked_sub(1).and_then(|i| target.get(i)) else {
                return Err(Error::new(HRESULT(-2147467259), "no desktop with that number"));
            };
            let array = ComPtr(internal_get_desktops(self.internal.ptr())?);
            for i in 0..objarray_get_count(array.ptr())? {
                let dd = ComPtr(objarray_get_at(array.ptr(), i, &self.set.desktop)?);
                if vd_get_id(dd.ptr())? == d.id {
                    let hs = hstring_new(name);
                    if hs.is_null() {
                        return Err(Error::new(HRESULT(-2147467259), "could not create the HSTRING"));
                    }
                    let hr = internal_set_desktop_name(self.internal.ptr(), dd.ptr(), hs);
                    WindowsDeleteString(hs);
                    return hr.ok();
                }
            }
            Err(Error::new(HRESULT(-2147467259), "desktop not found"))
        }
    }

    /// Remove o desktop do índice (1-based); fallback = desktop atual.
    pub fn remove_desktop(&self, index: usize) -> Result<()> {
        unsafe {
            let target = self.desktops()?;
            let Some(d) = index.checked_sub(1).and_then(|i| target.get(i)) else {
                return Err(Error::new(HRESULT(-2147467259), "no desktop with that number"));
            };
            let current = self.current_desktop_id();
            let fallback = match current {
                Some(c) if c != d.id => c,
                _ => target.first().map(|x| x.id).unwrap_or(d.id),
            };
            // resolve ponteiros reais dos dois desktops
            let array = ComPtr(internal_get_desktops(self.internal.ptr())?);
            // Os ComPtr ficam vivos até depois da chamada: guardar só o ponteiro
            // cru deixaria a referência cair no fim de cada volta do laço.
            let mut alvo: Option<ComPtr> = None;
            let mut reserva: Option<ComPtr> = None;
            for i in 0..objarray_get_count(array.ptr())? {
                let dd = ComPtr(objarray_get_at(array.ptr(), i, &self.set.desktop)?);
                let id = vd_get_id(dd.ptr())?;
                if id == d.id {
                    alvo = Some(dd);
                } else if id == fallback && reserva.is_none() {
                    reserva = Some(dd);
                }
                if alvo.is_some() && reserva.is_some() {
                    break;
                }
            }
            let Some(alvo) = alvo else {
                return Err(Error::new(HRESULT(-2147467259), "desktop not found"));
            };
            let pf = reserva.as_ref().map(|r| r.ptr()).unwrap_or(alvo.ptr());
            internal_remove_desktop(self.internal.ptr(), alvo.ptr(), pf).ok()
        }
    }

    /// Diagnóstico: valida o ponteiro IApplicationViewCollection com GetViews (slot 3).
    pub fn views_diag(&self) -> String {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(slot(self.views.ptr(), 3));
            let mut out: *mut c_void = null_mut();
            let hr = f(self.views.ptr(), &mut out);
            let _ = ComPtr(out);
            format!("views ptr={:p} GetViews hr={:08x}", self.views.ptr(), hr.0)
        }
    }

    /// Torna visível o desktop do índice (1-based).
    pub fn switch_desktop(&self, index: usize) -> Result<()> {
        unsafe {
            let list = self.desktops()?;
            let Some(d) = index.checked_sub(1).and_then(|i| list.get(i)) else {
                return Err(Error::new(HRESULT(-2147467259), "no desktop with that number"));
            };
            let array = ComPtr(internal_get_desktops(self.internal.ptr())?);
            for i in 0..objarray_get_count(array.ptr())? {
                let dd = ComPtr(objarray_get_at(array.ptr(), i, &self.set.desktop)?);
                if vd_get_id(dd.ptr())? == d.id {
                    let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                        core::mem::transmute(slot(self.internal.ptr(), VDMI_SWITCH_DESKTOP));
                    return f(self.internal.ptr(), dd.ptr()).ok();
                }
            }
            Err(Error::new(HRESULT(-2147467259), "desktop not found"))
        }
    }

    /// Janela está "em todos os desktops" (pinned)?
    pub fn is_pinned_id(id: GUID) -> bool {
        id == DESKTOP_ID_ALL_WINDOWS || id == DESKTOP_ID_ALL_APPS
    }
}

const fn guid_zeroed() -> GUID {
    guid(0, 0, 0, [0; 8])
}

#[allow(unused)]
fn _unused_zeroed() {
    let _ = guid_zeroed();
    let _ = null_mut::<c_void>();
}
