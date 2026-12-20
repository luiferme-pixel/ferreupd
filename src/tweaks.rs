//! Ajustes de sistema equivalentes a `GPO.cs` y `Common/ServiceHelper.cs` de `WuMgr`:
//! politicas de Windows Update (registro), Auto Update, bloqueo de servidores,
//! facilitadores (servicios `UsoSvc` / `WaaSMedicSvc` con ACL), autoarranque y tarea
//! programada "sin UAC". Todo lo que escribe en HKLM requiere administrador.

use std::ffi::c_void;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, KEY_READ, KEY_WRITE};

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Registry::{HKEY, RegGetKeySecurity};
use windows::Win32::System::Services::{
    ControlService, ENUM_SERVICE_STATUSW, EnumDependentServicesW, OpenSCManagerW, OpenServiceW,
    QueryServiceStatus, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_ACTIVE, SERVICE_CONTROL_STOP,
    SERVICE_ENUMERATE_DEPENDENTS, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP,
    SERVICE_STOP_PENDING, SERVICE_STOPPED,
};
use windows::Win32::System::TaskScheduler::{ITaskService, TASK_RUN_NO_FLAGS, TaskScheduler};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Windows, KNOWN_FOLDER_FLAG,
    SHGetKnownFolderPath,
};
use windows::core::{BSTR, GUID, Owned, PCWSTR, PWSTR};

use crate::wu;

/// Clave de politicas de Windows Update (la misma que usa `WuMgr`).
pub const WU_GPO: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
pub const WU_GPO_AU: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU";
pub const EXPLORER_POL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer";
pub const STORE_POL: &str = r"SOFTWARE\Policies\Microsoft\WindowsStore";
pub const SVC_PARAMS: &str = r"SYSTEM\CurrentControlSet\Services";
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE: &str = "ferreupd";
pub const TASK_NAME: &str = "ferreupd";
/// Nombres que usaba la version anterior (wumgr-rs) para el inicio con Windows y la tarea.
const LEGACY_RUN_VALUE: &str = crate::config::LEGACY_NAME;
const LEGACY_TASK_NAME: &str = crate::config::LEGACY_NAME;

/// Como de fiable es esta edicion de Windows con las politicas de Auto Update
/// (misma clasificacion que `GPO.GetRespect` de `WuMgr`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Respect {
    Full,
    Partial,
    None,
    Unknown,
}

pub fn respect() -> Respect {
    let cv = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", KEY_READ);
    let Ok(cv) = cv else {
        return Respect::Unknown;
    };
    let name: String = cv.get_value("ProductName").unwrap_or_default();
    let typ: String = cv.get_value("InstallationType").unwrap_or_default();
    if typ.eq_ignore_ascii_case("Server")
        || name.contains("Education")
        || name.contains("Enterprise")
    {
        return Respect::Full;
    }
    if typ.eq_ignore_ascii_case("Client") {
        if name.contains("Pro") {
            return Respect::Partial;
        }
        if name.contains("Home") {
            return Respect::None;
        }
    }
    Respect::Unknown
}

// ---------------------------------------------------------------------------
// Utilidades de registro
// ---------------------------------------------------------------------------

#[expect(
    clippy::needless_pass_by_value,
    reason = "se usa como `.map_err(io_err)`"
)]
fn io_err(e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => {
            t!("Se requieren permisos de administrador para cambiar esta opción.").to_string()
        }
        _ => e.to_string(),
    }
}

fn read_dword(path: &str, name: &str) -> Option<u32> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ)
        .ok()?
        .get_value::<u32, _>(name)
        .ok()
}

fn read_string(path: &str, name: &str) -> Option<String> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ)
        .ok()?
        .get_value::<String, _>(name)
        .ok()
}

fn write_hklm(path: &str, f: impl FnOnce(&RegKey) -> io::Result<()>) -> Result<(), String> {
    let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey(path)
        .map_err(io_err)?;
    f(&key).map_err(io_err)
}

fn set_dword(path: &str, name: &str, value: Option<u32>) -> Result<(), String> {
    let name = name.to_string();
    write_hklm(path, |k| match value {
        Some(v) => k.set_value(&name, &v),
        None => match k.delete_value(&name) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        },
    })
}

fn set_string(path: &str, name: &str, value: Option<&str>) -> Result<(), String> {
    let name = name.to_string();
    let value = value.map(ToString::to_string);
    write_hklm(path, |k| match value {
        Some(ref v) => k.set_value(&name, v),
        None => match k.delete_value(&name) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        },
    })
}

// ---------------------------------------------------------------------------
// Auto Update (pestana "Auto Update" de WuMgr)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AuOption {
    Default = 0,
    Disabled = 1,
    Notification = 2,
    Download = 3,
    Scheduled = 4,
    Managed = 5,
}

impl AuOption {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Disabled,
            2 => Self::Notification,
            3 => Self::Download,
            4 => Self::Scheduled,
            5 => Self::Managed,
            _ => Self::Default,
        }
    }
}

/// Lee la politica de Auto Update: (opcion, dia 0=diario 1=domingo..7=sabado, hora 0..23).
pub fn get_au() -> (AuOption, u32, u32) {
    let no = read_dword(WU_GPO_AU, "NoAutoUpdate");
    let opt = match no {
        Some(v) if v != 0 => AuOption::Disabled,
        _ => match read_dword(WU_GPO_AU, "AUOptions").unwrap_or(0) {
            2 => AuOption::Notification,
            3 => AuOption::Download,
            4 => AuOption::Scheduled,
            5 => AuOption::Managed,
            _ => AuOption::Default,
        },
    };
    let day = read_dword(WU_GPO_AU, "ScheduledInstallDay").unwrap_or(0);
    let time = read_dword(WU_GPO_AU, "ScheduledInstallTime").unwrap_or(0);
    (opt, day.min(7), time.min(23))
}

pub fn set_au(opt: AuOption, day: u32, time: u32) -> Result<(), String> {
    use RegVal::Dword;
    let sched = opt == AuOption::Scheduled;
    let au_options = match opt {
        AuOption::Disabled | AuOption::Default => None,
        o => Some(o as u32),
    };
    apply_all(&[
        (
            WU_GPO_AU,
            "NoAutoUpdate",
            Dword((opt == AuOption::Disabled).then_some(1)),
        ),
        (WU_GPO_AU, "AUOptions", Dword(au_options)),
        // Fuera de "instalacion programada" no deben quedar restos de la programacion.
        (
            WU_GPO_AU,
            "ScheduledInstallDay",
            Dword(sched.then_some(day.min(7))),
        ),
        (
            WU_GPO_AU,
            "ScheduledInstallTime",
            Dword(sched.then_some(time.min(23))),
        ),
    ])
}

/// Valor de registro a escribir (`None`: borrarlo).
enum RegVal {
    Dword(Option<u32>),
    Str(Option<String>),
}

fn write_val(path: &str, name: &str, v: &RegVal) -> Result<(), String> {
    match v {
        RegVal::Dword(d) => set_dword(path, name, *d),
        RegVal::Str(s) => set_string(path, name, s.as_deref()),
    }
}

/// Escribe todos los valores o ninguno: si uno falla, deja los ya escritos como estaban
/// (una politica a medias, p. ej. el servidor bloqueado sin `UseWUServer`, es peor que
/// no cambiar nada).
fn apply_all(changes: &[(&str, &str, RegVal)]) -> Result<(), String> {
    let old: Vec<RegVal> = changes
        .iter()
        .map(|(k, n, v)| match v {
            RegVal::Dword(_) => RegVal::Dword(read_dword(k, n)),
            RegVal::Str(_) => RegVal::Str(read_string(k, n)),
        })
        .collect();
    for (i, (k, n, v)) in changes.iter().enumerate() {
        if let Err(e) = write_val(k, n, v) {
            for j in (0..i).rev() {
                let _ = write_val(changes[j].0, changes[j].1, &old[j]);
            }
            return Err(e);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Opciones de la pestana "Options"
// ---------------------------------------------------------------------------

/// Estado del check "Incluir controladores" (tri-estado): 0=excluir, 1=incluir, 2=predeterminado.
pub fn get_drivers() -> u32 {
    match read_dword(WU_GPO, "ExcludeWUDriversInQualityUpdate") {
        Some(1) => 0,
        Some(0) => 1,
        _ => 2,
    }
}

pub fn set_drivers(state: u32) -> Result<(), String> {
    match state {
        0 => set_dword(WU_GPO, "ExcludeWUDriversInQualityUpdate", Some(1)),
        1 => set_dword(WU_GPO, "ExcludeWUDriversInQualityUpdate", Some(0)),
        _ => set_dword(WU_GPO, "ExcludeWUDriversInQualityUpdate", None),
    }
}

const WU_PAGE: &str = "windowsupdate";

/// Separa `SettingsPageVisibility` ("hide:a;b" o "showonly:a;b") en (modo, paginas).
fn parse_visibility(v: &str) -> (String, Vec<String>) {
    let v = v.trim();
    match v.split_once(':') {
        Some((mode, list)) => (
            mode.trim().to_ascii_lowercase(),
            list.split(';')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect(),
        ),
        None => (String::new(), Vec::new()),
    }
}

/// ¿Oculta este valor la pagina de Windows Update?
fn visibility_hides_wu(v: &str) -> bool {
    let (mode, pages) = parse_visibility(v);
    let listed = pages.iter().any(|p| p.eq_ignore_ascii_case(WU_PAGE));
    match mode.as_str() {
        "hide" => listed,
        "showonly" => !listed,
        _ => false,
    }
}

/// Nuevo valor de `SettingsPageVisibility` conservando las demas paginas ya configuradas.
/// `None` = borrar el valor.
fn visibility_with_wu(current: Option<&str>, hide: bool) -> Option<String> {
    let (mode, mut pages) = parse_visibility(current.unwrap_or(""));
    let is_wu = |p: &String| p.eq_ignore_ascii_case(WU_PAGE);
    match (mode.as_str(), hide) {
        ("showonly", true) => pages.retain(|p| !is_wu(p)),
        ("showonly", false) => {
            if !pages.iter().any(is_wu) {
                pages.push(WU_PAGE.to_string());
            }
        }
        (_, true) => {
            if mode != "hide" {
                pages.clear();
            }
            if !pages.iter().any(is_wu) {
                pages.push(WU_PAGE.to_string());
            }
            return Some(format!("hide:{}", pages.join(";")));
        }
        (_, false) => {
            if mode != "hide" {
                return current.map(ToString::to_string);
            }
            pages.retain(|p| !is_wu(p));
            if pages.is_empty() {
                return None;
            }
            return Some(format!("hide:{}", pages.join(";")));
        }
    }
    Some(format!("showonly:{}", pages.join(";")))
}

pub fn get_hide_page() -> bool {
    read_string(EXPLORER_POL, "SettingsPageVisibility").is_some_and(|s| visibility_hides_wu(&s))
}

pub fn set_hide_page(hide: bool) -> Result<(), String> {
    let current = read_string(EXPLORER_POL, "SettingsPageVisibility");
    let new = visibility_with_wu(current.as_deref(), hide);
    if new == current {
        return Ok(());
    }
    set_string(EXPLORER_POL, "SettingsPageVisibility", new.as_deref())
}

pub fn get_store_au() -> bool {
    read_dword(STORE_POL, "AutoDownload") == Some(2)
}

pub fn set_store_au(disable: bool) -> Result<(), String> {
    if disable {
        set_dword(STORE_POL, "AutoDownload", Some(2))
    } else {
        set_dword(STORE_POL, "AutoDownload", None)
    }
}

/// Bloqueo de servidores de Windows Update: 1=sí, 0=no, 2=indeterminado.
pub fn get_block_ms() -> u32 {
    let block = read_dword(WU_GPO, "DoNotConnectToWindowsUpdateInternetLocations");
    let wsus = read_dword(WU_GPO_AU, "UseWUServer");
    let b = matches!(block, Some(1));
    let w = matches!(wsus, Some(1));
    if b && w {
        1
    } else if matches!(block, None | Some(0)) && matches!(wsus, None | Some(0)) {
        0
    } else {
        2
    }
}

/// Servidor que pone «Bloquear servidores» (como WuMgr): un servidor que no existe.
const BLOCK_SERVER: &str = "\" \"";

pub fn set_block_ms(block: bool) -> Result<(), String> {
    use RegVal::{Dword, Str};
    if block {
        // Un servidor WSUS de verdad (de la empresa o puesto a mano) no se pisa: al
        // desbloquear no se podria restaurar, porque no se apunta en ningun sitio.
        for name in ["WUServer", "WUStatusServer", "UpdateServiceUrlAlternate"] {
            if let Some(server) = read_string(WU_GPO, name)
                && !server.trim().is_empty()
                && server != BLOCK_SERVER
            {
                return Err(tf!(
                    "Hay un servidor WSUS configurado ({server}) que no puso ferreupd; bloquear lo sustituiría y no se podría recuperar. Si sobra, pide al administrador que lo quite."
                ));
            }
        }
        let srv = || Str(Some(BLOCK_SERVER.to_string()));
        apply_all(&[
            (
                WU_GPO,
                "DoNotConnectToWindowsUpdateInternetLocations",
                Dword(Some(1)),
            ),
            (WU_GPO, "WUServer", srv()),
            (WU_GPO, "WUStatusServer", srv()),
            (WU_GPO, "UpdateServiceUrlAlternate", srv()),
            (WU_GPO_AU, "UseWUServer", Dword(Some(1))),
        ])?;
    } else {
        // Solo se quita lo que puso ferreupd (servidor " "): una configuracion WSUS de
        // la empresa no se toca.
        if let Some(server) = read_string(WU_GPO, "WUServer")
            && server != BLOCK_SERVER
        {
            return Err(tf!(
                "Hay un servidor WSUS configurado ({server}) que no puso ferreupd; no se quita. Si sobra, pide al administrador que lo cambie."
            ));
        }
        apply_all(&[
            (
                WU_GPO,
                "DoNotConnectToWindowsUpdateInternetLocations",
                Dword(None),
            ),
            (WU_GPO, "WUServer", Str(None)),
            (WU_GPO, "WUStatusServer", Str(None)),
            (WU_GPO, "UpdateServiceUrlAlternate", Str(None)),
            (WU_GPO_AU, "UseWUServer", Dword(None)),
        ])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Facilitadores de actualizacion (servicios UsoSvc y WaaSMedicSvc + ACL)
// ---------------------------------------------------------------------------

const FACILITATORS: [(&str, u32); 2] = [("UsoSvc", 2), ("WaaSMedicSvc", 3)];

/// 1=desactivados, 0=activos, 2=indeterminado.
pub fn get_disable_au() -> u32 {
    let uso = read_dword(&format!("{SVC_PARAMS}\\UsoSvc"), "Start");
    let medic = read_dword(&format!("{SVC_PARAMS}\\WaaSMedicSvc"), "Start");
    if uso == Some(4) && medic == Some(4) {
        1
    } else if uso != Some(4) && medic != Some(4) {
        0
    } else {
        2
    }
}

/// Quita/anade un ACE de denegacion para SYSTEM en un trozo SDDL de DACL.
fn sddl_aces(sddl: &str) -> (String, Vec<String>) {
    let (prefix, rest) = match sddl.find('(') {
        Some(i) => (&sddl[..i], &sddl[i..]),
        None => (sddl, ""),
    };
    let mut aces = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    for c in rest.chars() {
        if c == '(' {
            if depth > 0 {
                cur.push(c);
            }
            depth += 1;
            if depth == 1 {
                cur.clear();
                cur.push('(');
            }
        } else if c == ')' && depth > 0 {
            cur.push(')');
            depth -= 1;
            if depth == 0 {
                aces.push(std::mem::take(&mut cur));
            }
        } else if depth > 0 {
            cur.push(c);
        }
    }
    (prefix.to_string(), aces)
}

fn ace_is_deny_system(ace: &str) -> bool {
    ace.starts_with("(D;") && (ace.ends_with(";SY)") || ace.ends_with(";S-1-5-18)"))
}

fn sddl_has_deny_system(sddl: &str) -> bool {
    let (_, aces) = sddl_aces(sddl);
    aces.iter().any(|a| ace_is_deny_system(a))
}

/// Anade "denegar todo a SYSTEM" como PRIMER ACE: Windows evalua la DACL en orden y
/// se queda con el primer ACE que concede o deniega lo pedido, asi que una denegacion
/// detras de `(A;..;KA;;;SY)` (incluidos los heredados) no tendria ningun efecto.
fn sddl_add_deny_system(sddl: &str) -> String {
    if sddl_has_deny_system(sddl) {
        return sddl.to_string();
    }
    let (prefix, aces) = sddl_aces(sddl);
    let mut out = prefix;
    out.push_str("(D;;KA;;;SY)");
    for a in aces {
        out.push_str(&a);
    }
    out
}

fn sddl_remove_deny_system(sddl: &str) -> String {
    let (prefix, aces) = sddl_aces(sddl);
    let mut out = prefix;
    for a in aces {
        if !ace_is_deny_system(&a) {
            out.push_str(&a);
        }
    }
    out
}

fn key_sddl(key: &RegKey) -> Result<String, String> {
    unsafe {
        let hkey = HKEY(key.raw_handle());
        let mut needed: u32 = 0;
        let e = RegGetKeySecurity(hkey, DACL_SECURITY_INFORMATION, None, &raw mut needed);
        if e != ERROR_INSUFFICIENT_BUFFER && e != ERROR_SUCCESS {
            return Err(format!("RegGetKeySecurity: {}", e.0));
        }
        if needed == 0 {
            needed = 64;
        }
        let mut buf = vec![0u8; needed as usize];
        let e = RegGetKeySecurity(
            hkey,
            DACL_SECURITY_INFORMATION,
            Some(PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast::<c_void>())),
            &raw mut needed,
        );
        if e != ERROR_SUCCESS {
            return Err(format!("RegGetKeySecurity: {}", e.0));
        }
        let mut out = PWSTR::null();
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast::<c_void>()),
            1,
            DACL_SECURITY_INFORMATION,
            &raw mut out,
            None,
        )
        .map_err(|e| tf!("SD a SDDL: {e}"))?;
        let _free = Owned::new(HLOCAL(out.0.cast::<c_void>()));
        Ok(out.to_string().unwrap_or_default())
    }
}

/// Pone la DACL de `sddl` en la clave. Con `SetSecurityInfo` y no `RegSetKeySecurity`:
/// esta ultima no conserva la marca de herencia automatica (`D:AI`), y la clave quedaria
/// distinta de como estaba aunque los ACE fueran los mismos.
fn set_key_sddl(key: &RegKey, sddl: &str) -> Result<(), String> {
    use windows::Win32::Security::Authorization::{SE_REGISTRY_KEY, SetSecurityInfo};
    use windows::Win32::Security::{
        ACL, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION,
        UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    unsafe {
        let w: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(w.as_ptr()),
            1,
            &raw mut sd,
            None,
        )
        .map_err(|e| tf!("SDDL a SD: {e}"))?;
        // `dacl` apunta dentro de `sd`: se libera al salir, despues de usarla.
        let _free = Owned::new(HLOCAL(sd.0));
        let mut present = windows::core::BOOL(0);
        let mut defaulted = windows::core::BOOL(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        GetSecurityDescriptorDacl(sd, &raw mut present, &raw mut dacl, &raw mut defaulted)
            .map_err(|e| tf!("SDDL a SD: {e}"))?;
        // "D:P(...)" es una DACL protegida (sin herencia); si no, se deja heredar.
        let protected = sddl
            .split_once("D:")
            .is_some_and(|(_, rest)| rest.split('(').next().unwrap_or("").contains('P'));
        let info = DACL_SECURITY_INFORMATION
            | if protected {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
        let e = SetSecurityInfo(
            windows::Win32::Foundation::HANDLE(key.raw_handle()),
            SE_REGISTRY_KEY,
            info,
            None,
            None,
            Some(dacl),
            None,
        );
        if e != ERROR_SUCCESS {
            return Err(format!("SetSecurityInfo: {}", e.0));
        }
        Ok(())
    }
}

fn svc_key_open(name: &str) -> Result<RegKey, String> {
    let path = format!("{SVC_PARAMS}\\{name}");
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&path, KEY_ALL_ACCESS)
        .map_err(io_err)
}

/// Donde se apunta lo que habia antes de desactivar los facilitadores.
const STATE_KEY: &str = r"SOFTWARE\ferreupd\Facilitators";

/// Desactiva un facilitador. Si falla a medias, deshace lo que hizo esta llamada (y solo
/// eso): el modo de inicio vuelve al que tenia, no al normal, y lo apuntado se borra.
fn facilitator_disable_one(name: &str) -> Result<(), String> {
    let key = svc_key_open(name)?;
    // Lo de antes se apunta una sola vez (desactivar dos veces no pisa el original).
    let (state, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey(STATE_KEY)
        .map_err(io_err)?;
    let start_name = format!("{name}.Start");
    let deny_name = format!("{name}.Deny");
    let prev_start = key.get_value::<u32, _>("Start").ok();
    let mut recorded_start = false;
    if state.get_value::<u32, _>(&start_name).is_err()
        && let Some(prev) = prev_start
    {
        state.set_value(&start_name, &prev).map_err(io_err)?;
        recorded_start = true;
    }
    let undo = |start_changed: bool| {
        if start_changed && let Some(prev) = prev_start {
            let _ = key.set_value("Start", &prev);
        }
        if recorded_start {
            let _ = state.delete_value(&start_name);
            let _ = state.delete_value(format!("{name}.Running"));
        }
    };
    // Si estaba en marcha, al restaurar se vuelve a arrancar (si no, quedaria parado
    // hasta el proximo reinicio aunque su inicio vuelva a ser automatico).
    let running_name = format!("{name}.Running");
    if recorded_start && service_state(name).is_ok_and(|st| st == SERVICE_RUNNING.0) {
        let _ = state.set_value(&running_name, &1u32);
    }
    // Si no se puede parar (WaaSMedicSvc no se deja ni como administrador), sigue: con
    // inicio 4 y la denegacion ya no arranca, y queda parado en el proximo reinicio.
    let _ = stop_service(name);
    if let Err(e) = key.set_value("Start", &4u32) {
        undo(false);
        return Err(io_err(e));
    }
    let sddl = match key_sddl(&key) {
        Ok(s) => s,
        Err(e) => {
            undo(true);
            return Err(e);
        }
    };
    let new = sddl_add_deny_system(&sddl);
    if new != sddl {
        // Se apunta antes de ponerla: si se pusiera y no se pudiera apuntar, nadie la
        // quitaria al restaurar.
        if let Err(e) = state.set_value(&deny_name, &1u32) {
            undo(true);
            return Err(io_err(e));
        }
        if let Err(e) = set_key_sddl(&key, &new) {
            let _ = state.delete_value(&deny_name);
            undo(true);
            return Err(e);
        }
    }
    Ok(())
}

fn facilitator_restore_one(name: &str, normal_start: u32) -> Result<(), String> {
    let key = svc_key_open(name)?;
    let state = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(STATE_KEY, KEY_ALL_ACCESS)
        .ok();
    let recorded = |v: &str| {
        state
            .as_ref()
            .and_then(|k| k.get_value::<u32, _>(format!("{name}.{v}")).ok())
    };
    // Sin nada apuntado (version anterior de ferreupd) se quita la denegacion como antes;
    // si consta, solo la que puso ferreupd.
    let deny_ours = state.is_none() || recorded("Deny") == Some(1);
    if deny_ours {
        let sddl = key_sddl(&key)?;
        if sddl_has_deny_system(&sddl) {
            set_key_sddl(&key, &sddl_remove_deny_system(&sddl))?;
        }
    }
    let start = recorded("Start").unwrap_or(normal_start);
    key.set_value("Start", &start).map_err(io_err)?;
    let was_running = recorded("Running") == Some(1);
    if let Some(k) = &state {
        let _ = k.delete_value(format!("{name}.Start"));
        let _ = k.delete_value(format!("{name}.Deny"));
        let _ = k.delete_value(format!("{name}.Running"));
    }
    // Como estaba: si se paro al desactivarlo, se arranca (si no se deja, ya arrancara
    // solo en el proximo reinicio con su inicio de antes).
    if was_running {
        let _ = start_service(name);
    }
    Ok(())
}

/// Desactiva/restaura los facilitadores de actualizacion como hace `WuMgr`: modo de inicio
/// 4 (deshabilitado) + ACE "denegar SYSTEM" para que Windows no los reactive. Al
/// restaurar se vuelve al modo de inicio de antes y se quita solo la denegacion que puso
/// ferreupd. Si falla a medias, se deshace lo hecho.
pub fn set_disable_au(disable: bool) -> Result<(), String> {
    if disable {
        for (i, (name, _)) in FACILITATORS.iter().enumerate() {
            if let Err(e) = facilitator_disable_one(name) {
                // El que fallo ya se ha deshecho solo; los anteriores, enteros.
                let undo: Vec<String> = FACILITATORS[..i]
                    .iter()
                    .filter_map(|(n, st)| facilitator_restore_one(n, *st).err())
                    .collect();
                return Err(if undo.is_empty() {
                    tf!("{name}: {e} (se ha deshecho lo anterior)")
                } else {
                    tf!("{name}: {e}; además, al deshacer: {}", undo.join("; "))
                });
            }
        }
        Ok(())
    } else {
        let errs: Vec<String> = FACILITATORS
            .iter()
            .filter_map(|(n, st)| {
                facilitator_restore_one(n, *st)
                    .err()
                    .map(|e| format!("{n}: {e}"))
            })
            .collect();
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs.join("; "))
        }
    }
}

// ---------------------------------------------------------------------------
// Servicios (SCM)
// ---------------------------------------------------------------------------

/// Abre el servicio `name` con los permisos `access`. El handle se cierra solo al salir
/// de su ambito (`Owned`), tambien en los `?`; el del administrador de servicios, en
/// cuanto se ha abierto el servicio. `err` da el mensaje si no se puede abrir.
fn open_service(
    name: &str,
    access: u32,
    err: impl FnOnce(&windows::core::Error) -> String,
) -> Result<Owned<SC_HANDLE>, String> {
    unsafe {
        let scm = Owned::new(
            OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map_err(|e| format!("SCM: {e}"))?,
        );
        let w = wide_z(name);
        OpenServiceW(*scm, PCWSTR(w.as_ptr()), access)
            .map(|h| Owned::new(h))
            .map_err(|e| err(&e))
    }
}

pub fn service_state(name: &str) -> Result<u32, String> {
    let svc = open_service(name, SERVICE_QUERY_STATUS, |e| tf!("servicio {name}: {e}"))?;
    let mut st = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(*svc, &raw mut st) }.map_err(|e| e.to_string())?;
    Ok(st.dwCurrentState.0)
}

/// Espera (hasta `secs`) a que el servicio este en `want`. Devuelve el ultimo estado leido.
unsafe fn wait_service_state(
    svc: SC_HANDLE,
    want: SERVICE_STATUS_CURRENT_STATE,
    secs: u64,
) -> SERVICE_STATUS_CURRENT_STATE {
    let mut st = SERVICE_STATUS::default();
    for _ in 0..secs * 10 {
        if unsafe { QueryServiceStatus(svc, &raw mut st) }.is_ok() && st.dwCurrentState == want {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    st.dwCurrentState
}

/// Servicios que dependen de `svc` y estan en marcha.
unsafe fn active_dependents(svc: SC_HANDLE) -> Vec<String> {
    let mut need = 0u32;
    let mut count = 0u32;
    // Primera llamada para saber el tamano (falla con ERROR_MORE_DATA si hay alguno).
    if unsafe {
        EnumDependentServicesW(svc, SERVICE_ACTIVE, None, 0, &raw mut need, &raw mut count)
    }
    .is_ok()
        || need == 0
    {
        return Vec::new();
    }
    // Alineado como la estructura (contiene punteros).
    let mut buf = vec![0u64; (need as usize).div_ceil(8)];
    let ptr = buf.as_mut_ptr().cast::<ENUM_SERVICE_STATUSW>();
    if unsafe {
        EnumDependentServicesW(
            svc,
            SERVICE_ACTIVE,
            Some(ptr),
            (buf.len() * 8) as u32,
            &raw mut need,
            &raw mut count,
        )
    }
    .is_err()
    {
        return vec![t!("(no se pudieron enumerar)").into()];
    }
    (0..count as usize)
        .map(|i| unsafe { (*ptr.add(i)).lpServiceName.to_string().unwrap_or_default() })
        .collect()
}

/// Reinicia `wuauserv` cuando ha dejado de responder (como `WinSlim` Update): espera a que
/// termine un arranque o parada pendiente, no lo para si hay servicios dependientes en
/// marcha (no se fuerza), lo para, lo arranca y espera a que este en marcha (30 s por
/// paso). Devuelve los pasos dados, para el registro. Requiere administrador.
pub fn restart_wuauserv() -> Result<Vec<String>, String> {
    const STEP_SECS: u64 = 30;
    let mut steps = Vec::new();
    let owned = open_service(
        "wuauserv",
        SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS,
        |e| tf!("abrir wuauserv: {e}"),
    )?;
    let svc = *owned;
    unsafe {
        let r = (|| {
            let mut st = SERVICE_STATUS::default();
            QueryServiceStatus(svc, &raw mut st).map_err(|e| tf!("estado de wuauserv: {e}"))?;
            if st.dwCurrentState == SERVICE_START_PENDING {
                steps.push(t!("estaba arrancando; se espera a que termine").to_string());
                wait_service_state(svc, SERVICE_RUNNING, STEP_SECS);
            } else if st.dwCurrentState == SERVICE_STOP_PENDING {
                steps.push(t!("se estaba deteniendo; se espera a que termine").to_string());
                wait_service_state(svc, SERVICE_STOPPED, STEP_SECS);
            }
            QueryServiceStatus(svc, &raw mut st).map_err(|e| tf!("estado de wuauserv: {e}"))?;
            if st.dwCurrentState != SERVICE_STOPPED {
                let deps = active_dependents(svc);
                if !deps.is_empty() {
                    return Err(tf!(
                        "no se detiene wuauserv porque dependen de él servicios en marcha: {}",
                        deps.join(", ")
                    ));
                }
                ControlService(svc, SERVICE_CONTROL_STOP, &raw mut st)
                    .map_err(|e| tf!("detener wuauserv: {e}"))?;
                if wait_service_state(svc, SERVICE_STOPPED, STEP_SECS) != SERVICE_STOPPED {
                    return Err(tf!("wuauserv no se ha detenido en {STEP_SECS} s"));
                }
                steps.push(t!("detenido").to_string());
            }
            windows::Win32::System::Services::StartServiceW(svc, None)
                .map_err(|e| tf!("iniciar wuauserv: {e}"))?;
            if wait_service_state(svc, SERVICE_RUNNING, STEP_SECS) != SERVICE_RUNNING {
                return Err(tf!("wuauserv no ha llegado a iniciarse en {STEP_SECS} s"));
            }
            steps.push(t!("iniciado").to_string());
            Ok(())
        })();
        r.map(|()| steps)
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn service_start_type(name: &str) -> Option<u32> {
    read_dword(&format!("{SVC_PARAMS}\\{name}"), "Start")
}

/// ¿Esta wuauserv deshabilitado (inicio 4)?
pub fn wuauserv_disabled() -> bool {
    service_start_type("wuauserv") == Some(4)
}

pub fn stop_service(name: &str) -> Result<(), String> {
    let svc = open_service(name, SERVICE_STOP | SERVICE_QUERY_STATUS, |e| {
        tf!("servicio {name}: {e}")
    })?;
    let stopped = unsafe {
        let mut st = SERVICE_STATUS::default();
        let _ = ControlService(*svc, SERVICE_CONTROL_STOP, &raw mut st);
        wait_service_state(*svc, SERVICE_STOPPED, 8) == SERVICE_STOPPED
    };
    if stopped {
        Ok(())
    } else {
        Err(tf!("el servicio {name} no se ha detenido"))
    }
}

pub fn start_service(name: &str) -> Result<(), String> {
    use windows::Win32::Foundation::ERROR_SERVICE_ALREADY_RUNNING;
    let svc = open_service(name, SERVICE_START | SERVICE_QUERY_STATUS, |e| {
        tf!("servicio {name}: {e}")
    })?;
    if let Err(e) = unsafe { windows::Win32::System::Services::StartServiceW(*svc, None) } {
        if e.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() {
            // Ya estaba en marcha (o arrancando): se espera a que lo este y vale igual.
            unsafe { wait_service_state(*svc, SERVICE_RUNNING, 15) };
            return Ok(());
        }
        // Ha fallado de verdad: no tiene sentido esperar 15 s a que arranque.
        return Err(tf!("iniciar {name}: {e}"));
    }
    if unsafe { wait_service_state(*svc, SERVICE_RUNNING, 15) } == SERVICE_RUNNING {
        Ok(())
    } else {
        Err(tf!("el servicio {name} no ha llegado a iniciarse"))
    }
}

/// Habilita o deshabilita el servicio Windows Update (`wuauserv`).
/// Habilita (inicio manual) o deshabilita `wuauserv` a traves del administrador de
/// servicios, como `WuMgr`. Escribir `Start` en el registro no cambia la configuracion que
/// el administrador tiene en memoria: deshabilitar no surtia efecto hasta reiniciar y
/// habilitar despues podia fallar con `ERROR_SERVICE_DISABLED`.
pub fn set_wuauserv(enable: bool) -> Result<(), String> {
    use windows::Win32::System::Services::{
        ChangeServiceConfigW, ENUM_SERVICE_TYPE, SERVICE_CHANGE_CONFIG, SERVICE_DEMAND_START,
        SERVICE_DISABLED, SERVICE_ERROR, SERVICE_NO_CHANGE,
    };
    let start = if enable {
        SERVICE_DEMAND_START
    } else {
        SERVICE_DISABLED
    };
    let svc = open_service("wuauserv", SERVICE_CHANGE_CONFIG, |e| {
        tf!("abrir wuauserv: {e}")
    })?;
    unsafe {
        ChangeServiceConfigW(
            *svc,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            start,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
        .map_err(|e| tf!("configurar wuauserv: {e}"))?;
    }
    if enable {
        start_service("wuauserv")
    } else {
        // Deshabilitado antes de pararlo: un disparador ya no lo vuelve a arrancar.
        stop_service("wuauserv").map_err(|e| {
            tf!("wuauserv queda deshabilitado, pero sigue en marcha hasta reiniciar: {e}")
        })?;
        // El cliente de Windows Update lo vuelve a habilitar si se usa mientras tanto (una
        // busqueda en curso en otro programa, por ejemplo): mejor decirlo que darlo por hecho.
        if service_start_type("wuauserv") != Some(SERVICE_DISABLED.0) {
            return Err(t!(
                "Windows ha vuelto a habilitar wuauserv justo después de deshabilitarlo (lo hace el propio cliente de Windows Update si algún programa lo está usando). Vuelve a intentarlo cuando no haya ninguna búsqueda en curso."
            )
            .to_string());
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Autoarranque y tarea programada "sin UAC"
// ---------------------------------------------------------------------------

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ferreupd.exe"))
}

pub fn get_autostart() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .ok()
        .and_then(|k| {
            k.get_value::<String, _>(RUN_VALUE)
                .or_else(|_| k.get_value::<String, _>(LEGACY_RUN_VALUE))
                .ok()
        })
        .is_some_and(|v| !v.trim().is_empty())
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    if enable {
        let (key, _) = root.create_subkey(RUN_KEY).map_err(io_err)?;
        let val = format!("\"{}\" -tray", exe_path().display());
        key.set_value(RUN_VALUE, &val).map_err(io_err)?;
        let _ = key.delete_value(LEGACY_RUN_VALUE);
        Ok(())
    } else {
        let Ok(key) = root.open_subkey_with_flags(RUN_KEY, KEY_WRITE) else {
            return Ok(());
        };
        for name in [RUN_VALUE, LEGACY_RUN_VALUE] {
            match key.delete_value(name) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(io_err(e)),
            }
        }
        Ok(())
    }
}

/// Si estaba activado "Arrancar con Windows" con el nombre anterior (que apunta a
/// wumgr-rs.exe), se pasa al nombre y al exe actuales.
pub fn migrate_legacy_autostart() -> bool {
    let has_legacy = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .is_ok_and(|k| k.get_value::<String, _>(LEGACY_RUN_VALUE).is_ok());
    has_legacy && set_autostart(true).is_ok()
}

fn run_hidden(program: &str, args: &[&str]) -> Result<(i32, String), String> {
    // Ruta absoluta en System32: sin ella se buscaria primero junto al propio exe.
    let out = Command::new(crate::trust::sys_exe(program))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .map_err(|e| tf!("no se pudo ejecutar {program}: {e}"))?;
    let mut txt = String::from_utf8_lossy(&out.stdout).to_string();
    txt.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.code().unwrap_or(-1), txt.trim().to_string()))
}

/// ¿Esta la tarea «sin UAC» de esta version? La de la version anterior (`wumgr-rs`) no
/// cuenta: no se puede lanzar (`run_skipuac` solo usa la actual) y la casilla marcada
/// prometeria algo que no pasa. Se borra al activar o desactivar la opcion.
pub fn skipuac_installed() -> bool {
    task_exists(TASK_NAME)
}

fn task_exists(name: &str) -> bool {
    run_hidden("schtasks.exe", &["/Query", "/TN", name]).is_ok_and(|(code, _)| code == 0)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn skipuac_xml(exe: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>ferreupd se inicia como administrador sin solicitar UAC</Description>
  </RegistrationInfo>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      <Arguments>-NoUAC $(Arg0)</Arguments>
    </Exec>
  </Actions>
</Task>"#,
        xml_escape(exe)
    )
}

/// XML de la tarea en UTF-16LE con BOM, como declara su cabecera `encoding="UTF-16"`.
fn utf16_bom(s: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

/// ¿Esta `path` dentro de alguna de `roots`? (sin distinguir mayusculas, por componentes).
fn path_under(path: &str, roots: &[String]) -> bool {
    let p = path.to_lowercase();
    roots.iter().any(|r| {
        let r = r.trim_end_matches('\\').to_lowercase();
        !r.is_empty() && p.starts_with(&format!("{r}\\"))
    })
}

/// La tarea "sin UAC" arranca el exe con privilegios maximos cuando la lanza cualquier
/// proceso del usuario: si el exe esta en una carpeta que el usuario puede escribir
/// (Documentos, Descargas...), sustituirlo daria administrador sin aviso. Solo se
/// permite con el exe instalado en Archivos de programa o Windows y, ademas, con
/// permisos que solo dejen cambiarlo a los administradores (dentro de Windows hay
/// carpetas que los usuarios pueden escribir, como Temp o Tasks).
pub fn skipuac_exe_protected(exe: &std::path::Path) -> bool {
    skipuac_exe_real(exe).is_some()
}

/// La ruta real de `exe` si pasa [`skipuac_exe_protected`]: es la que hay que lanzar o
/// guardar en la tarea, no la recibida (ver [`crate::trust::admin_only_real`]).
pub fn skipuac_exe_real(exe: &std::path::Path) -> Option<PathBuf> {
    let real = crate::trust::admin_only_real(exe)?;
    skipuac_exe_location_ok(&real).then_some(real)
}

fn skipuac_exe_location_ok(exe: &std::path::Path) -> bool {
    let real = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let real = real.to_string_lossy();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real).to_string();
    let roots: Vec<String> = [
        FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesX86,
        FOLDERID_Windows,
    ]
    .iter()
    .filter_map(known_folder)
    .map(|p| p.to_string_lossy().to_string())
    .collect();
    path_under(&real, &roots)
}

/// Crea/borra la tarea programada que arranca ferreupd con privilegios altos sin UAC.
pub fn set_skipuac(enable: bool) -> Result<(), String> {
    if enable {
        let exe = exe_path();
        // En la tarea va la ruta real: la recibida podria pasar por una union que el
        // usuario cambiaria despues por una carpeta suya.
        let Some(real) = skipuac_exe_real(&exe) else {
            return Err(tf!(
                "Por seguridad, «Ejecutarse siempre como administrador» solo se puede activar con \
                 ferreupd instalado en Archivos de programa.\n\n\
                 Ahora se ejecuta desde {}, una carpeta que cualquier programa sin permisos puede \
                 modificar: si sustituyera el exe, la tarea lo ejecutaría como administrador sin \
                 pedir confirmación.",
                exe.display()
            ));
        };
        // El XML va a la carpeta que solo pueden cambiar SYSTEM y Administradores: en la
        // del usuario, un programa sin permisos podria cambiarlo entre la escritura y la
        // lectura de schtasks y crear una tarea elevada con otro comando.
        let dir = crate::trust::admin_work_dir()?;
        let xml_path = dir.join("skipuac-task.xml");
        std::fs::write(&xml_path, utf16_bom(&skipuac_xml(&real.to_string_lossy())))
            .map_err(|e| tf!("no se pudo escribir {}: {e}", xml_path.display()))?;
        let (code, txt) = run_hidden(
            "schtasks.exe",
            &[
                "/Create",
                "/TN",
                TASK_NAME,
                "/XML",
                &xml_path.to_string_lossy(),
                "/F",
            ],
        )?;
        let _ = std::fs::remove_file(&xml_path);
        if code != 0 {
            return Err(tf!(
                "No se pudo crear la tarea programada (¿administrador?): {txt}"
            ));
        }
        // La de la version anterior (apunta a wumgr-rs.exe) sobra.
        if task_exists(LEGACY_TASK_NAME) {
            let _ = run_hidden("schtasks.exe", &["/Delete", "/TN", LEGACY_TASK_NAME, "/F"]);
        }
        Ok(())
    } else {
        for name in [TASK_NAME, LEGACY_TASK_NAME] {
            if !task_exists(name) {
                continue;
            }
            let (code, txt) = run_hidden("schtasks.exe", &["/Delete", "/TN", name, "/F"])?;
            if code != 0 {
                return Err(tf!("No se pudo borrar la tarea programada {name}: {txt}"));
            }
        }
        Ok(())
    }
}

/// Primer `<Command>` de un XML de tarea (sin desescapar mas que lo basico).
fn task_command(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = xml[start..].find("</Command>")? + start;
    let c = xml[start..end]
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    Some(c.trim().trim_matches('"').to_string())
}

/// Linea de argumentos para `$(Arg0)`: cada argumento entre comillas.
pub fn task_args(args: &[String]) -> String {
    args.iter()
        .map(|a| format!("\"{}\"", a.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Ruta real (sin enlaces ni `\\?\`) en minusculas, para comparar.
fn real_path_lower(p: &std::path::Path) -> Option<String> {
    let real = std::fs::canonicalize(p).ok()?;
    let real = real.to_string_lossy();
    Some(real.strip_prefix(r"\\?\").unwrap_or(&real).to_lowercase())
}

/// ¿Puede la instancia sin elevar lanzar la tarea? Solo si apunta a este mismo exe y
/// este esta en una carpeta protegida (la misma condicion que para crearla): una tarea
/// antigua o cambiada no debe arrancar como administrador otro programa, ni este si
/// alguien lo ha movido a una carpeta que el usuario puede escribir.
fn task_target_ok(cmd: &std::path::Path, exe: &std::path::Path) -> bool {
    match (real_path_lower(cmd), real_path_lower(exe)) {
        (Some(a), Some(b)) => a == b && skipuac_exe_protected(cmd) && skipuac_exe_protected(exe),
        _ => false,
    }
}

/// Arranca la instancia elevada mediante la tarea programada (no requiere UAC),
/// pasandole `args` (las opciones de arranque: -tray, -offline...). Falla, para que
/// el llamador siga por la via normal (UAC), si la tarea no pasa [`task_target_ok`].
pub fn run_skipuac(args: &[String]) -> Result<(), String> {
    let line = task_args(args);
    // COM en un hilo propio (MTA) para no tocar el modelo del hilo de la ventana.
    std::thread::spawn(move || unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let r = run_skipuac_com(&line);
        if init {
            windows::Win32::System::Com::CoUninitialize();
        }
        r
    })
    .join()
    .unwrap_or_else(|_| Err(t!("No se pudo ejecutar la tarea programada").into()))
}

/// La parte COM de [`run_skipuac`] (los objetos se sueltan antes de `CoUninitialize`).
unsafe fn run_skipuac_com(line: &str) -> Result<(), String> {
    unsafe {
        let svc: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| tf!("Programador de tareas: {e}"))?;
        let empty = VARIANT::default();
        svc.Connect(&empty, &empty, &empty, &empty)
            .map_err(|e| tf!("Programador de tareas: {e}"))?;
        let folder = svc
            .GetFolder(&BSTR::from("\\"))
            .map_err(|e| tf!("Programador de tareas: {e}"))?;
        // Solo la tarea actual: la de la version anterior apunta a wumgr-rs.exe (se borra al
        // activar o desactivar la opcion).
        let task = folder
            .GetTask(&BSTR::from(TASK_NAME))
            .map_err(|e| tf!("tarea {TASK_NAME}: {e}"))?;
        let xml = task
            .Xml()
            .map(|b| String::from_utf16_lossy(&b))
            .unwrap_or_default();
        match task_command(&xml) {
            Some(cmd) if task_target_ok(std::path::Path::new(&cmd), &exe_path()) => {}
            Some(cmd) => {
                return Err(tf!(
                    "la tarea no apunta a este ferreupd en una carpeta protegida: {cmd}"
                ));
            }
            None => {
                return Err(t!("la tarea no tiene una acción de ejecución").into());
            }
        }
        let params = VARIANT::from(BSTR::from(line));
        task.RunEx(&params, TASK_RUN_NO_FLAGS.0, 0, &BSTR::new())
            .map(|_| ())
            .map_err(|e| tf!("No se pudo ejecutar la tarea programada: {e}"))
    }
}

// ---------------------------------------------------------------------------
// Tokens de configuracion (para aplicar opciones desde la instancia elevada)
// ---------------------------------------------------------------------------

/// Aplica una opcion expresada como token: `Manual=1`, `drivers=1`, `au=4,day=1,time=3`...
pub fn apply_token(token: &str) -> Result<(), String> {
    let token = token.trim();
    if token.is_empty() {
        return Ok(());
    }
    if token.starts_with("au=") {
        let (mut opt, mut day, mut time) = (AuOption::Default, 0u32, 0u32);
        for part in token.split(',') {
            let (k, v) = part
                .split_once('=')
                .ok_or_else(|| tf!("token no válido: {token}"))?;
            match k {
                "au" => {
                    let n: i32 = v.parse().map_err(|_| tf!("valor no válido: {v}"))?;
                    opt = AuOption::from_i32(n);
                }
                "day" => day = v.parse().map_err(|_| tf!("valor no válido: {v}"))?,
                "time" => time = v.parse().map_err(|_| tf!("valor no válido: {v}"))?,
                _ => return Err(tf!("token no válido: {token}")),
            }
        }
        return set_au(opt, day, time);
    }
    let (k, v) = token
        .split_once('=')
        .ok_or_else(|| tf!("token no válido: {token}"))?;
    let on = v == "1";
    match k {
        "drivers" => set_drivers(v.parse().map_err(|_| tf!("valor no válido: {v}"))?),
        "hidewu" => set_hide_page(on),
        "storeau" => set_store_au(on),
        "blockms" => set_block_ms(on),
        "disableau" => set_disable_au(on),
        // En un hilo propio: COM se inicializa en MTA y no debe tocar el hilo de la ventana
        // (que necesita STA para ShellExecute y el portapapeles).
        "msupdate" => {
            std::thread::spawn(move || wu::register_ms_update(on).map_err(|e| e.to_string()))
                .join()
                .unwrap_or_else(|_| Err(t!("error interno al registrar Microsoft Update").into()))
        }
        "skipuac" => set_skipuac(on),
        "autostart" => set_autostart(on),
        "wuauserv" => set_wuauserv(on),
        _ => Err(tf!("opción desconocida: {k}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denegar_y_quitar_deja_la_dacl_como_estaba() {
        // En una clave temporal de HKCU (sin permisos de administrador): poner y quitar la
        // denegacion debe devolver exactamente la DACL de antes, con la marca `AI` (con
        // RegSetKeySecurity se perdia).
        let path = format!(r"Software\ferreupd-prueba-sddl-{}", std::process::id());
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu.create_subkey(&path).unwrap();
        // Como las claves de servicio: ACE heredados (`ID`) y la marca `AI`.
        set_key_sddl(&key, "D:AI(A;CIID;KA;;;BU)(A;CIID;KA;;;SY)(A;CIID;KR;;;AC)").unwrap();
        let before = key_sddl(&key).unwrap();
        assert!(before.starts_with("D:AI"), "{before}");
        set_key_sddl(&key, &sddl_add_deny_system(&before)).unwrap();
        let denied = key_sddl(&key).unwrap();
        assert!(sddl_has_deny_system(&denied), "{denied}");
        assert!(denied.starts_with("D:AI(D;;KA;;;SY)"), "{denied}");
        set_key_sddl(&key, &sddl_remove_deny_system(&denied)).unwrap();
        let after = key_sddl(&key).unwrap();
        drop(key);
        let _ = hkcu.delete_subkey_all(&path);
        assert_eq!(after, before);
    }

    #[test]
    fn sddl_anade_y_quita_denegacion_system() {
        let base = "D:PAI(A;;KA;;;BA)(A;;KR;;;SY)";
        assert!(!sddl_has_deny_system(base));
        let deny = sddl_add_deny_system(base);
        // La denegacion va la primera, antes de cualquier permiso.
        assert_eq!(deny, "D:PAI(D;;KA;;;SY)(A;;KA;;;BA)(A;;KR;;;SY)");
        assert!(sddl_has_deny_system(&deny));
        assert_eq!(sddl_add_deny_system(&deny), deny);
        let restored = sddl_remove_deny_system(&deny);
        assert_eq!(restored, base);
        assert!(!sddl_has_deny_system(&restored));
    }

    #[test]
    fn sddl_con_denegacion_existente() {
        let s = "D:AI(D;;KA;;;SY)(A;;KA;;;BA)";
        assert!(sddl_has_deny_system(s));
        assert_eq!(sddl_remove_deny_system(s), "D:AI(A;;KA;;;BA)");
        // SID completo tambien cuenta
        assert!(sddl_has_deny_system("D:(D;;KA;;;S-1-5-18)"));
    }

    #[test]
    fn tokens_invalidos() {
        assert!(apply_token("").is_ok());
        assert!(apply_token("desconocido=1").is_err());
        assert!(apply_token("sin_igual").is_err());
        assert!(apply_token("drivers=x").is_err());
        assert!(apply_token("au=4,dia=1").is_err());
    }

    #[test]
    fn denegacion_delante_de_ace_heredados() {
        let s = "D:AI(A;CIID;KR;;;BU)(A;CIID;KA;;;BA)(A;CIID;KA;;;SY)";
        let d = sddl_add_deny_system(s);
        assert!(d.starts_with("D:AI(D;;KA;;;SY)("));
        assert_eq!(sddl_remove_deny_system(&d), s);
    }

    #[test]
    fn xml_tarea() {
        let x = skipuac_xml(r"C:\Users\a&b\ferreupd.exe");
        assert!(x.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(x.contains("a&amp;b"));
        assert!(x.contains("<Arguments>-NoUAC $(Arg0)</Arguments>"));
        assert_eq!(
            task_command(&x).as_deref(),
            Some(r"C:\Users\a&b\ferreupd.exe")
        );
        let b = utf16_bom("<a/>");
        assert_eq!(&b[..4], &[0xFF, 0xFE, b'<', 0]);
    }

    #[test]
    fn destino_de_la_tarea() {
        let np = crate::trust::system_dir().join("notepad.exe");
        let calc = crate::trust::system_dir().join("calc.exe");
        // Mismo exe y en carpeta protegida.
        assert!(task_target_ok(&np, &np));
        // La tarea apunta a otro programa (p. ej. la tarea antigua a wumgr-rs.exe).
        assert!(!task_target_ok(&calc, &np));
        // El exe de los tests esta en target\, que el usuario puede escribir.
        let me = std::env::current_exe().unwrap();
        assert!(!task_target_ok(&me, &me));
        // Ruta que no existe.
        assert!(!task_target_ok(
            std::path::Path::new(r"C:\no\existe.exe"),
            &np
        ));
    }

    #[test]
    fn tarea_ausente_no_lanza_nada() {
        // Solo si la tarea no existe: comprueba la ruta COM sin ejecutar nada.
        if !skipuac_installed() {
            let e = run_skipuac(&["-tray".to_string()]).unwrap_err();
            assert!(e.contains(TASK_NAME), "{e}");
        }
    }

    #[test]
    fn argumentos_de_la_tarea() {
        let a = vec![
            "-tray".to_string(),
            "-online".into(),
            "Microsoft Update".into(),
        ];
        assert_eq!(task_args(&a), r#""-tray" "-online" "Microsoft Update""#);
        assert_eq!(task_args(&[r#"x"y"#.to_string()]), r#""xy""#);
    }

    #[test]
    fn exe_protegido_por_ubicacion() {
        let roots = vec![r"C:\Program Files".to_string(), r"C:\Windows\".to_string()];
        assert!(path_under(
            r"C:\Program Files\ferreupd\ferreupd.exe",
            &roots
        ));
        assert!(path_under(r"c:\windows\x.exe", &roots));
        assert!(!path_under(r"C:\Program Files Evil\x.exe", &roots));
        assert!(!path_under(
            r"C:\Users\u\Documents\ferreupd\dist\ferreupd.exe",
            &roots
        ));
        assert!(!skipuac_exe_protected(std::path::Path::new(
            r"C:\Users\u\Documents\ferreupd.exe"
        )));
    }

    #[test]
    fn visibilidad_de_la_pagina() {
        assert_eq!(
            visibility_with_wu(None, true).as_deref(),
            Some("hide:windowsupdate")
        );
        assert_eq!(
            visibility_with_wu(Some("hide:about;bluetooth"), true).as_deref(),
            Some("hide:about;bluetooth;windowsupdate")
        );
        assert_eq!(
            visibility_with_wu(Some("hide:about;windowsupdate"), false).as_deref(),
            Some("hide:about")
        );
        assert_eq!(visibility_with_wu(Some("hide:windowsupdate"), false), None);
        assert_eq!(
            visibility_with_wu(Some("showonly:about;windowsupdate"), true).as_deref(),
            Some("showonly:about")
        );
        assert!(visibility_hides_wu("showonly:about"));
        assert!(visibility_hides_wu("hide:about;WindowsUpdate"));
        assert!(!visibility_hides_wu("hide:about"));
        assert_eq!(visibility_with_wu(None, false), None);
    }

    #[test]
    fn opcion_au_por_indice() {
        assert_eq!(AuOption::from_i32(-1), AuOption::Default);
        assert_eq!(AuOption::from_i32(3), AuOption::Download);
        assert_eq!(AuOption::from_i32(4), AuOption::Scheduled);
    }
}
