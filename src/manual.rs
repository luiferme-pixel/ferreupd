//! Modo "Descarga / instalacion manual" (equivalente a `UpdateDownloader.DownloadUpdatesManually`
//! y `UpdateInstaller.InstallUpdatesManually` de WuMgr):
//! descarga las URLs de cada actualizacion por HTTP y las instala/desinstala
//! con las herramientas nativas (wusa, msiexec, DISM...).
//!
//! Funciona sin WUA; la descarga no necesita administrador, la instalacion si.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::config::data_dir;
use crate::net;
use crate::trust::{VerifiedFile, sys_exe};
use crate::wu::{OpOutcome, OpReport, OpResult, UpdateInfo};

/// Carpeta donde se guardan las descargas manuales.
///
/// - Sin elevar: `%LOCALAPPDATA%\ferreupd\Updates` (solo se descarga, no se ejecuta nada).
/// - Elevado: `C:\ProgramData\ferreupd\Updates`, que solo pueden escribir SYSTEM y
///   Administradores ([`crate::trust::admin_work_dir`]). La carpeta del usuario la puede
///   escribir cualquier programa suyo sin elevar: si la instancia elevada instalara desde
///   ahi, ese programa podria dejarle instaladores (o DLL junto a ellos) para que los
///   ejecutara como administrador. Por eso la instancia elevada vuelve a descargar.
fn updates_dir() -> Result<PathBuf, String> {
    if unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() } {
        Ok(crate::trust::admin_work_dir()?.join("Updates"))
    } else {
        Ok(data_dir().join("Updates"))
    }
}

fn folder_name(u: &UpdateInfo) -> String {
    // KB + inicio del UpdateID: dos actualizaciones con la misma KB (p. ej. x64 y ARM64,
    // o varios productos) no comparten carpeta ni se instalan los ficheros de la otra.
    let id8: String = u
        .update_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    if let Some(kb) = u.kbs.first() {
        let kb = net::safe_dir_name(kb);
        if id8.is_empty() {
            kb
        } else {
            format!("{kb}_{id8}")
        }
    } else if !u.update_id.is_empty() {
        net::safe_dir_name(&u.update_id)
    } else {
        net::safe_dir_name(&u.title)
    }
}

fn update_dir(u: &UpdateInfo) -> Result<PathBuf, String> {
    Ok(updates_dir()?.join(folder_name(u)))
}

/// URL de la actualizacion con el nombre de fichero de cada una (en orden). Dos URL con
/// el mismo nombre (sin distinguir mayusculas) son el mismo fichero: los nombres de
/// Microsoft llevan el hash del contenido. Se descarga una vez y nada se pisa.
fn planned(u: &UpdateInfo) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for url in &u.downloads {
        let name = net::file_name_from_url(url);
        if !out.iter().any(|(_, x)| x.eq_ignore_ascii_case(&name)) {
            out.push((url.clone(), name));
        }
    }
    out
}

/// Nombres de fichero que se descargan para la actualizacion: solo esos se instalan,
/// nunca otra cosa que haya en la carpeta.
fn expected_names(u: &UpdateInfo) -> Vec<String> {
    planned(u).into_iter().map(|(_, n)| n).collect()
}

/// Ficheros ya descargados de la actualizacion, solo si estan todos los esperados. Uno
/// cuyo contenido no coincide con el hash de su nombre (corrupto o cambiado) se borra,
/// para que se vuelva a descargar.
fn existing_files(u: &UpdateInfo) -> Result<Vec<PathBuf>, String> {
    let dir = update_dir(u)?;
    let names = expected_names(u);
    let files: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
    let mut all_ok = !names.is_empty();
    for (f, n) in files.iter().zip(&names) {
        // Uno que no se puede abrir o leer tampoco vale: se trata como si faltara.
        let ok = match crate::trust::sha1_from_name(n) {
            Some(want) => hash_matches(f, &want),
            None => f.is_file(),
        };
        if !ok {
            let _ = std::fs::remove_file(f);
            all_ok = false;
        }
    }
    if all_ok { Ok(files) } else { Ok(Vec::new()) }
}

/// ¿Se puede leer `f` y su SHA-1 es `want`?
fn hash_matches(f: &Path, want: &[u8; 20]) -> bool {
    std::fs::File::open(f)
        .ok()
        .and_then(|h| crate::trust::sha1_of(&h).ok())
        .is_some_and(|got| &got == want)
}

/// Descarga todas las URLs de una actualizacion. Devuelve los ficheros descargados, ya
/// comprobados contra el hash de su nombre si lo lleva (uno que no coincide se borra).
fn download_one(
    u: &UpdateInfo,
    cancel: &AtomicBool,
    mut tick: impl FnMut(i32),
) -> Result<Vec<PathBuf>, String> {
    if u.downloads.is_empty() {
        return Err(t!("WUA no proporcionó URL de descarga para esta actualización").into());
    }
    let dir = update_dir(u)?;
    std::fs::create_dir_all(&dir).map_err(|e| tf!("no se puede crear {}: {e}", dir.display()))?;
    let mut files: Vec<PathBuf> = Vec::new();
    for (url, name) in planned(u) {
        if cancel.load(Ordering::Relaxed) {
            return Err(net::CANCELLED.into());
        }
        let url = &url;
        let want = crate::trust::sha1_from_name(&name);
        let dest = dir.join(name);
        let mut last_pct = -1i32;
        let res = net::download(url, &dest, cancel, &mut |got, total| {
            let pct = if total > 0 {
                ((i128::from(got) * 100) / i128::from(total)) as i32
            } else {
                0
            };
            if pct != last_pct {
                last_pct = pct;
                tick(pct);
            }
        });
        match res {
            Ok(_) => {
                if let Some(want) = want
                    && !hash_matches(&dest, &want)
                {
                    let _ = std::fs::remove_file(&dest);
                    return Err(tf!(
                        "{}: el contenido descargado no coincide con el hash de su nombre ({url})",
                        dest.display()
                    ));
                }
                files.push(dest);
            }
            Err(e) if e == net::CANCELLED => return Err(e),
            Err(e) => return Err(format!("{e} ({url})")),
        }
    }
    Ok(files)
}

fn outcome(title: &str, result: OpResult, hr: u32, reboot: bool, detail: String) -> OpOutcome {
    OpOutcome {
        title: title.to_string(),
        result,
        hr,
        reboot_required: reboot,
        detail,
    }
}

/// Descarga manual de varias actualizaciones (no requiere administrador).
pub fn manual_download(
    infos: &[UpdateInfo],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(i32, i32, i32),
) -> OpReport {
    let total = infos.len().max(1) as i32;
    let mut items = Vec::with_capacity(infos.len());
    let mut any_fail = false;
    let mut cancelled = false;
    for (i, u) in infos.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let base = i as i32 * 100 / total;
        let span = (i as i32 + 1) * 100 / total - base;
        progress(base, i as i32, 0);
        let res = download_one(u, cancel, |cp| {
            progress(base + span * cp / 100, i as i32, cp);
        });
        match res {
            Ok(files) => {
                let names: Vec<String> = files.iter().map(|p| p.display().to_string()).collect();
                items.push(outcome(
                    &u.title,
                    OpResult::Succeeded,
                    0,
                    false,
                    tf!("Descargado en {}", names.join(", ")),
                ));
            }
            Err(e) if e == net::CANCELLED => {
                cancelled = true;
                break;
            }
            Err(e) => {
                any_fail = true;
                items.push(outcome(&u.title, OpResult::Failed, 0, false, e));
            }
        }
        progress(base + span, i as i32, 100);
    }
    let call_result = if cancelled {
        OpResult::Aborted
    } else if any_fail {
        OpResult::Failed
    } else {
        OpResult::Succeeded
    };
    OpReport {
        call_result,
        call_hr: 0,
        items,
        reboot_required: false,
    }
}

/// Codigo de salida de wusa o de un .exe de actualizacion: como en `WuMgr`, el 1 tambien
/// cuenta como correcto.
fn exit_outcome(code: Option<i32>) -> (OpResult, bool) {
    match code {
        Some(1) => (OpResult::Succeeded, false),
        c => exit_outcome_strict(c),
    }
}

/// msiexec y DISM: el 1 es un error (`ERROR_INVALID_FUNCTION` / fallo de DISM).
fn exit_outcome_strict(code: Option<i32>) -> (OpResult, bool) {
    match code {
        Some(0) => (OpResult::Succeeded, false),
        Some(3010 | 1641) => (OpResult::Succeeded, true),
        _ => (OpResult::Failed, false),
    }
}

fn run_quiet(program: &Path, args: &[String]) -> Result<(Option<i32>, String), String> {
    let out = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .map_err(|e| tf!("no se pudo ejecutar {}: {e}", program.display()))?;
    let mut txt = String::from_utf8_lossy(&out.stdout).to_string();
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        if !txt.is_empty() {
            txt.push('\n');
        }
        txt.push_str(&err);
    }
    Ok((out.status.code(), txt))
}

fn extract_zip(zip: &Path, cancel: &AtomicBool) -> Result<PathBuf, String> {
    // Siempre en una carpeta vacia: lo que se instala tiene que venir de este zip (cuyo
    // hash se ha comprobado), no de una extraccion anterior.
    let dir = zip.with_extension("files");
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .map_err(|e| tf!("no se puede vaciar {}: {e}", dir.display()))?;
    }
    std::fs::create_dir(&dir).map_err(|e| tf!("no se puede crear {}: {e}", dir.display()))?;
    // tar.exe de System32 (Windows 10 1803 y posteriores) en vez de PowerShell: las rutas
    // van como argumentos (un nombre de fichero no puede anadir ordenes) y no carga
    // modulos desde PSModulePath, que la instancia elevada hereda del usuario. bsdtar
    // rechaza por defecto las rutas absolutas y las que salen de la carpeta con "..".
    // Nombres relativos a la carpeta del .zip: tar.exe recibe los argumentos en la
    // pagina de codigos ANSI y una ruta con caracteres fuera de ella llegaria cambiada.
    let (Some(parent), Some(zip_name), Some(dir_name)) =
        (zip.parent(), zip.file_name(), dir.file_name())
    else {
        return Err(tf!("ruta no válida: {}", zip.display()));
    };
    let tar = sys_exe("tar.exe");
    if !tar.is_file() {
        return Err(tf!(
            "no se puede descomprimir {}: falta tar.exe (Windows 10 1803 o posterior)",
            zip.display()
        ));
    }
    let out = Command::new(tar)
        .arg("-xf")
        .arg(zip_name)
        .arg("-C")
        .arg(dir_name)
        .current_dir(parent)
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .map_err(|e| tf!("no se pudo ejecutar {}: {e}", "tar.exe"))?;
    let code = out.status.code();
    let txt = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if code != Some(0) {
        return Err(tf!(
            "no se pudo descomprimir {}: {}",
            zip.display(),
            txt.trim()
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(net::CANCELLED.into());
    }
    Ok(dir)
}

fn find_installable(dir: &Path) -> Option<PathBuf> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        if depth > 4 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(d) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out, depth + 1);
            } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                let ext = ext.to_ascii_lowercase();
                if matches!(ext.as_str(), "msu" | "msi" | "cab" | "exe") {
                    out.push(p);
                }
            }
        }
    }
    let mut candidates = Vec::new();
    walk(dir, &mut candidates, 0);
    // El primero en orden alfabetico, como antes al ordenar.
    candidates.into_iter().min()
}

/// Instala un fichero descargado segun su extension. Devuelve (resultado, reboot, detalle).
///
/// El fichero se abre sin permitir escritura, se comprueba sobre ese handle y se mantiene
/// abierto hasta que termina el instalador:
/// - su SHA-1 tiene que ser el que Windows Update pone en el nombre (ver
///   [`crate::trust::sha1_from_name`]): las descargas van por http y, sin esto, alguien en
///   la red podria cambiarlo por otro paquete de Microsoft, firmado pero antiguo;
/// - los instaladores (.msu/.msi/.exe/.cab) ademas tienen que tener firma de Microsoft;
/// - de un .zip se instala lo de dentro solo si el hash del zip coincide (entonces todo lo
///   que trae es de Microsoft); `from_zip` marca esos ficheros, que no tienen por que
///   llevar hash propio (si lo llevan, se comprueba). Un zip no lleva firma Authenticode:
///   la confianza en lo que trae (tambien las DLL que cargue el instalador) es la del hash
///   de su nombre, que viene de los metadatos de Windows Update o del servidor WSUS que
///   haya configurado el administrador.
///
/// Ademas, la instancia elevada solo instala desde su carpeta protegida ([`updates_dir`]).
fn install_file(path: &Path, cancel: &AtomicBool, from_zip: bool) -> (OpResult, bool, String) {
    if cancel.load(Ordering::Relaxed) {
        return (OpResult::Aborted, false, String::new());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let installer = matches!(ext.as_str(), "msu" | "msi" | "exe" | "cab");
    if !installer && (ext != "zip" || from_zip) {
        return (
            OpResult::Failed,
            false,
            tf!("tipo de archivo no soportado: {}", path.display()),
        );
    }
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let want = if from_zip {
        // Lo de dentro de un zip ya comprobado no tiene por que llevar hash; si lo lleva,
        // tambien se comprueba.
        crate::trust::sha1_from_name(name)
    } else {
        match crate::trust::sha1_from_name(name) {
            Some(h) => Some(h),
            None => {
                return (
                    OpResult::Failed,
                    false,
                    tf!(
                        "no se instala {}: el nombre no lleva el hash de Windows Update y no se puede comprobar que sea el fichero de esta actualización",
                        path.display()
                    ),
                );
            }
        }
    };
    let verified = match VerifiedFile::open_checked(path, want, installer) {
        Ok(v) => v,
        Err(e) => {
            return (OpResult::Failed, false, tf!("no se instala: {e}"));
        }
    };
    let p = verified.path().to_string_lossy().to_string();
    match ext.as_str() {
        "msu" => {
            let args = vec![p, "/quiet".into(), "/norestart".into()];
            match run_quiet(&sys_exe("wusa.exe"), &args) {
                Ok((code, txt)) => {
                    let (r, rb) = exit_outcome(code);
                    (
                        r,
                        rb,
                        format!(
                            "wusa.exe: {}",
                            if txt.trim().is_empty() {
                                tf!("código {:?}", code)
                            } else {
                                txt.trim().to_string()
                            }
                        ),
                    )
                }
                Err(e) => (OpResult::Failed, false, e),
            }
        }
        "msi" => {
            let args = vec!["/i".into(), p, "/qn".into(), "/norestart".into()];
            match run_quiet(&sys_exe("msiexec.exe"), &args) {
                Ok((code, txt)) => {
                    let (r, rb) = exit_outcome_strict(code);
                    (r, rb, tf!("msiexec: código {:?} {}", code, txt.trim()))
                }
                Err(e) => (OpResult::Failed, false, e),
            }
        }
        "exe" => {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let special =
                name.starts_with("ndp") || name.starts_with("ofv") || name.contains("2553065");
            let args: Vec<String> = if special {
                vec!["/q".into(), "/norestart".into()]
            } else {
                vec!["/q".into(), "/z".into()]
            };
            match run_quiet(Path::new(&p), &args) {
                Ok((code, txt)) => {
                    let (r, rb) = exit_outcome(code);
                    (r, rb, tf!("{}: código {:?} {}", name, code, txt.trim()))
                }
                Err(e) => (OpResult::Failed, false, e),
            }
        }
        "cab" => {
            let info_args = vec![
                "/Online".into(),
                "/Get-PackageInfo".into(),
                format!("/PackagePath:{p}"),
                "/English".into(),
            ];
            match run_quiet(&sys_exe("dism.exe"), &info_args) {
                Ok((code, txt)) if code != Some(0) => {
                    return (
                        OpResult::Failed,
                        false,
                        tf!("dism /Get-PackageInfo: código {:?} {}", code, txt.trim()),
                    );
                }
                Ok((_, txt)) => {
                    if !txt.to_ascii_lowercase().contains("applicable : yes") {
                        return (
                            OpResult::Succeeded,
                            false,
                            t!("dism: el paquete no aplica a esta edición (omitido)").into(),
                        );
                    }
                }
                Err(e) => return (OpResult::Failed, false, e),
            }
            let args = vec![
                "/Online".into(),
                "/Quiet".into(),
                "/NoRestart".into(),
                "/Add-Package".into(),
                format!("/PackagePath:{p}"),
            ];
            match run_quiet(&sys_exe("dism.exe"), &args) {
                Ok((code, txt)) => {
                    let (r, rb) = exit_outcome_strict(code);
                    (r, rb, tf!("dism: código {:?} {}", code, txt.trim()))
                }
                Err(e) => (OpResult::Failed, false, e),
            }
        }
        "zip" => match extract_zip(verified.path(), cancel) {
            Ok(dir) => match find_installable(&dir) {
                Some(inner) => {
                    let (r, rb, d) = install_file(&inner, cancel, true);
                    (r, rb, format!("{} → {}", path.display(), d))
                }
                None => (
                    OpResult::Failed,
                    false,
                    tf!("{}: no contiene .msu/.msi/.cab/.exe", path.display()),
                ),
            },
            Err(e) => (OpResult::Failed, false, e),
        },
        _ => (
            OpResult::Failed,
            false,
            tf!("tipo de archivo no soportado: {}", path.display()),
        ),
    }
}

/// Instalacion manual: descarga si hace falta y ejecuta instaladores.
pub fn manual_install(
    infos: &[UpdateInfo],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(i32, i32, i32),
) -> OpReport {
    let total = infos.len().max(1) as i32;
    let mut items = Vec::with_capacity(infos.len());
    let mut any_fail = false;
    let mut reboot_any = false;
    let mut cancelled = false;
    for (i, u) in infos.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let base = i as i32 * 100 / total;
        let span = (i as i32 + 1) * 100 / total - base;
        progress(base, i as i32, 0);
        let mut files = match existing_files(u) {
            Ok(f) => f,
            Err(e) => {
                any_fail = true;
                items.push(outcome(&u.title, OpResult::Failed, 0, false, e));
                continue;
            }
        };
        if files.is_empty() {
            match download_one(u, cancel, |cp| {
                progress(base + span * cp / 100, i as i32, cp);
            }) {
                Ok(f) => files = f,
                Err(e) if e == net::CANCELLED => {
                    cancelled = true;
                    break;
                }
                Err(e) => {
                    any_fail = true;
                    items.push(outcome(&u.title, OpResult::Failed, 0, false, e));
                    continue;
                }
            }
        }
        let mut title_out = outcome(&u.title, OpResult::Succeeded, 0, false, String::new());
        let mut details = Vec::new();
        for (fi, f) in files.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            let (r, rb, d) = install_file(f, cancel, false);
            details.push(d);
            if rb {
                title_out.reboot_required = true;
                reboot_any = true;
            }
            if r == OpResult::Aborted {
                cancelled = true;
                title_out.result = OpResult::Aborted;
                break;
            }
            if r != OpResult::Succeeded {
                title_out.result = OpResult::Failed;
                any_fail = true;
            }
            progress(
                base + span * (fi as i32 + 1) / (files.len() as i32).max(1),
                i as i32,
                100,
            );
        }
        title_out.detail = details.join("; ");
        items.push(title_out);
        progress(base + span, i as i32, 100);
    }
    let call_result = if cancelled {
        OpResult::Aborted
    } else if any_fail {
        OpResult::Failed
    } else {
        OpResult::Succeeded
    };
    OpReport {
        call_result,
        call_hr: 0,
        items,
        reboot_required: reboot_any,
    }
}

/// Desinstalacion manual con `wusa /uninstall /kb:NNNN` (como `WuMgr`).
pub fn manual_uninstall(
    infos: &[UpdateInfo],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(i32, i32, i32),
) -> OpReport {
    let total = infos.len().max(1) as i32;
    let mut items = Vec::with_capacity(infos.len());
    let mut any_fail = false;
    let mut reboot_any = false;
    let mut cancelled = false;
    for (i, u) in infos.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        progress(i as i32 * 100 / total, i as i32, 0);
        if u.kbs.is_empty() {
            any_fail = true;
            items.push(outcome(
                &u.title,
                OpResult::Failed,
                0,
                false,
                t!("la actualización no tiene KB asociado").into(),
            ));
            continue;
        }
        let mut res = outcome(&u.title, OpResult::Succeeded, 0, false, String::new());
        let mut details = Vec::new();
        for kb in &u.kbs {
            let digits: String = kb.chars().filter(char::is_ascii_digit).collect();
            let args = vec![
                "/uninstall".to_string(),
                format!("/kb:{digits}"),
                "/quiet".to_string(),
                "/norestart".to_string(),
            ];
            match run_quiet(&sys_exe("wusa.exe"), &args) {
                Ok((code, txt)) => {
                    let (r, rb) = exit_outcome(code);
                    if rb {
                        res.reboot_required = true;
                        reboot_any = true;
                    }
                    if r != OpResult::Succeeded {
                        res.result = r;
                        any_fail = true;
                    }
                    details.push(tf!("wusa /kb:{digits}: código {:?} {}", code, txt.trim()));
                }
                Err(e) => {
                    res.result = OpResult::Failed;
                    any_fail = true;
                    details.push(e);
                }
            }
        }
        res.detail = details.join("; ");
        items.push(res);
        progress((i as i32 + 1) * 100 / total, i as i32, 100);
    }
    OpReport {
        call_result: if cancelled {
            OpResult::Aborted
        } else if any_fail {
            OpResult::Failed
        } else {
            OpResult::Succeeded
        },
        call_hr: 0,
        items,
        reboot_required: reboot_any,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un .zip con un fichero dentro se descomprime en `<zip>.files`, y un nombre con
    /// comilla tipografica no ejecuta nada (antes se descomprimia con PowerShell y
    /// «x’;orden;#.zip» partia la orden en dos).
    #[test]
    fn descomprime_sin_interpretar_el_nombre() {
        let d = std::env::temp_dir().join(format!("ferreupd-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src").join("dentro.txt"), b"hola").unwrap();
        let ok = d.join("windows-kb1.zip");
        let st = Command::new(sys_exe("tar.exe"))
            .args(["-a", "-cf", "windows-kb1.zip", "-C", "src", "dentro.txt"])
            .current_dir(&d)
            .creation_flags(CREATE_NO_WINDOW.0)
            .status()
            .unwrap();
        assert!(st.success());
        let cancel = AtomicBool::new(false);
        let out = extract_zip(&ok, &cancel).unwrap();
        assert_eq!(std::fs::read(out.join("dentro.txt")).unwrap(), b"hola");

        let marker_name = format!("ferreupd-inyectado-{}.txt", std::process::id());
        let marker = std::env::temp_dir().join(&marker_name);
        let _ = std::fs::remove_file(&marker);
        let bad = d.join(format!(
            "x\u{2019};New-Item -ItemType File -Path (Join-Path $env:TEMP '{marker_name}');#.zip"
        ));
        std::fs::write(&bad, std::fs::read(&ok).unwrap()).unwrap();
        let _ = extract_zip(&bad, &cancel);
        let injected = marker.exists();
        let _ = std::fs::remove_file(&marker);
        let _ = std::fs::remove_dir_all(&d);
        assert!(!injected, "se ejecuto la orden inyectada");
    }

    /// El zip se comprueba por el hash de su nombre y, abierto asi (sin permitir que se
    /// escriba), tar.exe lo puede leer; lo de una extraccion anterior no queda, y un zip
    /// con otro contenido se rechaza sin extraer nada.
    #[test]
    fn zip_con_hash_comprobado_y_carpeta_limpia() {
        let d = std::env::temp_dir().join(format!("ferreupd-ziph-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src").join("dentro.txt"), b"hola").unwrap();
        let st = Command::new(sys_exe("tar.exe"))
            .args(["-a", "-cf", "tmp.zip", "-C", "src", "dentro.txt"])
            .current_dir(&d)
            .creation_flags(CREATE_NO_WINDOW.0)
            .status()
            .unwrap();
        assert!(st.success());
        let bytes = std::fs::read(d.join("tmp.zip")).unwrap();
        let tmp = std::fs::File::open(d.join("tmp.zip")).unwrap();
        let h = crate::trust::sha1_of(&tmp).unwrap();
        drop(tmp);
        let hex = crate::trust::hex(&h);
        let zip = d.join(format!("windows-kb1_{hex}.zip"));
        std::fs::write(&zip, &bytes).unwrap();
        // Restos de una extraccion anterior.
        let files = zip.with_extension("files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("viejo.exe"), b"x").unwrap();

        let want = crate::trust::sha1_from_name(zip.file_name().unwrap().to_str().unwrap());
        let held = VerifiedFile::open_checked(&zip, want, false).unwrap();
        let cancel = AtomicBool::new(false);
        let out = extract_zip(held.path(), &cancel).unwrap();
        assert_eq!(std::fs::read(out.join("dentro.txt")).unwrap(), b"hola");
        assert!(!out.join("viejo.exe").exists());
        drop(held);

        // Otro contenido con el mismo nombre: no pasa la comprobacion.
        let mut otro = bytes;
        let last = otro.len() - 1;
        otro[last] ^= 1;
        std::fs::write(&zip, &otro).unwrap();
        assert!(VerifiedFile::open_checked(&zip, want, false).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn solo_los_ficheros_de_sus_urls() {
        let u = UpdateInfo {
            downloads: vec![
                "http://x/a/windows11.0-kb1-x64.msu".into(),
                "http://x/b/WINDOWS11.0-KB1-X64.msu".into(),
                "http://x/c/extra.cab".into(),
            ],
            ..Default::default()
        };
        // Mismo nombre (sin distinguir mayusculas): el mismo fichero, una vez.
        assert_eq!(
            expected_names(&u),
            vec![
                "windows11.0-kb1-x64.msu".to_string(),
                "extra.cab".to_string()
            ]
        );
    }

    #[test]
    fn codigos_de_salida() {
        assert_eq!(exit_outcome(Some(0)), (OpResult::Succeeded, false));
        assert_eq!(exit_outcome(Some(1)), (OpResult::Succeeded, false));
        assert_eq!(exit_outcome(Some(3010)), (OpResult::Succeeded, true));
        assert_eq!(exit_outcome(Some(1641)), (OpResult::Succeeded, true));
        assert_eq!(exit_outcome(Some(2)), (OpResult::Failed, false));
        assert_eq!(exit_outcome(None), (OpResult::Failed, false));
        assert_eq!(exit_outcome_strict(Some(1)), (OpResult::Failed, false));
        assert_eq!(exit_outcome_strict(Some(0)), (OpResult::Succeeded, false));
        assert_eq!(exit_outcome_strict(Some(3010)), (OpResult::Succeeded, true));
    }

    #[test]
    fn carpeta_por_kb_o_id() {
        let u = UpdateInfo {
            title: "Titulo raro / con signos".into(),
            kbs: vec!["KB5143579".into()],
            ..Default::default()
        };
        assert_eq!(folder_name(&u), "KB5143579");
        let u3 = UpdateInfo {
            kbs: vec!["KB5143579".into()],
            update_id: "1a2b3c4d-0000-1111-2222-333344445555".into(),
            ..Default::default()
        };
        assert_eq!(folder_name(&u3), "KB5143579_1a2b3c4d");
        let u2 = UpdateInfo {
            title: "Solo titulo / raro".into(),
            ..Default::default()
        };
        assert!(folder_name(&u2).starts_with("Solo titulo"));
    }
}
