//! Envoltorio sobre la API COM del Agente de Windows Update (`WUApiLib`).
//!
//! Equivale a `WuAgent.cs` + `UpdateDownloader.cs` + `UpdateInstaller.cs` de `WuMgr`.
//! Todo el COM vive aqui; el resto del programa solo ve estructuras Rust normales.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance,
    CoInitializeEx,
};
use windows::Win32::System::UpdateAgent::{
    IDownloadCompletedCallback, IDownloadCompletedCallback_Impl, IDownloadCompletedCallbackArgs,
    IDownloadJob, IDownloadProgressChangedCallback, IDownloadProgressChangedCallback_Impl,
    IDownloadProgressChangedCallbackArgs, IDownloadResult, IInstallationCompletedCallback,
    IInstallationCompletedCallback_Impl, IInstallationCompletedCallbackArgs, IInstallationJob,
    IInstallationProgressChangedCallback, IInstallationProgressChangedCallback_Impl,
    IInstallationProgressChangedCallbackArgs, IInstallationResult, ISearchCompletedCallback,
    ISearchCompletedCallback_Impl, ISearchCompletedCallbackArgs, ISearchJob, ISearchResult,
    IUpdate, IUpdateCollection, IUpdateDownloadContent2, IUpdateDownloadResult,
    IUpdateInstallationResult, IUpdateSearcher, IUpdateService, IUpdateServiceManager2,
    IUpdateSession, UpdateCollection, UpdateServiceManager, UpdateSession,
    iiRequiresExclusiveHandling, irbAlwaysRequiresReboot, ssDefault, ssManagedServer, ssOthers,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, IUnknown, Interface, Ref, implement};
#[allow(unused_imports)]
use windows_core as _windows_core_crate;

use crate::config::normalize_kb;

const CLIENT_ID: &str = "ferreupd";

/// GUID del servicio Microsoft Update.
pub const MS_UPDATE_GUID: &str = "7971f918-a847-4430-9279-4a52d1efe18d";
/// Nombre del servicio de analisis offline que se registra temporalmente. Distinto del de
/// `WuMgr` («Offline Sync Service»): con el mismo nombre, cada programa daba de baja (como
/// resto de una ejecucion anterior) el que el otro estaba usando.
pub const OFFLINE_SVC_NAME: &str = "ferreupd Offline Sync Service";
/// El de `WuMgr` (y de ferreupd hasta la 0.5.0): no es un origen que se pueda elegir.
const WUMGR_OFFLINE_SVC_NAME: &str = "Offline Sync Service";

/// Nombre del servicio offline de esta instancia: `OFFLINE_SVC_NAME #<pid>`. La ventana
/// normal y la elevada (o la linea de ordenes) pueden buscar a la vez, cada una con su
/// servicio; con un nombre comun, la que arrancaba daba de baja el de la otra.
fn offline_svc_name() -> String {
    format!("{OFFLINE_SVC_NAME} #{}", std::process::id())
}

/// Quien registro un servicio offline de ferreupd.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum SvcOwner {
    /// La version anterior, que no anotaba el proceso.
    Unknown,
    Pid(u32),
}

/// ¿Es `name` un servicio offline de ferreupd (de esta version o de la anterior, sin
/// numero de proceso)? Devuelve quien lo registro.
fn offline_svc_owner(name: &str) -> Option<SvcOwner> {
    if name == OFFLINE_SVC_NAME {
        return Some(SvcOwner::Unknown);
    }
    let pid = name.strip_prefix(OFFLINE_SVC_NAME)?.strip_prefix(" #")?;
    pid.parse().ok().map(SvcOwner::Pid)
}

/// ¿Sigue en marcha el proceso `pid`?
fn process_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    unsafe {
        match OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        ) {
            Ok(h) => {
                let alive = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
                let _ = CloseHandle(h);
                alive
            }
            // Sin permiso para abrirlo (la otra instancia elevada): esta vivo.
            Err(e) => e.code() == windows::Win32::Foundation::E_ACCESSDENIED,
        }
    }
}

/// URL oficial del catalogo offline (misma que usa `WuMgr`).
pub const OFFLINE_CAB_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkID=74689";
/// Consulta combinada que devuelve pendientes, instaladas y ocultas en una sola busqueda.
pub const GUI_SEARCH_QUERY: &str = "(IsInstalled = 0 and IsHidden = 0 and DeploymentAction=*) \
     or (IsInstalled = 1 and IsHidden = 0 and DeploymentAction=*) \
     or (IsHidden = 1 and DeploymentAction=*)";

#[derive(Clone, Default)]
pub struct UpdateInfo {
    pub title: String,
    pub kbs: Vec<String>,
    pub category: String,
    /// `CategoryID` (GUID) de la clasificacion de WUA: no depende del idioma.
    pub classification_id: String,
    pub date: String,
    pub size_mb: f64,
    pub downloaded: bool,
    pub hidden: bool,
    pub installed: bool,
    pub mandatory: bool,
    pub uninstallable: bool,
    pub beta: bool,
    #[allow(dead_code)]
    pub autoselect: bool,
    pub exclusive: bool,
    pub reboot: bool,
    #[allow(dead_code)]
    pub description: String,
    pub support_url: String,
    pub update_id: String,
    pub downloads: Vec<String>,
}

/// Identifica una actualizacion sin conservar el objeto COM (util para pasarla
/// entre hilos o entre la GUI y un proceso elevado).
#[derive(Clone, Default)]
pub struct UpdateKey {
    /// `UpdateID` de WUA: identifica una sola actualizacion.
    pub id: String,
    pub kbs: Vec<String>,
    pub title: String,
}

impl UpdateInfo {
    pub fn key(&self) -> UpdateKey {
        UpdateKey {
            id: self.update_id.clone(),
            kbs: self.kbs.clone(),
            title: self.title.clone(),
        }
    }

    /// Con `UpdateID` coincide solo esa actualizacion (dos drivers con el mismo titulo o
    /// dos paquetes con la misma KB son actualizaciones distintas). Sin `UpdateID`: por KB
    /// si la clave tiene KBs y, si no, por titulo exacto.
    pub fn matches_key(&self, k: &UpdateKey) -> bool {
        if !k.id.is_empty() {
            return self.update_id.eq_ignore_ascii_case(&k.id);
        }
        if k.kbs.is_empty() {
            !k.title.is_empty() && self.title == k.title
        } else {
            self.kbs
                .iter()
                .any(|x| k.kbs.iter().any(|y| x.eq_ignore_ascii_case(y)))
        }
    }
}

pub struct HistoryEntry {
    pub date: String,
    pub title: String,
    pub operation: &'static str,
    pub result: OpResult,
    pub hr: u32,
    pub client: String,
}

/// Actualizacion encontrada: la info legible + el objeto COM para operar con ella.
#[derive(Clone)]
pub struct FoundUpdate {
    pub info: UpdateInfo,
    pub update: IUpdate,
}

/// `WU_E_UH_DOESNOTSUPPORTACTION`: la actualizacion no admite la accion (p. ej. no se
/// puede desinstalar). Reintentarla no sirve.
pub const WU_E_UH_DOESNOTSUPPORTACTION: u32 = 0x8024_2004;

#[derive(Clone)]
pub struct OpOutcome {
    pub title: String,
    pub result: OpResult,
    pub hr: u32,
    pub reboot_required: bool,
    pub detail: String,
}

pub struct OpReport {
    pub call_result: OpResult,
    pub call_hr: u32,
    pub items: Vec<OpOutcome>,
    pub reboot_required: bool,
}

impl OpReport {
    /// WUA termino el trabajo pero dice que el servicio se paro o dejo de responder.
    ///
    /// Solo el resultado general: el codigo de una actualizacion suelta (p. ej. la de
    /// Defender con otro antivirus que lo tiene parado) no significa que wuauserv caiga.
    pub fn service_failed(&self) -> bool {
        is_service_failure(self.call_hr)
    }
}

pub enum WuError {
    Com(windows::core::Error),
    Msg(String),
    Cancelled,
    /// Se ha perdido el contacto con wuauserv a mitad de un trabajo.
    ServiceLost(String),
}

impl std::fmt::Display for WuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Com(e) => {
                let m = e.message();
                if m.is_empty() {
                    write!(f, "0x{:08X}", e.code().0 as u32)
                } else {
                    write!(f, "{m} (0x{:08X})", e.code().0 as u32)
                }
            }
            Self::Msg(m) | Self::ServiceLost(m) => write!(f, "{m}"),
            Self::Cancelled => {
                write!(f, "{}", t!("Operación cancelada"))
            }
        }
    }
}

impl From<windows::core::Error> for WuError {
    fn from(e: windows::core::Error) -> Self {
        Self::Com(e)
    }
}

pub type WuResult<T> = Result<T, WuError>;

impl WuError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    pub fn code(&self) -> Option<u32> {
        match self {
            Self::Com(e) => Some(e.code().0 as u32),
            _ => None,
        }
    }

    /// El servicio Windows Update ha dejado de responder (no es un fallo de la
    /// actualizacion ni de la red): se puede recuperar reiniciandolo.
    pub fn is_service_failure(&self) -> bool {
        matches!(self, Self::ServiceLost(_)) || self.code().is_some_and(is_service_failure)
    }
}

/// Codigos de "el servicio no esta / ha caido / no contesta".
pub fn is_service_failure(code: u32) -> bool {
    matches!(
        code,
        0x800706BA // RPC_S_SERVER_UNAVAILABLE
            | 0x800706BE // RPC_S_CALL_FAILED
            | 0x800706BF // RPC_S_CALL_FAILED_DNE
            | 0x80010108 // RPC_E_DISCONNECTED
            | 0x80010007 // RPC_E_SERVER_DIED
            | 0x80010012 // RPC_E_SERVER_DIED_DNE
            | 0x80080005 // CO_E_SERVER_EXEC_FAILURE
            | 0x80070426 // ERROR_SERVICE_NOT_ACTIVE
            | 0x8007041D // ERROR_SERVICE_REQUEST_TIMEOUT
            | 0x8024001E // WU_E_SERVICE_STOP
    )
}

/// Codigos de «el servicio esta parado» (no de «no contesta»): con el servicio en marcha
/// no indican una caida.
pub fn is_service_stopped_code(code: u32) -> bool {
    matches!(code, 0x80070426 | 0x8024001E)
}

/// Texto de `OperationResultCode`.
/// Resultado de una operacion (`OperationResultCode` de WUA). El texto se traduce al
/// mostrarlo; el codigo decide siempre con el valor, nunca con el texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum OpResult {
    NotStarted,
    InProgress,
    Succeeded,
    SucceededWithErrors,
    Failed,
    Aborted,
    Unknown,
}

impl OpResult {
    pub fn from_code(rc: i32) -> Self {
        match rc {
            0 => Self::NotStarted,
            1 => Self::InProgress,
            2 => Self::Succeeded,
            3 => Self::SucceededWithErrors,
            4 => Self::Failed,
            5 => Self::Aborted,
            _ => Self::Unknown,
        }
    }

    /// Correcta, con o sin errores en alguna actualizacion.
    pub fn succeeded(self) -> bool {
        matches!(self, Self::Succeeded | Self::SucceededWithErrors)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NotStarted => t!("No iniciada"),
            Self::InProgress => t!("En progreso"),
            Self::Succeeded => t!("Correcta"),
            Self::SucceededWithErrors => t!("Correcta con errores"),
            Self::Failed => t!("FALLIDA"),
            Self::Aborted => t!("Cancelada"),
            Self::Unknown => "?",
        }
    }
}

impl std::fmt::Display for OpResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `pad` respeta anchos como `{:<12}`.
        f.pad(self.label())
    }
}

fn bstr_to_string(b: &BSTR) -> String {
    String::try_from(b).unwrap_or_default()
}

/// Inicializa COM (MTA). Llamar antes de cualquier objeto WUA.
fn init_com() {
    unsafe {
        // S_OK, S_FALSE o RPC_E_CHANGED_MODE: en los tres casos podemos seguir.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// ¿Esta Windows Update instalando algo ahora (`IUpdateInstaller::IsBusy`, de este
/// programa o de otro, como el propio Windows)? `None` si no se sabe: el servicio no
/// contesta en `timeout` o falla al preguntar. Va en un hilo propio porque con el
/// servicio colgado la llamada puede no volver nunca.
pub(crate) fn installer_busy(timeout: Duration) -> Option<bool> {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let busy = new_session().ok().and_then(|s| unsafe {
            let inst = s.CreateUpdateInstaller().ok()?;
            inst.IsBusy()
                .ok()
                .map(windows::Win32::Foundation::VARIANT_BOOL::as_bool)
        });
        let _ = tx.send(busy);
    });
    rx.recv_timeout(timeout).ok().flatten()
}

pub(crate) fn new_session() -> WuResult<IUpdateSession> {
    init_com();
    let session: IUpdateSession = unsafe {
        CoCreateInstance(
            &UpdateSession,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
        )?
    };
    unsafe {
        let _ = session.SetClientApplicationID(&BSTR::from(CLIENT_ID));
        // Titulos y descripciones de las actualizaciones en el idioma de la interfaz
        // (los da Microsoft; sin esto llegan en el idioma de Windows).
        let lcid = crate::i18n::current().lcid;
        if let Ok(s2) =
            Interface::cast::<windows::Win32::System::UpdateAgent::IUpdateSession2>(&session)
        {
            let _ = s2.SetUserLocale(lcid);
        }
    }
    Ok(session)
}

/// Crea el gestor de servicios de actualizacion (Microsoft Update, offline...).
pub(crate) fn new_service_manager() -> WuResult<IUpdateServiceManager2> {
    init_com();
    let mgr: IUpdateServiceManager2 = unsafe {
        CoCreateInstance(
            &UpdateServiceManager,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
        )?
    };
    Ok(mgr)
}

/// Lista los nombres de los servicios de actualizacion registrados (Windows Update, Microsoft Update...).
pub fn list_services() -> WuResult<Vec<String>> {
    let mgr = new_service_manager()?;
    let mut out = Vec::new();
    unsafe {
        let coll = mgr.Services()?;
        for i in 0..coll.Count().unwrap_or(0) {
            if let Ok(s) = coll.get_Item(i)
                && let Ok(n) = s.Name()
            {
                let n = bstr_to_string(&n);
                if offline_svc_owner(&n).is_none()
                    && n != WUMGR_OFFLINE_SVC_NAME
                    && !n.is_empty()
                    && !out.contains(&n)
                {
                    out.push(n);
                }
            }
        }
    }
    Ok(out)
}

/// Registra o quita el servicio Microsoft Update (requiere administrador).
pub fn register_ms_update(enable: bool) -> WuResult<()> {
    let mgr = new_service_manager()?;
    unsafe {
        if enable {
            mgr.AddService2(&BSTR::from(MS_UPDATE_GUID), 7, &BSTR::from(""))?;
        } else {
            mgr.RemoveService(&BSTR::from(MS_UPDATE_GUID))?;
        }
    }
    Ok(())
}

fn add_download_contents(u: &IUpdate, out: &mut Vec<String>) {
    unsafe {
        let Ok(coll) = u.DownloadContents() else {
            return;
        };
        for i in 0..coll.Count().unwrap_or(0) {
            let Ok(c) = coll.get_Item(i) else {
                continue;
            };
            let delta = c
                .cast::<IUpdateDownloadContent2>()
                .ok()
                .and_then(|c2| c2.IsDeltaCompressedContent().ok())
                .is_some_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool);
            if delta {
                continue;
            }
            if let Ok(url) = c.DownloadUrl() {
                let s = bstr_to_string(&url);
                if !s.is_empty() && !out.contains(&s) {
                    out.push(s);
                }
            }
        }
    }
}

fn collect_downloads(u: &IUpdate) -> Vec<String> {
    let mut out = Vec::new();
    add_download_contents(u, &mut out);
    if out.is_empty() {
        unsafe {
            if let Ok(bundles) = u.BundledUpdates() {
                for i in 0..bundles.Count().unwrap_or(0) {
                    if let Ok(b) = bundles.get_Item(i) {
                        add_download_contents(&b, &mut out);
                    }
                }
            }
        }
    }
    out
}

// Clasificaciones de Windows Update (CategoryID fijos, los mismos en WSUS).
pub const CLS_SECURITY: &str = "0fa1201d-4330-4fa8-8ae9-b877473b6441";
pub const CLS_CRITICAL: &str = "e6cf1350-c01b-414d-a61f-263d14d133b4";
pub const CLS_DEFINITION: &str = "e0789628-ce08-4437-be74-2495b842f43b";
pub const CLS_DRIVERS: &str = "ebfc1fc5-71a4-4f7b-9aca-3b9a503104a0";

/// (texto de la columna Categoria, `CategoryID` de la clasificacion).
fn category_of(u: &IUpdate) -> (String, String) {
    let mut classification = String::new();
    let mut classification_id = String::new();
    let mut product = String::new();
    unsafe {
        if let Ok(cats) = u.Categories() {
            for i in 0..cats.Count().unwrap_or(0) {
                if let Ok(c) = cats.get_Item(i) {
                    let ty = c.Type().map(|t| bstr_to_string(&t)).unwrap_or_default();
                    let name = c.Name().map(|n| bstr_to_string(&n)).unwrap_or_default();
                    if ty.eq_ignore_ascii_case("UpdateClassification") {
                        classification = name;
                        classification_id = c
                            .CategoryID()
                            .map(|t| bstr_to_string(&t).to_ascii_lowercase())
                            .unwrap_or_default();
                    } else if ty.eq_ignore_ascii_case("Product") {
                        product = name;
                    }
                }
            }
        }
    }
    let text = if product.is_empty() {
        classification
    } else if classification.is_empty() {
        product
    } else {
        format!("{product}; {classification}")
    };
    (text, classification_id)
}

/// Como [`read_info`], pero falla si no se pueden leer el titulo o el identificador (el
/// objeto COM ya no sirve, p. ej. porque el servicio ha caido): no se da por buena una
/// ficha vacia.
pub(crate) fn try_read_info(u: &IUpdate) -> WuResult<UpdateInfo> {
    unsafe {
        u.Title()?;
        u.Identity()?.UpdateID()?;
    }
    Ok(read_info(u))
}

pub(crate) fn read_info(u: &IUpdate) -> UpdateInfo {
    let (category, classification_id) = category_of(u);
    unsafe {
        let title = u.Title().map(|t| bstr_to_string(&t)).unwrap_or_default();
        let mut kbs = Vec::new();
        if let Ok(c) = u.KBArticleIDs() {
            for k in 0..c.Count().unwrap_or(0) {
                if let Ok(b) = c.get_Item(k) {
                    kbs.push(format!("KB{}", bstr_to_string(&b)));
                }
            }
        }
        let size_mb = u
            .MaxDownloadSize()
            .map_or(0.0, |d| d.Anonymous2.Lo64 as f64 / 1_048_576.0);
        let date = u
            .LastDeploymentChangeTime()
            .map(ole_date_to_day)
            .unwrap_or_default();
        let exclusive = u
            .InstallationBehavior()
            .ok()
            .and_then(|b| b.Impact().ok())
            .is_some_and(|i| i == iiRequiresExclusiveHandling);
        let reboot = u
            .InstallationBehavior()
            .ok()
            .and_then(|b| b.RebootBehavior().ok())
            .is_some_and(|b| b == irbAlwaysRequiresReboot);
        let update_id = u
            .Identity()
            .ok()
            .and_then(|id| id.UpdateID().ok())
            .map(|b| bstr_to_string(&b))
            .unwrap_or_default();
        UpdateInfo {
            title,
            kbs,
            category,
            classification_id,
            date,
            size_mb,
            downloaded: u
                .IsDownloaded()
                .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
            hidden: u
                .IsHidden()
                .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
            installed: u
                .IsInstalled()
                .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
            mandatory: u
                .IsMandatory()
                .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
            uninstallable: u
                .IsUninstallable()
                .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
            beta: u
                .IsBeta()
                .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
            autoselect: u
                .AutoSelectOnWebSites()
                .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
            exclusive,
            reboot,
            description: u
                .Description()
                .map(|d| bstr_to_string(&d))
                .unwrap_or_default(),
            support_url: u
                .SupportUrl()
                .map(|d| bstr_to_string(&d))
                .unwrap_or_default(),
            update_id,
            downloads: collect_downloads(u),
        }
    }
}

// ---------------------------------------------------------------------------
// Servicios de actualizacion (online / offline)
// ---------------------------------------------------------------------------

/// Deja el buscador en modo online usando el servicio indicado (o Windows Update).
pub(crate) fn setup_online(
    mgr: &IUpdateServiceManager2,
    searcher: &IUpdateSearcher,
    source: Option<&str>,
) -> WuResult<()> {
    unsafe {
        let Some(src) = source.map(str::trim).filter(|s| !s.is_empty()) else {
            // Sin origen elegido: el servidor predeterminado de WUA (WSUS si lo hay).
            searcher.SetServerSelection(ssDefault)?;
            return Ok(());
        };
        let mut found: Option<(String, bool)> = None;
        if let Ok(coll) = mgr.Services() {
            for i in 0..coll.Count().unwrap_or(0) {
                if let Ok(s) = coll.get_Item(i) {
                    let name = s.Name().map(|n| bstr_to_string(&n)).unwrap_or_default();
                    let sid = s
                        .ServiceID()
                        .map(|x| bstr_to_string(&x))
                        .unwrap_or_default();
                    if name.eq_ignore_ascii_case(src) || sid.eq_ignore_ascii_case(src) {
                        let managed = s
                            .IsManaged()
                            .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool);
                        found = Some((sid, managed));
                        break;
                    }
                }
            }
        }
        match found {
            // WSUS: se consulta como servidor gestionado.
            Some((_, true)) => searcher.SetServerSelection(ssManagedServer)?,
            // WUA solo usa ServiceID con ServerSelection = ssOthers; con ssDefault lo ignora.
            Some((sid, false)) => {
                searcher.SetServerSelection(ssOthers)?;
                searcher.SetServiceID(&BSTR::from(sid))?;
            }
            None if is_guid(src) => {
                // Por si se paso directamente el GUID de un servicio (aun no registrado).
                searcher.SetServerSelection(ssOthers)?;
                searcher.SetServiceID(&BSTR::from(src))?;
            }
            None => {
                return Err(WuError::Msg(tf!(
                    "origen de actualizaciones desconocido: «{src}» (no está registrado en Windows Update)"
                )));
            }
        }
    }
    Ok(())
}

/// ¿Tiene `s` forma de GUID (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`, con o sin llaves)?
fn is_guid(s: &str) -> bool {
    let s = s
        .strip_prefix('{')
        .and_then(|r| r.strip_suffix('}'))
        .unwrap_or(s);
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Registra el paquete de analisis offline (`wsusscn2.cab`) como servicio temporal.
pub(crate) fn setup_offline(
    mgr: &IUpdateServiceManager2,
    searcher: &IUpdateSearcher,
    cab_path: &str,
) -> WuResult<IUpdateService> {
    unsafe {
        let svc =
            mgr.AddScanPackageService(&BSTR::from(offline_svc_name()), &BSTR::from(cab_path), 0)?;
        // Si falla a medias, el servicio recien registrado se da de baja: no se queda en
        // WUA hasta el proximo arranque.
        let r = (|| -> WuResult<()> {
            let id = svc.ServiceID()?;
            searcher.SetServerSelection(ssOthers)?;
            searcher.SetServiceID(&id)?;
            Ok(())
        })();
        match r {
            Ok(()) => Ok(svc),
            Err(e) => {
                remove_offline(mgr, Some(svc));
                Err(e)
            }
        }
    }
}

/// Da de baja los servicios offline que hayan quedado registrados de otra ejecucion: los
/// de procesos que ya no estan (y el de la version anterior, sin numero). Los de otra
/// instancia en marcha no se tocan.
pub(crate) fn remove_stale_offline(mgr: &IUpdateServiceManager2) {
    unsafe {
        let Ok(coll) = mgr.Services() else {
            return;
        };
        let mut ids = Vec::new();
        for i in 0..coll.Count().unwrap_or(0) {
            if let Ok(s) = coll.get_Item(i)
                && let Some(owner) =
                    offline_svc_owner(&s.Name().map(|n| bstr_to_string(&n)).unwrap_or_default())
                && match owner {
                    SvcOwner::Unknown => true,
                    SvcOwner::Pid(pid) => pid == std::process::id() || !process_alive(pid),
                }
                && let Ok(id) = s.ServiceID()
            {
                ids.push(id);
            }
        }
        for id in ids {
            let _ = mgr.RemoveService(&id);
        }
    }
}

/// Da de baja un servicio offline registrado (limpieza).
pub(crate) fn remove_offline(mgr: &IUpdateServiceManager2, svc: Option<IUpdateService>) {
    if let Some(s) = svc {
        unsafe {
            if let Ok(id) = s.ServiceID() {
                let _ = mgr.RemoveService(&id);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Busqueda
// ---------------------------------------------------------------------------

/// Opciones de busqueda de la GUI (equivalentes a las opciones de `WuMgr`).
#[derive(Clone, Default)]
pub struct SearchOptions {
    pub offline: bool,
    pub cab_path: String,
    pub source: Option<String>,
    pub include_superseded: bool,
}

/// Resultado de una busqueda combinada.
#[derive(Clone, Default)]
pub struct SearchSnapshot {
    pub pending: Vec<UpdateInfo>,
    pub installed: Vec<UpdateInfo>,
    pub hidden: Vec<UpdateInfo>,
    pub services: Vec<String>,
    /// La busqueda termino, pero con errores en algun origen (`orcSucceededWithErrors`).
    pub warning: Option<String>,
}

/// Clasifica las actualizaciones ya leidas en pendientes / instaladas / ocultas.
pub fn classify(found: &[FoundUpdate]) -> SearchSnapshot {
    let mut snap = SearchSnapshot::default();
    for f in found {
        if f.info.hidden {
            snap.hidden.push(f.info.clone());
        } else if f.info.installed {
            snap.installed.push(f.info.clone());
        } else {
            snap.pending.push(f.info.clone());
        }
    }
    snap
}

/// Callback COM vacio para la finalizacion de la busqueda.
#[implement(ISearchCompletedCallback)]
struct SearchDoneCb;
impl ISearchCompletedCallback_Impl for SearchDoneCb_Impl {
    fn Invoke(
        &self,
        _job: Ref<'_, ISearchJob>,
        _args: Ref<'_, ISearchCompletedCallbackArgs>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Estado de progreso compartido entre los callbacks COM y el bucle de espera.
#[derive(Default)]
struct JobProg {
    percent: AtomicI32,
    index: AtomicI32,
    cur_percent: AtomicI32,
}

impl JobProg {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            percent: AtomicI32::new(-1),
            index: AtomicI32::new(-1),
            cur_percent: AtomicI32::new(-1),
        })
    }
}

#[implement(IDownloadProgressChangedCallback)]
struct DlProgCb {
    st: Arc<JobProg>,
}
impl IDownloadProgressChangedCallback_Impl for DlProgCb_Impl {
    fn Invoke(
        &self,
        _job: Ref<'_, IDownloadJob>,
        args: Ref<'_, IDownloadProgressChangedCallbackArgs>,
    ) -> windows::core::Result<()> {
        if let Ok(a) = args.ok()
            && let Ok(p) = unsafe { a.Progress() }
        {
            unsafe {
                if let Ok(v) = p.PercentComplete() {
                    self.st.percent.store(v, Ordering::Relaxed);
                }
                if let Ok(v) = p.CurrentUpdateIndex() {
                    self.st.index.store(v, Ordering::Relaxed);
                }
                if let Ok(v) = p.CurrentUpdatePercentComplete() {
                    self.st.cur_percent.store(v, Ordering::Relaxed);
                }
            }
        }
        Ok(())
    }
}

#[implement(IDownloadCompletedCallback)]
struct DlDoneCb;
impl IDownloadCompletedCallback_Impl for DlDoneCb_Impl {
    fn Invoke(
        &self,
        _job: Ref<'_, IDownloadJob>,
        _args: Ref<'_, IDownloadCompletedCallbackArgs>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

#[implement(IInstallationProgressChangedCallback)]
struct InstProgCb {
    st: Arc<JobProg>,
}
impl IInstallationProgressChangedCallback_Impl for InstProgCb_Impl {
    fn Invoke(
        &self,
        _job: Ref<'_, IInstallationJob>,
        args: Ref<'_, IInstallationProgressChangedCallbackArgs>,
    ) -> windows::core::Result<()> {
        if let Ok(a) = args.ok()
            && let Ok(p) = unsafe { a.Progress() }
        {
            unsafe {
                if let Ok(v) = p.PercentComplete() {
                    self.st.percent.store(v, Ordering::Relaxed);
                }
                if let Ok(v) = p.CurrentUpdateIndex() {
                    self.st.index.store(v, Ordering::Relaxed);
                }
                if let Ok(v) = p.CurrentUpdatePercentComplete() {
                    self.st.cur_percent.store(v, Ordering::Relaxed);
                }
            }
        }
        Ok(())
    }
}

#[implement(IInstallationCompletedCallback)]
struct InstDoneCb;
impl IInstallationCompletedCallback_Impl for InstDoneCb_Impl {
    fn Invoke(
        &self,
        _job: Ref<'_, IInstallationJob>,
        _args: Ref<'_, IInstallationCompletedCallbackArgs>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Decision de cada vuelta del bucle de espera de un trabajo asincrono de WUA.
#[derive(Debug, PartialEq, Eq)]
enum WaitStep {
    Done,
    Continue,
    RequestAbort,
    GiveUp(&'static str),
}

/// Errores seguidos de `IsCompleted()` antes de dar por perdido el servicio (~6 s).
const MAX_POLL_ERRORS: u32 = 50;
/// Margen para que WUA termine tras pedirle cancelar (una instalacion puede acabar
/// la actualizacion en curso antes de parar).
const ABORT_GRACE: Duration = Duration::from_secs(10 * 60);

/// Logica pura de la espera (sin limite de tiempo: una LCU puede tardar mas de una hora).
/// Solo se rinde si `IsCompleted` falla una y otra vez (wuauserv se ha reiniciado o
/// caido) o si, tras pedir la cancelacion, el trabajo no termina en `ABORT_GRACE`.
#[derive(Default)]
struct JobWaiter {
    abort_at: Option<std::time::Instant>,
    errors: u32,
}

impl JobWaiter {
    fn step(
        &mut self,
        completed: Result<bool, ()>,
        cancel: bool,
        now: std::time::Instant,
    ) -> WaitStep {
        match completed {
            Ok(true) => return WaitStep::Done,
            Ok(false) => self.errors = 0,
            Err(()) => {
                self.errors += 1;
                if self.errors >= MAX_POLL_ERRORS {
                    return WaitStep::GiveUp(t!(
                        "se ha perdido la conexión con el servicio Windows Update (¿se ha reiniciado wuauserv?)"
                    ));
                }
            }
        }
        match self.abort_at {
            None if cancel => {
                self.abort_at = Some(now);
                WaitStep::RequestAbort
            }
            Some(t) if now.duration_since(t) > ABORT_GRACE => {
                WaitStep::GiveUp(t!("Windows Update no ha respondido a la cancelación"))
            }
            _ => WaitStep::Continue,
        }
    }

    fn aborted(&self) -> bool {
        self.abort_at.is_some()
    }
}

/// Espera a un trabajo de WUA. `Ok(true)` si se pidio cancelar; `Err` si hubo que
/// abandonarlo (entonces no se llama a `End*`, que podria bloquearse).
fn wait_job(
    is_completed: impl Fn() -> windows::core::Result<bool>,
    request_abort: impl Fn(),
    cancel: &AtomicBool,
    mut tick: impl FnMut(),
) -> WuResult<bool> {
    let mut w = JobWaiter::default();
    let mut last_err: Option<windows::core::Error> = None;
    loop {
        let polled = is_completed().map_err(|e| last_err = Some(e));
        let st = w.step(
            polled,
            cancel.load(Ordering::Relaxed),
            std::time::Instant::now(),
        );
        match st {
            WaitStep::Done => return Ok(w.aborted()),
            // Se rinde porque IsCompleted falla una y otra vez: si el error es de los de
            // «servicio caido», wuauserv se ha perdido; si es otro, se informa tal cual.
            WaitStep::GiveUp(msg) if w.errors >= MAX_POLL_ERRORS => {
                let hr = last_err.as_ref().map(|e| e.code().0 as u32);
                let code = hr.map(|c| format!(" (0x{c:08X})")).unwrap_or_default();
                return Err(if hr.is_some_and(is_service_failure) {
                    WuError::ServiceLost(format!("{msg}{code}"))
                } else {
                    WuError::Msg(format!("{msg}{code}"))
                });
            }
            WaitStep::GiveUp(msg) => return Err(WuError::Msg(msg.into())),
            WaitStep::RequestAbort => request_abort(),
            WaitStep::Continue => {}
        }
        tick();
        thread::sleep(Duration::from_millis(120));
    }
}

/// Primer HRESULT distinto de 0 de los avisos de una busqueda.
fn first_warning_hr(res: &ISearchResult) -> Option<i32> {
    unsafe {
        let w = res.Warnings().ok()?;
        (0..w.Count().unwrap_or(0))
            .filter_map(|i| w.get_Item(i).ok())
            .filter_map(|e| e.HResult().ok())
            .find(|&h| h != 0)
    }
}

/// Interpreta el `ResultCode` de una busqueda (ventana y linea de ordenes por igual):
/// abortada o fallida es un error (con el codigo de los avisos, para explicarlo y, si el
/// servicio ha caido, poder recuperarlo); terminada con errores devuelve el aviso. Si no
/// se puede leer el codigo, el error COM (no se da por fallida sin motivo).
fn check_search_result(res: &ISearchResult, cancel: &AtomicBool) -> WuResult<Option<String>> {
    let rc = unsafe { res.ResultCode()? }.0;
    let com = |h: i32| {
        WuError::Com(windows::core::Error::from_hresult(windows::core::HRESULT(
            h,
        )))
    };
    match rc {
        // Abortada: por Cancelar, o por el propio Windows Update (no es una cancelacion).
        5 => Err(if cancel.load(Ordering::Relaxed) {
            WuError::Cancelled
        } else {
            WuError::Msg(t!("Windows Update interrumpió la búsqueda").into())
        }),
        4 => Err(match first_warning_hr(res) {
            Some(h) => com(h),
            None => WuError::Msg(
                t!("Windows Update devolvió un error al buscar actualizaciones").into(),
            ),
        }),
        3 => Ok(Some(match first_warning_hr(res) {
            Some(h) => tf!(
                "La búsqueda terminó con errores y puede estar incompleta: {}",
                com(h)
            ),
            None => t!("La búsqueda terminó con errores y puede estar incompleta").into(),
        })),
        _ => Ok(None),
    }
}

/// Ejecuta una busqueda asincrona (cancelable) con el buscador ya configurado. Devuelve
/// tambien el aviso si termino con errores (ver [`check_search_result`]).
pub(crate) fn run_search_job(
    searcher: &IUpdateSearcher,
    criteria: &str,
    cancel: &AtomicBool,
) -> WuResult<(Vec<FoundUpdate>, Option<String>)> {
    unsafe {
        let cb: ISearchCompletedCallback = SearchDoneCb.into();
        let state = VARIANT::default();
        let job = searcher.BeginSearch(&BSTR::from(criteria), &cb, &state)?;
        let aborted = wait_job(
            || {
                job.IsCompleted()
                    .map(windows::Win32::Foundation::VARIANT_BOOL::as_bool)
            },
            || {
                let _ = job.RequestAbort();
            },
            cancel,
            || {},
        )?;
        if aborted {
            let _ = searcher.EndSearch(&job);
            return Err(WuError::Cancelled);
        }
        let res = searcher.EndSearch(&job)?;
        let warning = check_search_result(&res, cancel)?;
        let updates = res.Updates()?;
        let n = updates.Count()?;
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n {
            let u = updates.get_Item(i)?;
            let info = read_info(&u);
            out.push(FoundUpdate { info, update: u });
        }
        Ok((out, warning))
    }
}

/// Busca actualizaciones (sincrono) y devuelve las que pasan el filtro `keep`.
pub fn find(
    criteria: &str,
    online: bool,
    keep: impl Fn(&UpdateInfo) -> bool,
) -> WuResult<Vec<FoundUpdate>> {
    let session = new_session()?;
    let searcher: IUpdateSearcher = unsafe { session.CreateUpdateSearcher()? };
    unsafe {
        searcher.SetOnline(if online { VARIANT_TRUE } else { VARIANT_FALSE })?;
        let res = searcher.Search(&BSTR::from(criteria))?;
        // Igual que la busqueda de la ventana: una busqueda fallida no es «sin resultados».
        if let Some(w) = check_search_result(&res, &AtomicBool::new(false))? {
            eprintln!("{}", tf!("aviso: {w}"));
        }
        let updates = res.Updates()?;
        let n = updates.Count()?;
        let mut out = Vec::new();
        for i in 0..n {
            let u = updates.get_Item(i)?;
            let info = read_info(&u);
            if keep(&info) {
                out.push(FoundUpdate { info, update: u });
            }
        }
        Ok(out)
    }
}

pub fn search(criteria: &str, online: bool) -> WuResult<Vec<UpdateInfo>> {
    Ok(find(criteria, online, |_| true)?
        .into_iter()
        .map(|f| f.info)
        .collect())
}

// ---------------------------------------------------------------------------
// Operaciones (descarga / instalacion / desinstalacion)
// ---------------------------------------------------------------------------

/// Coleccion para un trabajo de WUA. Con `accept_eula` (descargar/instalar) acepta la
/// EULA de las que aun no la tienen aceptada, como `WuMgr`; al desinstalar no se toca.
pub(crate) fn build_collection(
    items: &[FoundUpdate],
    accept_eula: bool,
) -> WuResult<IUpdateCollection> {
    unsafe {
        let coll: IUpdateCollection =
            CoCreateInstance(&UpdateCollection, None::<&IUnknown>, CLSCTX_INPROC_SERVER)?;
        for it in items {
            if accept_eula
                && !it
                    .update
                    .EulaAccepted()
                    .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool)
            {
                it.update.AcceptEula()?;
            }
            coll.Add(&it.update)?;
        }
        Ok(coll)
    }
}

/// Resultado de una actualizacion que WUA no supo dar.
fn unknown_outcome(title: &str, e: &WuError) -> OpOutcome {
    OpOutcome {
        title: title.to_string(),
        result: OpResult::Failed,
        hr: match e {
            WuError::Com(c) => c.code().0 as u32,
            _ => 0,
        },
        reboot_required: false,
        detail: tf!("no se pudo leer el resultado: {e}"),
    }
}

unsafe fn report_from_download(titles: &[String], res: &IDownloadResult) -> WuResult<OpReport> {
    unsafe {
        let rc = res.ResultCode()?.0;
        let hr = res.HResult()? as u32;
        let mut items_out = Vec::with_capacity(titles.len());
        for (i, title) in titles.iter().enumerate() {
            // Si WUA no da el resultado de una, esa sale como fallida con el motivo; las
            // demas conservan el suyo.
            let one = || -> WuResult<(i32, u32)> {
                let r: IUpdateDownloadResult = res.GetUpdateResult(i as i32)?;
                Ok((r.ResultCode()?.0, r.HResult()? as u32))
            };
            items_out.push(match one() {
                Ok((code, hr)) => OpOutcome {
                    title: title.clone(),
                    result: OpResult::from_code(code),
                    hr,
                    reboot_required: false,
                    detail: String::new(),
                },
                Err(e) => unknown_outcome(title, &e),
            });
        }
        Ok(OpReport {
            call_result: OpResult::from_code(rc),
            call_hr: hr,
            items: items_out,
            reboot_required: false,
        })
    }
}

unsafe fn report_from_installation(
    titles: &[String],
    res: &IInstallationResult,
) -> WuResult<OpReport> {
    unsafe {
        let rc = res.ResultCode()?.0;
        let hr = res.HResult()? as u32;
        let reboot = res
            .RebootRequired()
            .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool);
        let mut items_out = Vec::with_capacity(titles.len());
        for (i, title) in titles.iter().enumerate() {
            let one = || -> WuResult<(i32, u32, bool)> {
                let r: IUpdateInstallationResult = res.GetUpdateResult(i as i32)?;
                Ok((
                    r.ResultCode()?.0,
                    r.HResult()? as u32,
                    r.RebootRequired()
                        .is_ok_and(windows::Win32::Foundation::VARIANT_BOOL::as_bool),
                ))
            };
            items_out.push(match one() {
                Ok((code, hr, rb)) => OpOutcome {
                    title: title.clone(),
                    result: OpResult::from_code(code),
                    hr,
                    reboot_required: rb,
                    detail: String::new(),
                },
                Err(e) => unknown_outcome(title, &e),
            });
        }
        Ok(OpReport {
            call_result: OpResult::from_code(rc),
            call_hr: hr,
            items: items_out,
            reboot_required: reboot,
        })
    }
}

/// Descarga las actualizaciones indicadas con progreso y cancelacion.
pub(crate) fn run_download_job(
    coll: &IUpdateCollection,
    titles: &[String],
    cancel: &AtomicBool,
    progress: &dyn Fn(i32, i32, i32),
) -> WuResult<OpReport> {
    let session = new_session()?;
    unsafe {
        let dl = session.CreateUpdateDownloader()?;
        dl.SetClientApplicationID(&BSTR::from(CLIENT_ID))?;
        dl.SetUpdates(coll)?;
        let st = JobProg::new();
        let pcb: IDownloadProgressChangedCallback = DlProgCb { st: st.clone() }.into();
        let ccb: IDownloadCompletedCallback = DlDoneCb.into();
        let state = VARIANT::default();
        let job = dl.BeginDownload(&pcb, &ccb, &state)?;
        wait_job(
            || {
                job.IsCompleted()
                    .map(windows::Win32::Foundation::VARIANT_BOOL::as_bool)
            },
            || {
                let _ = job.RequestAbort();
            },
            cancel,
            || {
                progress(
                    st.percent.load(Ordering::Relaxed),
                    st.index.load(Ordering::Relaxed),
                    st.cur_percent.load(Ordering::Relaxed),
                );
            },
        )?;
        // El resultado real: si al cancelar ya se habian completado actualizaciones (o
        // hace falta reiniciar), el informe lo refleja; "Cancelada" solo si WUA lo dice.
        let res = dl.EndDownload(&job)?;
        let rep = report_from_download(titles, &res)?;
        Ok(rep)
    }
}

/// Instala las actualizaciones indicadas con progreso y cancelacion.
pub(crate) fn run_install_job(
    coll: &IUpdateCollection,
    titles: &[String],
    cancel: &AtomicBool,
    progress: &dyn Fn(i32, i32, i32),
) -> WuResult<OpReport> {
    let session = new_session()?;
    unsafe {
        let inst = session.CreateUpdateInstaller()?;
        inst.SetClientApplicationID(&BSTR::from(CLIENT_ID))?;
        inst.SetUpdates(coll)?;
        let st = JobProg::new();
        let pcb: IInstallationProgressChangedCallback = InstProgCb { st: st.clone() }.into();
        let ccb: IInstallationCompletedCallback = InstDoneCb.into();
        let state = VARIANT::default();
        let job = inst.BeginInstall(&pcb, &ccb, &state)?;
        wait_job(
            || {
                job.IsCompleted()
                    .map(windows::Win32::Foundation::VARIANT_BOOL::as_bool)
            },
            || {
                let _ = job.RequestAbort();
            },
            cancel,
            || {
                progress(
                    st.percent.load(Ordering::Relaxed),
                    st.index.load(Ordering::Relaxed),
                    st.cur_percent.load(Ordering::Relaxed),
                );
            },
        )?;
        // El resultado real: si al cancelar ya se habian completado actualizaciones (o
        // hace falta reiniciar), el informe lo refleja; "Cancelada" solo si WUA lo dice.
        let res = inst.EndInstall(&job)?;
        let rep = report_from_installation(titles, &res)?;
        Ok(rep)
    }
}

/// Desinstala las actualizaciones indicadas con progreso y cancelacion.
pub(crate) fn run_uninstall_job(
    coll: &IUpdateCollection,
    titles: &[String],
    cancel: &AtomicBool,
    progress: &dyn Fn(i32, i32, i32),
) -> WuResult<OpReport> {
    let session = new_session()?;
    unsafe {
        let inst = session.CreateUpdateInstaller()?;
        inst.SetClientApplicationID(&BSTR::from(CLIENT_ID))?;
        inst.SetUpdates(coll)?;
        let st = JobProg::new();
        let pcb: IInstallationProgressChangedCallback = InstProgCb { st: st.clone() }.into();
        let ccb: IInstallationCompletedCallback = InstDoneCb.into();
        let state = VARIANT::default();
        let job = inst.BeginUninstall(&pcb, &ccb, &state)?;
        wait_job(
            || {
                job.IsCompleted()
                    .map(windows::Win32::Foundation::VARIANT_BOOL::as_bool)
            },
            || {
                let _ = job.RequestAbort();
            },
            cancel,
            || {
                progress(
                    st.percent.load(Ordering::Relaxed),
                    st.index.load(Ordering::Relaxed),
                    st.cur_percent.load(Ordering::Relaxed),
                );
            },
        )?;
        // El resultado real: si al cancelar ya se habian completado actualizaciones (o
        // hace falta reiniciar), el informe lo refleja; "Cancelada" solo si WUA lo dice.
        let res = inst.EndUninstall(&job)?;
        let rep = report_from_installation(titles, &res)?;
        Ok(rep)
    }
}

/// Descarga las actualizaciones indicadas (requiere administrador).
pub fn download(items: &[FoundUpdate]) -> WuResult<OpReport> {
    if items.is_empty() {
        return Err(WuError::Msg(
            t!("ninguna actualizacion seleccionada").into(),
        ));
    }
    let coll = build_collection(items, true)?;
    let titles: Vec<String> = items.iter().map(|it| it.info.title.clone()).collect();
    let cancel = AtomicBool::new(false);
    run_download_job(&coll, &titles, &cancel, &|_, _, _| {})
}

/// Descarga (si hace falta) e instala las actualizaciones indicadas (requiere administrador).
pub fn install(items: &[FoundUpdate]) -> WuResult<OpReport> {
    if items.is_empty() {
        return Err(WuError::Msg(
            t!("ninguna actualizacion seleccionada").into(),
        ));
    }
    let coll = build_collection(items, true)?;
    let titles: Vec<String> = items.iter().map(|it| it.info.title.clone()).collect();
    let cancel = AtomicBool::new(false);
    let drep = run_download_job(&coll, &titles, &cancel, &|_, _, _| {})?;
    if !drep.call_result.succeeded() {
        return Ok(drep);
    }
    run_install_job(&coll, &titles, &cancel, &|_, _, _| {})
}

/// Desinstala la actualizacion instalada que tenga ese KB. `Ok(None)` si no esta instalada.
pub fn uninstall(kb: &str) -> WuResult<Option<OpReport>> {
    let want = normalize_kb(kb);
    if want.is_empty() {
        return Err(WuError::Msg(tf!("KB no valido: {kb}")));
    }
    let items = find("IsInstalled=1", true, |u| {
        u.kbs.iter().any(|k| k.eq_ignore_ascii_case(&want))
    })?;
    if items.is_empty() {
        return Ok(None);
    }
    uninstall_items(&items).map(Some)
}

/// Desinstala las actualizaciones indicadas (ya obtenidas con `find`/`find_by_keys`).
pub fn uninstall_items(items: &[FoundUpdate]) -> WuResult<OpReport> {
    if items.is_empty() {
        return Err(WuError::Msg(
            t!("ninguna actualizacion seleccionada").into(),
        ));
    }
    // Como en la ventana: las que Windows Update no deja desinstalar no se le piden (toda
    // la operacion fallaria); salen en el informe como no desinstaladas.
    let (ok, refused): (Vec<&FoundUpdate>, Vec<&FoundUpdate>) =
        items.iter().partition(|f| f.info.uninstallable);
    let refused_outcomes: Vec<OpOutcome> = refused
        .iter()
        .map(|f| OpOutcome {
            title: f.info.title.clone(),
            result: OpResult::Failed,
            hr: WU_E_UH_DOESNOTSUPPORTACTION,
            reboot_required: false,
            detail: t!(
                "Windows Update no permite desinstalarla; prueba con el modo manual (wusa) o desde Configuración."
            )
            .into(),
        })
        .collect();
    if ok.is_empty() {
        return Ok(OpReport {
            call_result: OpResult::Failed,
            call_hr: WU_E_UH_DOESNOTSUPPORTACTION,
            items: refused_outcomes,
            reboot_required: false,
        });
    }
    let ok: Vec<FoundUpdate> = ok.into_iter().cloned().collect();
    let coll = build_collection(&ok, false)?;
    let titles: Vec<String> = ok.iter().map(|it| it.info.title.clone()).collect();
    let cancel = AtomicBool::new(false);
    let mut rep = run_uninstall_job(&coll, &titles, &cancel, &|_, _, _| {})?;
    if !refused_outcomes.is_empty() {
        rep.items.extend(refused_outcomes);
        if rep.call_result == OpResult::Succeeded {
            rep.call_result = OpResult::SucceededWithErrors;
        }
    }
    Ok(rep)
}

/// Oculta o muestra una actualizacion pendiente, operando sobre el objeto COM ya obtenido.
pub fn set_hidden_update(u: &FoundUpdate, hidden: bool) -> WuResult<String> {
    unsafe {
        u.update
            .SetIsHidden(if hidden { VARIANT_TRUE } else { VARIANT_FALSE })?;
    }
    Ok(u.info.title.clone())
}

/// Oculta o muestra las actualizaciones pendientes con ese KB (todas: x64 y ARM64, o
/// varios productos, comparten KB). Devuelve sus titulos.
pub fn set_hidden(kb: &str, hidden: bool) -> WuResult<Vec<String>> {
    let want = normalize_kb(kb);
    if want.is_empty() {
        return Err(WuError::Msg(tf!("KB no valido: {kb}")));
    }
    // Criterio explicito: para mostrar hay que buscar entre las ocultas.
    let criteria = if hidden {
        "IsInstalled=0 and IsHidden=0"
    } else {
        "IsInstalled=0 and IsHidden=1"
    };
    let items = find(criteria, true, |u| {
        u.kbs.iter().any(|k| k.eq_ignore_ascii_case(&want))
    })?;
    if items.is_empty() {
        return Err(WuError::Msg(tf!(
            "no hay ninguna actualizacion pendiente con {want}"
        )));
    }
    items
        .iter()
        .map(|it| set_hidden_update(it, hidden))
        .collect()
}

pub fn history(count: usize) -> WuResult<Vec<HistoryEntry>> {
    let session = new_session()?;
    let searcher: IUpdateSearcher = unsafe { session.CreateUpdateSearcher()? };
    unsafe {
        searcher.SetOnline(VARIANT_FALSE)?;
        let total = searcher.GetTotalHistoryCount()?;
        // QueryHistory(0, 0) falla (0x80240007): sin historial, o si se piden 0, vacio.
        let n = count.min(total.max(0) as usize) as i32;
        if n == 0 {
            return Ok(Vec::new());
        }
        let coll = searcher.QueryHistory(0, n)?;
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..coll.Count()? {
            // Una entrada que no se puede leer se salta; no tira el historial entero.
            let Ok(e) = coll.get_Item(i) else {
                continue;
            };
            let op = match e.Operation().map_or(0, |o| o.0) {
                1 => t!("Instalación"),
                2 => t!("Desinstalación"),
                _ => "?",
            };
            out.push(HistoryEntry {
                date: ole_date_to_string(e.Date().unwrap_or(0.0)),
                title: e.Title().map(|t| bstr_to_string(&t)).unwrap_or_default(),
                operation: op,
                result: e
                    .ResultCode()
                    .map_or(OpResult::Failed, |c| OpResult::from_code(c.0)),
                hr: e.HResult().unwrap_or(0) as u32,
                client: e
                    .ClientApplicationID()
                    .map(|c| bstr_to_string(&c))
                    .unwrap_or_default(),
            });
        }
        Ok(out)
    }
}

/// Convierte una fecha OLE Automation (dias desde 1899-12-30, UTC) a "YYYY-MM-DD HH:MM" local.
fn ole_date_to_string(ole: f64) -> String {
    use chrono::{Local, TimeZone, Utc};
    if !(ole.is_finite()) || ole <= 0.0 {
        return "-".to_string();
    }
    let unix_secs = ((ole - 25_569.0) * 86_400.0).round() as i64;
    match Utc.timestamp_opt(unix_secs, 0).single() {
        Some(dt) => dt
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
        None => "-".to_string(),
    }
}

/// Convierte una fecha OLE Automation a "YYYY-MM-DD" ("" si no es valida). Es la fecha
/// de publicacion, que WUA da como dia sin hora (medianoche UTC): se muestra tal cual,
/// sin pasarla a la hora local, o al oeste de UTC saldria el dia anterior.
fn ole_date_to_day(ole: f64) -> String {
    use chrono::{TimeZone, Utc};
    if !ole.is_finite() || ole <= 0.0 {
        return String::new();
    }
    let unix_secs = ((ole - 25_569.0) * 86_400.0).round() as i64;
    match Utc.timestamp_opt(unix_secs, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origen_con_forma_de_guid() {
        assert!(is_guid("7971f918-a847-4430-9279-4a52d1efe18d"));
        assert!(is_guid("{7971F918-A847-4430-9279-4A52D1EFE18D}"));
        assert!(!is_guid("Un origen con un nombre de mas de treinta letras"));
        assert!(!is_guid("7971f918-a847-4430-9279-4a52d1efe18"));
        assert!(!is_guid("7971f918a847443092794a52d1efe18d"));
    }

    #[test]
    fn servicio_offline_por_proceso() {
        let mio = offline_svc_name();
        assert_eq!(
            offline_svc_owner(&mio),
            Some(SvcOwner::Pid(std::process::id()))
        );
        // El de la version anterior (sin numero): de ferreupd, sin proceso.
        assert_eq!(offline_svc_owner(OFFLINE_SVC_NAME), Some(SvcOwner::Unknown));
        // El de WuMgr y otros no son de ferreupd.
        assert_eq!(offline_svc_owner(WUMGR_OFFLINE_SVC_NAME), None);
        assert_eq!(offline_svc_owner("Windows Update"), None);
        assert_eq!(offline_svc_owner(&format!("{OFFLINE_SVC_NAME} #x")), None);
        assert!(process_alive(std::process::id()));
        // Un PID que no existe (los PID son multiplos de 4).
        assert!(!process_alive(0xFFFF_FFF1));
    }

    /// Pregunta al Windows Update de verdad (solo lectura) si esta instalando.
    #[test]
    #[ignore = "usa el servicio Windows Update real"]
    fn installer_busy_responde() {
        let r = installer_busy(Duration::from_secs(60));
        println!("IsBusy: {r:?}");
        assert!(r.is_some());
    }

    #[test]
    fn fallos_del_servicio() {
        use windows::Win32::Foundation::{
            CO_E_SERVER_EXEC_FAILURE, ERROR_SERVICE_NOT_ACTIVE, ERROR_SERVICE_REQUEST_TIMEOUT,
            RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE, WIN32_ERROR,
        };
        // RPC_S_SERVER_UNAVAILABLE, RPC_S_CALL_FAILED, RPC_S_CALL_FAILED_DNE
        let (rpc_unavailable, rpc_failed, rpc_failed_dne) =
            (WIN32_ERROR(1722), WIN32_ERROR(1726), WIN32_ERROR(1727));
        // Los numeros de la lista son los de las constantes de Windows.
        for hr in [
            rpc_unavailable.to_hresult(),
            rpc_failed.to_hresult(),
            rpc_failed_dne.to_hresult(),
            ERROR_SERVICE_NOT_ACTIVE.to_hresult(),
            ERROR_SERVICE_REQUEST_TIMEOUT.to_hresult(),
            RPC_E_DISCONNECTED,
            RPC_E_SERVER_DIED,
            RPC_E_SERVER_DIED_DNE,
            CO_E_SERVER_EXEC_FAILURE,
        ] {
            assert!(is_service_failure(hr.0 as u32), "0x{:08X}", hr.0 as u32);
        }
        assert!(is_service_failure(0x8024001E));
        // Fallos de la actualizacion, de red o de permisos no se "arreglan" reiniciando.
        for c in [
            0x800f081fu32,
            0x80240022,
            0x8024402C,
            0x80070005,
            0x80244022,
        ] {
            assert!(!is_service_failure(c), "0x{c:08X}");
        }
        assert!(
            WuError::Com(windows::core::Error::from_hresult(RPC_E_DISCONNECTED))
                .is_service_failure()
        );
        assert!(!WuError::Msg("x".into()).is_service_failure());
        assert!(WuError::ServiceLost("x".into()).is_service_failure());
        // Informe de WUA: fallo del servicio en la llamada general; el de una sola
        // actualizacion no cuenta.
        let rep = |call_hr, item_hr| OpReport {
            call_result: OpResult::Failed,
            call_hr,
            items: vec![OpOutcome {
                title: "KB1".into(),
                result: OpResult::Failed,
                hr: item_hr,
                reboot_required: false,
                detail: String::new(),
            }],
            reboot_required: false,
        };
        assert!(rep(0x8024001E, 0).service_failed());
        assert!(!rep(0x80240022, 0x800706BA).service_failed());
        assert!(!rep(0x80240022, 0x800f081f).service_failed());
        assert!(!WuError::Cancelled.is_service_failure());
    }

    #[test]
    fn espera_termina_cancela_y_se_rinde() {
        let t0 = std::time::Instant::now();
        let mut w = JobWaiter::default();
        assert_eq!(w.step(Ok(false), false, t0), WaitStep::Continue);
        assert_eq!(w.step(Ok(true), false, t0), WaitStep::Done);
        assert!(!w.aborted());

        // Cancelar: se pide una sola vez y se espera hasta el margen.
        let mut w = JobWaiter::default();
        assert_eq!(w.step(Ok(false), true, t0), WaitStep::RequestAbort);
        assert_eq!(w.step(Ok(false), true, t0), WaitStep::Continue);
        assert!(w.aborted());
        let tarde = t0 + ABORT_GRACE + Duration::from_secs(1);
        assert!(matches!(
            w.step(Ok(false), true, tarde),
            WaitStep::GiveUp(_)
        ));

        // Errores sueltos de IsCompleted se toleran; muchos seguidos, no.
        let mut w = JobWaiter::default();
        for _ in 0..MAX_POLL_ERRORS - 1 {
            assert_eq!(w.step(Err(()), false, t0), WaitStep::Continue);
        }
        assert_eq!(w.step(Ok(false), false, t0), WaitStep::Continue);
        for _ in 0..MAX_POLL_ERRORS - 1 {
            w.step(Err(()), false, t0);
        }
        assert!(matches!(w.step(Err(()), false, t0), WaitStep::GiveUp(_)));

        // Sin cancelar no hay limite de tiempo (una LCU puede tardar horas).
        let mut w = JobWaiter::default();
        let horas = t0 + Duration::from_secs(5 * 3600);
        assert_eq!(w.step(Ok(false), false, horas), WaitStep::Continue);
    }

    #[test]
    fn coincidencia_por_kb_o_titulo() {
        let info = UpdateInfo {
            title: "Actualizacion X".into(),
            kbs: vec!["KB5143579".into()],
            size_mb: 1.0,
            ..Default::default()
        };
        let por_kb = UpdateKey {
            kbs: vec!["kb5143579".into()],
            ..Default::default()
        };
        let por_titulo = UpdateKey {
            title: "Actualizacion X".into(),
            ..Default::default()
        };
        let otro = UpdateKey {
            kbs: vec!["KB999".into()],
            title: "Actualizacion X".into(),
            ..Default::default()
        };
        assert!(info.matches_key(&por_kb));
        assert!(info.matches_key(&por_titulo));
        assert!(!info.matches_key(&otro));
    }

    /// Busqueda real (solo lectura, sin administrador) por cada origen registrado:
    /// comprueba que `ssOthers` + `ServiceID` funciona y que un origen desconocido falla.
    /// `cargo test -- --ignored busqueda_real` (tarda: consulta los servidores).
    #[test]
    #[ignore = "consulta los servidores de Windows Update (tarda ~1 min)"]
    fn busqueda_real_por_origen() {
        let Ok(mgr) = new_service_manager() else {
            panic!("UpdateServiceManager");
        };
        let Ok(session) = new_session() else {
            panic!("UpdateSession");
        };
        let searcher: IUpdateSearcher = unsafe { session.CreateUpdateSearcher().unwrap() };
        assert!(setup_online(&mgr, &searcher, Some("origen-que-no-existe")).is_err());
        let cancel = AtomicBool::new(false);
        let names = list_services().map_err(|e| e.to_string()).unwrap();
        for name in names {
            if let Err(e) = setup_online(&mgr, &searcher, Some(&name)) {
                panic!("{name}: {e}");
            }
            let sel = unsafe { searcher.ServerSelection().unwrap().0 };
            let n = run_search_job(&searcher, "IsInstalled=1 and IsHidden=0", &cancel)
                .map(|v| v.0.len())
                .map_err(|e| e.to_string());
            println!("origen {name}: ServerSelection={sel} -> {n:?}");
            assert!(n.is_ok(), "{name}: {n:?}");
        }
    }

    #[test]
    fn coincidencia_por_id_es_exclusiva() {
        // Dos drivers con el mismo titulo: marcar uno no debe arrastrar al otro.
        let a = UpdateInfo {
            title: "Intel - Display - 31.0".into(),
            update_id: "aaaa-1".into(),
            ..Default::default()
        };
        let b = UpdateInfo {
            title: "Intel - Display - 31.0".into(),
            update_id: "bbbb-2".into(),
            ..Default::default()
        };
        assert!(a.matches_key(&a.key()));
        assert!(!b.matches_key(&a.key()));
        // Misma KB, distinto UpdateID: tampoco.
        let x = UpdateInfo {
            kbs: vec!["KB1".into()],
            update_id: "x".into(),
            ..Default::default()
        };
        let y = UpdateInfo {
            kbs: vec!["KB1".into()],
            update_id: "y".into(),
            ..Default::default()
        };
        assert!(!y.matches_key(&x.key()));
        // Sin id (CLI / claves antiguas) se sigue buscando por KB.
        let k = UpdateKey {
            kbs: vec!["KB1".into()],
            ..Default::default()
        };
        assert!(x.matches_key(&k) && y.matches_key(&k));
    }

    #[test]
    fn fecha_ole_corta() {
        assert_eq!(ole_date_to_day(46023.0), "2026-01-01");
        assert_eq!(ole_date_to_day(0.0), "");
    }

    #[test]
    fn textos_de_resultado() {
        assert_eq!(OpResult::from_code(2), OpResult::Succeeded);
        assert_eq!(OpResult::from_code(4).to_string(), "FALLIDA");
        assert_eq!(OpResult::from_code(5).label(), "Cancelada");
        assert_eq!(OpResult::from_code(99).to_string(), "?");
        assert!(OpResult::SucceededWithErrors.succeeded() && !OpResult::Aborted.succeeded());
    }

    #[test]
    fn fecha_ole() {
        // 2026-01-01 00:00 UTC = 46023 dias OLE
        assert_eq!(ole_date_to_string(46023.0).len(), 16);
        assert_eq!(ole_date_to_string(0.0), "-");
        assert_eq!(ole_date_to_string(f64::NAN), "-");
    }

    #[test]
    fn snapshot_vacio() {
        let snap = SearchSnapshot {
            services: vec!["Windows Update".into()],
            ..Default::default()
        };
        assert_eq!(snap.pending.len(), 0);
        assert_eq!(snap.installed.len(), 0);
        assert_eq!(snap.hidden.len(), 0);
        assert_eq!(snap.services, vec!["Windows Update".to_string()]);
    }
}
