//! Configuracion: lista negra de KB y opciones en `%APPDATA%\ferreupd\config.ini`.
//!
//! Formato:
//! ```ini
//! # ferreupd config
//! [blacklist]
//! KB5143579
//!
//! [options]
//! Offline=0
//! Manual=0
//! ```
//! Equivale al `wumgr.ini` de `WuMgr` (seccion `[Options]`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Default, Clone)]
pub struct Config {
    pub blacklist: Vec<String>,
    pub options: BTreeMap<String, String>,
    /// `config.ini` existe pero no se pudo leer: guardar encima borraria la lista negra.
    unreadable: bool,
    /// Lo que se conserva al guardar aunque ferreupd no lo use: comentarios de la
    /// cabecera, de la lista negra (sueltos, con el numero de KB que tenian delante, para
    /// volver a ponerlos en su sitio, y al final de una KB) y de `[options]` (al principio
    /// de la seccion: las opciones se guardan ordenadas), y las secciones desconocidas tal
    /// cual (con sus lineas en blanco).
    head_comments: Vec<String>,
    bl_comments: Vec<(usize, String)>,
    bl_notes: BTreeMap<String, String>,
    opt_comments: Vec<String>,
    extra: Vec<String>,
}

/// Primera linea de `config.ini` (la escribe `to_text`; no se guarda como comentario).
const HEADER: &str = "# ferreupd config";

/// KB de una linea de la lista negra (sin la nota). Solo cuentan las palabras con forma
/// de KB («KB5031234», «kb-5031234», «KB 5031234»): en «KB5031234 Windows 11 23H2» o
/// «KB5031234 x64» el resto es texto, no otras KB. Un numero suelto solo si es lo unico
/// de la linea («5031234», como lo escribe a mano mucha gente).
fn blacklist_line_kbs(body: &str) -> Vec<String> {
    let toks: Vec<&str> = body
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let kb_token = |t: &str| {
        let l = t.to_ascii_lowercase();
        l.strip_prefix("kb")
            .map(|r| r.trim_start_matches('-'))
            .is_some_and(digits)
    };
    if let [one] = toks.as_slice() {
        return if kb_token(one) || digits(one) {
            vec![normalize_kb(one)]
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        if kb_token(t) {
            out.push(normalize_kb(t));
        } else if t.eq_ignore_ascii_case("kb")
            && let Some(n) = toks.get(i + 1).filter(|n| digits(n))
        {
            out.push(format!("KB{n}"));
            i += 1;
        }
        i += 1;
    }
    out
}

/// Texto de `config.ini` en la codificacion con que se haya guardado: UTF-8 (con o sin
/// BOM), UTF-16 (con BOM, el «Unicode» del Bloc de notas, o sin el) o ANSI (con la pagina
/// de codigos de Windows).
pub fn decode_text(b: &[u8]) -> String {
    if let Some(r) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(r).into_owned();
    }
    let utf16 = |r: &[u8], le: bool| {
        let u: Vec<u16> = r
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| {
                if le {
                    u16::from_le_bytes(c)
                } else {
                    u16::from_be_bytes(c)
                }
            })
            .collect();
        String::from_utf16_lossy(&u)
    };
    if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(r, true);
    }
    if let Some(r) = b.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(r, false);
    }
    // UTF-16 LE sin BOM: un ini empieza por un caracter ASCII seguido de un 0.
    if b.len() >= 2 && b.len().is_multiple_of(2) && b[0] != 0 && b[1] == 0 {
        return utf16(b, true);
    }
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => ansi_to_string(b),
    }
}

/// Texto ANSI (pagina de codigos de Windows, p. ej. 1252) a `String`.
fn ansi_to_string(b: &[u8]) -> String {
    use windows::Win32::Globalization::{
        CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar,
    };
    let n = unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None) };
    if n <= 0 {
        return b.iter().map(|&c| c as char).collect();
    }
    let mut w = vec![0u16; n as usize];
    let n =
        unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w)) };
    String::from_utf16_lossy(&w[..n.max(0) as usize])
}

/// Repite `f` unas veces si Windows niega el acceso un momento (antivirus, indexador o
/// la otra instancia con el fichero abierto).
fn with_retry<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut wait = 30;
    for _ in 0..5 {
        match f() {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(wait));
                wait *= 2;
            }
            r => return r,
        }
    }
    f()
}

/// Carpeta base del perfil. Como administrador, la del sistema y nunca la variable de
/// entorno: la instancia elevada hereda el entorno de quien la lanza, que el usuario sin
/// elevar puede cambiar para llevarla a otra carpeta. Si el sistema no la da (perfil sin
/// cargar), `C:\ProgramData` (su `ferreupd` es la carpeta protegida) y, si tampoco, una
/// ruta no valida, para que leer y escribir fallen en vez de ir a otro sitio.
fn profile_base(id: &windows::core::GUID, vars: &[&str]) -> PathBuf {
    if crate::trust::is_elevated() {
        return crate::trust::known_folder(id)
            .or_else(|| {
                crate::trust::admin_work_dir()
                    .ok()
                    .and_then(|d| d.parent().map(Path::to_path_buf))
            })
            .unwrap_or_else(|| PathBuf::from("<sin perfil>"));
    }
    vars.iter()
        .find_map(|v| std::env::var_os(v).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    profile_base(
        &windows::Win32::UI::Shell::FOLDERID_RoamingAppData,
        &["APPDATA"],
    )
    .join("ferreupd")
    .join("config.ini")
}

/// Nombre anterior de la aplicacion (wumgr-rs): sus carpetas se trasladan a las nuevas.
pub const LEGACY_NAME: &str = "wumgr-rs";

/// Mueve `%APPDATA%\wumgr-rs` y `%LOCALAPPDATA%\wumgr-rs` a sus nombres nuevos si
/// estos aun no existen (primer arranque tras el cambio de nombre). Devuelve lo movido.
///
/// Nunca como administrador: son carpetas del perfil que controla el usuario sin elevar, y
/// mover cosas en ellas con privilegios podria acabar moviendo ficheros protegidos. La
/// siguiente vez que se abra sin elevar se hara.
pub fn migrate_legacy_dirs() -> Vec<String> {
    if crate::trust::is_elevated() {
        return Vec::new();
    }
    let mut moved = Vec::new();
    for var in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var).map(PathBuf::from) {
            moved.extend(migrate_in(&base, false));
        }
    }
    moved
}

/// Pasa `<base>\wumgr-rs` a `<base>\ferreupd`.
fn migrate_in(base: &Path, elevated: bool) -> Vec<String> {
    let mut moved = Vec::new();
    let old = base.join(LEGACY_NAME);
    let new = base.join("ferreupd");
    if !old.is_dir() {
        return moved;
    }
    // Renombrar la carpeta entera mueve el enlace si lo fuera, no su contenido.
    if !new.exists() && fs::rename(&old, &new).is_ok() {
        moved.push(format!("{} -> {}", old.display(), new.display()));
        return moved;
    }
    // No se pudo renombrar entera (algo abierto) o ya existen las dos: se pasa cada
    // elemento que falte en la nueva; lo que no se pueda, se intenta el proximo arranque.
    // Nunca como administrador ni a traves de enlaces: estas carpetas las controla el
    // usuario, y una union convertiria esto en mover ficheros protegidos.
    if elevated
        || crate::trust::has_reparse_point(&old)
        || crate::trust::has_reparse_point(&new)
        || fs::create_dir_all(&new).is_err()
    {
        return moved;
    }
    if let Ok(rd) = fs::read_dir(&old) {
        for e in rd.flatten() {
            let to = new.join(e.file_name());
            if !to.exists() && fs::rename(e.path(), &to).is_ok() {
                moved.push(format!("{} -> {}", e.path().display(), to.display()));
            }
        }
    }
    // Solo si ha quedado vacia.
    let _ = fs::remove_dir(&old);
    moved
}

/// Directorio de datos de trabajo del usuario (catalogo offline, descargas manuales sin
/// elevar). La instancia elevada no escribe aqui: usa [`crate::trust::admin_work_dir`].
pub fn data_dir() -> PathBuf {
    profile_base(
        &windows::Win32::UI::Shell::FOLDERID_LocalAppData,
        &["LOCALAPPDATA", "APPDATA"],
    )
    .join("ferreupd")
}

const CAB_NAME: &str = "wsusscn2.cab";

/// Donde se descarga `wsusscn2.cab`. Sin elevar, en [`data_dir`]; como administrador, en
/// la carpeta protegida (`C:\ProgramData\ferreupd`): descargar en el perfil del usuario
/// supone borrar y renombrar ficheros que otro programa suyo podria redirigir.
pub fn cab_download_path() -> Result<PathBuf, String> {
    if crate::trust::is_elevated() {
        Ok(crate::trust::admin_work_dir()?.join(CAB_NAME))
    } else {
        Ok(data_dir().join(CAB_NAME))
    }
}

/// El `wsusscn2.cab` que se usa para buscar: como administrador, el de la carpeta
/// protegida si ya existe; si no, el del usuario, que solo se lee (lo abre el servicio de
/// Windows Update, que comprueba su firma).
pub fn cab_path() -> PathBuf {
    if crate::trust::is_elevated()
        && let Ok(p) = cab_download_path()
        && p.is_file()
    {
        return p;
    }
    data_dir().join(CAB_NAME)
}

/// "5143579", "kb5143579", "KB-5143579" -> "KB5143579" ("" si no hay digitos).
///
/// Toma el numero que sigue a «KB» o, si no aparece, el primer grupo de digitos: con
/// "KB5031234 x64" o un titulo "2024-10 ... (KB5044284)" no se juntan otros numeros.
pub fn normalize_kb(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let after_kb = lower.match_indices("kb").find_map(|(i, _)| {
        let rest = s[i + 2..].trim_start_matches(['-', ' ']);
        rest.starts_with(|c: char| c.is_ascii_digit())
            .then_some(rest)
    });
    let from = match after_kb {
        Some(r) => r,
        None => match s.find(|c: char| c.is_ascii_digit()) {
            Some(i) => &s[i..],
            None => return String::new(),
        },
    };
    let digits: String = from.chars().take_while(char::is_ascii_digit).collect();
    format!("KB{digits}")
}

impl Config {
    pub fn load() -> Self {
        let p = config_path();
        match with_retry(|| fs::read(&p)) {
            Ok(b) => Self::parse(&decode_text(&b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => Self {
                unreadable: true,
                ..Self::default()
            },
        }
    }

    fn parse(txt: &str) -> Self {
        let mut cfg = Self::default();
        {
            let mut section = String::new();
            for line in txt.lines() {
                let l = line.trim();
                if l.starts_with('[') && l.ends_with(']') {
                    section = l[1..l.len() - 1].trim().to_lowercase();
                    if !matches!(section.as_str(), "blacklist" | "options") {
                        // Una linea en blanco antes de cada seccion (y solo una: las que
                        // ya hubiera al final de la anterior no se acumulan al guardar).
                        while cfg.extra.last().is_some_and(String::is_empty) {
                            cfg.extra.pop();
                        }
                        cfg.extra.push(String::new());
                        cfg.extra.push(l.to_string());
                    }
                    continue;
                }
                // Secciones que ferreupd no conoce: se guardan tal cual.
                if !matches!(section.as_str(), "" | "blacklist" | "options") {
                    cfg.extra.push(line.trim_end().to_string());
                    continue;
                }
                if l.is_empty() {
                    continue;
                }
                if l.starts_with('#') || l.starts_with(';') {
                    match section.as_str() {
                        "blacklist" => cfg.bl_comments.push((cfg.blacklist.len(), l.to_string())),
                        "options" => cfg.opt_comments.push(l.to_string()),
                        _ if l != HEADER => cfg.head_comments.push(l.to_string()),
                        _ => {}
                    }
                    continue;
                }
                if section == "blacklist" {
                    // Sin comentarios al final ("KB123 # motivo 2025" no es KB1232025), que
                    // se conservan como nota de la (ultima) KB de la linea.
                    let (body, note) = match l.find(['#', ';']) {
                        Some(i) => (&l[..i], Some(l[i..].trim())),
                        None => (l, None),
                    };
                    // Varias KB en una linea ("KB1 KB2" o "KB1, KB2"): todas.
                    let mut last = None;
                    for kb in blacklist_line_kbs(body) {
                        if !cfg.blacklist.contains(&kb) {
                            cfg.blacklist.push(kb.clone());
                        }
                        last = Some(kb);
                    }
                    if let (Some(kb), Some(n)) = (last, note) {
                        cfg.bl_notes.insert(kb, n.to_string());
                    }
                } else if section == "options"
                    && let Some((k, v)) = l.split_once('=')
                {
                    cfg.options
                        .insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }
        while cfg.extra.last().is_some_and(String::is_empty) {
            cfg.extra.pop();
        }
        cfg
    }

    /// Texto de `config.ini` (lo que escribe `save`).
    fn to_text(&self) -> String {
        let mut s = format!("{HEADER}\n");
        for c in &self.head_comments {
            s.push_str(c);
            s.push('\n');
        }
        s.push_str("[blacklist]\n");
        // Cada comentario suelto delante de la KB que tenia detras (si se han quitado KB,
        // los que se quedan sin ella van al final).
        let mut comments = self.bl_comments.iter().peekable();
        for (i, kb) in self.blacklist.iter().enumerate() {
            while let Some((_, c)) = comments.next_if(|(pos, _)| *pos <= i) {
                s.push_str(c);
                s.push('\n');
            }
            s.push_str(kb);
            if let Some(n) = self.bl_notes.get(kb) {
                s.push(' ');
                s.push_str(n);
            }
            s.push('\n');
        }
        for (_, c) in comments {
            s.push_str(c);
            s.push('\n');
        }
        if !self.options.is_empty() || !self.opt_comments.is_empty() {
            s.push_str("\n[options]\n");
            for c in &self.opt_comments {
                s.push_str(c);
                s.push('\n');
            }
            for (k, v) in &self.options {
                s.push_str(k);
                s.push('=');
                s.push_str(v);
                s.push('\n');
            }
        }
        for l in &self.extra {
            s.push_str(l);
            s.push('\n');
        }
        s
    }

    pub fn save(&self) -> std::io::Result<PathBuf> {
        let p = config_path();
        if crate::trust::elevated_through_link(&p) {
            return Err(std::io::Error::other(tf!(
                "{} pasa por un enlace o una unión; como administrador no se guarda ahí",
                p.display()
            )));
        }
        if self.unreadable {
            return Err(std::io::Error::other(tf!(
                "no se pudo leer {}; no se guarda para no perder la lista negra",
                p.display()
            )));
        }
        let s = self.to_text();
        // Como administrador, sobre handles comprobados (ver `write_profile_file`): el
        // temporal y el renombrado no van por ruta, que se podria redirigir a otra carpeta.
        if crate::trust::is_elevated() {
            with_retry(|| crate::trust::write_profile_file(&p, s.as_bytes()))?;
            return Ok(p);
        }
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir)?;
        }
        // Escritura atomica: un corte a mitad no deja el fichero truncado.
        // `sync_all` antes de renombrar: si no, tras un corte de luz el renombrado podria
        // estar en disco y el contenido no (fichero vacio).
        let tmp = p.with_extension("ini.tmp");
        with_retry(|| {
            use std::io::Write;
            let mut f = fs::File::create(&tmp)?;
            f.write_all(s.as_bytes())?;
            f.sync_all()
        })?;
        with_retry(|| fs::rename(&tmp, &p))?;
        Ok(p)
    }

    pub fn contains(&self, kb: &str) -> bool {
        let k = normalize_kb(kb);
        !k.is_empty() && self.blacklist.contains(&k)
    }

    /// Devuelve true si la ha anadido (false si ya estaba o no era valida).
    pub fn add(&mut self, kb: &str) -> bool {
        let k = normalize_kb(kb);
        if k.is_empty() || self.blacklist.contains(&k) {
            return false;
        }
        self.blacklist.push(k);
        true
    }

    /// Devuelve true si la ha quitado.
    pub fn remove(&mut self, kb: &str) -> bool {
        let k = normalize_kb(kb);
        let before = self.blacklist.len();
        self.blacklist.retain(|x| *x != k);
        self.blacklist.len() != before
    }

    /// Valor de una opcion; el nombre no distingue mayusculas (como en los .ini de
    /// Windows): `autorun=1` escrito a mano vale igual que `AutoRun=1`.
    fn option(&self, name: &str) -> Option<&String> {
        self.options.get(name).or_else(|| {
            self.options
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v)
        })
    }

    pub fn get(&self, name: &str, def: &str) -> String {
        self.option(name)
            .cloned()
            .unwrap_or_else(|| def.to_string())
    }

    pub fn get_int(&self, name: &str, def: i32) -> i32 {
        self.option(name)
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(def)
    }

    /// Un salto de linea en el valor (p. ej. un `-online` con `\n`) añadiria lineas al
    /// fichero: se cambia por un espacio.
    pub fn set(&mut self, name: &str, value: &str) {
        let clean = |s: &str| s.replace(['\r', '\n'], " ").trim().to_string();
        let name = clean(name);
        self.options
            .retain(|k, _| !k.eq_ignore_ascii_case(&name) || *k == name);
        self.options.insert(name, clean(value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    /// Al guardar no se pierden los comentarios, las notas de cada KB, las secciones que
    /// ferreupd no conoce ni la segunda KB de una linea.
    #[test]
    fn guarda_sin_perder_lo_que_no_usa() {
        let txt = "# ferreupd config\n[blacklist]\n# las que rompen la impresora\nKB1 KB2, kb3 # motivo\n\n[options]\nTheme=dark\n\n[mio]\nclave=valor ; nota\n";
        let c = Config::parse(txt);
        assert_eq!(c.blacklist, ["KB1", "KB2", "KB3"]);
        let out = c.to_text();
        assert!(out.contains("# las que rompen la impresora\n"), "{out}");
        assert!(out.contains("KB3 # motivo\n"), "{out}");
        assert!(out.contains("\n[mio]\nclave=valor ; nota\n"), "{out}");
        assert!(out.contains("Theme=dark\n"), "{out}");
        // Guardar dos veces da lo mismo.
        assert_eq!(Config::parse(&out).to_text(), out);
    }

    #[test]
    fn codificaciones_del_ini() {
        // UTF-16 LE sin BOM.
        let w: Vec<u8> = "[options]\r\nA=1"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode_text(&w), "[options]\r\nA=1");
        // ANSI (1252 en este equipo): no es UTF-8.
        let ansi = b"A=Espa\xf1a";
        assert!(decode_text(ansi).starts_with("A=Espa"));
        assert!(!decode_text(ansi).contains('\0'));
    }

    #[test]
    fn migracion_por_elementos_sin_uniones() {
        let base = std::env::temp_dir().join(format!("ferreupd-mig-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("wumgr-rs")).unwrap();
        fs::create_dir_all(base.join("ferreupd")).unwrap();
        fs::write(base.join("wumgr-rs").join("config.ini"), "x").unwrap();
        // Las dos existen: se pasa el fichero y la antigua, vacia, se borra.
        assert_eq!(migrate_in(&base, false).len(), 1);
        assert!(base.join("ferreupd").join("config.ini").exists());
        assert!(!base.join("wumgr-rs").exists());
        // Como administrador no se pasa nada elemento a elemento.
        fs::create_dir_all(base.join("wumgr-rs")).unwrap();
        fs::write(base.join("wumgr-rs").join("a.txt"), "x").unwrap();
        assert_eq!(migrate_in(&base, true), [] as [String; 0]);
        assert!(base.join("wumgr-rs").join("a.txt").exists());
        // La antigua es una union a otra carpeta: su contenido no se mueve.
        let target = base.join("protegida");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("b.txt"), "x").unwrap();
        fs::remove_dir_all(base.join("wumgr-rs")).unwrap();
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(base.join("wumgr-rs"))
            .arg(&target)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok);
        assert_eq!(migrate_in(&base, false), [] as [String; 0]);
        assert!(target.join("b.txt").exists());
        let _ = fs::remove_dir(base.join("wumgr-rs"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn opciones_sin_mayusculas_ni_saltos() {
        let mut c = Config::parse("[options]\nautorun=1\n");
        assert_eq!(c.get_int("AutoRun", 0), 1);
        c.set("AutoRun", "0");
        assert_eq!(c.options.len(), 1);
        assert_eq!(c.get_int("autorun", 1), 0);
        c.set("Online", "svc\r\n[blacklist]\nKB1");
        assert_eq!(c.get("Online", ""), "svc  [blacklist] KB1");
        assert_eq!(
            Config::parse(&{
                let mut s = String::from("[options]\n");
                for (k, v) in &c.options {
                    let _ = writeln!(s, "{k}={v}");
                }
                s
            })
            .blacklist,
            [] as [String; 0]
        );
    }

    #[test]
    fn normaliza_kb() {
        assert_eq!(normalize_kb("5143579"), "KB5143579");
        assert_eq!(normalize_kb("kb5143579"), "KB5143579");
        assert_eq!(normalize_kb(" KB-5143579 "), "KB5143579");
        assert_eq!(normalize_kb("abc"), "");
        assert_eq!(normalize_kb(""), "");
        // Texto detras o delante: no se juntan otros numeros.
        assert_eq!(normalize_kb("KB5031234 x64"), "KB5031234");
        assert_eq!(normalize_kb("5031234 x64"), "KB5031234");
        assert_eq!(
            normalize_kb("2024-10 Actualización acumulativa (KB5044284)"),
            "KB5044284"
        );
        assert_eq!(normalize_kb("kb 5044284"), "KB5044284");
    }

    /// Un config.ini en ANSI o en UTF-16 conserva la lista negra (antes se leia como
    /// vacio y el siguiente guardado la borraba).
    #[test]
    fn lee_ansi_y_utf16() {
        let mut ansi = b"# configuraci\xf3n\n[blacklist]\nKB5000001\n".to_vec();
        ansi.extend_from_slice(b"[options]\nManual=1\n");
        let c = Config::parse(&decode_text(&ansi));
        assert_eq!(c.blacklist, vec!["KB5000001".to_string()]);
        assert_eq!(c.get_int("Manual", 0), 1);

        let txt = "[blacklist]\r\nKB5000002\r\n";
        let mut le = vec![0xFF, 0xFE];
        for u in txt.encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
        }
        let c = Config::parse(&decode_text(&le));
        assert_eq!(c.blacklist, vec!["KB5000002".to_string()]);

        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(b"[blacklist]\nKB5000003\n");
        assert_eq!(
            Config::parse(&decode_text(&bom)).blacklist,
            vec!["KB5000003".to_string()]
        );
    }

    /// Si no se pudo leer, guardar no toca el fichero.
    #[test]
    fn no_guarda_lo_que_no_pudo_leer() {
        let c = Config {
            unreadable: true,
            ..Config::default()
        };
        assert!(c.save().is_err());
    }

    #[test]
    fn alta_baja_y_consulta() {
        let mut c = Config::default();
        assert!(c.add("kb123"));
        assert!(!c.add("123"));
        assert!(c.contains("123"));
        assert!(!c.contains("999"));
        assert!(c.remove("KB123"));
        assert!(!c.remove("123"));
        assert!(!c.contains("123"));
    }

    /// Texto detras de una KB que no es otra KB: «Windows 11 23H2», «x64».
    #[test]
    fn lista_negra_con_texto_detras() {
        let c = Config::parse(
            "[blacklist]\nKB5031234 Windows 11 23H2 # motivo\nKB5000001 x64\n5000002\nKB 5000003, kb-5000004\nWindows 11\n",
        );
        assert_eq!(
            c.blacklist,
            [
                "KB5031234",
                "KB5000001",
                "KB5000002",
                "KB5000003",
                "KB5000004"
            ]
        );
        assert_eq!(
            c.bl_notes.get("KB5031234").map(String::as_str),
            Some("# motivo")
        );
    }

    /// Los comentarios siguen en su sitio al guardar: cabecera, entre KB y en [options];
    /// y las lineas en blanco de una seccion desconocida.
    #[test]
    fn comentarios_en_su_sitio() {
        let txt = "# ferreupd config\n# mio\n[blacklist]\nKB1\n# antes de KB2\nKB2\n# final\n\n[options]\n; tema\nTheme=dark\n\n[mio]\na=1\n\nb=2\n";
        let c = Config::parse(txt);
        let out = c.to_text();
        assert_eq!(out, txt);
        assert_eq!(Config::parse(&out).to_text(), out);
    }

    #[test]
    fn lista_negra_con_comentarios() {
        let c = Config::parse(
            "[blacklist]\nKB5143579 # rompe el audio (2025)\nKB1 ; otro\n# KB999\n[options]\nManual=1\n",
        );
        assert_eq!(
            c.blacklist,
            vec!["KB5143579".to_string(), "KB1".to_string()]
        );
        assert_eq!(c.get_int("Manual", 0), 1);
    }

    #[test]
    fn opciones_tipadas() {
        let mut c = Config::default();
        assert_eq!(c.get_int("Manual", 0), 0);
        c.set("Manual", "1");
        c.set("Source", "Windows Update");
        assert_eq!(c.get_int("Manual", 0), 1);
        assert_eq!(c.get("Source", ""), "Windows Update");
        assert_eq!(c.get_int("AutoUpdate", 2), 2);
    }
}
