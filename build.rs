//! Incrusta icono + VERSIONINFO + manifest de Windows en el .exe usando `windres` (MinGW).
//!
//! El manifest se compila como `default-manifest.o` propio dentro de `OUT_DIR` y se
//! pasa a gcc con `-B<OUT_DIR>`: la spec de MinGW-W64 autoenlaza `default-manifest.o`
//! y asi se sustituye el de la libreria (evita el error de ld "multiple non-default
//! manifests" y de paso incluye Common-Controls 6 + `PerMonitorV2`).
//!
//! `windres` se busca en `WINDRES`, en el PATH y en el paquete `WinGet` de `WinLibs`. Sin el
//! manifest el exe sale con controles antiguos, sin `TaskDialog` ni escalado por monitor y
//! sin pedir el nivel de ejecucion correcto: si falta `windres`, falla o no se pueden
//! leer los recursos, la compilacion falla. Para compilar aun asi sin recursos (pruebas),
//! `FERREUPD_SIN_RECURSOS=1`.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Localiza `windres.exe`: variable WINDRES, PATH o paquete `WinLibs` de `WinGet`.
fn find_windres() -> Option<PathBuf> {
    if let Ok(v) = env::var("WINDRES") {
        let p = PathBuf::from(v);
        if p.is_file() {
            return Some(p);
        }
    }
    let path = env::var_os("PATH").unwrap_or_default();
    for dir in env::split_paths(&path) {
        let c = dir.join("windres.exe");
        if c.is_file() {
            return Some(c);
        }
    }
    let local = env::var_os("LOCALAPPDATA")?;
    let pkgs = PathBuf::from(local)
        .join("Microsoft")
        .join("WinGet")
        .join("Packages");
    for e in fs::read_dir(pkgs).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.contains("winlibs") {
            let c = e.path().join("mingw64").join("bin").join("windres.exe");
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

fn windres(windres_exe: &Path, out_dir: &Path, rc_path: &str, obj_name: &str, link: bool) -> bool {
    let obj = out_dir.join(obj_name);
    // `windres` invoca a gcc para preprocesar: su directorio bin debe estar en PATH.
    let mut path = OsString::new();
    if let Some(bin) = windres_exe.parent() {
        path.push(bin);
        path.push(";");
    }
    path.push(env::var_os("PATH").unwrap_or_default());
    // Formato del objeto segun el destino: un windres de 32 bits no debe generar un
    // objeto que el enlazador de 64 rechace (o al reves).
    let target = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "pe-i386",
        _ => "pe-x86-64",
    };
    let output = Command::new(windres_exe)
        .env("PATH", path)
        .args(["-F", target, "-I", "assets", "-i", rc_path, "-o"])
        .arg(&obj)
        .args(["-O", "coff"])
        .output();
    match output {
        Ok(o) if o.status.success() => {
            if link {
                println!("cargo:rustc-link-arg={}", obj.display());
            }
            true
        }
        Ok(o) => {
            eprintln!(
                "windres fallo ({:?}) con {rc_path}: {}",
                o.status.code(),
                String::from_utf8_lossy(&o.stderr).trim()
            );
            false
        }
        Err(e) => {
            eprintln!("no se pudo ejecutar {}: {e}", windres_exe.display());
            false
        }
    }
}

/// Sin recursos: error que para la compilacion, salvo con `FERREUPD_SIN_RECURSOS=1`
/// (entonces solo un aviso).
fn no_resources(why: &str) -> ! {
    if env::var("FERREUPD_SIN_RECURSOS").is_ok_and(|v| v == "1") {
        println!("cargo:warning={why}: el exe se genera sin icono ni manifest");
        std::process::exit(0);
    }
    eprintln!(
        "{why}: el exe saldria sin icono ni manifest (controles antiguos, sin TaskDialog ni \
         escalado por monitor).\nInstala MinGW (ver «Compilar» en el README) o, solo para \
         pruebas, compila con FERREUPD_SIN_RECURSOS=1."
    );
    std::process::exit(1);
}

fn main() {
    println!("cargo:rerun-if-env-changed=FERREUPD_SIN_RECURSOS");
    println!("cargo:rerun-if-changed=assets/ferreupd.rc");
    println!("cargo:rerun-if-changed=assets/ferreupd.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=assets/ferreupd.manifest");
    // Traducciones: añadir o cambiar un lang/*.po vuelve a compilar el programa.
    println!("cargo:rerun-if-changed=lang");
    // Con MSVC los objetos de windres y el `-B` para el manifest no sirven: saldria un exe
    // sin manifest (controles antiguos, sin TaskDialog ni escalado por monitor) sin
    // ningun aviso. Mejor parar con una explicacion.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        eprintln!(
            "ferreupd se compila con el target GNU (x86_64-pc-windows-gnu), no con MSVC.\n\
             Instala MinGW y el toolchain GNU (ver «Compilar» en el README):\n  \
             rustup toolchain install stable-x86_64-pc-windows-gnu\n  \
             rustup override set stable-x86_64-pc-windows-gnu"
        );
        std::process::exit(1);
    }
    // Instalar windres (o cambiar WINDRES) despues de una compilacion sin el debe
    // volver a ejecutar esto; si no, el exe seguiria sin icono ni manifest.
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=PATH");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    // La version sale de Cargo.toml: "@VER@" (0.5.0), "@VER4@" (0.5.0.0) y "@VERC@" (0,5,0,0).
    // Las de cuatro numeros salen de MAJOR.MINOR.PATCH: una version "0.6.0-beta.1" no
    // vale en VERSIONINFO ni en el manifest.
    let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let num = |k: &str| {
        env::var(k)
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0)
    };
    let (maj, min, pat) = (
        num("CARGO_PKG_VERSION_MAJOR"),
        num("CARGO_PKG_VERSION_MINOR"),
        num("CARGO_PKG_VERSION_PATCH"),
    );
    let ver4 = format!("{maj}.{min}.{pat}.0");
    let verc = ver4.replace('.', ",");
    let fill = |src: &str, dst: &str| -> PathBuf {
        let t = fs::read_to_string(src)
            .unwrap_or_else(|e| no_resources(&format!("no se puede leer {src} ({e})")));
        let t = t
            .replace("@VER4@", &ver4)
            .replace("@VERC@", &verc)
            .replace("@VER@", &ver);
        let p = out.join(dst);
        fs::write(&p, t).unwrap_or_else(|e| {
            no_resources(&format!("no se puede escribir {} ({e})", p.display()))
        });
        p
    };
    let manifest = fill("assets/ferreupd.manifest", "ferreupd.manifest");
    let res_rc = fill("assets/ferreupd.rc", "ferreupd.rc");
    if !Path::new("assets/ferreupd.ico").is_file() {
        no_resources("falta assets/ferreupd.ico");
    }
    let manifest_rc = out.join("manifest.rc");
    let manifest_esc = manifest.to_string_lossy().replace('\\', "/");
    fs::write(&manifest_rc, format!("1 24 \"{manifest_esc}\"\n")).unwrap_or_else(|e| {
        no_resources(&format!(
            "no se puede escribir {} ({e})",
            manifest_rc.display()
        ))
    });

    let Some(wr) = find_windres() else {
        no_resources("windres no encontrado");
    };
    let ok_res = windres(&wr, &out, &res_rc.to_string_lossy(), "ferreupd-res.o", true);
    let ok_man = windres(
        &wr,
        &out,
        &manifest_rc.to_string_lossy(),
        "default-manifest.o",
        false,
    );
    if ok_res && ok_man {
        // Que gcc encuentre primero nuestro default-manifest.o (el de MinGW tiene el mismo nombre).
        println!("cargo:rustc-link-arg=-B{}", out.display());
    } else {
        no_resources("windres fallo");
    }
}
