//! Hilo trabajador COM persistente.
//!
//! Mantiene viva una unica sesion WUA con los objetos `IUpdate` de la ultima
//! busqueda (como hace `WuMgr` en su proceso principal), de modo que descargar,
//! instalar, desinstalar u ocultar no necesita volver a buscar. Todas las
//! operaciones se pueden cancelar y notifican progreso.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::UpdateAgent::{
    IUpdateSearcher, IUpdateService, IUpdateServiceManager2, IUpdateSession,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::manual;
use crate::net;
use crate::tweaks;
use crate::wu::{
    self, FoundUpdate, OpReport, OpResult, SearchOptions, SearchSnapshot, UpdateInfo, UpdateKey,
    WuError, WuResult,
};

pub const WM_APP_AGENT: u32 = WM_APP + 12;
pub const WM_APP_PROGRESS: u32 = WM_APP + 13;

/// Mensaje de progreso (se envia empaquetado en un Box por `WM_APP_PROGRESS`).
pub struct ProgressMsg {
    pub percent: i32,
    pub index: i32,
    pub cur_percent: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpKind {
    Download,
    Install,
    Uninstall,
    ManualDownload,
    ManualInstall,
    ManualUninstall,
}

impl OpKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Download => t!("Descargar"),
            Self::Install => t!("Instalar"),
            Self::Uninstall => t!("Desinstalar"),
            Self::ManualDownload => t!("Descargar (manual)"),
            Self::ManualInstall => t!("Instalar (manual)"),
            Self::ManualUninstall => t!("Desinstalar (manual)"),
        }
    }

    /// La accion pedida, sin el modo: `start_op` vuelve a elegir WUA o manual segun la config.
    pub fn base(self) -> Self {
        match self {
            Self::ManualDownload => Self::Download,
            Self::ManualInstall => Self::Install,
            Self::ManualUninstall => Self::Uninstall,
            x => x,
        }
    }
}

pub enum Cmd {
    Search {
        opts: SearchOptions,
        cab_download: bool,
    },
    Download {
        keys: Vec<UpdateKey>,
        install: bool,
    },
    Uninstall {
        keys: Vec<UpdateKey>,
    },
    Hide {
        keys: Vec<UpdateKey>,
        hidden: bool,
    },
    DownloadCab,
    Manual {
        kind: OpKind,
        keys: Vec<UpdateKey>,
    },
    Shutdown,
}

pub enum AgentEvent {
    Search {
        res: Result<SearchSnapshot, String>,
        cancelled: bool,
        ms: u128,
        /// La busqueda fallida dejo al agente sin resultados (se dio de baja el servicio
        /// offline anterior): la ventana tiene que vaciar la lista que muestra.
        lists_lost: bool,
    },
    Op {
        kind: OpKind,
        res: Result<OpReport, String>,
        cancelled: bool,
        snapshot: Option<SearchSnapshot>,
    },
    Hide {
        hidden: bool,
        res: Result<(Vec<String>, Vec<String>), String>,
        snapshot: Option<SearchSnapshot>,
    },
    Cab {
        res: Result<(String, u64), String>,
        cancelled: bool,
    },
    /// Aviso para el registro de actividad (p. ej. recuperacion del servicio).
    Note(String),
}

/// Numeros de orden para que «Cancelar» afecte solo a la orden a la que se refiere.
#[derive(Default)]
struct Seq {
    /// Ordenes enviadas al hilo COM.
    sent: AtomicU64,
    /// Orden que estaba en marcha (o en cola) cuando se pulso Cancelar.
    cancel_for: AtomicU64,
}

#[derive(Clone)]
pub struct AgentHandle {
    tx: Sender<Cmd>,
    cancel: Arc<AtomicBool>,
    seq: Arc<Seq>,
    /// Se pone a true cuando el hilo COM ha terminado (incluida su limpieza).
    done: Arc<(Mutex<bool>, Condvar)>,
}

impl AgentHandle {
    fn send(&self, c: Cmd) -> bool {
        self.seq.sent.fetch_add(1, Ordering::AcqRel);
        self.tx.send(c).is_ok()
    }
    pub fn search(&self, opts: SearchOptions, cab_download: bool) -> bool {
        self.send(Cmd::Search { opts, cab_download })
    }
    pub fn download(&self, keys: Vec<UpdateKey>, install: bool) -> bool {
        self.send(Cmd::Download { keys, install })
    }
    pub fn uninstall(&self, keys: Vec<UpdateKey>) -> bool {
        self.send(Cmd::Uninstall { keys })
    }
    pub fn hide(&self, keys: Vec<UpdateKey>, hidden: bool) -> bool {
        self.send(Cmd::Hide { keys, hidden })
    }
    pub fn download_cab(&self) -> bool {
        self.send(Cmd::DownloadCab)
    }
    pub fn manual(&self, kind: OpKind, keys: Vec<UpdateKey>) -> bool {
        self.send(Cmd::Manual { kind, keys })
    }
    /// Cancela la ultima orden enviada, aunque el hilo COM aun no la haya recogido; si
    /// ya habia terminado, no afecta a la siguiente.
    pub fn request_cancel(&self) {
        self.seq
            .cancel_for
            .store(self.seq.sent.load(Ordering::Acquire), Ordering::Release);
        self.cancel.store(true, Ordering::Relaxed);
    }
    /// Pide al hilo COM que termine (cancelando lo que este haciendo) y espera hasta
    /// `timeout` a que acabe su limpieza (baja del servicio offline): si el proceso
    /// saliera antes, el servicio podria quedarse registrado en WUA.
    pub fn shutdown(&self, timeout: Duration) {
        self.request_cancel();
        let _ = self.tx.send(Cmd::Shutdown);
        let (lock, cv) = &*self.done;
        if let Ok(g) = lock.lock() {
            let _ = cv.wait_timeout_while(g, timeout, |done| !*done);
        }
    }
}

/// Marca el hilo como terminado al salir de su funcion (tambien si sale por error).
struct DoneGuard(Arc<(Mutex<bool>, Condvar)>);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        let (lock, cv) = &*self.0;
        if let Ok(mut d) = lock.lock() {
            *d = true;
        }
        cv.notify_all();
    }
}

pub fn spawn(hwnd: isize) -> AgentHandle {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel2 = cancel.clone();
    let seq = Arc::new(Seq::default());
    let seq2 = seq.clone();
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let guard = DoneGuard(done.clone());
    thread::spawn(move || {
        let _guard = guard;
        let fail = |e: String| {
            post_agent(
                hwnd,
                AgentEvent::Search {
                    res: Err(tf!("no se pudo iniciar el agente COM: {e}")),
                    cancelled: false,
                    ms: 0,
                    lists_lost: false,
                },
            );
        };
        // La sesion de WUA se abre al arrancar, salvo con wuauserv deshabilitado: abrirla
        // hace que el cliente de Windows Update vuelva a habilitar el servicio, y un
        // «deshabilitar wuauserv» recien aplicado quedaria deshecho al momento. Entonces
        // se abre con la primera orden (una busqueda despues de habilitarlo).
        let open = |cancel: Arc<AtomicBool>| -> Result<Worker, String> {
            let mut w = Worker::new(hwnd, cancel).map_err(|e| e.to_string())?;
            // Restos de una ejecucion anterior que no pudo limpiar (como hace WuMgr al arrancar).
            if let Ok(m) = w.ensure_mgr() {
                wu::remove_stale_offline(&m);
            }
            Ok(w)
        };
        let mut worker: Option<Worker> = None;
        if !tweaks::wuauserv_disabled() {
            match open(cancel2.clone()) {
                Ok(w) => worker = Some(w),
                Err(e) => {
                    fail(e);
                    return;
                }
            }
        }
        let mut started = 0u64;
        while let Ok(cmd) = rx.recv() {
            if matches!(cmd, Cmd::Shutdown) {
                break;
            }
            started += 1;
            if worker.is_none() {
                match open(cancel2.clone()) {
                    Ok(w) => worker = Some(w),
                    Err(e) => {
                        fail(e);
                        continue;
                    }
                }
            }
            let Some(w) = worker.as_mut() else {
                continue;
            };
            // Cancelar pulsado para esta orden mientras esperaba en la cola: se respeta.
            // Uno pulsado para la anterior, ya terminada, se descarta.
            w.cancel.store(
                seq2.cancel_for.load(Ordering::Acquire) == started,
                Ordering::Relaxed,
            );
            w.handle(cmd);
        }
        // limpieza
        if let Some(w) = worker.as_mut()
            && let Some(m) = &w.mgr
        {
            w.lists.clear();
            wu::remove_offline(m, w.offline.take());
        }
    });
    AgentHandle {
        tx,
        cancel,
        seq,
        done,
    }
}

/// Clave de este proceso para los mensajes que llevan un puntero en `lparam`. La
/// ventana solo convierte `lparam` en un `Box` si `wparam` trae esta clave: otro
/// programa que le mande un `WM_APP+n` no la conoce y su mensaje se descarta.
pub fn msg_key() -> usize {
    use std::hash::{BuildHasher, Hasher};
    static KEY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *KEY.get_or_init(|| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u32(std::process::id());
        (h.finish() as usize) | 1
    })
}

/// Avisa a la ventana. Si la cola esta llena se reintenta unos segundos: perder el aviso
/// de fin de una operacion dejaria la ventana «ocupada» para siempre.
fn post_agent(hwnd: isize, ev: AgentEvent) {
    let ptr = Box::into_raw(Box::new(ev));
    let h = HWND(hwnd as *mut std::ffi::c_void);
    for i in 0..50 {
        let ok = unsafe {
            PostMessageW(
                Some(h),
                WM_APP_AGENT,
                WPARAM(msg_key()),
                LPARAM(ptr as isize),
            )
        };
        if ok.is_ok() {
            return;
        }
        // Ventana ya cerrada: no hay a quien avisar.
        if !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(h)) }.as_bool() {
            break;
        }
        thread::sleep(Duration::from_millis(20 + i * 4));
    }
    unsafe {
        drop(Box::from_raw(ptr));
    }
}

/// Porcentaje de un bloque leido de wsusscn2.cab: se manda solo cuando cambia (antes
/// era un mensaje por bloque, decenas de miles por descarga).
fn post_cab_progress(hwnd: isize, got: u64, total: u64, last: &mut i32) {
    let pct = cab_percent(got, total);
    if pct != *last {
        *last = pct;
        post_progress(hwnd, pct, -1, 0);
    }
}

fn cab_percent(got: u64, total: u64) -> i32 {
    if total > 0 {
        ((i128::from(got) * 100) / i128::from(total)).clamp(0, 100) as i32
    } else {
        0
    }
}

fn post_progress(hwnd: isize, percent: i32, index: i32, cur_percent: i32) {
    let ptr = Box::into_raw(Box::new(ProgressMsg {
        percent,
        index,
        cur_percent,
    }));
    let ok = unsafe {
        PostMessageW(
            Some(HWND(hwnd as *mut std::ffi::c_void)),
            WM_APP_PROGRESS,
            WPARAM(msg_key()),
            LPARAM(ptr as isize),
        )
    };
    if ok.is_err() {
        unsafe {
            drop(Box::from_raw(ptr));
        }
    }
}

/// Descarga con errores seguida de instalacion: las que no se instalaron porque no se
/// descargaron llevan el error de la descarga (el de la instalacion no dice nada util).
fn merge_download_failures(inst: &mut OpReport, dl: &OpReport) {
    for (i, d) in inst.items.iter_mut().zip(&dl.items) {
        if !d.result.succeeded() && !i.result.succeeded() {
            i.result = d.result;
            i.hr = d.hr;
            i.detail = t!("no se instaló porque falló la descarga").into();
        }
    }
}

struct Worker {
    hwnd: isize,
    cancel: Arc<AtomicBool>,
    session: IUpdateSession,
    searcher: IUpdateSearcher,
    mgr: Option<IUpdateServiceManager2>,
    offline: Option<IUpdateService>,
    lists: Vec<FoundUpdate>,
    has_lists: bool,
    services: Vec<String>,
    /// Opciones de la ultima busqueda correcta (para rehacerla tras recuperar el servicio).
    last_search: Option<SearchOptions>,
}

impl Worker {
    fn new(hwnd: isize, cancel: Arc<AtomicBool>) -> WuResult<Self> {
        let session = wu::new_session()?;
        let searcher: IUpdateSearcher = unsafe { session.CreateUpdateSearcher()? };
        Ok(Self {
            hwnd,
            cancel,
            session,
            searcher,
            mgr: None,
            offline: None,
            lists: Vec::new(),
            has_lists: false,
            services: Vec::new(),
            last_search: None,
        })
    }

    /// Windows Update ha dejado de responder: reinicia `wuauserv` (solo con permisos de
    /// administrador) y vuelve a crear la sesion COM; los `IUpdate` anteriores ya no
    /// sirven. Cada paso va al registro de actividad.
    fn recover_service(&mut self, why: &str) -> Result<(), String> {
        let note = |hwnd, m: String| post_agent(hwnd, AgentEvent::Note(m));
        note(
            self.hwnd,
            tf!("Windows Update no responde ({why}); se intenta recuperar"),
        );
        let admin = unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() };
        // Si Windows esta instalando algo (este programa u otro), parar el servicio lo
        // cortaria a medias: entonces solo se vuelve a conectar. Si no contesta en 10 s
        // (colgado, que es cuando hace falta reiniciarlo) se sigue.
        let busy = admin && wu::installer_busy(Duration::from_secs(10)) == Some(true);
        if busy {
            note(
                self.hwnd,
                t!("Windows está instalando actualizaciones; no se reinicia el servicio, solo se vuelve a conectar")
                    .into(),
            );
        } else if admin {
            match tweaks::restart_wuauserv() {
                Ok(steps) => note(
                    self.hwnd,
                    tf!("Servicio Windows Update reiniciado: {}", steps.join(", ")),
                ),
                Err(e) => note(self.hwnd, tf!("No se pudo reiniciar Windows Update: {e}")),
            }
        } else {
            note(
                self.hwnd,
                t!(
                    "Sin permisos de administrador no se reinicia el servicio; solo se vuelve a conectar")
                .into(),
            );
        }
        // Los objetos del servicio caido ya no sirven: se sueltan antes de crear los
        // nuevos, para que si esto falla no se sigan usando (la busqueda siguiente pide
        // buscar de nuevo en vez de fallar con objetos muertos).
        // El servicio offline se intenta dar de baja con los objetos viejos (si el servicio
        // no se reinicio, aun sirven); si no se puede, lo hace `remove_stale_offline` con
        // el gestor nuevo, que tambien quita los de este proceso.
        if let (Some(m), Some(svc)) = (self.mgr.take(), self.offline.take()) {
            wu::remove_offline(&m, Some(svc));
        }
        self.mgr = None;
        self.offline = None;
        self.lists.clear();
        self.has_lists = false;
        self.services.clear();
        let session = wu::new_session().map_err(|e| e.to_string())?;
        let searcher = unsafe { session.CreateUpdateSearcher() }.map_err(|e| e.to_string())?;
        self.session = session;
        self.searcher = searcher;
        let m = self.ensure_mgr().map_err(|e| e.to_string())?;
        wu::remove_stale_offline(&m);
        Ok(())
    }

    /// Tras una descarga/instalacion/desinstalacion que fallo porque el servicio cayo
    /// (error, o informe de WUA con un codigo de servicio): recupera y repite la ultima
    /// busqueda, para que "Reintentar" encuentre las actualizaciones.
    fn recover_after_op(&mut self, res: WuResult<OpReport>) -> WuResult<OpReport> {
        let why = match &res {
            Err(e) if !e.is_cancelled() && e.is_service_failure() => e.to_string(),
            // «Servicio parado» con el servicio en marcha (4 = SERVICE_RUNNING) no viene de
            // una caida: no se reinicia nada. Los de «no contesta» (RPC, tiempo agotado) si
            // se recuperan: un servicio colgado tambien figura en marcha.
            Ok(r)
                if r.service_failed()
                    && r.call_result != OpResult::Aborted
                    && !(wu::is_service_stopped_code(r.call_hr)
                        && tweaks::service_state("wuauserv").ok() == Some(4)) =>
            {
                format!("0x{:08X}", r.call_hr)
            }
            _ => return res,
        };
        if self.cancel.load(Ordering::Relaxed) {
            return res;
        }
        let tail = self.recover_and_search(&why);
        match res {
            // El informe de WUA se conserva (detalles por actualizacion) y lo hecho va al
            // registro de actividad.
            Ok(r) => {
                post_agent(
                    self.hwnd,
                    AgentEvent::Note(format!("Windows Update {tail}")),
                );
                Ok(r)
            }
            Err(e) => Err(WuError::Msg(tf!(
                "{e}\n\nWindows Update dejó de responder: {tail}."
            ))),
        }
    }

    /// Recupera el servicio y repite la ultima busqueda. Devuelve como ha ido, para
    /// completar «Windows Update …».
    fn recover_and_search(&mut self, why: &str) -> String {
        if let Err(m) = self.recover_service(why) {
            tf!("no se pudo recuperar ({m})")
        } else {
            let again = match self.last_search.clone() {
                Some(o) if !self.cancel.load(Ordering::Relaxed) => {
                    post_agent(
                        self.hwnd,
                        AgentEvent::Note(t!("Se vuelve a buscar actualizaciones").into()),
                    );
                    self.search_inner(&o, false).is_ok()
                }
                _ => false,
            };
            if again {
                t!("se ha recuperado y se ha vuelto a buscar; puedes reintentar").into()
            } else {
                t!("se ha recuperado; vuelve a buscar antes de reintentar").into()
            }
        }
    }

    fn ensure_mgr(&mut self) -> WuResult<IUpdateServiceManager2> {
        if let Some(m) = &self.mgr {
            return Ok(m.clone());
        }
        let m = wu::new_service_manager()?;
        self.mgr = Some(m.clone());
        Ok(m)
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Search { opts, cab_download } => self.do_search(&opts, cab_download),
            Cmd::Download { keys, install } => self.do_download(&keys, install),
            Cmd::Uninstall { keys } => self.do_uninstall(&keys),
            Cmd::Hide { keys, hidden } => self.do_hide(&keys, hidden),
            Cmd::DownloadCab => self.do_download_cab(),
            Cmd::Manual { kind, keys } => self.do_manual(kind, &keys),
            Cmd::Shutdown => {}
        }
    }

    fn service_names(&mut self) -> Vec<String> {
        if self.services.is_empty() {
            self.services = wu::list_services().unwrap_or_default();
        }
        self.services.clone()
    }

    fn snapshot(&self) -> SearchSnapshot {
        let mut s = wu::classify(&self.lists);
        s.services.clone_from(&self.services);
        s
    }

    fn refresh_and_snapshot(&mut self) -> Option<SearchSnapshot> {
        if !self.has_lists {
            return None;
        }
        // Si una no se puede releer, se queda con lo que se leyo en la busqueda (mejor que
        // publicarla sin titulo ni identificador).
        for f in &mut self.lists {
            if let Ok(info) = wu::try_read_info(&f.update) {
                f.info = info;
            }
        }
        let _ = self.service_names();
        Some(self.snapshot())
    }

    fn do_search(&mut self, opts: &SearchOptions, cab_download: bool) {
        let t0 = Instant::now();
        let mut res = self.search_inner(opts, cab_download);
        // La misma regla que tras una operacion (`recover_after_op`): un codigo de «servicio
        // parado» con el servicio en marcha no es una caida y no se reinicia nada.
        // Si se ha pulsado Cancelar, tampoco: el error puede venir de la propia cancelacion.
        if let Err(e) = &res
            && !e.is_cancelled()
            && !self.cancel.load(Ordering::Relaxed)
            && e.is_service_failure()
            && !(e.code().is_some_and(wu::is_service_stopped_code)
                && tweaks::service_state("wuauserv").ok() == Some(4))
        {
            // Una sola vez: si tras reiniciar sigue fallando, el error es el de verdad.
            let why = e.to_string();
            res = match self.recover_service(&why) {
                Ok(()) if self.cancel.load(Ordering::Relaxed) => Err(WuError::Cancelled),
                Ok(()) => {
                    post_agent(
                        self.hwnd,
                        AgentEvent::Note(t!("Se repite la búsqueda").into()),
                    );
                    self.search_inner(opts, false)
                }
                Err(m) => Err(WuError::Msg(tf!(
                    "{why}\n\nWindows Update no responde y no se pudo recuperar: {m}"
                ))),
            };
        }
        if res.is_ok() {
            self.last_search = Some(opts.clone());
        }
        let ms = t0.elapsed().as_millis();
        let ev = match res {
            Ok(snap) => AgentEvent::Search {
                res: Ok(snap),
                cancelled: false,
                ms,
                lists_lost: false,
            },
            Err(e) => {
                let c = e.is_cancelled() || self.cancel.load(Ordering::Relaxed);
                self.cancel.store(false, Ordering::Relaxed);
                AgentEvent::Search {
                    res: Err(e.to_string()),
                    cancelled: c,
                    ms,
                    lists_lost: !self.has_lists,
                }
            }
        };
        post_agent(self.hwnd, ev);
    }

    fn search_inner(
        &mut self,
        opts: &SearchOptions,
        cab_download: bool,
    ) -> WuResult<SearchSnapshot> {
        unsafe {
            self.searcher
                .SetIncludePotentiallySupersededUpdates(if opts.include_superseded {
                    windows::Win32::Foundation::VARIANT_TRUE
                } else {
                    windows::Win32::Foundation::VARIANT_FALSE
                })?;
        }
        let mgr = self.ensure_mgr()?;
        if opts.offline {
            // El servicio offline anterior se da de baja antes de descargar: si no, el cab
            // nuevo se escribiria encima del que todavia esta usando.
            self.drop_offline(&mgr);
            if cab_download {
                let dest = std::path::PathBuf::from(&opts.cab_path);
                let cancel = self.cancel.clone();
                let hwnd = self.hwnd;
                let mut last = -1;
                net::download(wu::OFFLINE_CAB_URL, &dest, &cancel, &mut |got, total| {
                    post_cab_progress(hwnd, got, total, &mut last);
                })
                .map_err(|e| {
                    if e == net::CANCELLED {
                        WuError::Cancelled
                    } else {
                        WuError::Msg(tf!("No se pudo descargar wsusscn2.cab: {e}"))
                    }
                })?;
            }
            if !std::path::Path::new(&opts.cab_path).exists() {
                return Err(WuError::Msg(tf!(
                    "No existe el catálogo offline {}.\nDescarga wsusscn2.cab o desactiva el modo offline.",
                    opts.cab_path
                )));
            }
            let svc = wu::setup_offline(&mgr, &self.searcher, &opts.cab_path)?;
            self.offline = Some(svc);
        } else {
            self.drop_offline(&mgr);
            wu::setup_online(&mgr, &self.searcher, opts.source.as_deref())?;
        }
        let (found, warning) =
            wu::run_search_job(&self.searcher, wu::GUI_SEARCH_QUERY, &self.cancel)?;
        self.lists = found;
        self.has_lists = true;
        self.services.clear();
        let _ = self.service_names();
        let mut snap = self.snapshot();
        snap.warning = warning;
        Ok(snap)
    }

    /// Indices de `self.lists` que coinciden con las claves y el predicado.
    fn select_indices(
        &self,
        keys: &[UpdateKey],
        pred: impl Fn(&UpdateInfo) -> bool,
    ) -> WuResult<Vec<usize>> {
        if !self.has_lists {
            return Err(WuError::Msg(
                t!("No hay resultados de búsqueda cargados; busca actualizaciones primero.").into(),
            ));
        }
        if keys.is_empty() {
            return Err(WuError::Msg(
                t!("ninguna actualizacion seleccionada").into(),
            ));
        }
        let mut idx = Vec::new();
        for (i, f) in self.lists.iter().enumerate() {
            if pred(&f.info) && keys.iter().any(|k| f.info.matches_key(k)) {
                idx.push(i);
            }
        }
        if idx.is_empty() {
            return Err(WuError::Msg(
                t!(
                    "No se encontró la actualización en la última búsqueda. Vuelve a buscar e inténtalo de nuevo.")
                .into(),
            ));
        }
        Ok(idx)
    }

    fn finish_op(&mut self, kind: OpKind, res: WuResult<OpReport>, cancelled: bool, refresh: bool) {
        let snapshot = if refresh {
            self.refresh_and_snapshot()
        } else {
            None
        };
        let (res, cancelled) = match res {
            Ok(r) => {
                let c = cancelled || r.call_result == OpResult::Aborted;
                (Ok(r), c)
            }
            Err(e) => {
                let c = e.is_cancelled();
                (Err(e.to_string()), cancelled || c)
            }
        };
        // Siempre: si se pulso Cancelar justo cuando el trabajo terminaba, el aviso no
        // debe quedarse puesto y abortar la siguiente operacion nada mas empezar.
        self.cancel.store(false, Ordering::Relaxed);
        post_agent(
            self.hwnd,
            AgentEvent::Op {
                kind,
                res,
                cancelled,
                snapshot,
            },
        );
    }

    fn do_download(&mut self, keys: &[UpdateKey], install: bool) {
        let kind = if install {
            OpKind::Install
        } else {
            OpKind::Download
        };
        let res = self.download_inner(keys, install);
        let res = self.recover_after_op(res);
        self.finish_op(kind, res, false, true);
    }

    fn download_inner(&self, keys: &[UpdateKey], install: bool) -> WuResult<OpReport> {
        let sel = self.select_indices(keys, |u| !u.installed && !u.hidden)?;
        let items: Vec<FoundUpdate> = sel.iter().map(|&i| self.lists[i].clone()).collect();
        let coll = wu::build_collection(&items, true)?;
        let titles: Vec<String> = items.iter().map(|i| i.info.title.clone()).collect();
        let hwnd = self.hwnd;
        let cancel = self.cancel.clone();
        let rep = wu::run_download_job(&coll, &titles, &cancel, &|p, i, c| {
            post_progress(hwnd, p, i, c);
        })?;
        // Cancelado durante la descarga (aunque esta llegara a terminar): no se instala.
        if rep.call_result == OpResult::Aborted || cancel.load(Ordering::Relaxed) {
            let mut rep = rep;
            if install {
                // El informe es el de la descarga: sin esto, «Instalar» saldria como
                // correcta sin haber instalado nada.
                rep.call_result = OpResult::Aborted;
                for it in &mut rep.items {
                    if it.result.succeeded() {
                        it.result = OpResult::Aborted;
                        it.detail = t!("descargada; no se instaló porque se canceló").into();
                    }
                }
            }
            return Ok(rep);
        }
        if !install {
            return Ok(rep);
        }
        if !rep.call_result.succeeded() {
            // El informe es el de la descarga: se dice por que no se ha instalado nada.
            let mut rep = rep;
            for it in &mut rep.items {
                if it.detail.is_empty() {
                    it.detail = if it.result.succeeded() {
                        t!("descargada; no se instaló porque falló la descarga de otras").into()
                    } else {
                        t!("no se instaló porque falló la descarga").into()
                    };
                }
            }
            return Ok(rep);
        }
        let mut inst = wu::run_install_job(&coll, &titles, &cancel, &|p, i, c| {
            post_progress(hwnd, p, i, c);
        })?;
        merge_download_failures(&mut inst, &rep);
        Ok(inst)
    }

    fn do_uninstall(&mut self, keys: &[UpdateKey]) {
        let res = self.uninstall_inner(keys);
        let res = self.recover_after_op(res);
        self.finish_op(OpKind::Uninstall, res, false, true);
    }

    fn uninstall_inner(&self, keys: &[UpdateKey]) -> WuResult<OpReport> {
        let sel = self.select_indices(keys, |u| u.installed)?;
        // Las que Windows Update no deja desinstalar no se le mandan (el trabajo entero
        // fallaria); salen en el informe como no desinstaladas.
        let (items, refused): (Vec<FoundUpdate>, Vec<FoundUpdate>) = sel
            .iter()
            .map(|&i| self.lists[i].clone())
            .partition(|f| f.info.uninstallable);
        let refused_outcomes = refused.iter().map(|f| wu::OpOutcome {
            title: f.info.title.clone(),
            result: OpResult::Failed,
            hr: wu::WU_E_UH_DOESNOTSUPPORTACTION,
            reboot_required: false,
            detail: t!(
                "Windows Update no permite desinstalarla; prueba con el modo manual (wusa) o desde Configuración."
            )
            .into(),
        });
        if items.is_empty() {
            return Ok(OpReport {
                call_result: OpResult::Failed,
                // Como la linea de ordenes (`wu::uninstall_items`).
                call_hr: wu::WU_E_UH_DOESNOTSUPPORTACTION,
                items: refused_outcomes.collect(),
                reboot_required: false,
            });
        }
        let coll = wu::build_collection(&items, false)?;
        let titles: Vec<String> = items.iter().map(|i| i.info.title.clone()).collect();
        let hwnd = self.hwnd;
        let cancel = self.cancel.clone();
        let mut rep = wu::run_uninstall_job(&coll, &titles, &cancel, &|p, i, c| {
            post_progress(hwnd, p, i, c);
        })?;
        if !refused.is_empty() {
            rep.items.extend(refused_outcomes);
            if rep.call_result == OpResult::Succeeded {
                rep.call_result = OpResult::SucceededWithErrors;
            }
        }
        Ok(rep)
    }

    fn do_hide(&mut self, keys: &[UpdateKey], hidden: bool) {
        let pred = move |u: &UpdateInfo| {
            if hidden {
                !u.installed && !u.hidden
            } else {
                u.hidden
            }
        };
        let mut ok_titles = Vec::new();
        let mut errs: Vec<String> = Vec::new();
        // Primer error de «servicio caido»: como tras una busqueda u operacion, se
        // recupera el servicio.
        let mut svc_fail: Option<String> = None;
        let res: Result<(Vec<String>, Vec<String>), String> = (|| {
            let sel = self.select_indices(keys, pred).map_err(|e| e.to_string())?;
            for &i in &sel {
                match wu::set_hidden_update(&self.lists[i], hidden) {
                    Ok(t) => ok_titles.push(t),
                    Err(e) => {
                        if svc_fail.is_none() && !e.is_cancelled() && e.is_service_failure() {
                            svc_fail = Some(e.to_string());
                        }
                        errs.push(format!("{}: {e}", self.lists[i].info.title));
                    }
                }
            }
            if ok_titles.is_empty() && !errs.is_empty() {
                return Err(errs.join("\n"));
            }
            Ok((ok_titles, errs))
        })();
        let res = match (svc_fail, res) {
            (Some(why), res) if !self.cancel.load(Ordering::Relaxed) => {
                let tail = self.recover_and_search(&why);
                match res {
                    Ok(r) => {
                        post_agent(
                            self.hwnd,
                            AgentEvent::Note(format!("Windows Update {tail}")),
                        );
                        Ok(r)
                    }
                    Err(e) => Err(tf!("{e}\n\nWindows Update dejó de responder: {tail}.")),
                }
            }
            (_, res) => res,
        };
        let snapshot = self.refresh_and_snapshot();
        post_agent(
            self.hwnd,
            AgentEvent::Hide {
                hidden,
                res,
                snapshot,
            },
        );
    }

    /// Da de baja el servicio offline registrado, si lo hay. Sus `IUpdate` dejan de valer.
    fn drop_offline(&mut self, mgr: &IUpdateServiceManager2) {
        if self.offline.is_some() {
            self.lists.clear();
            self.has_lists = false;
            wu::remove_offline(mgr, self.offline.take());
        }
    }

    fn do_download_cab(&mut self) {
        // No se escribe encima del cab que esta usando el servicio offline.
        if self.offline.is_some()
            && let Ok(mgr) = self.ensure_mgr()
        {
            self.drop_offline(&mgr);
        }
        let cancel = self.cancel.clone();
        let hwnd = self.hwnd;
        let mut last = -1;
        let (dest, res) = match crate::config::cab_download_path() {
            Ok(dest) => {
                let res = net::download(wu::OFFLINE_CAB_URL, &dest, &cancel, &mut |got, total| {
                    post_cab_progress(hwnd, got, total, &mut last);
                });
                (dest, res)
            }
            Err(e) => (std::path::PathBuf::new(), Err(e)),
        };
        let cancelled =
            self.cancel.load(Ordering::Relaxed) || matches!(&res, Err(e) if e == net::CANCELLED);
        self.cancel.store(false, Ordering::Relaxed);
        let ev = match res {
            Ok(n) => AgentEvent::Cab {
                res: Ok((dest.display().to_string(), n)),
                cancelled: false,
            },
            Err(e) => AgentEvent::Cab {
                res: Err(e),
                cancelled,
            },
        };
        post_agent(self.hwnd, ev);
    }

    fn do_manual(&self, kind: OpKind, keys: &[UpdateKey]) {
        let hwnd = self.hwnd;
        let cancel = self.cancel.clone();
        let infos: WuResult<Vec<UpdateInfo>> = (|| {
            let pred = |u: &UpdateInfo| match kind {
                OpKind::ManualUninstall => u.installed,
                _ => !u.installed && !u.hidden,
            };
            let sel = self.select_indices(keys, pred)?;
            Ok(sel.iter().map(|&i| self.lists[i].info.clone()).collect())
        })();
        let res: WuResult<OpReport> = match infos {
            Ok(list) => match kind {
                OpKind::ManualDownload => {
                    Ok(manual::manual_download(&list, &cancel, &mut |p, i, c| {
                        post_progress(hwnd, p, i, c);
                    }))
                }
                OpKind::ManualInstall => {
                    Ok(manual::manual_install(&list, &cancel, &mut |p, i, c| {
                        post_progress(hwnd, p, i, c);
                    }))
                }
                OpKind::ManualUninstall => {
                    Ok(manual::manual_uninstall(&list, &cancel, &mut |p, i, c| {
                        post_progress(hwnd, p, i, c);
                    }))
                }
                _ => Err(WuError::Msg(t!("operación manual no válida").into())),
            },
            Err(e) => Err(e),
        };
        let cancelled = self.cancel.load(Ordering::Relaxed)
            || matches!(&res, Ok(r) if r.call_result == OpResult::Aborted)
            || matches!(&res, Err(e) if e.is_cancelled());
        self.cancel.store(false, Ordering::Relaxed);
        post_agent(
            self.hwnd,
            AgentEvent::Op {
                kind,
                res: res.map_err(|e| e.to_string()),
                cancelled,
                snapshot: None,
            },
        );
    }

    #[allow(dead_code)]
    fn _session(&self) -> &IUpdateSession {
        &self.session
    }
}
