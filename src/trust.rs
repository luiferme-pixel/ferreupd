//! Confianza en ficheros que se ejecutan con privilegios: rutas absolutas de las
//! herramientas del sistema y verificacion Authenticode de los instaladores descargados.
//!
//! Un instalador del modo manual vive en una carpeta que el usuario sin elevar puede
//! escribir. Para que la instancia elevada no ejecute algo cambiado entre la
//! comprobacion y la ejecucion, [`VerifiedFile`] abre el fichero sin permitir escritura
//! ni borrado a nadie mas, verifica la firma sobre ese mismo handle y lo mantiene
//! abierto mientras corre el instalador, que recibe la ruta final (sin enlaces) del handle.

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::{
    CERT_CHAIN_POLICY_FLAGS, CERT_CHAIN_POLICY_MICROSOFT_ROOT, CERT_CHAIN_POLICY_PARA,
    CERT_CHAIN_POLICY_STATUS, CertVerifyCertificateChainPolicy,
    MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG,
};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE,
    WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::Win32::Storage::FileSystem::{
    FILE_NAME_NORMALIZED, GETFINALPATHNAMEBYHANDLE_FLAGS, GetFinalPathNameByHandleW,
    VOLUME_NAME_DOS,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::core::{Owned, PCWSTR};

const FILE_SHARE_READ: u32 = 0x1;

/// Permisos de la carpeta de trabajo de la instancia elevada: solo SYSTEM y
/// Administradores, sin heredar nada de `C:\ProgramData` (donde cualquier usuario puede
/// crear carpetas y ficheros).
const ADMIN_DIR_SDDL: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// ¿Los permisos de una carpeta (en SDDL, con propietario y DACL) son de fiar para la
/// instancia elevada? Propietario SYSTEM o Administradores, DACL protegida (sin herencia)
/// y solo con entradas de SYSTEM, Administradores o `TrustedInstaller`.
pub fn trusted_dir_sddl(sddl: &str) -> bool {
    let Some(rest) = sddl.strip_prefix("O:") else {
        return false;
    };
    let Some((owner, dacl)) = rest.split_once("D:") else {
        return false;
    };
    if !matches!(owner, "BA" | "SY") {
        return false;
    }
    let (flags, aces) = match dacl.find('(') {
        Some(i) => (&dacl[..i], &dacl[i..]),
        None => return false,
    };
    if !flags.contains('P') {
        return false;
    }
    let trusted_sid = |sid: &str| matches!(sid, "SY" | "BA") || sid == TRUSTED_INSTALLER;
    let mut n = 0;
    for ace in aces.split(')').filter(|a| !a.is_empty()) {
        let Some(ace) = ace.strip_prefix('(') else {
            return false;
        };
        let fields: Vec<&str> = ace.split(';').collect();
        if fields.len() < 6 || !trusted_sid(fields[5]) {
            return false;
        }
        n += 1;
    }
    n > 0
}

const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// SYSTEM, Administradores o `TrustedInstaller`.
fn admin_sid(sid: &str) -> bool {
    matches!(sid, "SY" | "BA")
        || sid == TRUSTED_INSTALLER
        || sid == "S-1-5-18"
        || sid == "S-1-5-32-544"
}

/// Derechos de una entrada de SDDL (`FA`, `0x1301bf`, `DCLCRPCR`...). Un codigo que no se
/// conoce cuenta como todos los derechos (se prefiere rechazar a dar por buena).
fn sddl_rights(r: &str) -> u32 {
    if let Some(h) = r.strip_prefix("0x").or_else(|| r.strip_prefix("0X")) {
        return u32::from_str_radix(h, 16).unwrap_or(u32::MAX);
    }
    if !r.len().is_multiple_of(2) {
        return u32::MAX;
    }
    let mut m = 0u32;
    for i in (0..r.len()).step_by(2) {
        m |= match &r[i..i + 2] {
            "GA" => 0x1000_0000,
            "GR" => 0x8000_0000,
            "GW" => 0x4000_0000,
            "GX" => 0x2000_0000,
            "FA" => 0x001F_01FF,
            "FR" => 0x0012_0089,
            "FW" => 0x0012_0116,
            "FX" => 0x0012_00A0,
            "RC" => 0x0002_0000,
            "SD" => 0x0001_0000,
            "WD" => 0x0004_0000,
            "WO" => 0x0008_0000,
            "CC" => 0x1,
            "DC" => 0x2,
            "LC" => 0x4,
            "SW" => 0x8,
            "RP" => 0x10,
            "WP" => 0x20,
            "DT" => 0x40,
            "LO" => 0x80,
            "CR" => 0x100,
            _ => return u32::MAX,
        };
    }
    m
}

/// Derechos que da un SDDL (propietario y DACL) a quien no es SYSTEM, Administradores ni
/// `TrustedInstaller`, sobre el propio objeto (sin las entradas solo heredables). Un
/// propietario que no es de esos tiene siempre `WRITE_DAC`.
pub fn non_admin_rights(sddl: &str) -> u32 {
    let Some(rest) = sddl.strip_prefix("O:") else {
        return u32::MAX;
    };
    let Some((owner, dacl)) = rest.split_once("D:") else {
        return u32::MAX;
    };
    let owner = owner.split("G:").next().unwrap_or(owner);
    let mut m = if admin_sid(owner) { 0 } else { 0x0004_0000 };
    let Some(i) = dacl.find('(') else {
        // Sin entradas: «D:NO_ACCESS_CONTROL» o DACL nula da todo a todos.
        return if dacl.starts_with("NO_ACCESS_CONTROL") {
            u32::MAX
        } else {
            m
        };
    };
    for ace in dacl[i..].split(')').filter(|a| !a.is_empty()) {
        let Some(ace) = ace.strip_prefix('(') else {
            return u32::MAX;
        };
        let f: Vec<&str> = ace.split(';').collect();
        if f.len() < 6 {
            return u32::MAX;
        }
        // Solo las de permitir, y no las que solo se heredan.
        if !matches!(f[0], "A") || f[1].contains("IO") || admin_sid(f[5]) {
            continue;
        }
        m |= sddl_rights(f[2]);
    }
    m
}

/// Derechos de escritura (incluidos los genericos) que permiten cambiar o sustituir un
/// fichero, o anadir y borrar en una carpeta.
const W_FILE: u32 = 0x2 | 0x4 | 0x10 | 0x100 | 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x5000_0000;
const W_DIR_CONTENT: u32 = 0x2 | 0x4 | 0x40 | 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x5000_0000;
const W_ANCESTOR: u32 = 0x40 | 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x1000_0000;

/// Propietario y DACL de `path` por ruta.
fn sddl_by_path(path: &Path) -> Option<String> {
    use windows::Win32::Foundation::HLOCAL;
    use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };
    let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let err = GetNamedSecurityInfoW(
            PCWSTR(w.as_ptr()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            &raw mut sd,
        );
        if err.0 != 0 {
            return None;
        }
        let _free = Owned::new(HLOCAL(sd.0));
        sd_to_sddl(sd)
    }
}

/// ¿Solo SYSTEM, Administradores o `TrustedInstaller` pueden cambiar `path` (un fichero o
/// una carpeta) o su contenido? Ver [`admin_only_real`].
pub fn admin_only(path: &Path) -> bool {
    admin_only_real(path).is_some()
}

/// La ruta real de `path` (sin `\\?\`) si solo SYSTEM, Administradores o `TrustedInstaller`
/// pueden cambiarla: el propio objeto, su carpeta (para que nadie deje ahi una DLL) y las
/// carpetas de encima (para que nadie la renombre).
///
/// Si alguna carpeta de `path` es un enlace o una union, no: la ruta real podria estar
/// protegida, pero el enlace no tiene por que estarlo (una union en el perfil hacia
/// Archivos de programa), y quien la use despues por esa ruta podria acabar en otra
/// carpeta. Quien vaya a ejecutar, escribir o guardar la ruta debe usar la devuelta.
pub fn admin_only_real(path: &Path) -> Option<PathBuf> {
    if has_reparse_point(path) {
        return None;
    }
    let real = std::fs::canonicalize(path).ok()?;
    admin_only_checks(&real).then(|| PathBuf::from(strip_verbatim(&real.to_string_lossy())))
}

fn admin_only_checks(real: &Path) -> bool {
    let rights = |p: &Path| sddl_by_path(p).map_or(u32::MAX, |s| non_admin_rights(&s));
    let is_dir = real.is_dir();
    let (dir, first_ok) = if is_dir {
        (real.to_path_buf(), true)
    } else {
        (
            match real.parent() {
                Some(p) => p.to_path_buf(),
                None => return false,
            },
            rights(real) & W_FILE == 0,
        )
    };
    if !first_ok || rights(&dir) & W_DIR_CONTENT != 0 {
        return false;
    }
    let mut cur = dir.parent();
    while let Some(a) = cur {
        if rights(a) & W_ANCESTOR != 0 {
            return false;
        }
        cur = a.parent();
    }
    true
}

/// ¿Hay un enlace o una union en `path` o en alguna carpeta de encima? Solo se mira en un
/// proceso elevado: escribir o borrar ahi, en carpetas del perfil que el usuario sin
/// elevar controla, podria acabar en una carpeta del sistema.
pub fn elevated_through_link(path: &Path) -> bool {
    if !is_elevated() {
        return false;
    }
    has_reparse_point(path)
}

/// ¿Corre este proceso como administrador?
pub fn is_elevated() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

/// Carpeta conocida del perfil (`AppData\Roaming`, `AppData\Local`) segun el sistema y no
/// segun `APPDATA`/`LOCALAPPDATA`: la instancia elevada hereda el entorno de quien la
/// lanza, y ese entorno lo puede cambiar el usuario sin elevar.
pub fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KNOWN_FOLDER_FLAG, SHGetKnownFolderPath};
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.ok().map(PathBuf::from)
    }
}

/// Escribe `data` en `path`, un fichero del perfil del usuario, desde la instancia elevada.
///
/// El perfil lo puede cambiar cualquier programa del usuario sin elevar: si se escribiera
/// por ruta (o con un temporal y un renombrado por ruta), podria cambiar una carpeta por
/// una union entre la comprobacion y la escritura y hacer que un administrador cree, borre
/// o mueva ficheros donde quiera. Por eso:
///
/// - la carpeta se abre sin seguir enlaces y se comprueba en ese handle que es una carpeta
///   normal cuya ruta real es la pedida;
/// - el temporal se crea nuevo, sin seguir un enlace final, y se comprueba en su handle que
///   es un fichero normal, sin otros enlaces duros, y que su ruta real es la pedida (si no,
///   se borra por el handle);
/// - se escribe y se lleva a disco, y se renombra por el handle a `path` dentro de la
///   carpeta abierta (`RootDirectory`), sin volver a resolver la ruta.
///
/// Asi el cambio es atomico: un corte o un proceso muerto a mitad deja el fichero anterior
/// entero, nunca uno vacio o a medias. Si `path` ya existia como otro enlace duro, solo se
/// sustituye esa entrada de la carpeta; el otro fichero no se toca.
pub fn write_profile_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use windows::Wdk::Storage::FileSystem::{
        FILE_RENAME_INFORMATION, FileRenameInformation, NtSetInformationFile,
    };
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FileDispositionInfo,
        GetFileInformationByHandle, SetFileInformationByHandle,
    };
    use windows::Win32::System::IO::IO_STATUS_BLOCK;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    let refuse = |why: &str| {
        std::io::Error::other(tf!(
            "{}: {why}; como administrador no se escribe ahí",
            path.display()
        ))
    };
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(refuse(t!("no es la ruta de un fichero")));
    };
    let dir_h = ensure_profile_dir(dir)?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = dir.join(&tmp_name);
    let file = OpenOptions::new()
        .access_mode(GENERIC_WRITE | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .create_new(true)
        .open(&tmp)?;
    let h = HANDLE(file.as_raw_handle());
    let delete_tmp = || {
        let del = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        let _ = unsafe {
            SetFileInformationByHandle(
                h,
                FileDispositionInfo,
                (&raw const del).cast::<c_void>(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
    };
    let problem = (|| {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(h, &raw mut info) }.is_err() {
            return Some(t!("no se pueden leer sus atributos"));
        }
        if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0)
            != 0
        {
            return Some(t!("es un enlace o una carpeta"));
        }
        if info.nNumberOfLinks != 1 {
            return Some(t!("tiene otros enlaces duros"));
        }
        match final_path(h) {
            Some(real) if same_path(&real, &tmp) => None,
            _ => Some(t!("pasa por un enlace o una unión")),
        }
    })();
    if let Some(why) = problem {
        delete_tmp();
        return Err(refuse(why));
    }
    let written = (|| {
        (&file).write_all(data)?;
        file.sync_all()?;
        // Renombrado relativo a la carpeta abierta: `SetFileInformationByHandle` no acepta
        // `RootDirectory`, asi que va directo a ntdll. FILE_RENAME_INFORMATION lleva el
        // nombre al final, de tamano variable.
        let wide: Vec<u16> = name.encode_wide().collect();
        let head = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName);
        let size = size_of::<FILE_RENAME_INFORMATION>().max(head + wide.len() * 2);
        let mut buf = vec![0u64; size.div_ceil(8)];
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        let mut iosb = IO_STATUS_BLOCK::default();
        let status = unsafe {
            (*info).Anonymous.ReplaceIfExists = 1;
            (*info).RootDirectory = HANDLE(dir_h.as_raw_handle());
            (*info).FileNameLength = (wide.len() * 2) as u32;
            #[expect(
                clippy::cast_ptr_alignment,
                reason = "el bufer es de u64 y FileName esta en un desplazamiento par"
            )]
            let dst = info.cast::<u8>().add(head).cast::<u16>();
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            NtSetInformationFile(
                h,
                &raw mut iosb,
                info as *const c_void,
                size as u32,
                FileRenameInformation,
            )
        };
        status
            .ok()
            .map_err(|e| std::io::Error::from_raw_os_error(e.code().0))
    })();
    if written.is_err() {
        delete_tmp();
    }
    written
}

/// Crea (un solo nivel) y comprueba la carpeta de un fichero del perfil para
/// [`write_profile_file`]: tiene que ser una carpeta normal cuya ruta real sea `dir`.
fn ensure_profile_dir(dir: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, FILE_TRAVERSE};
    match std::fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    // El handle se devuelve abierto: el renombrado va relativo a el.
    let d = open_no_follow(dir, FILE_READ_ATTRIBUTES.0 | FILE_TRAVERSE.0).filter(|d| {
        let attrs = d.metadata().map_or(0, |m| m.file_attributes());
        attrs & 0x10 != 0
            && attrs & 0x400 == 0
            && final_path(HANDLE(d.as_raw_handle())).is_some_and(|real| same_path(&real, dir))
    });
    if let Some(d) = d {
        Ok(d)
    } else {
        Err(std::io::Error::other(tf!(
            "{} pasa por un enlace o una unión; como administrador no se escribe ahí",
            dir.display()
        )))
    }
}

/// Misma ruta sin distinguir mayusculas (como NTFS) ni el prefijo `\\?\`.
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        strip_verbatim(&p.to_string_lossy())
            .trim_end_matches('\\')
            .to_lowercase()
    };
    norm(a) == norm(b)
}

pub(crate) fn has_reparse_point(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let mut cur = Some(path);
    while let Some(p) = cur {
        if let Ok(m) = std::fs::symlink_metadata(p)
            && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        {
            return true;
        }
        cur = p.parent();
    }
    false
}

/// Si `path` es una carpeta normal (no un enlace ni una union), su propietario y DACL en
/// SDDL. Las dos cosas se miran sobre el mismo handle, abierto sin seguir enlaces: con
/// dos consultas por ruta, alguien podria cambiar la carpeta por una union entre una y
/// otra y que se dieran por buenos los permisos de otra carpeta.
fn dir_check(path: &Path) -> Option<String> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_READ_ATTRIBUTES, READ_CONTROL,
    };
    let dir = open_no_follow(path, READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0)?;
    let attrs = dir.metadata().ok()?.file_attributes();
    if attrs & FILE_ATTRIBUTE_DIRECTORY.0 == 0 || attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return None;
    }
    handle_sddl(&dir)
}

/// Abre `path` (tambien una carpeta) sin seguir un enlace o union final.
fn open_no_follow(path: &Path, access: u32) -> Option<File> {
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    OpenOptions::new()
        .access_mode(access)
        .share_mode(0x7)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .ok()
}

/// Propietario y DACL del objeto abierto en `f`, en SDDL.
fn handle_sddl(f: &File) -> Option<String> {
    use windows::Win32::Foundation::HLOCAL;
    use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };
    let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let err = GetSecurityInfo(
            HANDLE(f.as_raw_handle()),
            SE_FILE_OBJECT,
            info,
            None,
            None,
            None,
            None,
            Some(&raw mut sd),
        );
        if err.0 != 0 {
            return None;
        }
        let _free = Owned::new(HLOCAL(sd.0));
        sd_to_sddl(sd)
    }
}

/// Propietario y DACL de un descriptor de seguridad, en SDDL.
fn sd_to_sddl(sd: windows::Win32::Security::PSECURITY_DESCRIPTOR) -> Option<String> {
    use windows::Win32::Foundation::HLOCAL;
    use windows::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    use windows::Win32::Security::{DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION};
    let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    unsafe {
        let mut s = windows::core::PWSTR::null();
        let ok =
            ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, info, &raw mut s, None);
        let _free = Owned::new(HLOCAL(s.0.cast::<c_void>()));
        ok.ok().and_then(|()| s.to_string().ok())
    }
}

/// Crea `path` con los permisos de [`ADMIN_DIR_SDDL`] en la misma llamada (sin un
/// momento en que otro pueda escribir). `Ok(false)` si ya existia.
fn create_admin_dir(path: &Path, sddl: &str) -> Result<bool, String> {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::CreateDirectoryW;
    let sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let w: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            1,
            &raw mut sd,
            None,
        )
        .map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let _free = Owned::new(HLOCAL(sd.0));
        match CreateDirectoryW(PCWSTR(w.as_ptr()), Some(&raw const sa)) {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => Ok(false),
            Err(e) => Err(tf!("no se puede crear {}: {e}", path.display())),
        }
    }
}

/// Carpeta de trabajo de la instancia elevada (`C:\ProgramData\ferreupd`): ahi descarga e
/// instala el modo manual. Solo SYSTEM y Administradores pueden escribir en ella, asi que
/// ningun programa del usuario puede dejar ficheros, DLL o uniones para que se ejecuten
/// como administrador.
///
/// Cualquier usuario puede crear carpetas en `C:\ProgramData`: si `ferreupd` ya existe y
/// no tiene exactamente esos permisos (o es un enlace), se aparta con otro nombre y se
/// crea de nuevo.
pub fn admin_work_dir() -> Result<PathBuf, String> {
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_ProgramData, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
    };
    // Ruta del sistema, no la variable %ProgramData% (el usuario puede cambiarla).
    let program_data = unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_ProgramData, KNOWN_FOLDER_FLAG(0), None)
            .map_err(|e| e.to_string())?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const c_void));
        PathBuf::from(s.map_err(|e| e.to_string())?)
    };
    let base = program_data.join("ferreupd");
    for _ in 0..2 {
        let created = create_admin_dir(&base, ADMIN_DIR_SDDL)?;
        if dir_check(&base).is_some_and(|s| trusted_dir_sddl(&s)) {
            return Ok(base);
        }
        if created {
            // Recien creada y aun asi no pasa la comprobacion: no se usa.
            return Err(tf!(
                "la carpeta protegida {} no quedó con los permisos esperados",
                base.display()
            ));
        }
        // No es de fiar: se aparta (los Administradores pueden renombrar cualquier cosa
        // de C:\ProgramData) y se vuelve a crear.
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        let aside = program_data.join(format!("ferreupd.no-fiable-{secs}"));
        let from: Vec<u16> = base
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let to: Vec<u16> = aside
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        }
        .map_err(|e| {
            tf!(
                "{} existe con permisos que no son de fiar y no se puede apartar: {e}",
                base.display()
            )
        })?;
    }
    Err(tf!(
        "no se puede preparar la carpeta protegida {}",
        base.display()
    ))
}

/// `C:\Windows\System32` segun el sistema (no segun variables de entorno, que hereda
/// la instancia elevada de quien la lanza).
pub fn system_dir() -> PathBuf {
    let mut buf = vec![0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return PathBuf::from(r"C:\Windows\System32");
    }
    PathBuf::from(String::from_utf16_lossy(&buf[..n]))
}

/// Ruta absoluta de una herramienta del sistema (`wusa.exe`, `WindowsPowerShell\v1.0\powershell.exe`...).
/// `Command::new("wusa.exe")` buscaria primero en la carpeta del propio exe.
pub fn sys_exe(rel: &str) -> PathBuf {
    system_dir().join(rel)
}

/// Quita el prefijo `\\?\` que devuelve `GetFinalPathNameByHandleW` (wusa y DISM no lo aceptan).
fn strip_verbatim(p: &str) -> String {
    if let Some(rest) = p.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = p.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        p.to_string()
    }
}

/// Fichero abierto en exclusiva de escritura y con firma de Microsoft comprobada.
/// Mientras viva, nadie puede modificarlo, borrarlo ni renombrarlo (ni sus carpetas).
pub struct VerifiedFile {
    _file: File,
    path: PathBuf,
}

impl VerifiedFile {
    /// Ruta final del fichero verificado: es la que hay que pasar al instalador.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Solo la firma, sin hash (los tests de la verificacion Authenticode).
    #[cfg(test)]
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_checked(path, None, true)
    }

    /// Abre el fichero (sin permitir que se escriba) y comprueba sobre ese handle, en
    /// este orden: que su SHA-1 sea `sha1` (si se da) y que tenga firma de Microsoft (si
    /// `signed`). La firma dice quien lo hizo; el hash, que es el de esta actualizacion
    /// (y no otro paquete antiguo de Microsoft cambiado por el camino, que las descargas
    /// de Windows Update van por http).
    pub fn open_checked(path: &Path, sha1: Option<[u8; 20]>, signed: bool) -> Result<Self, String> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .map_err(|e| tf!("no se puede abrir {}: {e}", path.display()))?;
        let h = HANDLE(file.as_raw_handle());
        let final_path = final_path(h).unwrap_or_else(|| path.to_path_buf());
        if let Some(want) = sha1 {
            let got = sha1_of(&file).map_err(|e| format!("{}: {e}", final_path.display()))?;
            if got != want {
                return Err(tf!(
                    "{}: el contenido no coincide con el hash de Windows Update (SHA-1 {}, se esperaba {})",
                    final_path.display(),
                    hex(&got),
                    hex(&want)
                ));
            }
        }
        if signed {
            verify_microsoft(h, &final_path)
                .map_err(|e| format!("{}: {e}", final_path.display()))?;
        }
        Ok(Self {
            _file: file,
            path: final_path,
        })
    }
}

/// SHA-1 que Windows Update pone en el nombre de sus ficheros: `nombre_<40 hex>.ext`
/// (download.windowsupdate.com) o `<40 hex>.ext` (WSUS). `None` si no lo lleva.
pub fn sha1_from_name(name: &str) -> Option<[u8; 20]> {
    let stem = Path::new(name).file_stem()?.to_str()?;
    let n = stem.len();
    if n < 40 || !stem.is_char_boundary(n - 40) {
        return None;
    }
    let (head, hexpart) = stem.split_at(n - 40);
    if !(head.is_empty() || head.ends_with('_')) {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hexpart.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// SHA-1 de un fichero ya abierto, desde el principio (`BCrypt` de Windows).
pub fn sha1_of(file: &File) -> Result<[u8; 20], String> {
    use std::io::{Read, Seek, SeekFrom};
    use windows::Win32::Security::Cryptography::{
        BCRYPT_HASH_HANDLE, BCRYPT_SHA1_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
        BCryptFinishHash, BCryptHashData,
    };
    let mut f = file;
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut h = BCRYPT_HASH_HANDLE::default();
    unsafe { BCryptCreateHash(BCRYPT_SHA1_ALG_HANDLE, &raw mut h, None, None, 0) }
        .ok()
        .map_err(|e| format!("SHA-1: {e}"))?;
    let r = (|| {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            unsafe { BCryptHashData(h, &buf[..n], 0) }
                .ok()
                .map_err(|e| format!("SHA-1: {e}"))?;
        }
        let mut out = [0u8; 20];
        unsafe { BCryptFinishHash(h, &mut out, 0) }
            .ok()
            .map_err(|e| format!("SHA-1: {e}"))?;
        Ok(out)
    })();
    unsafe {
        let _ = BCryptDestroyHash(h);
    }
    r
}

/// Hexadecimal en minusculas, sin una cadena temporal por byte.
pub fn hex(b: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(char::from(DIGITS[usize::from(x >> 4)]));
        s.push(char::from(DIGITS[usize::from(x & 0xf)]));
    }
    s
}

fn final_path(h: HANDLE) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    loop {
        let n = unsafe {
            GetFinalPathNameByHandleW(
                h,
                &mut buf,
                GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0),
            )
        } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            return Some(PathBuf::from(strip_verbatim(&String::from_utf16_lossy(
                &buf[..n],
            ))));
        }
        buf.resize(n + 1, 0);
    }
}

/// Comprueba la firma Authenticode del fichero abierto en `h` y que la cadena termine en
/// una raiz de Microsoft (2010, la de los componentes de Windows, o 2011, la de aplicaciones).
///
/// Se comprueba tambien que ningun certificado de la cadena este revocado. Si no se puede
/// comprobar (sin conexion, como en el modo offline), se acepta igual que antes; un
/// certificado revocado se rechaza siempre.
fn verify_microsoft(h: HANDLE, path: &Path) -> Result<(), String> {
    const CERT_E_REVOKED: u32 = 0x800B_010C;
    const CRYPT_E_REVOKED: u32 = 0x8009_2010;
    match verify_microsoft_with(h, path, true) {
        Err((CERT_E_REVOKED | CRYPT_E_REVOKED, msg)) => Err(msg),
        Err((code, _)) if code != 0 => verify_microsoft_with(h, path, false).map_err(|(_, m)| m),
        r => r.map_err(|(_, m)| m),
    }
}

/// `Err((codigo de WinVerifyTrust, texto))`; codigo 0 si fallo la raiz, no la firma.
fn verify_microsoft_with(h: HANDLE, path: &Path, revocation: bool) -> Result<(), (u32, String)> {
    use windows::Win32::Security::WinTrust::{
        WINTRUST_DATA_PROVIDER_FLAGS, WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        WTD_REVOKE_WHOLECHAIN,
    };
    let wpath: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut fi = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wpath.as_ptr()),
        hFile: h,
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: if revocation {
            WTD_REVOKE_WHOLECHAIN
        } else {
            WTD_REVOKE_NONE
        },
        dwProvFlags: if revocation {
            WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
        } else {
            WINTRUST_DATA_PROVIDER_FLAGS(0)
        },
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    data.Anonymous.pFile = &raw mut fi;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let status = unsafe {
        WinVerifyTrust(
            HWND::default(),
            &raw mut action,
            (&raw mut data).cast::<c_void>(),
        )
    };
    let result = if status != 0 {
        Err((
            status as u32,
            tf!(
                "firma digital no válida o ausente (0x{:08X})",
                status as u32
            ),
        ))
    } else {
        microsoft_root(data.hWVTStateData).map_err(|m| (0, m))
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust(
            HWND::default(),
            &raw mut action,
            (&raw mut data).cast::<c_void>(),
        );
    }
    result
}

fn microsoft_root(state: HANDLE) -> Result<(), String> {
    unsafe {
        let prov = WTHelperProvDataFromStateData(state);
        if prov.is_null() {
            return Err(t!("sin datos del firmante").into());
        }
        let sgnr = WTHelperGetProvSignerFromChain(prov, 0, false, 0);
        if sgnr.is_null() || (*sgnr).pChainContext.is_null() {
            return Err(t!("sin cadena de certificados del firmante").into());
        }
        let chain = (*sgnr).pChainContext;
        for flags in [
            CERT_CHAIN_POLICY_FLAGS(0),
            MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG,
        ] {
            let para = CERT_CHAIN_POLICY_PARA {
                cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
                dwFlags: flags,
                pvExtraPolicyPara: std::ptr::null_mut(),
            };
            let mut st = CERT_CHAIN_POLICY_STATUS {
                cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
                ..Default::default()
            };
            if CertVerifyCertificateChainPolicy(
                CERT_CHAIN_POLICY_MICROSOFT_ROOT,
                chain,
                &raw const para,
                &raw mut st,
            )
            .as_bool()
                && st.dwError == 0
            {
                return Ok(());
            }
        }
        Err(
            t!("la firma no es de Microsoft (la cadena no termina en una raíz de Microsoft)")
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_en_el_nombre_de_los_ficheros_de_windows_update() {
        let h = sha1_from_name("am_delta_fc690b66efca91ec751a1bf3b4061a4c5c42ca61.exe").unwrap();
        assert_eq!(hex(&h), "fc690b66efca91ec751a1bf3b4061a4c5c42ca61");
        // WSUS: el nombre es solo el hash; mayusculas valen.
        assert!(sha1_from_name("FC690B66EFCA91EC751A1BF3B4061A4C5C42CA61.cab").is_some());
        for malo in [
            "windows10.0-kb5005565-x64.msu",
            "kbfc690b66efca91ec751a1bf3b4061a4c5c42ca61.msu", // sin '_' delante
            "x_fc690b66efca91ec751a1bf3b4061a4c5c42ca6z.cab", // no es hex
            "x_c690b66efca91ec751a1bf3b4061a4c5c42ca61.cab",  // 39
            "ñ_fc690b66efca91ec751a1bf3b4061a4c5c42ca6.cab",
            "",
        ] {
            assert!(sha1_from_name(malo).is_none(), "{malo}");
        }
    }

    #[test]
    fn sha1_de_un_fichero() {
        let dir = std::env::temp_dir().join(format!("ferreupd-sha1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("abc.bin");
        std::fs::write(&p, b"abc").unwrap();
        let f = File::open(&p).unwrap();
        assert_eq!(
            hex(&sha1_of(&f).unwrap()),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        // Con el hash en el nombre: vale el bueno, no otro.
        let ok = dir.join("x_a9993e364706816aba3e25717850c26c9cd0d89d.zip");
        std::fs::write(&ok, b"abc").unwrap();
        let want = sha1_from_name(ok.file_name().unwrap().to_str().unwrap());
        assert!(VerifiedFile::open_checked(&ok, want, false).is_ok());
        std::fs::write(&ok, b"abd").unwrap();
        assert!(VerifiedFile::open_checked(&ok, want, false).is_err());
        drop(f);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derechos_de_quien_no_es_administrador() {
        // Archivos de programa tipico: solo lectura y ejecucion para Usuarios.
        assert_eq!(
            non_admin_rights(
                "O:S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464D:PAI(A;;FA;;;S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464)(A;CIIO;GA;;;S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464)(A;;0x1301bf;;;SY)(A;OICIIO;GA;;;SY)(A;;0x1301bf;;;BA)(A;OICIIO;GA;;;BA)(A;;0x1200a9;;;BU)(A;OICIIO;GXGR;;;BU)(A;OICIIO;GA;;;CO)(A;;0x1200a9;;;AC)"
            ) & W_DIR_CONTENT,
            0
        );
        // Propietario un usuario: WRITE_DAC implicito.
        assert_ne!(
            non_admin_rights("O:S-1-5-21-1-2-3-1001D:P(A;;FA;;;SY)") & W_FILE,
            0
        );
        // Usuarios pueden crear carpetas (como en C:\): cuenta para la carpeta del exe,
        // no para las de encima.
        let root = "O:SYD:(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)(A;CI;LC;;;AU)(A;OICIIO;SDGXGWGR;;;AU)";
        assert_ne!(non_admin_rights(root) & W_DIR_CONTENT, 0);
        assert_eq!(non_admin_rights(root) & W_ANCESTOR, 0);
        // Escritura para Usuarios autenticados.
        assert_ne!(non_admin_rights("O:BAD:(A;;FW;;;AU)") & W_FILE, 0);
        // Codigo desconocido: se rechaza.
        assert_eq!(sddl_rights("ZZ"), u32::MAX);
        assert_eq!(sddl_rights("0x1200a9"), 0x1200a9);
    }

    #[test]
    fn escribe_ficheros_del_perfil_sin_seguir_enlaces() {
        let base = std::env::temp_dir().join(format!("ferreupd-wpf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // Crea la carpeta (un nivel) y el fichero; al reescribir, lo deja con lo nuevo.
        let dir = base.join("ferreupd");
        let f = dir.join("config.ini");
        write_profile_file(&f, b"primera version larga").unwrap();
        write_profile_file(&f, b"corta").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"corta");

        // Sin restos del temporal.
        let restos = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(restos, 1);

        // Un fichero con otro enlace duro (podria ser uno protegido): se sustituye la
        // entrada de la carpeta, pero el otro fichero no se toca.
        let otro = base.join("protegido.txt");
        std::fs::write(&otro, b"original").unwrap();
        let enlace = dir.join("enlace.ini");
        std::fs::hard_link(&otro, &enlace).unwrap();
        write_profile_file(&enlace, b"pisado").unwrap();
        assert_eq!(std::fs::read(&otro).unwrap(), b"original");
        assert_eq!(std::fs::read(&enlace).unwrap(), b"pisado");

        // La carpeta es una union a otra: no se escribe, ni se deja un fichero nuevo alli.
        let destino = base.join("destino");
        std::fs::create_dir_all(&destino).unwrap();
        let union = base.join("union");
        let made = std::process::Command::new(system_dir().join("cmd.exe"))
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(&union)
            .arg(&destino)
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            assert!(write_profile_file(&union.join("config.ini"), b"x").is_err());
            assert!(!destino.join("config.ini").exists());
            // Y una carpeta de encima que es una union, tambien.
            std::fs::create_dir_all(destino.join("sub")).unwrap();
            assert!(write_profile_file(&union.join("sub").join("config.ini"), b"x").is_err());
            assert!(!destino.join("sub").join("config.ini").exists());
            std::fs::remove_dir(&union).unwrap();
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn detecta_uniones_en_la_ruta() {
        let d = std::env::temp_dir().join(format!("ferreupd-rp-{}", std::process::id()));
        let j = std::env::temp_dir().join(format!("ferreupd-rpj-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let _ = std::fs::remove_dir(&j);
        let made = std::process::Command::new(system_dir().join("cmd.exe"))
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(&j)
            .arg(&d)
            .output()
            .is_ok_and(|o| o.status.success());
        let plain = has_reparse_point(&d.join("x.txt"));
        let via = has_reparse_point(&j.join("x.txt"));
        let _ = std::fs::remove_dir(&j);
        let _ = std::fs::remove_dir(&d);
        assert!(made);
        assert!(!plain);
        assert!(via);
    }

    #[test]
    fn solo_administradores_en_el_equipo() {
        let sys = system_dir();
        assert!(admin_only(&sys.join("notepad.exe")), "notepad.exe");
        // C:\Windows\Temp lo pueden escribir los usuarios.
        let wtemp = sys.parent().unwrap().join("Temp");
        if wtemp.is_dir() {
            assert!(!admin_only(&wtemp));
        }
        assert!(!admin_only(&std::env::temp_dir()));
        assert!(!admin_only(&std::env::current_exe().unwrap()));
    }

    /// Una union del usuario hacia System32: la ruta real esta protegida, pero la union
    /// no (el usuario puede cambiarla luego por una carpeta suya).
    #[test]
    fn union_hacia_carpeta_protegida_no_cuenta() {
        let sys = system_dir();
        let j = std::env::temp_dir().join(format!("ferreupd-sysj-{}", std::process::id()));
        let _ = std::fs::remove_dir(&j);
        let made = std::process::Command::new(sys.join("cmd.exe"))
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(&j)
            .arg(&sys)
            .output()
            .is_ok_and(|o| o.status.success());
        let via = admin_only(&j.join("notepad.exe"));
        let _ = std::fs::remove_dir(&j);
        assert!(made);
        assert!(!via);
        let real = admin_only_real(&sys.join("notepad.exe")).expect("notepad.exe");
        assert!(!real.to_string_lossy().starts_with(r"\\?\"));
        assert!(same_path(&real, &sys.join("notepad.exe")));
    }

    #[test]
    fn permisos_de_la_carpeta_elevada() {
        // Lo que crea admin_work_dir.
        assert!(trusted_dir_sddl("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
        assert!(trusted_dir_sddl(
            "O:SYD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        ));
        // Propietario un usuario (la creo el sin elevar).
        assert!(!trusted_dir_sddl(
            "O:S-1-5-21-1-2-3-1001D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        ));
        // Hereda de C:\ProgramData: los usuarios pueden crear dentro.
        assert!(!trusted_dir_sddl(
            "O:BAD:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)(A;CIID;DCLCRPCR;;;BU)"
        ));
        // Protegida pero con una entrada para Usuarios o para todos.
        assert!(!trusted_dir_sddl(
            "O:BAD:P(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;BU)"
        ));
        assert!(!trusted_dir_sddl("O:BAD:P(A;OICI;FA;;;BA)(A;;FA;;;WD)"));
        // Sin entradas, o texto raro.
        assert!(!trusted_dir_sddl("O:BAD:P"));
        assert!(!trusted_dir_sddl(""));
        assert!(!trusted_dir_sddl("D:P(A;OICI;FA;;;BA)"));
    }

    /// Los permisos con que se crea la carpeta, tal como Windows los devuelve, pasan la
    /// misma comprobacion que se hace antes de usarla.
    #[test]
    fn los_permisos_de_creacion_pasan_la_comprobacion() {
        use windows::Win32::Foundation::HLOCAL;
        use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        use windows::Win32::Security::PSECURITY_DESCRIPTOR;
        let w: Vec<u16> = ADMIN_DIR_SDDL
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(w.as_ptr()),
                1,
                &raw mut sd,
                None,
            )
            .unwrap();
        }
        let _free = unsafe { Owned::new(HLOCAL(sd.0)) };
        let back = sd_to_sddl(sd).expect("sddl");
        assert!(trusted_dir_sddl(&back), "{back}");
    }

    /// Una carpeta creada por el usuario sin elevar (como las que puede dejar en
    /// C:\ProgramData) nunca se da por buena, y una union no se sigue.
    #[test]
    fn carpeta_del_usuario_no_es_de_fiar() {
        let d = std::env::temp_dir().join(format!("ferreupd-sddl-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let sddl = dir_check(&d).expect("sddl");
        assert!(!trusted_dir_sddl(&sddl), "{sddl}");
        // Union a otra carpeta (mklink /J no pide permisos): no es una carpeta normal.
        let j = std::env::temp_dir().join(format!("ferreupd-union-{}", std::process::id()));
        let _ = std::fs::remove_dir(&j);
        let made = std::process::Command::new(system_dir().join("cmd.exe"))
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(&j)
            .arg(&d)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(made, "mklink /J");
        let through_junction = dir_check(&j);
        std::fs::remove_dir(&j).unwrap();
        std::fs::remove_dir(&d).unwrap();
        assert!(through_junction.is_none());
    }

    /// La carpeta se crea con la DACL pedida en la misma llamada (protegida, solo SYSTEM
    /// y Administradores). Sin elevar no se puede poner de propietario a Administradores:
    /// se prueba solo la DACL.
    #[test]
    fn crea_la_carpeta_con_la_dacl_protegida() {
        let d = std::env::temp_dir().join(format!("ferreupd-crea-{}", std::process::id()));
        let _ = std::fs::remove_dir(&d);
        let dacl = format!("D:{}", ADMIN_DIR_SDDL.split_once("D:").unwrap().1);
        assert!(create_admin_dir(&d, &dacl).unwrap());
        assert!(!create_admin_dir(&d, &dacl).unwrap(), "ya existia");
        // Sin elevar no se puede abrir con CreateFile (siempre pide FILE_READ_ATTRIBUTES,
        // que solo tienen SYSTEM y Administradores); el propietario si puede leer los
        // permisos por ruta, y en un test no hay carrera de la que protegerse.
        let got = sddl_by_path(&d).expect("sddl");
        // Como propietario se pueden cambiar los permisos: se vuelven a los heredados de
        // %TEMP% para poder borrarla.
        let _ = std::process::Command::new(system_dir().join("icacls.exe"))
            .arg(&d)
            .arg("/reset")
            .output();
        let removed = std::fs::remove_dir(&d);
        let got_dacl = got.split_once("D:").unwrap().1;
        assert!(trusted_dir_sddl(&format!("O:BAD:{got_dacl}")), "{got}");
        removed.expect("borrar la carpeta de prueba");
    }

    #[test]
    fn quita_prefijo_verbatim() {
        assert_eq!(strip_verbatim(r"\\?\C:\a\b.msu"), r"C:\a\b.msu");
        assert_eq!(strip_verbatim(r"\\?\UNC\srv\sh\x.cab"), r"\\srv\sh\x.cab");
        assert_eq!(strip_verbatim(r"C:\x"), r"C:\x");
    }

    #[test]
    fn herramientas_en_system32() {
        let p = sys_exe("wusa.exe");
        assert!(p.is_absolute());
        assert!(p.ends_with("wusa.exe"));
        assert!(p.is_file());
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ferreupd-trust-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rechaza_fichero_sin_firma() {
        let dir = tmp_dir("sinfirma");
        let f = dir.join("falso.msu");
        std::fs::write(&f, b"no es un paquete firmado").unwrap();
        assert!(VerifiedFile::open(&f).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ficheros reales del sistema (se omiten si no existen en este equipo).
    fn existing(paths: &[&str]) -> Vec<PathBuf> {
        paths
            .iter()
            .map(|p| PathBuf::from(std::env::var("SystemRoot").unwrap_or_default()).join(p))
            .filter(|p| p.is_file())
            .collect()
    }

    #[test]
    fn acepta_firma_de_microsoft_windows() {
        // Firma embebida de "Microsoft Windows" (raiz Microsoft 2010).
        for p in existing(&[r"System32\MRT.exe"]) {
            let v = VerifiedFile::open(&p).unwrap_or_else(|e| panic!("{e}"));
            assert!(v.path().is_absolute());
        }
    }

    #[test]
    fn acepta_firma_de_microsoft_corporation_y_detecta_manipulacion() {
        // Firma embebida de "Microsoft Corporation" (raiz Microsoft 2011).
        let edge = PathBuf::from(std::env::var("ProgramFiles(x86)").unwrap_or_default())
            .join(r"Microsoft\Edge\Application\msedge.exe");
        if !edge.is_file() {
            return;
        }
        let dir = tmp_dir("edge");
        let copy = dir.join("msedge.exe");
        std::fs::copy(&edge, &copy).unwrap();
        {
            let v = VerifiedFile::open(&copy).unwrap_or_else(|e| panic!("{e}"));
            // Mientras se mantiene abierto, nadie puede cambiarlo, borrarlo ni renombrarlo.
            assert!(OpenOptions::new().write(true).open(&copy).is_err());
            assert!(std::fs::remove_file(&copy).is_err());
            assert!(std::fs::rename(&copy, dir.join("otro.exe")).is_err());
            assert!(std::fs::rename(&dir, dir.with_extension("movida")).is_err());
            drop(v);
        }
        // Un byte cambiado en medio invalida la firma.
        let mut bytes = std::fs::read(&copy).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xFF;
        std::fs::write(&copy, &bytes).unwrap();
        assert!(VerifiedFile::open(&copy).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rechaza_firma_de_otra_empresa() {
        for base in ["ProgramFiles", "ProgramFiles(x86)"] {
            let chrome = PathBuf::from(std::env::var(base).unwrap_or_default())
                .join(r"Google\Chrome\Application\chrome.exe");
            if chrome.is_file() {
                let e = VerifiedFile::open(&chrome)
                    .err()
                    .expect("chrome.exe no es de Microsoft");
                assert!(e.contains("no es de Microsoft"), "{e}");
            }
        }
    }

    #[test]
    fn un_exe_retenido_se_puede_ejecutar() {
        // El instalador se lanza mientras se mantiene el handle de solo lectura compartida.
        let src = sys_exe("whoami.exe");
        if !src.is_file() {
            return;
        }
        let dir = tmp_dir("whoami");
        let copy = dir.join("whoami.exe");
        std::fs::copy(&src, &copy).unwrap();
        let held = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&copy)
            .unwrap();
        let st = std::process::Command::new(&copy)
            .output()
            .expect("se lanza con el handle retenido");
        assert!(st.status.success());
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
