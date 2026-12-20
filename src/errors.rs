//! Explicacion de codigos de error de Windows Update.
//!
//! La tabla (`errors_table.rs`) se genera desde `wumgr/UpdateErrors.cs` del
//! proyecto original (379 codigos). Encima anadimos "pistas" accionables para
//! los codigos que mas veces han aparecido en la practica.

use crate::errors_table;

/// Descripcion del codigo (de la tabla de `WuMgr`). Sin el codigo delante: quien la
/// muestra ya lo pone (antes salia «0x…: Unknown Error: 0x…»).
pub fn describe(code: u32) -> String {
    match errors_table::lookup(code) {
        Some(s) => s.to_string(),
        None => t!("sin descripción en la tabla de errores de Windows Update").to_string(),
    }
}

pub fn hint(code: u32) -> Option<&'static str> {
    Some(match code {
        0x800f081f => t!(
            "CBS_E_SOURCE_MISSING / CBS_E_NOT_FOUND: al almacen de componentes le faltan piezas que la actualizacion necesita.\n\
             Pasos: 1) revisar C:\\Windows\\Logs\\CBS\\CBS.log (buscar el id de la actualizacion, p.ej. 0x800f081f / 'Could not find ... in package');\n\
                    2) DISM /Online /Cleanup-Image /RestoreHealth y sfc /scannow (admin);\n\
                    3) si DISM devuelve 0x800f0915, restaurar con una fuente (/Source:WIM:...) o reparacion in-place con ISO."
        ),
        0x800f0915 => t!(
            "CBS_E_REPAIR_CONTENT_MISSING: Windows no encuentra en Windows Update el contenido para reparar el almacen.\n\
             Requiere fuente: DISM /Online /Cleanup-Image /RestoreHealth /Source:WIM:<install.wim>:1 /LimitAccess, o reparacion in-place con ISO de la misma version."
        ),
        0x800736b3 => t!(
            "ERROR_SXS_ASSEMBLY_NOT_FOUND: se referencia un ensamblado que ya no existe en WinSxS. Suele acompanar a un paquete a medio aplicar; no se puede desinstalar."
        ),
        0x80240016 => t!(
            "WU_E_INSTALL_NOT_ALLOWED: Windows Update ya esta haciendo otra operacion. Puede ser una que se cancelo y que Windows aun no ha terminado (ferreupd la deja de esperar a los 10 minutos), una instalacion de Windows o un reinicio pendiente.\n\
             Espera unos minutos y vuelve a intentarlo; si sigue, reinicia el equipo."
        ),
        0x80240022 => t!(
            "WU_E_ALL_UPDATES_FAILED: todas las actualizaciones de la operacion fallaron (mirar el error por actualizacion)."
        ),
        0x80240044 => t!(
            "WU_E_NOT_ADMIN / falta de permisos: la operacion de descarga/instalacion requiere ejecutar como administrador."
        ),
        0x80244018 => t!(
            "WU_E_PT_HTTP_STATUS_FORBIDDEN: el servidor respondio 403 a la descarga (proxy/filtro o servidor de update)."
        ),
        0x80244022 => t!(
            "WU_E_PT_HTTP_STATUS_SERVICE_UNAVAIL: el servicio de update no esta disponible temporalmente (503)."
        ),
        0x80070005 => t!(
            "E_ACCESSDENIED: acceso denegado (permisos o carpeta en uso, p.ej. C:\\Windows\\SoftwareDistribution)."
        ),
        0x800f0821 => {
            t!("CBS_E_DEPENDENCY_NOT_FOUND: falta un paquete del que depende la actualizacion.")
        }
        0x800f0805 => t!("CBS_E_INVALID_PACKAGE: paquete (.mum/.cab) invalido en el almacen."),
        0x80070422 => t!(
            "ERROR_SERVICE_DISABLED: el servicio Windows Update (wuauserv) esta deshabilitado.\n\
             Habilitarlo en la pestana Herramientas de ferreupd, o como administrador: sc config wuauserv start= demand"
        ),
        _ => return None,
    })
}
