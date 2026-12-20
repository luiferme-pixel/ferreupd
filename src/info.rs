//! Datos del sistema leidos del registro (equivalente minimo a lo que `WuMgr`
//! muestra en su cabecera).

use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

/// Resumen del sistema para la cabecera de la GUI y `ferreupd info`.
pub struct SysInfo {
    pub product: String,
    pub edition: String,
    pub display_version: String,
    pub build: String,
    pub ubr: u32,
    pub reboot_cbs: bool,
    pub reboot_wu: bool,
    /// Ficheros que Windows sustituira al reiniciar (`PendingFileRenameOperations`).
    pub reboot_files: bool,
}

impl SysInfo {
    pub fn reboot_pending(&self) -> bool {
        self.reboot_cbs || self.reboot_wu || self.reboot_files
    }

    /// Nombre comercial coherente con la build (Windows 10 y 11 comparten `ProductName` en el registro).
    pub fn product_name(&self) -> String {
        let mut name = self.product.clone();
        if let Ok(build) = self.build.parse::<u32>()
            && build >= 22000
        {
            name = name.replace("Windows 10", "Windows 11");
        }
        name
    }
}

pub fn get() -> SysInfo {
    let mut s = SysInfo {
        product: String::new(),
        edition: String::new(),
        display_version: String::new(),
        build: String::new(),
        ubr: 0,
        reboot_cbs: false,
        reboot_wu: false,
        reboot_files: false,
    };
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(k) = hklm.open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion") {
        s.product = k.get_value("ProductName").unwrap_or_default();
        s.edition = k.get_value("EditionID").unwrap_or_default();
        s.display_version = k.get_value("DisplayVersion").unwrap_or_default();
        s.build = k.get_value("CurrentBuild").unwrap_or_default();
        s.ubr = k.get_value("UBR").unwrap_or(0);
    }
    s.reboot_cbs = hklm
        .open_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\RebootPending")
        .is_ok();
    s.reboot_wu = hklm
        .open_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsUpdate\\Auto Update\\RebootRequired")
        .is_ok();
    s.reboot_files = hklm
        .open_subkey("SYSTEM\\CurrentControlSet\\Control\\Session Manager")
        .is_ok_and(|k| {
            [
                "PendingFileRenameOperations",
                "PendingFileRenameOperations2",
            ]
            .iter()
            .any(|v| {
                k.get_value::<Vec<String>, _>(v)
                    .is_ok_and(|l| l.iter().any(|x| !x.trim().is_empty()))
            })
        });
    s
}

pub fn print() {
    let s = get();
    if s.product.is_empty() {
        println!("{}", t!("No se pudo leer CurrentVersion del registro"));
    } else {
        println!("{}", tf!("Producto : {} ({})", s.product_name(), s.edition));
        println!(
            "{}",
            tf!(
                "Versión  : {}  build {}.{}",
                s.display_version,
                s.build,
                s.ubr
            )
        );
    }
    let yes_no = |b: bool| if b { t!("sí") } else { "no" };
    println!(
        "{}",
        tf!("Reinicio pendiente (CBS) : {}", yes_no(s.reboot_cbs))
    );
    println!(
        "{}",
        tf!("Reinicio pendiente (WU)  : {}", yes_no(s.reboot_wu))
    );
    println!(
        "{}",
        tf!("Reinicio pendiente (ficheros) : {}", yes_no(s.reboot_files))
    );
}
