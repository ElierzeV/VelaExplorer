//! Ventana, pestañas y conexión con WebView2.
//!
//! Regla de este fichero: dentro de `app(|a| …)` solo se tocan datos. Las llamadas a Windows o a
//! WebView2 pueden procesar mensajes y volver a entrar aquí, así que siempre se hacen fuera.
use crate::{dibujo::*, red};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    os::windows::process::CommandExt,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use vela::{
    bloqueo::{self, Decision, Motor},
    datos::{self, Ajustes, Enlace, Sesion},
    direcciones as dir, paginas,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    core::{Error, Interface, HRESULT, Result, BOOL, HSTRING, PCSTR, PCWSTR, PWSTR, w},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, DataExchange::COPYDATASTRUCT, LibraryLoader::*, ProcessStatus::*, Threading::*},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

const CLASE: PCWSTR = w!("VelaVentana");
const WM_TAREA: u32 = WM_APP + 1;
const WM_LISTAS: u32 = WM_APP + 2;
const WM_ABRIR: usize = 0x56454C41;
const RELOJ: usize = 1;
/// Página vacía a la que van todos los marcos bloqueados. Con un 403, cada sitio de anuncios
/// conservaría un proceso propio; así comparten uno y la web recibe igualmente el evento `load`.
const MARCO_VACIO: PCWSTR = w!("Location: https://bloqueado.invalid/");
const DIA: u64 = 86_400;

struct Pestana {
    id: u32,
    url: String,
    titulo: String,
    privada: bool,
    ctrl: Option<ICoreWebView2Controller>,
    vista: Option<ICoreWebView2>,
    creando: bool,
    cargando: bool,
    atras: bool,
    adelante: bool,
    /// Dirección del documento principal, sin fragmento.
    principal: String,
    /// Última dirección corregida: evita bucles si la web insiste en la original.
    corregida: String,
    /// Dirección http original cuando se ha forzado https.
    original_http: Option<String>,
    bloqueados: u32,
    vista_en: Instant,
    clic_central: Option<Instant>,
    suspendida: bool,
    escrita: bool,
    audio: bool,
    descargas: u32,
    caidas: u8,
    icono: Option<Imagen>,
    /// Guion inyectado por cada host: identificador para poder quitarlo.
    guiones: HashMap<String, String>,
    cosmetica: HashMap<String, (bool, HashSet<String>)>,
    /// Id del grupo al que pertenece, o None si no está en ninguno.
    grupo: Option<u32>,
}

/// Un grupo de pestañas al estilo Chrome. `ancho_nombre` es el ancho medido del texto, en píxeles.
#[derive(Clone)]
struct Grupo {
    id: u32,
    nombre: String,
    color: u8,
    plegado: bool,
    ancho_nombre: i32,
}

impl Pestana {
    fn nueva(id: u32, url: &str, titulo: &str, privada: bool) -> Self {
        Pestana {
            id,
            url: url.into(),
            titulo: titulo.into(),
            privada,
            ctrl: None,
            vista: None,
            creando: false,
            cargando: false,
            atras: false,
            adelante: false,
            principal: String::new(),
            corregida: String::new(),
            original_http: None,
            bloqueados: 0,
            vista_en: Instant::now(),
            clic_central: None,
            suspendida: false,
            escrita: false,
            audio: false,
            descargas: 0,
            caidas: 0,
            icono: None,
            guiones: HashMap::new(),
            cosmetica: HashMap::new(),
            grupo: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zona {
    Nada,
    Pestana(usize),
    CerrarPestana(usize),
    Grupo(usize),
    Nueva,
    Atras,
    Adelante,
    Recargar,
    Campo,
    Escudo,
    Estrella,
    Menu,
}

#[derive(Clone, Copy, PartialEq)]
enum Orden {
    Nueva,
    NuevaPrivada,
    Cerrar,
    Reabrir,
    Siguiente,
    Anterior,
    Ir(usize),
    Barra,
    Favorito,
    Historial,
    Descargas,
    Recargar,
    Atras,
    Adelante,
    Completa,
}

struct App {
    hwnd: HWND,
    edit: HWND,
    grupos: Vec<Grupo>,
    fuente: HFONT,
    fuente_mini: HFONT,
    escala: f32,
    ancho: i32,
    alto: i32,
    carpeta: PathBuf,
    ajustes: Ajustes,
    favoritos: Vec<Enlace>,
    historial: Vec<Enlace>,
    entorno: Option<ICoreWebView2Environment>,
    motor: Rc<Motor>,
    pestanas: Vec<Pestana>,
    activa: usize,
    siguiente_id: u32,
    cerradas: Vec<Enlace>,
    http_permitido: HashSet<String>,
    encima: Zona,
    pulsada: Zona,
    siguiendo: bool,
    /// Los cambios del cuadro de texto los hace el programa, no el usuario.
    mudo: bool,
    borrando: bool,
    completa: Option<(WINDOW_STYLE, WINDOWPLACEMENT)>,
    guardar_sesion: bool,
    guardar_historial: bool,
    memoria_mb: u32,
    actualizando: bool,
    aviso_listas: bool,
    inicio: Instant,
}

/// WebView2 se pide antes de cargar los datos, para que arranque mientras tanto.
/// Aquí espera lo que responda antes de que la ventana esté lista.
#[derive(Default)]
struct Adelanto {
    listo: bool,
    entorno: Option<Result<ICoreWebView2Environment>>,
    /// Hay una vista pedida que aún no tiene pestaña.
    pedida: bool,
    vista: Option<(HRESULT, Option<ICoreWebView2Controller>)>,
    fin: Option<ICoreWebView2CreateCoreWebView2ControllerCompletedHandler>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static ADELANTO: RefCell<Adelanto> = RefCell::default();
    static COLA: RefCell<VecDeque<Box<dyn FnOnce()>>> = RefCell::default();
}

fn app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(a.borrow_mut().as_mut().expect("aplicación sin iniciar")))
}
fn hay_app() -> bool {
    APP.with(|a| a.borrow().is_some())
}
fn pestana<R>(id: u32, f: impl FnOnce(&mut Pestana) -> R) -> Option<R> {
    app(|a| a.pestanas.iter_mut().find(|p| p.id == id).map(f))
}
fn ventana() -> HWND {
    app(|a| a.hwnd)
}
/// Ejecuta algo cuando termine el evento actual.
fn luego(f: impl FnOnce() + 'static) {
    COLA.with(|c| c.borrow_mut().push_back(Box::new(f)));
    unsafe {
        let _ = PostMessageW(Some(ventana()), WM_TAREA, WPARAM(0), LPARAM(0));
    }
}
fn repintar() {
    app(|a| {
        let r = RECT { left: 0, top: 0, right: a.ancho, bottom: a.barra() };
        (a.hwnd, r)
    })
    .pipe(|(h, r)| unsafe {
        let _ = InvalidateRect(Some(h), Some(&r), false);
    });
}
trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

fn cadena(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => take_pwstr(p),
        Err(_) => String::new(),
    }
}
fn logico(f: impl FnOnce(*mut BOOL) -> Result<()>) -> bool {
    let mut b = BOOL(0);
    f(&mut b).is_ok() && b.as_bool()
}
fn hs(s: &str) -> HSTRING {
    HSTRING::from(s)
}
fn preguntar(t: &str, botones: MESSAGEBOX_STYLE) -> bool {
    let h = if hay_app() { Some(ventana()) } else { None };
    let r = unsafe { MessageBoxW(h, &hs(t), w!("Vela"), botones) };
    r == IDYES || r == IDOK
}

fn carpeta() -> PathBuf {
    let p = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Vela");
    let _ = std::fs::create_dir_all(&p);
    p
}
fn registrar(t: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(carpeta().join("errores.log")) {
        let _ = writeln!(f, "[{}] {t}", datos::ahora());
    }
}

// ───────────────────────────── Arranque ─────────────────────────────

pub fn iniciar() {
    std::panic::set_hook(Box::new(|i| registrar(&format!("fallo interno: {i}"))));
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("--actualizar-listas") {
        std::process::exit(match bloqueo::compilar(&mut red::bajar).and_then(|d| datos::escribir(&carpeta().join("motor.dat"), &d).map_err(|e| e.to_string())) {
            Ok(()) => 0,
            Err(e) => {
                registrar(&format!("listas: {e}"));
                1
            }
        });
    }
    let pedida = arg.filter(|a| !a.starts_with("--")).map(|a| if std::path::Path::new(&a).is_file() { format!("file:///{}", a.replace('\\', "/")) } else { a });
    unsafe {
        // Si ya hay una ventana abierta, se le pasa la dirección y se sale.
        if let Ok(h) = FindWindowW(CLASE, None) {
            let u: Vec<u16> = pedida.as_deref().unwrap_or("").encode_utf16().collect();
            let c = COPYDATASTRUCT { dwData: WM_ABRIR, cbData: (u.len() * 2) as u32, lpData: u.as_ptr() as *mut _ };
            let _ = SetForegroundWindow(h);
            SendMessageW(h, WM_COPYDATA, None, Some(LPARAM(&c as *const _ as isize)));
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        crate::dibujo::iniciar();
        menus_oscuros();
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let icono = LoadIconW(Some(inst), PCWSTR(1 as *const u16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(procedimiento),
            hInstance: inst,
            hIcon: icono,
            hIconSm: icono,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASE,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = match CreateWindowExW(Default::default(), CLASE, w!("Vela"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 1280, 820, None, None, Some(inst), None) {
            Ok(h) => h,
            Err(e) => return registrar(&format!("ventana: {e}")),
        };
        let oscuro = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &oscuro as *const _ as *const _, 4);
        let color = cr(FONDO);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &color as *const _ as *const _, 4);
        let edit = CreateWindowExW(Default::default(), w!("EDIT"), None, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, Some(hwnd), None, Some(inst), None).unwrap();
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(32_000)), None);
        let pista = w!("Buscar o escribir una dirección");
        SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(pista.0 as isize)));

        if cfg!(not(feature = "demo")) {
            crear_entorno(hwnd);
        }
        let c = carpeta();
        let sesion: Sesion = datos::leer(&c.join("sesion.json"));
        let a = App {
            hwnd,
            edit,
            grupos: vec![],
            fuente: HFONT::default(),
            fuente_mini: HFONT::default(),
            escala: 1.0,
            ancho: 0,
            alto: 0,
            ajustes: datos::leer(&c.join("ajustes.json")),
            favoritos: datos::leer(&c.join("favoritos.json")),
            historial: datos::leer(&c.join("historial.json")),
            motor: Rc::new(Motor::cargar(std::fs::read(c.join("motor.dat")).ok())),
            carpeta: c,
            entorno: None,
            pestanas: vec![],
            activa: 0,
            siguiente_id: 1,
            cerradas: vec![],
            http_permitido: HashSet::new(),
            encima: Zona::Nada,
            pulsada: Zona::Nada,
            siguiendo: false,
            mudo: false,
            borrando: false,
            completa: None,
            guardar_sesion: false,
            guardar_historial: false,
            memoria_mb: 0,
            actualizando: false,
            aviso_listas: false,
            inicio: Instant::now(),
        };
        APP.with(|x| *x.borrow_mut() = Some(a));
        // Las pestañas anteriores aparecen, pero solo se carga la activa.
        app(|a| {
            for g in &sesion.grupos {
                a.grupos.push(Grupo { id: g.id, nombre: g.nombre.clone(), color: g.color, plegado: g.plegado, ancho_nombre: 0 });
            }
            for e in sesion.pestanas {
                let id = a.id();
                a.pestanas.push(Pestana::nueva(id, &e.url, &e.titulo, false));
                // Solo se respeta el grupo si todavía existe.
                a.pestanas.last_mut().unwrap().grupo = e.grupo.filter(|gid| a.grupos.iter().any(|q| q.id == *gid));
            }
            if let Some(m) = a.grupos.iter().map(|g| g.id).max() {
                a.siguiente_id = a.siguiente_id.max(m);
            }
            let usados: HashSet<u32> = a.pestanas.iter().filter_map(|p| p.grupo).collect();
            a.grupos.retain(|g| usados.contains(&g.id));
            a.activa = sesion.activa.min(a.pestanas.len().saturating_sub(1));
            if let Some(u) = pedida {
                let (id, u) = (a.id(), dir::interpretar(&u, a.ajustes.url_buscador()));
                a.pestanas.push(Pestana::nueva(id, &u, "", false));
                a.activa = a.pestanas.len() - 1;
            }
            if a.pestanas.is_empty() {
                let id = a.id();
                a.pestanas.push(Pestana::nueva(id, paginas::INICIO, "Nueva pestaña", false));
            }
            // La pestaña activa no puede quedar oculta: si su grupo estaba plegado, se despliega.
            if let Some(gi) = a.grupo_de(a.activa) {
                a.grupos[gi].plegado = false;
            }
        });
        cambiar_escala(GetDpiForWindow(hwnd));
        let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        if cfg!(not(feature = "demo")) {
            let r = ADELANTO.with(|x| {
                let mut x = x.borrow_mut();
                x.listo = true;
                x.entorno.take()
            });
            if let Some(r) = r {
                entorno_listo(r);
            }
        } else {
            activar(app(|a| a.activa));
        }
        SetTimer(Some(hwnd), RELOJ, 10_000, None);

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if !antes_de_despachar(&m) {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        // Los objetos COM se sueltan antes de cerrar COM.
        let a = APP.with(|x| x.borrow_mut().take());
        drop(a);
        drop(ADELANTO.with(|x| x.take()));
    }
}

/// Menús emergentes oscuros. Función sin nombre público de Windows 10 1903 y posteriores.
unsafe fn menus_oscuros() {
    if let Ok(m) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
        if let Some(f) = GetProcAddress(m, PCSTR(135 as *const u8)) {
            let f: unsafe extern "system" fn(i32) -> i32 = core::mem::transmute(f);
            f(2);
        }
    }
}

fn crear_entorno(hwnd: HWND) {
    let datos = carpeta().join("perfil");
    let o = CoreWebView2EnvironmentOptions::default();
    unsafe {
        // Evita que WebRTC revele las direcciones IP de la red local.
        o.set_additional_browser_arguments("--force-webrtc-ip-handling-policy=default_public_interface_only --webrtc-ip-handling-policy=default_public_interface_only".into());
        // Los informes de fallos del motor no se envían a Microsoft.
        o.set_is_custom_crash_reporting_enabled(true);
    }
    let o: ICoreWebView2EnvironmentOptions = o.into();
    let r = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            None,
            &hs(&datos.to_string_lossy()),
            &o,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |r, e| {
                let r = r.and_then(|_| e.ok_or_else(|| Error::from(E_POINTER)));
                if ADELANTO.with(|x| x.borrow().listo) {
                    entorno_listo(r);
                } else {
                    if let Ok(e) = &r {
                        adelantar_vista(e, hwnd);
                    }
                    ADELANTO.with(|x| x.borrow_mut().entorno = Some(r));
                }
                Ok(())
            })),
        )
    };
    if let Err(e) = r {
        if ADELANTO.with(|x| x.borrow().listo) {
            sin_motor(&e.message());
        } else {
            ADELANTO.with(|x| x.borrow_mut().entorno = Some(Err(e)));
        }
    }
}

fn entorno_listo(r: Result<ICoreWebView2Environment>) {
    match r {
        Ok(e) => {
            app(|a| a.entorno = Some(e));
            activar(app(|a| a.activa));
        }
        Err(e) => luego(move || sin_motor(&format!("{e:?}"))),
    }
}

/// Pide la primera vista sin esperar a tener pestañas. La recoge `crear_vista`.
fn adelantar_vista(env: &ICoreWebView2Environment, hwnd: HWND) {
    let h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(|r, c| {
        let r = r.map_or_else(|e| e.code(), |_| S_OK);
        let fin = ADELANTO.with(|x| {
            let mut x = x.borrow_mut();
            let f = x.fin.take();
            if f.is_none() {
                x.vista = Some((r, c.clone()));
            }
            f
        });
        match fin {
            Some(f) => unsafe { f.Invoke(r, c.as_ref()) },
            None => Ok(()),
        }
    }));
    // Si falla, la primera pestaña la pide por el camino normal.
    let pedida = unsafe { env.CreateCoreWebView2Controller(hwnd, &h) }.is_ok();
    ADELANTO.with(|x| x.borrow_mut().pedida = pedida);
}

fn sin_motor(e: &str) {
    registrar(&format!("WebView2: {e}"));
    preguntar("No se ha podido iniciar Microsoft Edge WebView2.\n\nSuele venir con Windows 10 y 11. Si falta, instala «WebView2 Runtime» desde la web de Microsoft y vuelve a abrir Vela.", MB_OK | MB_ICONERROR);
    unsafe {
        let _ = DestroyWindow(ventana());
    }
}

// ───────────────────────────── Pestañas ─────────────────────────────

enum Modo {
    Navegar,
    /// Ventana pedida por una web: conserva la relación con la que la abrió (inicios de sesión).
    Emergente(ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral, u32),
}

fn abrir(url: &str, privada: bool, delante: bool) {
    let i = app(|a| {
        let id = a.id();
        let t = if url == paginas::INICIO { "Nueva pestaña" } else { "" };
        let mut p = Pestana::nueva(id, url, t, privada);
        p.icono = None;
        let i = if delante && url == paginas::INICIO { a.pestanas.len() } else { (a.activa + 1).min(a.pestanas.len()) };
        a.pestanas.insert(i, p);
        if i <= a.activa && a.pestanas.len() > 1 {
            a.activa += 1;
        }
        a.guardar_sesion = true;
        i
    });
    if delante {
        activar(i);
        if url == paginas::INICIO {
            enfocar_barra();
        }
    } else {
        let id = app(|a| a.pestanas[i].id);
        crear_vista(id, Modo::Navegar);
        repintar();
    }
}

fn activar(i: usize) {
    let Some((antes, ahora, id, creando, hwnd, zona)) = app(|a| {
        if i >= a.pestanas.len() {
            return None;
        }
        let ant = (a.activa != i).then(|| a.pestanas.get_mut(a.activa)).flatten().map(|p| {
            p.vista_en = Instant::now();
            (p.ctrl.clone(), p.vista.clone())
        });
        a.activa = i;
        a.guardar_sesion = true;
        let zona = a.zona_web();
        let hwnd = a.hwnd;
        let p = &mut a.pestanas[i];
        p.vista_en = Instant::now();
        p.suspendida = false;
        Some((ant, (p.ctrl.clone(), p.vista.clone()), p.id, p.creando, hwnd, zona))
    }) else {
        return;
    };
    unsafe {
        if let (Some(c), Some(v)) = &ahora {
            memoria_baja(v, false);
            let _ = c.SetBounds(zona);
            let _ = c.SetIsVisible(!IsIconic(hwnd).as_bool());
        }
        if let Some((Some(c), v)) = antes {
            let _ = c.SetIsVisible(false);
            if let Some(v) = v {
                memoria_baja(&v, true);
            }
        }
        if let Some(c) = &ahora.0 {
            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
    if ahora.0.is_none() && !creando {
        crear_vista(id, Modo::Navegar);
    }
    refrescar(true);
}

unsafe fn memoria_baja(v: &ICoreWebView2, baja: bool) {
    if let Ok(v) = v.cast::<ICoreWebView2_19>() {
        let _ = v.SetMemoryUsageTargetLevel(if baja { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL });
    }
}

/// Actualiza título, dirección y barra. Con `forzar`, también si se estaba escribiendo.
fn refrescar(forzar: bool) {
    let (hwnd, edit, t, u) = app(|a| {
        let p = &a.pestanas[a.activa];
        let t = if p.titulo.is_empty() { p.url.clone() } else { p.titulo.clone() };
        let u = if p.url.starts_with(paginas::ORIGEN) || p.url == "about:blank" { String::new() } else { p.url.clone() };
        (a.hwnd, a.edit, format!("{t}{} — Vela", if p.privada { " (privada)" } else { "" }), u)
    });
    unsafe {
        let _ = SetWindowTextW(hwnd, &hs(&t));
        if (forzar || GetFocus() != edit) && texto_barra() != u {
            poner_texto(&u);
        }
    }
    repintar();
}

fn poner_texto(t: &str) {
    let e = app(|a| {
        a.mudo = true;
        a.edit
    });
    unsafe {
        let _ = SetWindowTextW(e, &hs(t));
    }
    app(|a| a.mudo = false);
}

fn texto_barra() -> String {
    let e = app(|a| a.edit);
    unsafe {
        let mut v = vec![0u16; GetWindowTextLengthW(e) as usize + 1];
        let n = GetWindowTextW(e, &mut v);
        String::from_utf16_lossy(&v[..n as usize])
    }
}

fn enfocar_barra() {
    let e = app(|a| a.edit);
    unsafe {
        let _ = SetFocus(Some(e));
        SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
}

fn enfocar_web() {
    if let Some(c) = app(|a| a.pestanas[a.activa].ctrl.clone()) {
        unsafe {
            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    } else {
        unsafe {
            let _ = SetFocus(Some(ventana()));
        }
    }
}

fn navegar(id: u32, url: &str) {
    let v = pestana(id, |p| {
        p.url = url.into();
        p.vista.clone()
    })
    .flatten();
    match v {
        Some(v) => unsafe {
            if v.Navigate(&hs(url)).is_err() {
                let _ = v.Navigate(w!("about:blank"));
            }
        },
        None => {
            if pestana(id, |p| !p.creando) == Some(true) {
                crear_vista(id, Modo::Navegar);
            }
        }
    }
}

fn cerrar(i: usize) {
    let Some(d) = app(|a| a.pestanas.get(i).map(|p| p.descargas)) else { return };
    if d > 0 && !preguntar("Esta pestaña tiene descargas en curso. ¿Cerrarla de todos modos?", MB_YESNO | MB_ICONQUESTION) {
        return;
    }
    let (p, activa, quedan) = app(|a| {
        let p = a.pestanas.remove(i);
        if !p.privada && !p.url.starts_with(paginas::ORIGEN) {
            a.cerradas.push(Enlace { url: p.url.clone(), titulo: p.titulo.clone(), cuando: 0, grupo: None });
            if a.cerradas.len() > 25 {
                a.cerradas.remove(0);
            }
        }
        let era = a.activa == i;
        if a.activa > i || a.activa >= a.pestanas.len() {
            a.activa = a.activa.saturating_sub(1);
        }
        limpiar_grupos(a);
        a.guardar_sesion = true;
        (p, era.then_some(a.activa), a.pestanas.len())
    });
    if quedan == 0 {
        // Cerrar la última pestaña cierra el programa; la próxima vez se abre en blanco.
        app(|a| {
            let id = a.id();
            a.pestanas.push(Pestana::nueva(id, paginas::INICIO, "Nueva pestaña", false));
        });
        cerrar_vista(p);
        unsafe {
            let _ = PostMessageW(Some(ventana()), WM_CLOSE, WPARAM(1), LPARAM(0));
        }
        return;
    }
    if let Some(n) = activa {
        activar(n);
    }
    cerrar_vista(p);
    repintar();
}

fn cerrar_vista(mut p: Pestana) {
    if let Some(c) = p.ctrl.take() {
        unsafe {
            let _ = c.Close();
        }
    }
}

/// Libera del todo una pestaña oculta. Se vuelve a cargar al entrar en ella.
fn descargar_de_memoria(id: u32) {
    let c = pestana(id, |p| {
        p.vista = None;
        p.guiones.clear();
        p.cosmetica.clear();
        p.suspendida = true;
        p.atras = false;
        p.adelante = false;
        p.cargando = false;
        p.ctrl.take()
    })
    .flatten();
    if let Some(c) = c {
        unsafe {
            let _ = c.Close();
        }
    }
    repintar();
}

fn crear_vista(id: u32, modo: Modo) {
    let Some((env, hwnd, privada)) = app(|a| {
        let e = a.entorno.clone()?;
        let h = a.hwnd;
        let p = a.pestanas.iter_mut().find(|p| p.id == id)?;
        p.creando = true;
        Some((e, h, p.privada))
    }) else {
        return;
    };
    let env2 = env.clone();
    let fin = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |r, c| {
        pestana(id, |p| p.creando = false);
        let Some(c) = c.filter(|_| r.is_ok()) else {
            registrar(&format!("pestaña: {r:?}"));
            if let Modo::Emergente(_, d, _) = modo {
                unsafe { d.Complete()? };
            }
            return Ok(());
        };
        if pestana(id, |_| ()).is_none() {
            // Se cerró mientras se creaba.
            unsafe { c.Close()? };
            if let Modo::Emergente(a, d, _) = modo {
                unsafe {
                    a.SetHandled(true)?;
                    d.Complete()?;
                }
            }
            return Ok(());
        }
        let v = unsafe { c.CoreWebView2()? };
        if let Err(e) = preparar_vista(id, &env2, &c, &v) {
            registrar(&format!("preparar: {e}"));
        }
        pestana(id, |p| {
            p.ctrl = Some(c.clone());
            p.vista = Some(v.clone());
            p.suspendida = false;
        });
        let es_activa = app(|a| a.pestanas[a.activa].id == id);
        let zona = app(|a| a.zona_web());
        unsafe {
            c.SetBounds(zona)?;
            c.SetIsVisible(es_activa && !IsIconic(hwnd).as_bool())?;
            match modo {
                Modo::Navegar => {
                    // Puede haber cambiado mientras se creaba.
                    let u = pestana(id, |p| p.url.clone()).unwrap_or_default();
                    for h in ["www.youtube.com", "m.youtube.com", "www.twitch.tv"] {
                        inyectar(id, &format!("https://{h}/"));
                    }
                    inyectar(id, &u);
                    navegar(id, &u);
                    if es_activa && GetFocus() != app(|a| a.edit) {
                        c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
                    }
                }
                Modo::Emergente(a, d, madre) => {
                    inyectar(id, &cadena(|p| a.Uri(p)));
                    a.SetNewWindow(&v)?;
                    a.SetHandled(true)?;
                    d.Complete()?;
                    // Con Ctrl o clic central se queda en segundo plano.
                    let detras = GetKeyState(VK_CONTROL.0 as i32) < 0
                        || pestana(madre, |p| p.clic_central.take().is_some_and(|t| t.elapsed() < Duration::from_secs(2))) == Some(true);
                    if !detras {
                        luego(move || {
                            if let Some(i) = app(|a| a.pestanas.iter().position(|p| p.id == id)) {
                                activar(i);
                            }
                        });
                    }
                }
            }
        }
        Ok(())
    }));
    if !privada {
        // La primera pestaña usa la vista que se pidió al arrancar.
        let (pedida, vista) = ADELANTO.with(|x| {
            let mut x = x.borrow_mut();
            (std::mem::take(&mut x.pedida), x.vista.take())
        });
        if pedida {
            match vista {
                Some((r, c)) => luego(move || unsafe {
                    let _ = fin.Invoke(r, c.as_ref());
                }),
                None => ADELANTO.with(|x| x.borrow_mut().fin = Some(fin)),
            }
            return;
        }
    }
    let r = unsafe {
        if privada {
            env.cast::<ICoreWebView2Environment10>().and_then(|e| {
                let o = e.CreateCoreWebView2ControllerOptions()?;
                o.SetProfileName(w!("privado"))?;
                o.SetIsInPrivateModeEnabled(true)?;
                e.CreateCoreWebView2ControllerWithOptions(hwnd, &o, &fin)
            })
        } else {
            env.CreateCoreWebView2Controller(hwnd, &fin)
        }
    };
    if let Err(e) = r {
        registrar(&format!("crear pestaña: {e}"));
        pestana(id, |p| p.creando = false);
    }
}

fn preparar_vista(id: u32, env: &ICoreWebView2Environment, c: &ICoreWebView2Controller, v: &ICoreWebView2) -> Result<()> {
    let mut t = 0i64;
    unsafe {
        let s = v.Settings()?;
        s.SetAreHostObjectsAllowed(false)?;
        if let Ok(s) = s.cast::<ICoreWebView2Settings4>() {
            s.SetIsPasswordAutosaveEnabled(true)?;
            s.SetIsGeneralAutofillEnabled(true)?;
        }
        if let Ok(p) = v.cast::<ICoreWebView2_13>().and_then(|v| v.Profile()) {
            if let Ok(p) = p.cast::<ICoreWebView2Profile3>() {
                p.SetPreferredTrackingPreventionLevel(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED)?;
            }
        }
        v.AddScriptToExecuteOnDocumentCreated(&hs(bloqueo::GUION_BASE), None)?;

        // Todas las peticiones pasan por el motor de bloqueo, también las de los workers.
        match v.cast::<ICoreWebView2_22>() {
            Ok(v) => v.AddWebResourceRequestedFilterWithRequestSourceKinds(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)?,
            Err(_) => v.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?,
        }
        let e = env.clone();
        v.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, a| match a {
                Some(a) => peticion(id, &e, &a),
                None => Ok(()),
            })),
            &mut t,
        )?;
        v.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, a| match a {
                Some(a) => empieza(id, &a),
                None => Ok(()),
            })),
            &mut t,
        )?;
        v.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    inyectar(id, &cadena(|p| a.Uri(p)));
                }
                Ok(())
            })),
            &mut t,
        )?;
        v.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, a| match a {
                Some(a) => termina(id, &a),
                None => Ok(()),
            })),
            &mut t,
        )?;
        v.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    let u = cadena(|p| v.Source(p));
                    pestana(id, |p| {
                        // Cambios sin recarga (history.pushState): el documento principal es el mismo.
                        if dir::es_web(&u) {
                            p.principal = dir::sin_fragmento(&u).into();
                        }
                        p.url = u;
                    });
                    app(|a| a.guardar_sesion = true);
                    si_activa(id);
                }
                Ok(())
            })),
            &mut t,
        )?;
        v.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    let (x, y) = (logico(|b| v.CanGoBack(b)), logico(|b| v.CanGoForward(b)));
                    pestana(id, |p| (p.atras, p.adelante) = (x, y));
                    repintar();
                }
                Ok(())
            })),
            &mut t,
        )?;
        v.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    let x = cadena(|p| v.DocumentTitle(p));
                    pestana(id, |p| p.titulo = x.clone());
                    app(|a| {
                        a.guardar_sesion = true;
                        if let Some(p) = a.pestanas.iter().find(|p| p.id == id && !p.privada) {
                            let u = p.url.clone();
                            if let Some(h) = a.historial.iter_mut().rev().take(20).find(|h| h.url == u) {
                                h.titulo = x;
                                a.guardar_historial = true;
                            }
                        }
                    });
                    si_activa(id);
                }
                Ok(())
            })),
            &mut t,
        )?;
        v.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, a| match a {
                Some(a) => ventana_nueva(id, a),
                None => Ok(()),
            })),
            &mut t,
        )?;
        v.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                luego(move || {
                    if let Some(i) = app(|a| a.pestanas.iter().position(|p| p.id == id)) {
                        cerrar(i);
                    }
                });
                Ok(())
            })),
            &mut t,
        )?;
        v.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |v, _| {
                if let Some(v) = v {
                    let x = logico(|b| v.ContainsFullScreenElement(b));
                    if app(|a| a.pestanas[a.activa].id == id) {
                        luego(move || pantalla_completa(x));
                    }
                }
                Ok(())
            })),
            &mut t,
        )?;
        v.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |v, a| {
                if let (Some(v), Some(a)) = (v, a) {
                    mensaje(id, &v, &cadena(|p| a.Source(p)), &cadena(|p| a.WebMessageAsJson(p)));
                }
                Ok(())
            })),
            &mut t,
        )?;
        let e = env.clone();
        v.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    let mut k = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    a.ProcessFailedKind(&mut k)?;
                    let e = e.clone();
                    luego(move || proceso_caido(id, k, &e));
                }
                Ok(())
            })),
            &mut t,
        )?;
        if let Ok(v) = v.cast::<ICoreWebView2_4>() {
            v.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, a| {
                    if let Some(a) = a {
                        let op = a.DownloadOperation()?;
                        pestana(id, |p| p.descargas += 1);
                        let mut acabada = false;
                        let mut t = 0;
                        op.add_StateChanged(
                            &StateChangedEventHandler::create(Box::new(move |o, _| {
                                let mut s = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
                                if let Some(o) = o {
                                    o.State(&mut s)?;
                                }
                                if s != COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS && !acabada {
                                    acabada = true;
                                    pestana(id, |p| p.descargas = p.descargas.saturating_sub(1));
                                }
                                Ok(())
                            })),
                            &mut t,
                        )?;
                    }
                    Ok(())
                })),
                &mut t,
            )?;
        }
        if let Ok(v) = v.cast::<ICoreWebView2_8>() {
            v.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |v, _| {
                    if let Some(v) = v.and_then(|v| v.cast::<ICoreWebView2_8>().ok()) {
                        let x = logico(|b| v.IsDocumentPlayingAudio(b));
                        pestana(id, |p| {
                            p.audio = x;
                            p.vista_en = Instant::now();
                        });
                        repintar();
                    }
                    Ok(())
                })),
                &mut t,
            )?;
        }
        if let Ok(v) = v.cast::<ICoreWebView2_15>() {
            v.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |v, _| {
                    if let Some(v) = v.and_then(|v| v.cast::<ICoreWebView2_15>().ok()) {
                        v.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |_, s| {
                                let i = s.and_then(|s| Imagen::de_flujo(&s));
                                let viejo = pestana(id, |p| std::mem::replace(&mut p.icono, i));
                                drop(viejo);
                                repintar();
                                Ok(())
                            })),
                        )?;
                    }
                    Ok(())
                })),
                &mut t,
            )?;
        }
        c.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    let mut k = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    a.KeyEventKind(&mut k)?;
                    if k == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || k == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                        let mut vk = 0;
                        a.VirtualKey(&mut vk)?;
                        if let Some(o) = atajo(vk as u16) {
                            a.SetHandled(true)?;
                            luego(move || ejecutar(o));
                        }
                    }
                }
                Ok(())
            })),
            &mut t,
        )?;
    }
    Ok(())
}


fn si_activa(id: u32) {
    if app(|a| a.pestanas[a.activa].id == id) {
        refrescar(false);
    } else {
        repintar();
    }
}

// ───────────────────────────── Navegación y bloqueo ─────────────────────────────

fn escudo(url: &str) -> bool {
    let s = dir::sitio(url);
    app(|a| !a.ajustes.sin_escudo.contains(&s))
}

fn empieza(id: u32, a: &ICoreWebView2NavigationStartingEventArgs) -> Result<()> {
    let uri = cadena(|p| unsafe { a.Uri(p) });
    let redir = logico(|b| unsafe { a.IsRedirected(b) });
    if dir::es_web(&uri) && !uri.starts_with(paginas::ORIGEN) {
        // Un formulario enviado (POST) perdería sus datos si se relanza.
        let envio = unsafe { a.RequestHeaders() }.is_ok_and(|h| logico(|b| unsafe { h.Contains(w!("Content-Type"), b) }));
        if !envio {
            let (motor, permitido) = app(|a| (a.motor.clone(), a.http_permitido.contains(&dir::host(&uri))));
            let mut n = uri.clone();
            let mut original = None;
            if let Some(s) = dir::a_https(&n).filter(|_| !permitido) {
                original = Some(uri.clone());
                n = s;
            }
            if escudo(&n) {
                if let Some(s) = dir::limpiar(&n) {
                    n = s;
                }
                if let Some(s) = motor.limpiar(&n) {
                    n = s;
                }
            }
            if n != uri && pestana(id, |p| p.corregida != n) == Some(true) {
                unsafe { a.SetCancel(true)? };
                pestana(id, |p| {
                    p.corregida = n.clone();
                    if original.is_some() {
                        p.original_http = original;
                    }
                });
                luego(move || navegar(id, &n));
                return Ok(());
            }
        }
    }
    pestana(id, |p| {
        p.principal = dir::sin_fragmento(&uri).into();
        p.cargando = true;
        p.escrita = false;
        if !redir {
            p.bloqueados = 0;
        }
    });
    inyectar(id, &uri);
    repintar();
    Ok(())
}

fn termina(id: u32, a: &ICoreWebView2NavigationCompletedEventArgs) -> Result<()> {
    let bien = logico(|b| unsafe { a.IsSuccess(b) });
    let mut e = COREWEBVIEW2_WEB_ERROR_STATUS::default();
    unsafe { a.WebErrorStatus(&mut e)? };
    if !bien && e == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
        // Cancelada: por el usuario, por una descarga o porque se relanza corregida.
        pestana(id, |p| p.cargando = false);
        repintar();
        return Ok(());
    }
    let http = pestana(id, |p| {
        p.cargando = false;
        p.corregida.clear();
        if bien {
            p.caidas = 0;
        }
        p.original_http.take()
    })
    .flatten();
    if bien {
        app(|a| {
            if let Some((u, t)) = a.pestanas.iter().find(|p| p.id == id && !p.privada).map(|p| (p.url.clone(), p.titulo.clone())) {
                if dir::es_web(&u) && !u.starts_with(paginas::ORIGEN) {
                    datos::anotar(&mut a.historial, &u, &t);
                    a.guardar_historial = true;
                }
            }
        });
    } else if let Some(h) = http {
        luego(move || {
            let s = dir::host(&h);
            if preguntar(&format!("{s} no responde con conexión segura (HTTPS).\n\nSi continúas, otras personas de la red podrían ver o cambiar lo que envíes. ¿Abrir sin cifrar?"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) {
                app(|a| a.http_permitido.insert(s));
                navegar(id, &h);
            }
        });
    }
    repintar();
    Ok(())
}

/// Registra en la vista los scriptlets y estilos del host de `uri`, una sola vez.
fn inyectar(id: u32, uri: &str) {
    let h = dir::host(uri);
    if h.is_empty() || uri.starts_with(paginas::ORIGEN) {
        return;
    }
    let Some((v, principal)) = pestana(id, |p| {
        if p.guiones.contains_key(&h) {
            return None;
        }
        p.vista.clone().map(|v| (v, p.principal.clone()))
    })
    .flatten() else {
        return;
    };
    if !escudo(uri) || !escudo(&principal) {
        return;
    }
    let c = app(|a| a.motor.clone()).cosmetica(uri, &h);
    pestana(id, |p| {
        p.guiones.insert(h.clone(), String::new());
        p.cosmetica.insert(h.clone(), (c.sin_genericas, c.excepciones));
    });
    if let Some(g) = c.guion {
        let r = unsafe {
            v.AddScriptToExecuteOnDocumentCreated(
                &hs(&g),
                &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, n| {
                    pestana(id, |p| p.guiones.insert(h, n));
                    Ok(())
                })),
            )
        };
        if let Err(e) = r {
            registrar(&format!("guion: {e}"));
        }
    }
}

fn peticion(id: u32, env: &ICoreWebView2Environment, a: &ICoreWebView2WebResourceRequestedEventArgs) -> Result<()> {
    unsafe {
        let r = a.Request()?;
        let uri = cadena(|p| r.Uri(p));
        let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
        a.ResourceContext(&mut ctx)?;
        let Some((principal, privada)) = pestana(id, |p| (p.principal.clone(), p.privada)) else { return Ok(()) };
        let es_doc = ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT;
        let es_principal = es_doc && dir::sin_fragmento(&uri) == principal;

        if uri.starts_with(paginas::ORIGEN) {
            // Las páginas internas solo existen como página principal, nunca dentro de otra.
            let (html, cab) = match (es_principal, dir::sin_fragmento(&uri)) {
                (true, paginas::INICIO) => app(|a| paginas::inicio(&a.favoritos, a.ajustes.bloqueados_total, privada)),
                (true, paginas::HISTORIAL) => app(|a| paginas::historial(&a.historial)),
                _ => return a.SetResponse(&env.CreateWebResourceResponse(None, 404, w!("Not Found"), w!(""))?),
            };
            let s = SHCreateMemStream(Some(html.as_bytes()));
            return a.SetResponse(&env.CreateWebResourceResponse(s.as_ref(), 200, w!("OK"), &hs(&cab))?);
        }
        if es_doc && !es_principal && uri == "https://bloqueado.invalid/" {
            return a.SetResponse(&env.CreateWebResourceResponse(None, 200, w!("OK"), w!("Content-Type: text/html"))?);
        }
        if es_principal {
            if let Ok(h) = r.Headers() {
                let _ = h.SetHeader(w!("Sec-GPC"), w!("1"));
            }
            return Ok(());
        }
        if principal.is_empty() || principal.starts_with(paginas::ORIGEN) || !escudo(&principal) {
            return Ok(());
        }
        #[allow(non_upper_case_globals)]
        let tipo = match ctx {
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK => "media",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xhr",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT => "csp_report",
            _ => "other",
        };
        let metodo = cadena(|p| r.Method(p));
        let motor = app(|a| a.motor.clone());
        let resp = match motor.decidir(&uri, &principal, tipo, &metodo) {
            Decision::Permitir => return Ok(()),
            Decision::Bloquear if es_doc => env.CreateWebResourceResponse(None, 302, w!("Found"), MARCO_VACIO)?,
            Decision::Bloquear => env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!("Access-Control-Allow-Origin: *"))?,
            Decision::Sustituir(m, d) => {
                let s = SHCreateMemStream(Some(&d));
                env.CreateWebResourceResponse(s.as_ref(), 200, w!("OK"), &hs(&format!("Content-Type: {m}\r\nAccess-Control-Allow-Origin: *")))?
            }
        };
        a.SetResponse(&resp)?;
        app(|a| a.ajustes.bloqueados_total += 1);
        pestana(id, |p| p.bloqueados += 1);
        if app(|a| a.pestanas[a.activa].id == id) {
            repintar();
        }
    }
    Ok(())
}

fn ventana_nueva(madre: u32, a: ICoreWebView2NewWindowRequestedEventArgs) -> Result<()> {
    let Some((principal, privada)) = pestana(madre, |p| (p.principal.clone(), p.privada)) else { return Ok(()) };
    unsafe {
        // Con el escudo se cierran las que se abren solas y, aunque haya clic, las de publicidad.
        let motor = app(|x| x.motor.clone());
        let anuncio = || !matches!(motor.decidir(&cadena(|p| a.Uri(p)), &principal, "popup", "GET"), Decision::Permitir);
        if escudo(&principal) && (!logico(|b| a.IsUserInitiated(b)) || anuncio()) {
            a.SetHandled(true)?;
            pestana(madre, |p| p.bloqueados += 1);
            repintar();
            return Ok(());
        }
        let d = a.GetDeferral()?;
        let uri = cadena(|p| a.Uri(p));
        let id = app(|x| {
            let id = x.id();
            let i = x.pestanas.iter().position(|p| p.id == madre).map_or(x.pestanas.len(), |i| i + 1);
            x.pestanas.insert(i, Pestana::nueva(id, &uri, "", privada));
            if i <= x.activa {
                x.activa += 1;
            }
            id
        });
        crear_vista(id, Modo::Emergente(a, d, madre));
        repintar();
    }
    Ok(())
}

/// Mensajes de las páginas. Cualquier web puede enviarlos: solo las internas pueden dar órdenes.
fn mensaje(id: u32, v: &ICoreWebView2, origen: &str, json: &str) {
    if json.len() > 4 << 20 {
        return;
    }
    let Ok(m) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let texto = |k: &str| m[k].as_str().unwrap_or("").to_owned();
    if origen.starts_with(paginas::ORIGEN) {
        match texto("v").as_str() {
            "ir" => {
                let u = app(|a| dir::interpretar(&texto("t"), a.ajustes.url_buscador()));
                luego(move || navegar(id, &u));
            }
            "quitar" => {
                let u = texto("u");
                app(|a| a.favoritos.retain(|f| f.url != u));
                guardar_favoritos();
            }
            "vaciar" => luego(move || {
                if preguntar("¿Borrar todo el historial?", MB_YESNO | MB_ICONQUESTION) {
                    app(|a| {
                        a.historial.clear();
                        a.guardar_historial = true;
                    });
                    guardar_pendiente();
                    navegar(id, paginas::HISTORIAL);
                }
            }),
            _ => {}
        }
        return;
    }
    match texto("v").as_str() {
        "d" => {
            pestana(id, |p| p.escrita = true);
        }
        "m" => {
            pestana(id, |p| p.clic_central = Some(Instant::now()));
        }
        "c" => {
            if !escudo(origen) {
                return;
            }
            let lista = |k: &str| -> Vec<String> { m[k].as_array().into_iter().flatten().filter_map(|x| x.as_str()).take(20_000).map(str::to_owned).collect() };
            let motor = app(|a| a.motor.clone());
            let Some((sin, exc)) = pestana(id, |p| p.cosmetica.get(&dir::host(origen)).cloned()).flatten() else { return };
            if sin {
                return;
            }
            let css = motor.genericas(&lista("c"), &lista("i"), &exc);
            if !css.is_empty() {
                let r = serde_json::json!({ "v": "css", "r": css }).to_string();
                unsafe {
                    let _ = v.PostWebMessageAsJson(&hs(&r));
                }
            }
        }
        _ => {}
    }
}

fn proceso_caido(id: u32, k: COREWEBVIEW2_PROCESS_FAILED_KIND, env: &ICoreWebView2Environment) {
    if k == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
        // Ha caído todo el motor: se rehace. Llega un aviso por pestaña; basta con el primero.
        // Los demás son del motor caído y no deben desmontar el nuevo.
        let caido = app(|a| if a.entorno.as_ref() == Some(env) { a.entorno.take() } else { None });
        if caido.is_none() {
            return;
        }
        registrar("el motor se cerró de forma inesperada");
        let muertas: Vec<_> = app(|a| {
            a.pestanas
                .iter_mut()
                .map(|p| {
                    p.creando = false;
                    p.cargando = false;
                    p.guiones.clear();
                    (p.vista.take(), p.ctrl.take())
                })
                .collect()
        });
        drop(muertas);
        crear_entorno(ventana());
    } else if k == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
        let v = pestana(id, |p| {
            p.caidas += 1;
            (p.caidas <= 2).then(|| p.vista.clone()).flatten()
        })
        .flatten();
        if let Some(v) = v {
            unsafe {
                let _ = v.Reload();
            }
        }
    }
}

fn cambiar_escudo() {
    let (id, url, s, quitar, v) = app(|a| {
        let p = &mut a.pestanas[a.activa];
        let (id, url, v) = (p.id, p.url.clone(), p.vista.clone());
        let s = dir::sitio(&url);
        if !dir::es_web(&url) || url.starts_with(paginas::ORIGEN) || s.is_empty() {
            return (id, url, String::new(), vec![], v);
        }
        let apagado = a.ajustes.sin_escudo.contains(&s);
        let mut quitar = vec![];
        if apagado {
            a.ajustes.sin_escudo.retain(|x| *x != s);
        } else {
            a.ajustes.sin_escudo.push(s.clone());
        }
        // Se rehacen los guiones con el nuevo estado.
        let p = &mut a.pestanas[a.activa];
        quitar.extend(p.guiones.drain().map(|x| x.1).filter(|x| !x.is_empty()));
        p.cosmetica.clear();
        (id, url, s, quitar, v)
    });
    if s.is_empty() {
        return;
    }
    guardar_ajustes();
    if let Some(v) = v {
        unsafe {
            for q in quitar {
                let _ = v.RemoveScriptToExecuteOnDocumentCreated(&hs(&q));
            }
            inyectar(id, &url);
            let _ = v.Reload();
        }
    }
    repintar();
}

// ───────────────────────────── Memoria y mantenimiento ─────────────────────────────

fn medir_memoria() -> u32 {
    let mut pids = vec![unsafe { GetCurrentProcessId() }];
    if let Some(e) = app(|a| a.entorno.clone()).and_then(|e| e.cast::<ICoreWebView2Environment8>().ok()) {
        unsafe {
            if let Ok(l) = e.GetProcessInfos() {
                let mut n = 0;
                let _ = l.Count(&mut n);
                for i in 0..n {
                    let mut p = 0;
                    if l.GetValueAtIndex(i).and_then(|x| x.ProcessId(&mut p)).is_ok() {
                        pids.push(p as u32);
                    }
                }
            }
        }
    }
    let mut total = 0usize;
    for p in pids {
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p) else { continue };
            // La memoria privada es la misma cifra que muestra el Administrador de tareas.
            let mut m = PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
            if GetProcessMemoryInfo(h, &mut m as *mut _ as *mut PROCESS_MEMORY_COUNTERS, m.cb).is_ok() {
                total += m.PrivateWorkingSetSize;
            } else {
                let mut m = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
                if GetProcessMemoryInfo(h, &mut m as *mut _ as *mut PROCESS_MEMORY_COUNTERS, m.cb).is_ok() {
                    total += m.PrivateUsage;
                }
            }
            let _ = CloseHandle(h);
        }
    }
    (total >> 20) as u32
}

fn mantenimiento() {
    // 1. Suspender las pestañas que llevan un rato ocultas.
    let suspender: Vec<(u32, ICoreWebView2)> = app(|a| {
        let min = a.ajustes.suspender_min;
        let act = a.activa;
        a.pestanas
            .iter()
            .enumerate()
            .filter(|(i, p)| *i != act && min > 0 && !p.suspendida && !p.audio && !p.cargando && p.descargas == 0 && p.vista_en.elapsed() > Duration::from_secs(min as u64 * 60))
            .filter_map(|(_, p)| p.vista.clone().map(|v| (p.id, v)))
            .collect()
    });
    for (id, v) in suspender {
        unsafe {
            if let Ok(v) = v.cast::<ICoreWebView2_3>() {
                let _ = v.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(move |_, ok| {
                    if ok {
                        app(|a| {
                            let act = a.pestanas[a.activa].id;
                            if let Some(p) = a.pestanas.iter_mut().find(|p| p.id == id && id != act) {
                                p.suspendida = true;
                            }
                        });
                        repintar();
                    }
                    Ok(())
                })));
            }
        }
    }
    // 2. Si se supera el límite, liberar la pestaña oculta más antigua.
    let mb = medir_memoria();
    let victima = app(|a| {
        a.memoria_mb = mb;
        let act = a.activa;
        (a.ajustes.limite_mb > 0 && mb > a.ajustes.limite_mb)
            .then(|| {
                a.pestanas
                    .iter()
                    .enumerate()
                    .filter(|(i, p)| *i != act && p.ctrl.is_some() && !p.privada && !p.audio && !p.escrita && !p.cargando && p.descargas == 0)
                    .min_by_key(|(_, p)| p.vista_en)
                    .map(|(_, p)| p.id)
            })
            .flatten()
    });
    if let Some(id) = victima {
        descargar_de_memoria(id);
    }
    // 3. Guardar y poner al día las listas.
    guardar_pendiente();
    let toca = app(|a| a.inicio.elapsed() > Duration::from_secs(45) && datos::ahora().saturating_sub(a.ajustes.listas_actualizadas) > DIA);
    if toca {
        actualizar_listas(false);
    }
}

fn actualizar_listas(avisar: bool) {
    if cfg!(feature = "demo") || app(|a| {
        a.aviso_listas |= avisar;
        std::mem::replace(&mut a.actualizando, true)
    }) {
        return;
    }
    let h = ventana().0 as isize;
    std::thread::spawn(move || {
        // Se compila en otro proceso para devolver al sistema toda la memoria que usa.
        let bien = std::env::current_exe()
            .and_then(|e| std::process::Command::new(e).arg("--actualizar-listas").creation_flags(CREATE_NO_WINDOW.0 | BELOW_NORMAL_PRIORITY_CLASS.0).status())
            .is_ok_and(|s| s.success());
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_LISTAS, WPARAM(bien as usize), LPARAM(0));
        }
    });
}

fn listas_listas(bien: bool) {
    if bien {
        let m = Rc::new(Motor::cargar(std::fs::read(app(|a| a.carpeta.join("motor.dat"))).ok()));
        app(|a| a.motor = m);
    }
    let avisar = app(|a| {
        a.actualizando = false;
        // Si falla, se reintenta al cabo de una hora.
        a.ajustes.listas_actualizadas = if bien { datos::ahora() } else { datos::ahora() - DIA + 3600 };
        std::mem::take(&mut a.aviso_listas)
    });
    guardar_ajustes();
    if avisar {
        preguntar(if bien { "Listas de bloqueo actualizadas." } else { "No se han podido actualizar las listas. Se siguen usando las anteriores.\n\nEl motivo está en errores.log." }, MB_OK | if bien { MB_ICONINFORMATION } else { MB_ICONWARNING });
    }
}

fn guardar_ajustes() {
    app(|a| datos::guardar(&a.carpeta.join("ajustes.json"), &a.ajustes));
}
fn guardar_favoritos() {
    app(|a| datos::guardar(&a.carpeta.join("favoritos.json"), &a.favoritos));
    repintar();
}
fn guardar_pendiente() {
    app(|a| {
        if std::mem::take(&mut a.guardar_historial) {
            datos::guardar(&a.carpeta.join("historial.json"), &a.historial);
        }
        if std::mem::take(&mut a.guardar_sesion) {
            let act = a.pestanas.get(a.activa).map(|p| p.id);
            let v: Vec<&Pestana> = a.pestanas.iter().filter(|p| !p.privada).collect();
            let ids: HashSet<u32> = v.iter().filter_map(|p| p.grupo).collect();
            let s = Sesion {
                activa: v.iter().position(|p| Some(p.id) == act).unwrap_or(0),
                pestanas: v.iter().map(|p| Enlace { url: p.url.clone(), titulo: p.titulo.clone(), cuando: 0, grupo: p.grupo }).collect(),
                grupos: a.grupos.iter().filter(|g| ids.contains(&g.id)).map(|g| datos::GrupoDat { id: g.id, nombre: g.nombre.clone(), color: g.color, plegado: g.plegado }).collect(),
            };
            datos::guardar(&a.carpeta.join("sesion.json"), &s);
            datos::guardar(&a.carpeta.join("ajustes.json"), &a.ajustes);
        }
    });
}

// ───────────────────────────── Órdenes ─────────────────────────────

fn atajo(vk: u16) -> Option<Orden> {
    let baja = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let (c, s, alt) = (baja(VK_CONTROL), baja(VK_SHIFT), baja(VK_MENU));
    let k = VIRTUAL_KEY(vk);
    if c && alt {
        return None; // AltGr: @, #, €…
    }
    Some(match (c, s, alt) {
        (true, false, false) => match k {
            VK_T => Orden::Nueva,
            VK_W | VK_F4 => Orden::Cerrar,
            VK_TAB | VK_NEXT => Orden::Siguiente,
            VK_PRIOR => Orden::Anterior,
            VK_L => Orden::Barra,
            VK_D => Orden::Favorito,
            VK_H => Orden::Historial,
            VK_J => Orden::Descargas,
            VK_R => Orden::Recargar,
            VK_9 => Orden::Ir(usize::MAX),
            _ if (VK_1.0..=VK_8.0).contains(&vk) => Orden::Ir((vk - VK_1.0) as usize),
            _ => return None,
        },
        (true, true, false) => match k {
            VK_T => Orden::Reabrir,
            VK_N => Orden::NuevaPrivada,
            VK_TAB => Orden::Anterior,
            _ => return None,
        },
        (false, false, true) => match k {
            VK_LEFT => Orden::Atras,
            VK_RIGHT => Orden::Adelante,
            VK_D => Orden::Barra,
            _ => return None,
        },
        (false, false, false) => match k {
            VK_F5 => Orden::Recargar,
            VK_F6 => Orden::Barra,
            VK_F11 => Orden::Completa,
            _ => return None,
        },
        _ => return None,
    })
}

fn ejecutar(o: Orden) {
    let (i, n, v) = app(|a| (a.activa, a.pestanas.len(), a.pestanas[a.activa].vista.clone()));
    match o {
        Orden::Nueva => abrir(paginas::INICIO, false, true),
        Orden::NuevaPrivada => abrir(paginas::INICIO, true, true),
        Orden::Cerrar => cerrar(i),
        Orden::Reabrir => {
            if let Some(e) = app(|a| a.cerradas.pop()) {
                abrir(&e.url, false, true);
            }
        }
        Orden::Siguiente => activar((i + 1) % n),
        Orden::Anterior => activar((i + n - 1) % n),
        Orden::Ir(k) => {
            let k = if k == usize::MAX { n - 1 } else { k };
            if k < n {
                activar(k);
            }
        }
        Orden::Barra => enfocar_barra(),
        Orden::Favorito => {
            app(|a| {
                let p = &a.pestanas[a.activa];
                let (u, t) = (p.url.clone(), if p.titulo.is_empty() { p.url.clone() } else { p.titulo.clone() });
                if !dir::es_web(&u) || u.starts_with(paginas::ORIGEN) {
                    return;
                }
                if a.favoritos.iter().any(|f| f.url == u) {
                    a.favoritos.retain(|f| f.url != u);
                } else {
                    a.favoritos.push(Enlace { url: u, titulo: t, cuando: datos::ahora(), grupo: None });
                }
            });
            guardar_favoritos();
        }
        Orden::Historial => {
            guardar_pendiente();
            abrir(paginas::HISTORIAL, false, true);
        }
        Orden::Descargas => {
            if let Some(v) = v.and_then(|v| v.cast::<ICoreWebView2_9>().ok()) {
                unsafe {
                    let _ = v.OpenDefaultDownloadDialog();
                }
            }
        }
        Orden::Recargar => {
            if let Some(v) = v {
                unsafe {
                    let _ = v.Reload();
                }
            }
        }
        Orden::Atras => {
            if let Some(v) = v {
                unsafe {
                    let _ = v.GoBack();
                }
            }
        }
        Orden::Adelante => {
            if let Some(v) = v {
                unsafe {
                    let _ = v.GoForward();
                }
            }
        }
        Orden::Completa => pantalla_completa(app(|a| a.completa.is_none())),
    }
}

fn pantalla_completa(si: bool) {
    let (h, e, guardado) = app(|a| (a.hwnd, a.edit, a.completa));
    if si == guardado.is_some() {
        return;
    }
    unsafe {
        if si {
            let est = WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32);
            let mut pl = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut pl);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            app(|a| a.completa = Some((est, pl)));
            let _ = ShowWindow(e, SW_HIDE);
            SetWindowLongPtrW(h, GWL_STYLE, (est.0 & !(WS_OVERLAPPEDWINDOW.0)) as isize);
            let r = mi.rcMonitor;
            let _ = SetWindowPos(h, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
        } else if let Some((est, pl)) = guardado {
            app(|a| a.completa = None);
            SetWindowLongPtrW(h, GWL_STYLE, est.0 as isize);
            let _ = SetWindowPlacement(h, &pl);
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
            let _ = ShowWindow(e, SW_SHOW);
        }
    }
    colocar();
}

fn menu() {
    let (h, aj, mem, act, r) = app(|a| {
        let r = a.zonas().into_iter().find(|z| z.0 == Zona::Menu).map(|z| z.1).unwrap_or_default();
        (a.hwnd, a.ajustes.clone(), a.memoria_mb, a.actualizando, r)
    });
    let mem = if mem == 0 { medir_memoria() } else { mem };
    const LIMITES: &[u32] = &[1024, 1536, 2048, 3072, 4096, 8192, 0];
    const MINUTOS: &[u32] = &[1, 2, 5, 15, 30, 60, 0];
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let ad = |m: HMENU, id: usize, t: &str, marca: bool| {
            let _ = AppendMenuW(m, MF_STRING | if marca { MF_CHECKED } else { MF_UNCHECKED }, id, &hs(t));
        };
        let sep = |m: HMENU| {
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        };
        let sub = |m: HMENU, s: HMENU, t: &str| {
            let _ = AppendMenuW(m, MF_POPUP, s.0 as usize, &hs(t));
        };
        ad(m, 1, "Nueva pestaña\tCtrl+T", false);
        ad(m, 2, "Nueva pestaña privada\tCtrl+Mayús+N", false);
        ad(m, 3, "Reabrir la última cerrada\tCtrl+Mayús+T", false);
        sep(m);
        ad(m, 4, "Historial\tCtrl+H", false);
        ad(m, 5, "Descargas\tCtrl+J", false);
        ad(m, 6, "Importar favoritos de Brave", false);
        sep(m);
        let gb = |x: u32| if x == 0 { "Sin límite".into() } else { format!("{} GB", x as f32 / 1024.0).replace('.', ",") };
        if let Ok(s) = CreatePopupMenu() {
            for (i, l) in LIMITES.iter().enumerate() {
                ad(s, 100 + i, &gb(*l), aj.limite_mb == *l);
            }
            sub(m, s, "Límite de memoria");
        }
        if let Ok(s) = CreatePopupMenu() {
            for (i, l) in MINUTOS.iter().enumerate() {
                ad(s, 200 + i, &if *l == 0 { "Nunca".into() } else { format!("{l} min") }, aj.suspender_min == *l);
            }
            sub(m, s, "Suspender pestañas ocultas tras");
        }
        if let Ok(s) = CreatePopupMenu() {
            for (i, b) in datos::BUSCADORES.iter().enumerate() {
                ad(s, 300 + i, b.0, aj.buscador == i);
            }
            sub(m, s, "Buscador");
        }
        sep(m);
        ad(m, 7, if act { "Actualizando listas…" } else { "Actualizar listas de bloqueo" }, false);
        ad(m, 8, "Borrar datos de navegación…", false);
        sep(m);
        let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, &hs(&format!("Memoria en uso: {} MB", paginas::miles(mem as u64))));
        let mut p = POINT { x: r.right, y: r.bottom };
        let _ = ClientToScreen(h, &mut p);
        let _ = SetForegroundWindow(h);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_TOPALIGN, p.x, p.y, None, h, None).0 as usize;
        let _ = DestroyMenu(m);
        match id {
            1 => ejecutar(Orden::Nueva),
            2 => ejecutar(Orden::NuevaPrivada),
            3 => ejecutar(Orden::Reabrir),
            4 => ejecutar(Orden::Historial),
            5 => ejecutar(Orden::Descargas),
            6 => importar(),
            7 => actualizar_listas(true),
            8 => borrar_datos(),
            100..200 => app(|a| a.ajustes.limite_mb = LIMITES[id - 100]),
            200..300 => app(|a| a.ajustes.suspender_min = MINUTOS[id - 200]),
            300..400 => app(|a| a.ajustes.buscador = id - 300),
            _ => return,
        }
        if id >= 100 {
            guardar_ajustes();
        }
    }
}

/// Reordena las pestañas para que las de cada grupo queden juntas, en el sitio donde el grupo aparece primero.
fn reordenar(a: &mut App) {
    let activa_id = a.pestanas.get(a.activa).map(|p| p.id);
    let mut orden: Vec<usize> = Vec::with_capacity(a.pestanas.len());
    let mut visto = vec![false; a.pestanas.len()];
    for i in 0..a.pestanas.len() {
        if visto[i] {
            continue;
        }
        match a.pestanas[i].grupo {
            Some(gid) => {
                for j in i..a.pestanas.len() {
                    if !visto[j] && a.pestanas[j].grupo == Some(gid) {
                        visto[j] = true;
                        orden.push(j);
                    }
                }
            }
            None => {
                visto[i] = true;
                orden.push(i);
            }
        }
    }
    let mut viejo: Vec<Option<Pestana>> = a.pestanas.drain(..).map(Some).collect();
    a.pestanas = orden.into_iter().map(|k| viejo[k].take().unwrap()).collect();
    if let Some(pos) = activa_id.and_then(|id| a.pestanas.iter().position(|p| p.id == id)) {
        a.activa = pos;
    }
}

/// Quita los grupos que se han quedado sin ninguna pestaña.
fn limpiar_grupos(a: &mut App) {
    let usados: HashSet<u32> = a.pestanas.iter().filter_map(|p| p.grupo).collect();
    a.grupos.retain(|g| usados.contains(&g.id));
}

/// ¿Las pestañas de cada grupo forman un bloque contiguo? (invariante que mantiene la barra).
fn contiguo(a: &App) -> bool {
    a.grupos.iter().all(|g| {
        let pos: Vec<usize> = a.pestanas.iter().enumerate().filter(|(_, p)| p.grupo == Some(g.id)).map(|(k, _)| k).collect();
        match (pos.first(), pos.last()) {
            (Some(&f), Some(&l)) => l - f + 1 == pos.len(),
            _ => true,
        }
    })
}

/// Mete la pestaña `i` en el grupo `nuevo` (o la saca si es None) y recoloca para no romper ningún grupo.
fn poner_en_grupo(i: usize, nuevo: Option<u32>) {
    app(|a| {
        if i >= a.pestanas.len() {
            return;
        }
        a.pestanas[i].grupo = nuevo;
        reordenar(a);
        limpiar_grupos(a);
        a.guardar_sesion = true;
    });
    repintar();
}

/// Crea un grupo nuevo con la pestaña `i` y abre el renombrado sobre su chip.
fn nuevo_grupo(i: usize) {
    let id = app(|a| {
        if i >= a.pestanas.len() {
            return None;
        }
        let usados: HashSet<u8> = a.grupos.iter().map(|g| g.color).collect();
        let color = (0..GRUPOS.len() as u8).find(|c| !usados.contains(c)).unwrap_or((a.grupos.len() % GRUPOS.len()) as u8);
        let id = a.id();
        a.grupos.push(Grupo { id, nombre: String::new(), color, plegado: false, ancho_nombre: 0 });
        a.pestanas[i].grupo = Some(id);
        reordenar(a);
        a.guardar_sesion = true;
        Some(id)
    });
    repintar();
    if let Some(gi) = id.and_then(|id| app(|a| a.grupos.iter().position(|g| g.id == id))) {
        renombrar_grupo(gi);
    }
}

/// Pliega o despliega un grupo. Al plegar, si la pestaña activa queda dentro, salta a otra visible.
fn alternar_plegado(gi: usize) {
    let accion = app(|a| {
        let g = a.grupos.get(gi)?;
        let (id, plegar) = (g.id, !g.plegado);
        if plegar && a.pestanas.get(a.activa).and_then(|p| p.grupo) == Some(id) {
            match (0..a.pestanas.len()).find(|&j| a.pestanas[j].grupo != Some(id)) {
                Some(j) => return Some((plegar, Some(j))),
                None => return None,
            }
        }
        Some((plegar, None))
    });
    let Some((plegar, saltar)) = accion else { return };
    if let Some(j) = saltar {
        activar(j);
    }
    app(|a| {
        if let Some(g) = a.grupos.get_mut(gi) {
            g.plegado = plegar;
        }
        a.guardar_sesion = true;
    });
    repintar();
}

fn fijar_color(gi: usize, color: u8) {
    app(|a| {
        if let Some(g) = a.grupos.get_mut(gi) {
            g.color = color;
            a.guardar_sesion = true;
        }
    });
    repintar();
}

/// Deshace el grupo: sus pestañas quedan sueltas.
fn desagrupar(gi: usize) {
    app(|a| {
        let Some(id) = a.grupos.get(gi).map(|g| g.id) else { return };
        for p in &mut a.pestanas {
            if p.grupo == Some(id) {
                p.grupo = None;
            }
        }
        a.grupos.remove(gi);
        a.guardar_sesion = true;
    });
    repintar();
}

/// Cierra todas las pestañas del grupo.
fn cerrar_grupo(gi: usize) {
    let ids: Vec<u32> = app(|a| match a.grupos.get(gi) {
        Some(g) => a.pestanas.iter().filter(|p| p.grupo == Some(g.id)).map(|p| p.id).collect(),
        None => vec![],
    });
    for id in ids {
        if let Some(i) = app(|a| a.pestanas.iter().position(|p| p.id == id)) {
            cerrar(i);
        }
    }
}

/// Fija el nombre del grupo y mide su ancho para dimensionar el chip.
fn fijar_nombre(gid: u32, nombre: String) {
    app(|a| {
        let f = a.fuente;
        if let Some(g) = a.grupos.iter_mut().find(|g| g.id == gid) {
            g.nombre = nombre;
            g.ancho_nombre = if g.nombre.is_empty() { 0 } else { medir(f, &g.nombre) };
        }
        a.guardar_sesion = true;
    });
    repintar();
}

/// Vuelve a medir los nombres de los grupos (tras un cambio de fuente o de escala).
fn remedir_grupos() {
    app(|a| {
        let f = a.fuente;
        for g in &mut a.grupos {
            g.ancho_nombre = if g.nombre.is_empty() { 0 } else { medir(f, &g.nombre) };
        }
    });
}

/// Pregunta el nombre del grupo con un diálogo y lo guarda si el usuario acepta.
fn renombrar_grupo(gi: usize) {
    let datos = app(|a| a.grupos.get(gi).map(|g| (g.id, g.nombre.clone())));
    let Some((id, actual)) = datos else { return };
    if let Some(nombre) = pedir_nombre(&actual) {
        fijar_nombre(id, nombre.trim().to_string());
    }
}

struct Dialogo {
    edit: HWND,
    resultado: Option<String>,
    hecho: bool,
}
thread_local! {
    static DLG: RefCell<Dialogo> = RefCell::new(Dialogo { edit: HWND(std::ptr::null_mut()), resultado: None, hecho: false });
    static DLG_REG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

extern "system" fn dlg_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COMMAND => {
                match (w.0 & 0xFFFF) as i32 {
                    1 => {
                        let edit = DLG.with(|d| d.borrow().edit);
                        let n = GetWindowTextLengthW(edit).max(0) as usize;
                        let mut v = vec![0u16; n + 1];
                        let got = GetWindowTextW(edit, &mut v);
                        let t = String::from_utf16_lossy(&v[..got as usize]);
                        DLG.with(|d| {
                            let mut d = d.borrow_mut();
                            d.resultado = Some(t);
                            d.hecho = true;
                        });
                        let _ = DestroyWindow(h);
                    }
                    2 => {
                        DLG.with(|d| d.borrow_mut().hecho = true);
                        let _ = DestroyWindow(h);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                DLG.with(|d| d.borrow_mut().hecho = true);
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

/// Diálogo modal pequeño que pide un nombre. Devuelve None si se cancela.
fn pedir_nombre(actual: &str) -> Option<String> {
    let (padre, fuente, e) = app(|a| (a.hwnd, a.fuente, a.escala));
    let px = |x: i32| (x as f32 * e).round() as i32;
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let clase = w!("VelaDialogo");
        DLG_REG.with(|r| {
            if !r.get() {
                let wc = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(dlg_proc),
                    hInstance: inst,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: GetSysColorBrush(COLOR_3DFACE),
                    lpszClassName: clase,
                    ..Default::default()
                };
                RegisterClassExW(&wc);
                r.set(true);
            }
        });
        DLG.with(|d| {
            let mut d = d.borrow_mut();
            d.resultado = None;
            d.hecho = false;
        });
        let (aw, ah) = (px(340), px(160));
        let mut pr = RECT::default();
        let _ = GetWindowRect(padre, &mut pr);
        let x = pr.left + ((pr.right - pr.left) - aw) / 2;
        let y = pr.top + ((pr.bottom - pr.top) - ah) / 2;
        let dlg = match CreateWindowExW(WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT, clase, &hs("Nombre del grupo"), WS_POPUP | WS_CAPTION | WS_SYSMENU, x, y, aw, ah, Some(padre), None, Some(inst), None) {
            Ok(h) => h,
            Err(_) => return None,
        };
        let mut cr = RECT::default();
        let _ = GetClientRect(dlg, &mut cr);
        let (cw, ch) = (cr.right, cr.bottom);
        let crear = |clase: PCWSTR, texto: &str, estilo: WINDOW_STYLE, id: isize, rx: i32, ry: i32, rw: i32, rh: i32| {
            let c = CreateWindowExW(Default::default(), clase, &hs(texto), WS_CHILD | WS_VISIBLE | estilo, rx, ry, rw, rh, Some(dlg), Some(HMENU(id as *mut _)), Some(inst), None).unwrap_or_default();
            SendMessageW(c, WM_SETFONT, Some(WPARAM(fuente.0 as usize)), Some(LPARAM(1)));
            c
        };
        crear(w!("STATIC"), "Nombre del grupo:", WINDOW_STYLE(0), 9, px(16), px(14), cw - px(32), px(18));
        let edit = crear(w!("EDIT"), actual, WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_BORDER | WS_TABSTOP, 100, px(16), px(38), cw - px(32), px(26));
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(60)), None);
        SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        let (bw, by) = (px(96), ch - px(16) - px(30));
        crear(w!("BUTTON"), "Aceptar", WINDOW_STYLE(BS_DEFPUSHBUTTON as u32) | WS_TABSTOP, 1, cw - px(16) - bw * 2 - px(8), by, bw, px(30));
        crear(w!("BUTTON"), "Cancelar", WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP, 2, cw - px(16) - bw, by, bw, px(30));
        DLG.with(|d| d.borrow_mut().edit = edit);
        let _ = EnableWindow(padre, false);
        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = SetFocus(Some(edit));
        let mut msg = MSG::default();
        loop {
            if DLG.with(|d| d.borrow().hecho) {
                break;
            }
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 {
                if r.0 == 0 {
                    let _ = PostMessageW(None, WM_QUIT, msg.wParam, msg.lParam);
                }
                break;
            }
            if !IsDialogMessageW(dlg, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = EnableWindow(padre, true);
        let _ = SetForegroundWindow(padre);
        enfocar_web();
        DLG.with(|d| d.borrow_mut().resultado.take())
    }
}

/// Menú del clic derecho sobre una pestaña.
fn menu_pestana(i: usize, mx: i32, my: i32) {
    let Some((h, grupos, actual)) = app(|a| {
        let p = a.pestanas.get(i)?;
        Some((a.hwnd, a.grupos.iter().map(|g| (g.id, g.nombre.clone())).collect::<Vec<_>>(), p.grupo))
    }) else {
        return;
    };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        if let Ok(s) = CreatePopupMenu() {
            let _ = AppendMenuW(s, MF_STRING, 530, &hs("Nuevo grupo"));
            if !grupos.is_empty() {
                let _ = AppendMenuW(s, MF_SEPARATOR, 0, None);
            }
            for (k, (gid, nombre)) in grupos.iter().enumerate() {
                let etq = if nombre.is_empty() { format!("Grupo {}", k + 1) } else { nombre.clone() };
                let _ = AppendMenuW(s, MF_STRING | if actual == Some(*gid) { MF_CHECKED } else { MF_UNCHECKED }, 540 + k, &hs(&etq));
            }
            let _ = AppendMenuW(m, MF_POPUP, s.0 as usize, &hs("Añadir a grupo"));
        }
        if actual.is_some() {
            let _ = AppendMenuW(m, MF_STRING, 510, &hs("Quitar del grupo"));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, 520, &hs("Cerrar pestaña"));
        let mut p = POINT { x: mx, y: my };
        let _ = ClientToScreen(h, &mut p);
        let _ = SetForegroundWindow(h);
        let id = TrackPopupMenu(m, TPM_RETURNCMD, p.x, p.y, None, h, None).0 as usize;
        let _ = DestroyMenu(m);
        match id {
            510 => poner_en_grupo(i, None),
            520 => cerrar(i),
            530 => nuevo_grupo(i),
            540..1000 => {
                if let Some((gid, _)) = grupos.get(id - 540) {
                    poner_en_grupo(i, Some(*gid));
                }
            }
            _ => {}
        }
    }
}

/// Menú del clic derecho sobre el chip de un grupo.
fn menu_grupo(gi: usize, mx: i32, my: i32) {
    const COLORES: &[&str] = &["Azul", "Verde", "Ámbar", "Rojo", "Morado", "Rosa", "Cian", "Gris"];
    let Some((h, plegado, color)) = app(|a| a.grupos.get(gi).map(|g| (a.hwnd, g.plegado, g.color))) else { return };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, 600, &hs("Renombrar"));
        if let Ok(s) = CreatePopupMenu() {
            for (k, n) in COLORES.iter().enumerate() {
                let _ = AppendMenuW(s, MF_STRING | if color == k as u8 { MF_CHECKED } else { MF_UNCHECKED }, 610 + k, &hs(n));
            }
            let _ = AppendMenuW(m, MF_POPUP, s.0 as usize, &hs("Color"));
        }
        let _ = AppendMenuW(m, MF_STRING, 620, &hs(if plegado { "Desplegar" } else { "Plegar" }));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, 630, &hs("Desagrupar"));
        let _ = AppendMenuW(m, MF_STRING, 640, &hs("Cerrar grupo"));
        let mut p = POINT { x: mx, y: my };
        let _ = ClientToScreen(h, &mut p);
        let _ = SetForegroundWindow(h);
        let id = TrackPopupMenu(m, TPM_RETURNCMD, p.x, p.y, None, h, None).0 as usize;
        let _ = DestroyMenu(m);
        match id {
            600 => renombrar_grupo(gi),
            610..618 => fijar_color(gi, (id - 610) as u8),
            620 => alternar_plegado(gi),
            630 => desagrupar(gi),
            640 => cerrar_grupo(gi),
            _ => {}
        }
    }
}

fn importar() {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join(r"BraveSoftware\Brave-Browser\User Data");
    let mut perfiles: Vec<PathBuf> = std::fs::read_dir(&base).into_iter().flatten().flatten().map(|d| d.path().join("Bookmarks")).filter(|p| p.is_file()).collect();
    perfiles.sort();
    let mut n = 0;
    for p in &perfiles {
        let l = std::fs::read(p).map(|b| datos::favoritos_chromium(&b)).unwrap_or_default();
        app(|a| {
            let mut ya: HashSet<String> = a.favoritos.iter().map(|f| f.url.clone()).collect();
            for e in l {
                if ya.insert(e.url.clone()) {
                    a.favoritos.push(e);
                    n += 1;
                }
            }
        });
    }
    guardar_favoritos();
    let t = if perfiles.is_empty() { "No se han encontrado favoritos de Brave en este equipo.".into() } else { format!("Favoritos importados: {n}.") };
    preguntar(&t, MB_OK | MB_ICONINFORMATION);
    let p = app(|a| (a.pestanas[a.activa].url == paginas::INICIO).then(|| a.pestanas[a.activa].vista.clone()).flatten());
    if let Some(v) = p {
        unsafe {
            let _ = v.Reload();
        }
    }
}

fn borrar_datos() {
    if !preguntar("Se borrarán el historial, las cookies, la caché y los datos de los sitios. Se cerrarán tus sesiones en las webs.\n\nLos favoritos y las contraseñas guardadas se conservan. ¿Continuar?", MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) {
        return;
    }
    app(|a| {
        a.historial.clear();
        a.cerradas.clear();
        a.guardar_historial = true;
    });
    guardar_pendiente();
    let v = app(|a| a.pestanas.iter().filter(|p| !p.privada).find_map(|p| p.vista.clone()));
    let r = v.ok_or_else(Error::empty).and_then(|v| unsafe {
        let p: ICoreWebView2Profile2 = v.cast::<ICoreWebView2_13>()?.Profile()?.cast()?;
        p.ClearBrowsingData(
            COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE | COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY | COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY,
            &ClearBrowsingDataCompletedHandler::create(Box::new(|r| {
                luego(move || {
                    preguntar(if r.is_ok() { "Datos de navegación borrados." } else { "No se han podido borrar todos los datos." }, MB_OK | MB_ICONINFORMATION);
                });
                Ok(())
            })),
        )
    });
    if r.is_err() {
        preguntar("Se ha borrado el historial, pero no las cookies ni la caché. Abre una pestaña normal y vuelve a intentarlo.", MB_OK | MB_ICONWARNING);
    }
}

// ───────────────────────────── Interfaz ─────────────────────────────

impl App {
    fn id(&mut self) -> u32 {
        self.siguiente_id += 1;
        self.siguiente_id
    }
    fn px(&self, x: i32) -> i32 {
        (x as f32 * self.escala).round() as i32
    }
    fn tira(&self) -> i32 {
        self.px(38)
    }
    fn barra(&self) -> i32 {
        if self.completa.is_some() {
            0
        } else {
            self.px(84)
        }
    }
    fn zona_web(&self) -> RECT {
        RECT { left: 0, top: self.barra(), right: self.ancho, bottom: self.alto.max(self.barra()) }
    }

    /// Índice en `grupos` del grupo de la pestaña `i`, si pertenece a alguno.
    fn grupo_de(&self, i: usize) -> Option<usize> {
        self.pestanas.get(i).and_then(|p| p.grupo).and_then(|id| self.grupos.iter().position(|g| g.id == id))
    }
    /// ¿La pestaña `i` está oculta por tener su grupo plegado?
    fn plegado(&self, i: usize) -> bool {
        self.grupo_de(i).is_some_and(|gi| self.grupos[gi].plegado)
    }
    /// Ancho del chip del grupo `gi`: un botón pequeño si no tiene nombre, o el ancho del texto.
    fn ancho_chip(&self, gi: usize) -> i32 {
        let g = &self.grupos[gi];
        if g.nombre.is_empty() {
            self.px(24)
        } else {
            (g.ancho_nombre + self.px(16)).clamp(self.px(40), self.px(180))
        }
    }

    /// Todas las zonas activas de la barra. Sirve tanto para pintar como para el ratón.
    fn zonas(&self) -> Vec<(Zona, RECT)> {
        let mut z = vec![];
        if self.completa.is_some() {
            return z;
        }
        let r = |x: i32, y: i32, w: i32, h: i32| RECT { left: x, top: y, right: x + w, bottom: y + h };
        let (m, b) = (self.px(8), self.px(30));
        let (y, h) = (self.px(5), self.tira() - self.px(5));
        // Ancho que se llevan los chips y cuántas pestañas se ven (las de un grupo plegado no).
        let mut ancho_chips = 0;
        let mut visibles = 0;
        let mut prev: Option<usize> = None;
        for i in 0..self.pestanas.len() {
            let g = self.grupo_de(i);
            if g != prev {
                if let Some(gi) = g {
                    ancho_chips += self.ancho_chip(gi) + self.px(4);
                }
            }
            prev = g;
            if !self.plegado(i) {
                visibles += 1;
            }
        }
        let ancho = ((self.ancho - 2 * m - b - self.px(4) - ancho_chips) / visibles.max(1)).clamp(self.px(14), self.px(230));
        let mut x = m;
        prev = None;
        for i in 0..self.pestanas.len() {
            let g = self.grupo_de(i);
            if g != prev {
                if let Some(gi) = g {
                    z.push((Zona::Grupo(gi), r(x, y, self.ancho_chip(gi), h)));
                    x += self.ancho_chip(gi) + self.px(4);
                }
            }
            prev = g;
            if self.plegado(i) {
                continue;
            }
            if ancho >= self.px(80) || (i == self.activa && ancho >= self.px(48)) {
                z.push((Zona::CerrarPestana(i), r(x + ancho - self.px(28), y + (h - self.px(22)) / 2, self.px(22), self.px(22))));
            }
            z.push((Zona::Pestana(i), r(x, y, ancho - self.px(2), h)));
            x += ancho;
        }
        z.push((Zona::Nueva, r(x + self.px(2), y + (h - self.px(26)) / 2, self.px(28), self.px(26))));
        let (y, l) = (self.tira() + self.px(6), self.px(34));
        let mut x = m;
        for q in [Zona::Atras, Zona::Adelante, Zona::Recargar] {
            z.push((q, r(x, y, l, l)));
            x += l + self.px(2);
        }
        let mut d = self.ancho - m - l;
        z.push((Zona::Menu, r(d, y, l, l)));
        d -= self.px(68) + self.px(2);
        z.push((Zona::Escudo, r(d, y, self.px(68), l)));
        let campo = r(x + self.px(6), y, (d - x - self.px(14)).max(self.px(60)), l);
        z.push((Zona::Estrella, r(campo.right - l, y, l, l)));
        z.push((Zona::Campo, campo));
        z
    }

    fn zona_en(&self, x: i32, y: i32) -> Zona {
        self.zonas().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map_or(Zona::Nada, |z| z.0)
    }

    fn pintar(&self, l: &Lienzo) {
        let z = self.zonas();
        let act = &self.pestanas[self.activa];
        l.rect(RECT { left: 0, top: 0, right: self.ancho, bottom: self.tira() }, FONDO);
        l.rect(RECT { left: 0, top: self.tira(), right: self.ancho, bottom: self.barra() }, BARRA);
        let px = |x| self.px(x);
        // Fondo tenue de cada grupo, detrás de su chip y de sus pestañas visibles.
        for (gi, g) in self.grupos.iter().enumerate() {
            let (mut izq, mut der) = (i32::MAX, i32::MIN);
            for (q, rr) in &z {
                let dentro = matches!(*q, Zona::Grupo(k) if k == gi) || matches!(*q, Zona::Pestana(k) if self.grupo_de(k) == Some(gi));
                if dentro {
                    izq = izq.min(rr.left);
                    der = der.max(rr.right);
                }
            }
            if der > izq {
                let fondo = mezcla(FONDO, GRUPOS[(g.color as usize) % GRUPOS.len()], 0.22);
                l.redondo(RECT { left: izq - px(3), top: px(3), right: der + px(3), bottom: self.tira() - px(1) }, 8.0 * self.escala, fondo, false);
            }
        }
        for (q, r) in z.iter().rev() {
            let (r, enc) = (*r, self.encima == *q);
            let boton = |i: Icono, activo: bool| {
                if enc && activo {
                    l.redondo(r, 6.0 * self.escala, ENCIMA, false);
                }
                l.icono(i, r, if activo { TEXTO } else { APAGADO });
            };
            match *q {
                Zona::Grupo(gi) => {
                    let g = &self.grupos[gi];
                    let base = GRUPOS[(g.color as usize) % GRUPOS.len()];
                    let col = if enc { mezcla(base, TEXTO, 0.18) } else { base };
                    if g.nombre.is_empty() {
                        let cy = (r.top + r.bottom) / 2;
                        l.redondo(RECT { left: r.left + px(3), top: cy - px(7), right: r.right - px(1), bottom: cy + px(7) }, 7.0 * self.escala, col, false);
                    } else {
                        l.redondo(r, 8.0 * self.escala, col, false);
                        // El nombre va en color oscuro sobre el chip claro.
                        l.texto(&g.nombre, RECT { left: r.left + px(8), top: r.top, right: r.right - px(6), bottom: r.bottom }, self.fuente, FONDO, false);
                    }
                }
                Zona::Pestana(i) => {
                    let p = &self.pestanas[i];
                    let es = i == self.activa;
                    let sobre = enc || self.encima == Zona::CerrarPestana(i);
                    if es {
                        l.redondo(r, 8.0 * self.escala, BARRA, true);
                    } else if sobre {
                        l.redondo(r, 8.0 * self.escala, PESTANA_ENCIMA, true);
                    }
                    let ancho = r.right - r.left;
                    let lado = px(16);
                    let ix = if ancho < px(48) { r.left + (ancho - lado) / 2 } else { r.left + px(12) };
                    let iy = r.top + (r.bottom - r.top - lado) / 2;
                    let ri = RECT { left: ix, top: iy, right: ix + lado, bottom: iy + lado };
                    let tenue = p.suspendida || (p.ctrl.is_none() && !p.creando && !es);
                    let c = if es { TEXTO } else if tenue { APAGADO } else { TENUE };
                    if ancho >= px(20) {
                        if p.cargando {
                            let m = px(4);
                            l.redondo(RECT { left: ri.left + m, top: ri.top + m, right: ri.right - m, bottom: ri.bottom - m }, 4.0 * self.escala, ACENTO, false);
                        } else if p.audio {
                            l.icono(Icono::Sonido, ri, ACENTO);
                        } else if let Some(im) = &p.icono {
                            l.imagen(im, ri);
                        } else {
                            let inicial: String = p.titulo.chars().find(|c| c.is_alphanumeric()).unwrap_or('·').to_uppercase().collect();
                            l.redondo(ri, 4.0 * self.escala, if p.privada { PRIVADO } else { ENCIMA }, false);
                            l.texto(&inicial, ri, self.fuente_mini, if p.privada { FONDO } else { c }, true);
                        }
                    }
                    if ancho >= px(64) {
                        let cierra = z.iter().any(|k| k.0 == Zona::CerrarPestana(i));
                        let rt = RECT { left: ri.right + px(8), top: r.top, right: r.right - if cierra { px(30) } else { px(6) }, bottom: r.bottom };
                        let t = if p.titulo.is_empty() { &p.url } else { &p.titulo };
                        l.texto(t, rt, self.fuente, if p.privada && !tenue { PRIVADO } else { c }, false);
                    }
                }
                Zona::CerrarPestana(i) => {
                    let sobre = enc || self.encima == Zona::Pestana(i);
                    if enc {
                        l.redondo(r, 5.0 * self.escala, ENCIMA, false);
                    }
                    if sobre || i == self.activa {
                        l.icono(Icono::Cerrar, r, if enc { TEXTO } else { TENUE });
                    }
                }
                Zona::Nueva => boton(Icono::Mas, true),
                Zona::Atras => boton(Icono::Atras, act.atras),
                Zona::Adelante => boton(Icono::Adelante, act.adelante),
                Zona::Recargar => boton(if act.cargando { Icono::Parar } else { Icono::Recargar }, true),
                Zona::Menu => boton(Icono::Menu, true),
                Zona::Campo => {
                    l.redondo(r, 8.0 * self.escala, CAMPO, false);
                    if act.url.starts_with("http://") || (act.url.starts_with("https://") && !act.url.starts_with(paginas::ORIGEN)) {
                        let seguro = act.url.starts_with("https://");
                        l.icono(Icono::Candado(seguro), RECT { left: r.left + px(4), top: r.top, right: r.left + px(32), bottom: r.bottom }, if seguro { TENUE } else { ACENTO });
                    }
                }
                Zona::Estrella => {
                    let web = dir::es_web(&act.url) && !act.url.starts_with(paginas::ORIGEN);
                    if web {
                        let si = self.favoritos.iter().any(|f| f.url == act.url);
                        l.icono(Icono::Estrella(si), r, if si { ACENTO } else if enc { TEXTO } else { TENUE });
                    }
                }
                Zona::Escudo => {
                    let si = !self.ajustes.sin_escudo.contains(&dir::sitio(&act.url));
                    if enc {
                        l.redondo(r, 6.0 * self.escala, ENCIMA, false);
                    }
                    let c = if si { ACENTO } else { APAGADO };
                    l.icono(Icono::Escudo(si), RECT { left: r.left + px(4), top: r.top, right: r.left + px(32), bottom: r.bottom }, c);
                    let n = if !si { "off".into() } else if act.bloqueados > 999 { "999+".into() } else { act.bloqueados.to_string() };
                    l.texto(&n, RECT { left: r.left + px(34), top: r.top, right: r.right, bottom: r.bottom }, self.fuente, if si { TEXTO } else { TENUE }, false);
                }
                Zona::Nada => {}
            }
        }
    }
}

fn cambiar_escala(ppp: u32) {
    let viejas = app(|a| {
        a.escala = ppp as f32 / 96.0;
        (a.fuente, a.fuente_mini)
    });
    let crea = |t: f32, peso: i32| unsafe {
        CreateFontW(-(t * ppp as f32 / 96.0).round() as i32, 0, 0, 0, peso, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"))
    };
    let (f, m) = (crea(13.0, 400), crea(10.0, 600));
    let e = app(|a| {
        a.fuente = f;
        a.fuente_mini = m;
        a.edit
    });
    unsafe {
        SendMessageW(e, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
        for v in [viejas.0, viejas.1] {
            if !v.is_invalid() {
                let _ = DeleteObject(v.into());
            }
        }
    }
    remedir_grupos();
    colocar();
}

/// Recoloca el cuadro de dirección y la web según el tamaño actual.
fn colocar() {
    let h = ventana();
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut r);
        if IsIconic(h).as_bool() {
            return;
        }
    }
    let (e, c, web, ctrl) = app(|a| {
        a.ancho = r.right;
        a.alto = r.bottom;
        let c = a.zonas().into_iter().find(|z| z.0 == Zona::Campo).map(|z| z.1).map(|c| {
            let alto = a.px(19);
            (c.left + a.px(34), c.top + (c.bottom - c.top - alto) / 2, (c.right - c.left - a.px(72)).max(1), alto)
        });
        (a.edit, c, a.zona_web(), a.pestanas.get(a.activa).and_then(|p| p.ctrl.clone()))
    });
    unsafe {
        if let Some((x, y, w, al)) = c {
            let _ = SetWindowPos(e, None, x, y, w, al, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if let Some(c) = ctrl {
            let _ = c.SetBounds(web);
        }
        let _ = InvalidateRect(Some(h), None, false);
    }
}

/// Teclas y clics que hay que atender antes que los controles.
fn antes_de_despachar(m: &MSG) -> bool {
    if !hay_app() {
        return false;
    }
    let e = app(|a| a.edit);
    if m.hwnd == e {
        if m.message == WM_KEYDOWN || (m.message == WM_SYSKEYDOWN && m.wParam.0 as u16 == VK_RETURN.0) {
            let k = VIRTUAL_KEY(m.wParam.0 as u16);
            app(|a| a.borrando = k == VK_BACK || k == VK_DELETE);
            if k == VK_RETURN {
                let t = texto_barra();
                let (id, u, nueva) = app(|a| (a.pestanas[a.activa].id, dir::interpretar(&t, a.ajustes.url_buscador()), unsafe { GetKeyState(VK_MENU.0 as i32) } < 0));
                if nueva {
                    abrir(&u, false, true);
                } else {
                    navegar(id, &u);
                    enfocar_web();
                    refrescar(true);
                }
                return true;
            }
            if k == VK_ESCAPE {
                refrescar(true);
                enfocar_web();
                return true;
            }
        }
        if m.message == WM_LBUTTONDOWN && unsafe { GetFocus() } != e {
            // Primer clic: seleccionar toda la dirección.
            enfocar_barra();
            return true;
        }
    }
    if m.message == WM_KEYDOWN || m.message == WM_SYSKEYDOWN {
        if let Some(o) = atajo(m.wParam.0 as u16) {
            ejecutar(o);
            return true;
        }
    }
    false
}

fn completar_texto() {
    let t = texto_barra();
    let c = app(|a| if a.borrando { None } else { datos::completar(&t, &a.favoritos, &a.historial) });
    if let Some(c) = c.filter(|c| *c != t) {
        let e = app(|a| a.edit);
        unsafe {
            // Solo si el cursor está al final de lo escrito.
            let (mut ini, mut fin) = (0u32, 0u32);
            SendMessageW(e, EM_GETSEL, Some(WPARAM(&mut ini as *mut _ as usize)), Some(LPARAM(&mut fin as *mut _ as isize)));
            let n = t.encode_utf16().count();
            if fin as usize == n {
                poner_texto(&c);
                SendMessageW(e, EM_SETSEL, Some(WPARAM(n)), Some(LPARAM(-1)));
            }
        }
    }
}

fn soltar(z: Zona) {
    match z {
        Zona::CerrarPestana(i) => cerrar(i),
        Zona::Nueva => ejecutar(Orden::Nueva),
        Zona::Atras => ejecutar(Orden::Atras),
        Zona::Adelante => ejecutar(Orden::Adelante),
        Zona::Recargar => {
            let (c, v) = app(|a| (a.pestanas[a.activa].cargando, a.pestanas[a.activa].vista.clone()));
            match v {
                Some(v) if c => unsafe {
                    let _ = v.Stop();
                },
                _ => ejecutar(Orden::Recargar),
            }
        }
        Zona::Campo => enfocar_barra(),
        Zona::Escudo => cambiar_escudo(),
        Zona::Estrella => ejecutar(Orden::Favorito),
        Zona::Menu => menu(),
        Zona::Grupo(gi) => alternar_plegado(gi),
        Zona::Pestana(_) | Zona::Nada => {}
    }
}

extern "system" fn procedimiento(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if !hay_app() {
            return DefWindowProcW(h, m, w, l);
        }
        let (mx, my) = ((l.0 & 0xFFFF) as i16 as i32, (l.0 >> 16 & 0xFFFF) as i16 as i32);
        match m {
            WM_TAREA => {
                let f = COLA.with(|c| c.borrow_mut().pop_front());
                if let Some(f) = f {
                    f();
                }
            }
            WM_LISTAS => listas_listas(w.0 == 1),
            WM_TIMER => mantenimiento(),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut p);
                let (an, ba, web, e) = app(|a| (a.ancho, a.barra(), a.zona_web(), a.escala));
                if p.rcPaint.bottom > ba {
                    let b = CreateSolidBrush(cr(BARRA));
                    FillRect(dc, &web, b);
                    let _ = DeleteObject(b.into());
                }
                if ba > 0 && p.rcPaint.top < ba {
                    let li = Lienzo::nuevo(dc, an, ba, e);
                    app(|a| a.pintar(&li));
                    li.copiar(dc, an, ba);
                }
                let _ = EndPaint(h, &p);
            }
            WM_CTLCOLOREDIT => {
                thread_local!(static PINCEL: HBRUSH = unsafe { CreateSolidBrush(cr(CAMPO)) });
                let dc = HDC(w.0 as *mut _);
                SetTextColor(dc, cr(TEXTO));
                SetBkColor(dc, cr(CAMPO));
                return LRESULT(PINCEL.with(|p| p.0 as isize));
            }
            WM_COMMAND => {
                let n = (w.0 >> 16) as u32;
                let ctrl = HWND(l.0 as *mut _);
                if n == EN_CHANGE && ctrl == app(|a| a.edit) && !app(|a| a.mudo) {
                    completar_texto();
                }
            }
            WM_SIZE => {
                let v = app(|a| a.pestanas.get(a.activa).and_then(|p| p.ctrl.clone()));
                if let Some(c) = v {
                    let _ = c.SetIsVisible(w.0 as u32 != SIZE_MINIMIZED);
                }
                colocar();
            }
            WM_MOVE => {
                if let Some(c) = app(|a| a.pestanas.get(a.activa).and_then(|p| p.ctrl.clone())) {
                    let _ = c.NotifyParentWindowPositionChanged();
                }
            }
            WM_DPICHANGED => {
                let r = *(l.0 as *const RECT);
                cambiar_escala((w.0 & 0xFFFF) as u32);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_GETMINMAXINFO => {
                let e = app(|a| a.escala);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (480.0 * e) as i32, y: (320.0 * e) as i32 };
            }
            WM_SETFOCUS => enfocar_web_si_hay(),
            WM_MOUSEMOVE => {
                let (cambia, sigue) = app(|a| {
                    let z = a.zona_en(mx, my);
                    let mut c = z != a.encima;
                    a.encima = z;
                    // Arrastrar una pestaña la cambia de sitio, salvo que rompa un grupo.
                    if let (Zona::Pestana(i), Zona::Pestana(j) | Zona::CerrarPestana(j)) = (a.pulsada, z) {
                        if i != j && w.0 & 1 != 0 {
                            let p = a.pestanas.remove(i);
                            a.pestanas.insert(j, p);
                            if contiguo(a) {
                                a.activa = j;
                                a.pulsada = Zona::Pestana(j);
                                a.guardar_sesion = true;
                                c = true;
                            } else {
                                let p = a.pestanas.remove(j);
                                a.pestanas.insert(i, p);
                            }
                        }
                    }
                    (c, std::mem::replace(&mut a.siguiendo, true))
                });
                if !sigue {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                if cambia {
                    repintar();
                }
            }
            WM_MOUSELEAVE => {
                app(|a| {
                    a.siguiendo = false;
                    a.encima = Zona::Nada;
                });
                repintar();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let z = app(|a| {
                    a.pulsada = a.zona_en(mx, my);
                    a.pulsada
                });
                SetCapture(h);
                if let Zona::Pestana(i) = z {
                    if i != app(|a| a.activa) {
                        activar(i);
                    }
                } else if z == Zona::Nada && m == WM_LBUTTONDBLCLK && my < app(|a| a.tira()) {
                    ejecutar(Orden::Nueva);
                }
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let z = app(|a| {
                    let p = std::mem::replace(&mut a.pulsada, Zona::Nada);
                    if a.zona_en(mx, my) == p { p } else { Zona::Nada }
                });
                soltar(z);
            }
            WM_MBUTTONUP => {
                if let Zona::Pestana(i) | Zona::CerrarPestana(i) = app(|a| a.zona_en(mx, my)) {
                    cerrar(i);
                }
            }
            WM_RBUTTONUP => match app(|a| a.zona_en(mx, my)) {
                Zona::Pestana(i) | Zona::CerrarPestana(i) => menu_pestana(i, mx, my),
                Zona::Grupo(gi) => menu_grupo(gi, mx, my),
                _ => {}
            },
            WM_COPYDATA => {
                let c = &*(l.0 as *const COPYDATASTRUCT);
                if c.dwData == WM_ABRIR {
                    let u = if c.cbData > 0 && !c.lpData.is_null() && c.cbData < 1 << 16 {
                        String::from_utf16_lossy(std::slice::from_raw_parts(c.lpData as *const u16, c.cbData as usize / 2))
                    } else {
                        String::new()
                    };
                    luego(move || {
                        let h = ventana();
                        if IsIconic(h).as_bool() {
                            let _ = ShowWindow(h, SW_RESTORE);
                        }
                        let _ = SetForegroundWindow(h);
                        if !u.is_empty() {
                            let u = app(|a| dir::interpretar(&u, a.ajustes.url_buscador()));
                            // Otro programa del equipo puede enviar este mensaje. Solo se abre lo que podría
                            // ser un enlace o un fichero: nunca páginas internas del motor (`edge://…`) ni
                            // `view-source:`, que servirían para abrir ajustes del motor o leer ficheros.
                            if dir::es_web(&u) || u.starts_with("file:///") || u.starts_with(paginas::ORIGEN) {
                                abrir(&u, false, true);
                            }
                        }
                    });
                    return LRESULT(1);
                }
            }
            WM_CLOSE => {
                let d: u32 = app(|a| a.pestanas.iter().map(|p| p.descargas).sum());
                if d > 0 && !preguntar("Hay descargas en curso. ¿Salir de todos modos?", MB_YESNO | MB_ICONQUESTION) {
                    return LRESULT(0);
                }
                app(|a| a.guardar_sesion = true);
                guardar_pendiente();
                let v: Vec<_> = app(|a| a.pestanas.iter_mut().filter_map(|p| p.ctrl.take()).collect());
                for c in v {
                    let _ = c.Close();
                }
                let _ = DestroyWindow(h);
            }
            WM_ENDSESSION if w.0 != 0 => {
                app(|a| a.guardar_sesion = true);
                guardar_pendiente();
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(h), RELOJ);
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

fn enfocar_web_si_hay() {
    if let Some(c) = app(|a| a.pestanas.get(a.activa).and_then(|p| p.ctrl.clone())) {
        unsafe {
            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
}
