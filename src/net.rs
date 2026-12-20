//! Descargas HTTP(S) con `WinHTTP` (sin dependencias externas).
//!
//! Se usa para el catalogo offline `wsusscn2.cab` y para el modo
//! "Descarga/instalacion manual" de `WuMgr`.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTP_PORT, INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_CONTENT_RANGE, WINHTTP_QUERY_ETAG, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LAST_MODIFIED, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::PCWSTR;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Handle de `WinHTTP` que se cierra solo.
struct H(*mut c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct Url {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(u: &str) -> Result<Url, String> {
    let u = u.trim();
    let (https, rest) = if let Some(r) = u.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = u.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(tf!("URL no soportada: {u}"));
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => match rest.find('?') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        },
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>().map_err(|_| tf!("puerto no valido: {p}"))?,
        ),
        None => (
            hostport.to_string(),
            if https {
                INTERNET_DEFAULT_HTTPS_PORT
            } else {
                INTERNET_DEFAULT_HTTP_PORT
            },
        ),
    };
    if host.is_empty() {
        return Err(tf!("URL sin host: {u}"));
    }
    let path = if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    };
    Ok(Url {
        https,
        host,
        port,
        path,
    })
}

fn resolve_location(base: &Url, loc: &str) -> String {
    let loc = loc.trim();
    // El esquema no distingue mayusculas («HTTPS://...» es absoluta); se deja en
    // minusculas, que es como lo entiende `parse_url`.
    let lower = loc.get(..8).unwrap_or(loc).to_ascii_lowercase();
    if lower.starts_with("https://") {
        return format!("https://{}", &loc[8..]);
    }
    if lower.starts_with("http://") {
        return format!("http://{}", &loc[7..]);
    }
    let scheme = if base.https { "https" } else { "http" };
    // «//servidor/ruta»: mismo esquema, otro servidor.
    if let Some(rest) = loc.strip_prefix("//") {
        return format!("{scheme}://{rest}");
    }
    let default_port = if base.https {
        INTERNET_DEFAULT_HTTPS_PORT
    } else {
        INTERNET_DEFAULT_HTTP_PORT
    };
    let host = if base.port == default_port {
        base.host.clone()
    } else {
        format!("{}:{}", base.host, base.port)
    };
    if loc.starts_with('/') {
        format!("{scheme}://{host}{loc}")
    } else {
        let dir = match base.path.rfind('/') {
            Some(i) => &base.path[..=i],
            None => "/",
        };
        format!("{scheme}://{host}{dir}{loc}")
    }
}

fn query_string(request: *mut c_void, level: u32) -> Option<String> {
    let mut buf = vec![0u16; 2048];
    for _ in 0..2 {
        let mut len = (buf.len() * 2) as u32;
        let ok = unsafe {
            WinHttpQueryHeaders(
                request,
                level,
                PCWSTR::null(),
                Some(buf.as_mut_ptr().cast::<c_void>()),
                &raw mut len,
                std::ptr::null_mut(),
            )
        };
        if ok.is_ok() {
            let n = (len as usize / 2).min(buf.len());
            return Some(String::from_utf16_lossy(&buf[..n]));
        }
        // ERROR_INSUFFICIENT_BUFFER: `len` trae los bytes necesarios.
        let need = len as usize / 2 + 1;
        if need <= buf.len() {
            return None;
        }
        buf.resize(need, 0);
    }
    None
}

fn query_u32(request: *mut c_void, level: u32) -> Option<u32> {
    let mut val: u32 = 0;
    let mut len = 4u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            level,
            PCWSTR::null(),
            Some((&raw mut val).cast::<c_void>()),
            &raw mut len,
            std::ptr::null_mut(),
        )
    };
    ok.ok().map(|()| val)
}

/// Handle de la peticion, compartido con el hilo que vigila «Cancelar»: ese hilo lo
/// cierra para cortar una llamada bloqueante de `WinHTTP` (abrir la conexion, esperar la
/// respuesta o leer pueden tardar hasta los tiempos maximos de `WinHTTP`).
struct ReqH<'a> {
    slot: &'a AtomicPtr<c_void>,
}

impl ReqH<'_> {
    fn get(&self) -> *mut c_void {
        self.slot.load(Ordering::Acquire)
    }
}

impl Drop for ReqH<'_> {
    fn drop(&mut self) {
        close_slot(self.slot);
    }
}

fn close_slot(slot: &AtomicPtr<c_void>) {
    let h = slot.swap(std::ptr::null_mut(), Ordering::AcqRel);
    if !h.is_null() {
        unsafe {
            let _ = WinHttpCloseHandle(h);
        }
    }
}

/// Respuesta HTTP abierta: mantiene viva la peticion y sus handles padre.
struct Resp<'a> {
    request: ReqH<'a>,
    _conn: H,
    _sess: H,
    status: u32,
    location: Option<String>,
    total: u64,
    etag: Option<String>,
    last_modified: Option<String>,
    content_range: Option<String>,
}

/// `range`: pedir desde el byte indicado, con `If-Range` si hay validador (si el fichero
/// del servidor ha cambiado, responde 200 con el fichero entero en vez de 206).
fn open_request<'a>(
    u: &Url,
    range: Option<(u64, Option<&str>)>,
    slot: &'a AtomicPtr<c_void>,
    cancel: &AtomicBool,
) -> Result<Resp<'a>, String> {
    unsafe {
        let agent = wide(concat!("ferreupd/", env!("CARGO_PKG_VERSION")));
        let mut session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            session = WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        if session.is_null() {
            session = WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        let sess = H(session);
        if sess.0.is_null() {
            return Err(t!("no se pudo iniciar WinHTTP").into());
        }
        let _ = WinHttpSetTimeouts(sess.0, 15000, 15000, 30000, 60000);
        // Las redirecciones las sigue este codigo (y no deja pasar de https a http); sin
        // esto WinHTTP las seguiria solo con su politica por defecto.
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        let _ = WinHttpSetOption(Some(sess.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never));
        let whost = wide(&u.host);
        let conn = H(WinHttpConnect(sess.0, PCWSTR(whost.as_ptr()), u.port, 0));
        if conn.0.is_null() {
            return Err(tf!("no se puede conectar con {}", u.host));
        }
        let verb = wide("GET");
        let path = wide(&u.path);
        let flags = if u.https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let raw = WinHttpOpenRequest(
            conn.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if raw.is_null() {
            return Err(t!("no se pudo crear la petición HTTP").into());
        }
        slot.store(raw, Ordering::Release);
        let req = ReqH { slot };
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        let cancelled_or = |e: String| {
            if cancel.load(Ordering::Relaxed) {
                CANCELLED.to_string()
            } else {
                e
            }
        };
        let headers: Option<Vec<u16>> = range.map(|(from, validator)| {
            let mut h = format!("Range: bytes={from}-");
            if let Some(v) = validator {
                let _ = write!(h, "\r\nIf-Range: {v}");
            }
            h.encode_utf16().collect()
        });
        WinHttpSendRequest(req.get(), headers.as_deref(), None, 0, 0, 0)
            .map_err(|e| cancelled_or(tf!("envío HTTP: {e}")))?;
        WinHttpReceiveResponse(req.get(), std::ptr::null_mut())
            .map_err(|e| cancelled_or(tf!("respuesta HTTP: {e}")))?;
        let r = req.get();
        let status =
            query_u32(r, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER).unwrap_or(0);
        let location = query_string(r, WINHTTP_QUERY_LOCATION);
        // Como texto: WINHTTP_QUERY_FLAG_NUMBER solo da 32 bits (ficheros de mas de 4 GB).
        let total = query_string(r, WINHTTP_QUERY_CONTENT_LENGTH)
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        Ok(Resp {
            etag: query_string(r, WINHTTP_QUERY_ETAG),
            last_modified: query_string(r, WINHTTP_QUERY_LAST_MODIFIED),
            content_range: query_string(r, WINHTTP_QUERY_CONTENT_RANGE),
            request: req,
            _conn: conn,
            _sess: sess,
            status,
            location,
            total,
        })
    }
}

/// Error de una descarga cancelada. Es una marca interna (no se muestra ni se traduce):
/// quien llama la compara para tratar la cancelacion aparte.
pub const CANCELLED: &str = "cancelada";

/// Ruta temporal de una descarga en curso (`<destino>.part`).
pub fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

/// Una redireccion no puede bajar de https a http.
fn redirect_allowed(from: &Url, to: &str) -> bool {
    !(from.https && to.trim().to_ascii_lowercase().starts_with("http://"))
}

/// Datos de una descarga a medias (`<destino>.part.meta`): para reanudarla en otra
/// ejecucion hace falta saber que el fichero del servidor sigue siendo el mismo.
#[derive(Debug, PartialEq)]
struct PartMeta {
    url: String,
    validator: String,
    total: u64,
}

const META_MAGIC: &str = "ferreupd-part 1";

pub fn meta_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part.meta");
    dest.with_file_name(name)
}

fn format_meta(m: &PartMeta) -> String {
    format!("{META_MAGIC}\n{}\n{}\n{}\n", m.url, m.validator, m.total)
}

fn parse_meta(s: &str) -> Option<PartMeta> {
    let mut l = s.lines();
    if l.next()? != META_MAGIC {
        return None;
    }
    let url = l.next()?.to_string();
    let validator = l.next()?.to_string();
    let total = l.next()?.trim().parse().ok()?;
    Some(PartMeta {
        url,
        validator,
        total,
    })
}

/// `Content-Range: bytes INICIO-FIN/TOTAL` -> (inicio, fin, total).
fn parse_content_range(s: &str) -> Option<(u64, u64, u64)> {
    let r = s.trim().strip_prefix("bytes")?.trim();
    let (span, total) = r.split_once('/')?;
    let (a, b) = span.split_once('-')?;
    Some((
        a.trim().parse().ok()?,
        b.trim().parse().ok()?,
        total.trim().parse().ok()?,
    ))
}

/// Validador para `If-Range`: `ETag` fuerte o, si no hay, Last-Modified. Un `ETag` debil
/// (`W/"..."`) no vale para rangos.
fn validator_of(resp: &Resp<'_>) -> Option<String> {
    let etag = resp
        .etag
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty() && !e.starts_with("W/"));
    etag.map(str::to_string).or_else(|| {
        resp.last_modified
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    })
}

/// ¿Trae la respuesta parcial el mismo validador con el que se pidio el rango? Una `ETag`
/// se compara con la `ETag`; si no, con Last-Modified.
fn same_validator(
    validator: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> bool {
    match validator {
        Some(v) if v.starts_with('"') => etag.map(str::trim) == Some(v),
        Some(v) => last_modified.map(str::trim) == Some(v),
        None => true,
    }
}

/// Desde donde seguir una descarga a medias de una ejecucion anterior (0 = de nuevo).
/// Solo si el `.part.meta` es de la misma URL, trae validador y el parcial no esta
/// completo o pasado de tamano.
fn resume_point(part_len: u64, meta: Option<&PartMeta>, url: &str) -> Option<(u64, String)> {
    let m = meta?;
    (part_len > 0
        && m.url == url
        && !m.validator.is_empty()
        && (m.total == 0 || part_len < m.total))
        .then(|| (part_len, m.validator.clone()))
}

/// Intentos por descarga: el primero y tres reintentos seguidos sin avanzar tras un
/// corte de red.
const MAX_ATTEMPTS: u32 = 4;
/// Tope de intentos en total, aunque cada uno avance algo: un servidor que manda unos
/// bytes y corta no deja la descarga reintentando para siempre.
const MAX_TOTAL_ATTEMPTS: u32 = 20;
const RETRY_WAIT_SECS: [u64; 3] = [2, 5, 10];

enum Attempt {
    Done(u64),
    /// Corte de red o descarga incompleta: se reintenta desde `have` bytes (0 si no hay
    /// validador: sin el, no se sabria si lo que falta es del mismo fichero).
    Retry {
        err: String,
        have: u64,
        validator: Option<String>,
        total: u64,
    },
    Fatal(String),
    Cancelled,
}

/// Como administrador solo se descarga en una carpeta que nadie mas que un administrador
/// puede cambiar (la de [`crate::trust::admin_work_dir`] o una suya): una descarga borra,
/// trunca y renombra ficheros por ruta, y en una carpeta del usuario otro programa suyo
/// podria cambiarla por una union entre una operacion y otra y redirigirlas a donde
/// quisiera. La carpeta se crea si falta, pero solo dentro de una ya protegida.
fn protected_dest(dest: &Path) -> Result<(), String> {
    let dir = dest.parent().unwrap_or_else(|| Path::new("."));
    let refuse = || {
        tf!(
            "{} no es una carpeta protegida; como administrador no se descarga ahí",
            dir.display()
        )
    };
    let mut existing = dir;
    while !existing.exists() {
        existing = existing.parent().ok_or_else(refuse)?;
    }
    if !crate::trust::admin_only(existing) {
        return Err(refuse());
    }
    std::fs::create_dir_all(dir).map_err(|e| tf!("no se puede crear {}: {e}", dir.display()))?;
    if crate::trust::admin_only(dir) {
        Ok(())
    } else {
        Err(refuse())
    }
}

/// Descarga `url` en `dest`. `progress(recibidos, total)` (total = 0 si se desconoce).
///
/// Se escribe en `<dest>.part` y solo se renombra a `dest` si la descarga termina entera
/// (sin errores de red y, si el servidor dio el tamano, con ese tamano): un corte nunca
/// deja un fichero truncado con el nombre final ni pisa una copia buena anterior.
///
/// Si la conexion se corta, se reintenta hasta tres veces siguiendo desde donde iba
/// (`Range` + `If-Range`). Si se cancela o se agotan los intentos, el parcial se conserva
/// con su `.part.meta` y la siguiente descarga del mismo fichero sigue desde ahi.
///
/// Como administrador solo se descarga en una carpeta protegida (ver `protected_dest`).
pub fn download(
    url: &str,
    dest: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64, String> {
    if crate::trust::is_elevated() {
        protected_dest(dest)?;
    } else if let Some(dir) = dest.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let url = url.trim();
    let part = part_path(dest);
    let meta_file = meta_path(dest);
    let part_len = std::fs::metadata(&part).map_or(0, |m| m.len());
    let meta = std::fs::read_to_string(&meta_file)
        .ok()
        .and_then(|t| parse_meta(&t));
    // Completa en una ejecucion anterior, pero no se pudo renombrar (p. ej. el antivirus
    // tenia el fichero abierto): no se vuelve a descargar.
    // Si tampoco se puede ahora, se dice por que y se conserva (antes se borraba y se
    // descargaba entero otra vez).
    if let Some(m) = &meta
        && m.url == url
        && m.total > 0
        && part_len == m.total
    {
        std::fs::rename(&part, dest)
            .map_err(|e| tf!("no se puede renombrar a {}: {e}", dest.display()))?;
        let _ = std::fs::remove_file(&meta_file);
        progress(part_len, part_len);
        return Ok(part_len);
    }
    let (mut have, mut validator) = if let Some((h, v)) = resume_point(part_len, meta.as_ref(), url)
    {
        (h, Some(v))
    } else {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(&meta_file);
        (0, None)
    };
    let mut total = meta.as_ref().map_or(0, |m| m.total);
    // Hilo que cierra la peticion en curso al pulsar Cancelar.
    let slot = AtomicPtr::new(std::ptr::null_mut());
    let finished = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !finished.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    close_slot(&slot);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let r = (|| {
            let mut last_err = String::new();
            // Fallos seguidos sin avanzar: con progreso, el contador vuelve a empezar.
            let mut failures = 0;
            let mut attempts = 0;
            while failures < MAX_ATTEMPTS && attempts < MAX_TOTAL_ATTEMPTS {
                attempts += 1;
                if failures > 0 {
                    let secs =
                        RETRY_WAIT_SECS[(failures as usize - 1).min(RETRY_WAIT_SECS.len() - 1)];
                    for _ in 0..secs * 10 {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(CANCELLED.into());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
                match fetch_once(
                    url,
                    &part,
                    &meta_file,
                    (have, validator.as_deref(), total),
                    &slot,
                    cancel,
                    progress,
                ) {
                    Attempt::Done(n) => {
                        // `rename` reemplaza el destino: la copia anterior no se borra
                        // antes, por si el renombrado falla.
                        std::fs::rename(&part, dest)
                            .map_err(|e| tf!("no se puede renombrar a {}: {e}", dest.display()))?;
                        let _ = std::fs::remove_file(&meta_file);
                        progress(n, n);
                        return Ok(n);
                    }
                    Attempt::Cancelled => return Err(CANCELLED.into()),
                    // Lo descargado se conserva: un error HTTP pasajero (403, 404 del
                    // CDN) no tira cientos de MB; la proxima vez If-Range dice si sirve.
                    Attempt::Fatal(e) => return Err(e),
                    Attempt::Retry {
                        err,
                        have: h,
                        validator: v,
                        total: t,
                    } => {
                        last_err = err;
                        let h = if v.is_some() { h } else { 0 };
                        if h > have {
                            failures = 0;
                        }
                        failures += 1;
                        have = h;
                        validator = v;
                        total = t;
                    }
                }
            }
            Err(tf!(
                "{last_err} (tras {attempts} intentos; lo descargado se conserva y la próxima vez seguirá desde ahí)"
            ))
        })();
        finished.store(true, Ordering::Relaxed);
        r
    })
}

/// Tope para una descarga de tamano desconocido (sin Content-Length).
const MAX_UNKNOWN_SIZE: u64 = 16 << 30;

/// Bytes libres para quien llama en la unidad de `dir`.
fn free_space(dir: &Path) -> Option<u64> {
    let w: Vec<u16> = dir
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    unsafe {
        windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            PCWSTR(w.as_ptr()),
            Some(&raw mut free),
            None,
            None,
        )
        .ok()?;
    }
    Some(free)
}

/// Un intento: sigue las redirecciones y recibe desde `have` (`known`: lo que ya se
/// tiene, su validador y el tamano total que dio el servidor, 0 si no se sabe).
fn fetch_once(
    url: &str,
    part: &Path,
    meta_file: &Path,
    known: (u64, Option<&str>, u64),
    slot: &AtomicPtr<c_void>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Attempt {
    let (have, validator, known_total) = known;
    let retry = |err: String, have: u64| Attempt::Retry {
        err,
        have,
        validator: validator.map(str::to_string),
        total: known_total,
    };
    let restart = |err: String| Attempt::Retry {
        err,
        have: 0,
        validator: None,
        total: 0,
    };
    let mut current = url.to_string();
    for _redirect in 0..8 {
        let u = match parse_url(&current) {
            Ok(u) => u,
            Err(e) => return Attempt::Fatal(e),
        };
        let range = (have > 0).then_some((have, validator));
        let resp = match open_request(&u, range, slot, cancel) {
            Ok(r) => r,
            Err(e) if e == CANCELLED => return Attempt::Cancelled,
            // Sin conexion, DNS, tiempo agotado...: se reintenta.
            Err(e) => return retry(e, have),
        };
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp.location.clone() else {
                return Attempt::Fatal(tf!("redirección sin Location (HTTP {})", resp.status));
            };
            let next = resolve_location(&u, &loc);
            if !redirect_allowed(&u, &next) {
                return Attempt::Fatal(tf!("redirección insegura de https a http: {next}"));
            }
            current = next;
            continue;
        }
        let (start, total) = match resp.status {
            // Parcial: tiene que empezar justo donde nos quedamos y ser del mismo tamano
            // total que la otra vez.
            // Y con el mismo validador (ETag o Last-Modified) que la otra vez: un servidor
            // que no mira If-Range podria mandar un trozo de otro fichero. Si la respuesta
            // no lo trae, tampoco vale (no se puede saber que sea el mismo fichero).
            206 if have > 0
                && !same_validator(
                    validator,
                    resp.etag.as_deref(),
                    resp.last_modified.as_deref(),
                ) =>
            {
                return restart(
                    t!("el fichero ha cambiado en el servidor; se descarga de nuevo").into(),
                );
            }
            206 if have > 0 => match resp.content_range.as_deref().and_then(parse_content_range) {
                Some((a, _, t)) if a == have && (known_total == 0 || t == known_total) => (have, t),
                _ => {
                    return restart(
                        t!("el servidor devolvió un rango distinto; se descarga de nuevo").into(),
                    );
                }
            },
            // Entero (primera vez, o el fichero cambio y If-Range no coincide).
            200 => (0, resp.total),
            416 => {
                return restart(t!("rango no válido; se descarga de nuevo").into());
            }
            s if (500..600).contains(&s) => {
                return retry(tf!("HTTP {s} al descargar {current}"), have);
            }
            s => {
                return Attempt::Fatal(tf!("HTTP {s} al descargar {current}"));
            }
        };
        if total > 0
            && let Some(dir) = part.parent()
            && let Some(free) = free_space(dir)
            && free < total.saturating_sub(start)
        {
            return Attempt::Fatal(tf!(
                "no hay espacio en {}: faltan {} MB",
                dir.display(),
                total.saturating_sub(start).saturating_sub(free) / (1 << 20) + 1
            ));
        }
        let validator = if start == 0 {
            validator_of(&resp)
        } else {
            validator.map(str::to_string)
        };
        if start == 0 {
            // Primero se vacia el parcial y despues se apunta el validador nuevo: al
            // reves, un corte entre medias dejaria datos viejos con el validador nuevo.
            let _ = std::fs::remove_file(part);
            // Para poder seguir en otra ejecucion si esta se corta.
            match &validator {
                Some(v) => {
                    let _ = std::fs::write(
                        meta_file,
                        format_meta(&PartMeta {
                            url: url.to_string(),
                            validator: v.clone(),
                            total,
                        }),
                    );
                }
                None => {
                    let _ = std::fs::remove_file(meta_file);
                }
            }
        }
        let (got, err) = receive(&resp, part, start, total, cancel, progress);
        let done = start + got;
        if let Some(e) = err {
            return match e {
                RecvError::Cancelled => Attempt::Cancelled,
                RecvError::Io(e) => Attempt::Fatal(e),
                RecvError::Net(_) if cancel.load(Ordering::Relaxed) => Attempt::Cancelled,
                RecvError::Net(e) => Attempt::Retry {
                    err: e,
                    have: done,
                    validator,
                    total,
                },
            };
        }
        if total > 0 && done != total {
            return Attempt::Retry {
                err: tf!("descarga incompleta de {current}: {done} de {total} bytes"),
                have: if done < total { done } else { 0 },
                validator: if done < total { validator } else { None },
                total: if done < total { total } else { 0 },
            };
        }
        return Attempt::Done(done);
    }
    Attempt::Fatal(t!("demasiadas redirecciones").into())
}

enum RecvError {
    Cancelled,
    Net(String),
    Io(String),
}

/// Escribe el cuerpo en `part` a partir del byte `start` (lo anterior se conserva).
/// Devuelve los bytes recibidos en este intento y el error, si lo hubo.
fn receive(
    resp: &Resp<'_>,
    part: &Path,
    start: u64,
    total: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> (u64, Option<RecvError>) {
    let io =
        |e: std::io::Error| RecvError::Io(tf!("error de escritura en {}: {e}", part.display()));
    let mut file = match OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(part)
    {
        Ok(f) => f,
        Err(e) => return (0, Some(io(e))),
    };
    if let Err(e) = file
        .set_len(start)
        .and_then(|()| file.seek(SeekFrom::Start(start)).map(|_| ()))
    {
        return (0, Some(io(e)));
    }
    let mut received: u64 = 0;
    let mut buf = vec![0u8; 65536];
    let err = loop {
        if cancel.load(Ordering::Relaxed) {
            break Some(RecvError::Cancelled);
        }
        let mut avail: u32 = 0;
        if let Err(e) = unsafe { WinHttpQueryDataAvailable(resp.request.get(), &raw mut avail) } {
            break Some(RecvError::Net(tf!("error de red durante la descarga: {e}")));
        }
        if avail == 0 {
            break None;
        }
        let want = avail.min(buf.len() as u32);
        let mut got: u32 = 0;
        if let Err(e) = unsafe {
            WinHttpReadData(
                resp.request.get(),
                buf.as_mut_ptr().cast::<c_void>(),
                want,
                &raw mut got,
            )
        } {
            break Some(RecvError::Net(tf!("error de red durante la descarga: {e}")));
        }
        if got == 0 {
            break None;
        }
        if let Err(e) = file.write_all(&buf[..got as usize]) {
            break Some(io(e));
        }
        received += u64::from(got);
        if total == 0 && start + received > MAX_UNKNOWN_SIZE {
            break Some(RecvError::Io(tf!(
                "el servidor no dio el tamaño y ya van más de {} GB; se detiene",
                MAX_UNKNOWN_SIZE >> 30
            )));
        }
        progress(start + received, total);
    };
    // Lo recibido se guarda tambien si hubo error: es desde donde se reanuda. `sync_data`
    // (no `flush`, que en un `File` no hace nada): el tamano del `.part` que se mira al
    // reanudar tiene que corresponder a datos que esten en disco.
    if let Err(e) = file.sync_data() {
        return (received, Some(io(e)));
    }
    (received, err)
}

/// Nombre de fichero seguro a partir de una URL (para descargas manuales).
pub fn file_name_from_url(u: &str) -> String {
    let no_q = u.split('?').next().unwrap_or(u);
    let no_f = no_q.split('#').next().unwrap_or(no_q);
    let last = no_f.rsplit('/').next().unwrap_or("").trim();
    let clean: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '%') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Windows quita los puntos del final («a.cab.» seria «a.cab»).
    let clean = clean.trim_end_matches('.').to_string();
    if clean.is_empty() {
        return "archivo.bin".to_string();
    }
    // Nombres de dispositivo (CON, NUL.cab, COM1.msu...): no son ficheros.
    let stem = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved { format!("_{clean}") } else { clean }
}

/// Nombre de fichero seguro a partir de un titulo/KB (para carpetas de descarga).
pub fn safe_dir_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
            out.push(c);
        } else if !c.is_whitespace() {
            out.push('_');
        }
        if out.len() >= 90 {
            break;
        }
    }
    let t = out.trim().trim_matches('_').to_string();
    if t.is_empty() {
        "update".to_string()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rango_con_el_mismo_validador() {
        let lm = "Tue, 10 Dec 2026 10:00:00 GMT";
        // ETag: igual, distinta o ausente.
        assert!(same_validator(Some("\"a\""), Some(" \"a\" "), None));
        assert!(!same_validator(Some("\"a\""), Some("\"b\""), None));
        assert!(!same_validator(Some("\"a\""), None, Some(lm)));
        // Last-Modified: igual, distinta o ausente.
        assert!(same_validator(Some(lm), Some("\"x\""), Some(lm)));
        assert!(!same_validator(
            Some(lm),
            None,
            Some("Wed, 11 Dec 2026 10:00:00 GMT")
        ));
        assert!(!same_validator(Some(lm), None, None));
        assert!(same_validator(None, None, None));
    }

    /// Como administrador no se descarga en una carpeta que el usuario puede cambiar (la
    /// de temporales del usuario) ni se crea nada dentro de ella; System32 si cuenta como
    /// protegida.
    #[test]
    fn solo_carpetas_protegidas_como_administrador() {
        let dir = std::env::temp_dir().join(format!("ferreupd_prot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(protected_dest(&dir.join("sub").join("x.cab")).is_err());
        assert!(!dir.exists());
        assert!(protected_dest(&crate::trust::system_dir().join("x.cab")).is_ok());
    }

    /// Cancelar mientras se abre la conexion (direccion que no contesta) vuelve enseguida,
    /// sin esperar a los tiempos maximos de `WinHTTP`.
    #[test]
    fn cancelar_mientras_conecta() {
        let dir = std::env::temp_dir().join(format!("ferreupd_cancel_{}", std::process::id()));
        let dest = dir.join("x.bin");
        let cancel = AtomicBool::new(false);
        let t0 = std::time::Instant::now();
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(700));
                cancel.store(true, Ordering::Relaxed);
            });
            download("http://10.255.255.1/x.bin", &dest, &cancel, &mut |_, _| {})
        });
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r.unwrap_err(), CANCELLED);
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            t0.elapsed()
        );
    }

    #[test]
    fn nombres_reservados_y_puntos() {
        assert_eq!(file_name_from_url("http://x/NUL.cab"), "_NUL.cab");
        assert_eq!(file_name_from_url("http://x/con"), "_con");
        assert_eq!(file_name_from_url("http://x/com1.msu"), "_com1.msu");
        assert_eq!(file_name_from_url("http://x/COMMON.cab"), "COMMON.cab");
        assert_eq!(file_name_from_url("http://x/a.cab..."), "a.cab");
        assert_eq!(file_name_from_url("http://x/..."), "archivo.bin");
    }

    #[test]
    fn nombre_desde_url() {
        assert_eq!(
            file_name_from_url("https://example.com/a/b/Windows11.23H2-KB5031234-x64.msu?x=1"),
            "Windows11.23H2-KB5031234-x64.msu"
        );
        assert_eq!(file_name_from_url("https://example.com/"), "archivo.bin");
    }

    #[test]
    fn resuelve_redirecciones() {
        let base = parse_url("https://a.example/x/y/z").unwrap();
        assert_eq!(
            resolve_location(&base, "https://b.example/q"),
            "https://b.example/q"
        );
        assert_eq!(
            resolve_location(&base, "/other/p"),
            "https://a.example/other/p"
        );
        assert_eq!(
            resolve_location(&base, "w.cab"),
            "https://a.example/x/y/w.cab"
        );
        assert_eq!(
            resolve_location(&parse_url("http://h:8080/z").unwrap(), "/p"),
            "http://h:8080/p"
        );
        // Esquema en mayusculas y «//servidor/ruta».
        assert_eq!(
            resolve_location(&base, "HTTPS://b.example/q"),
            "https://b.example/q"
        );
        assert_eq!(
            resolve_location(&base, "//cdn.example/f.cab"),
            "https://cdn.example/f.cab"
        );
        // Y de https a «HTTP://» sigue sin permitirse.
        assert!(!redirect_allowed(&base, "HTTP://b.example/q"));
    }

    #[test]
    fn rango_y_metadatos_de_reanudacion() {
        assert_eq!(
            parse_content_range("bytes 100-199/35147"),
            Some((100, 199, 35147))
        );
        assert_eq!(
            parse_content_range(" bytes 0-9/705394480 "),
            Some((0, 9, 705394480))
        );
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range("items 1-2/3"), None);
        let m = PartMeta {
            url: "https://h/x.cab".into(),
            validator: "\"80bef631418cdd1:0\"".into(),
            total: 705394480,
        };
        assert_eq!(parse_meta(&format_meta(&m)), Some(m));
        assert_eq!(parse_meta("otra cosa\n"), None);
        let m = parse_meta(&format_meta(&PartMeta {
            url: "u".into(),
            validator: "v".into(),
            total: 1000,
        }));
        // Se reanuda: misma URL, con validador, parcial a medias.
        assert_eq!(
            resume_point(400, m.as_ref(), "u"),
            Some((400, "v".to_string()))
        );
        // No: otra URL, parcial vacio o completo, sin metadatos.
        assert_eq!(resume_point(400, m.as_ref(), "otra"), None);
        assert_eq!(resume_point(0, m.as_ref(), "u"), None);
        assert_eq!(resume_point(1000, m.as_ref(), "u"), None);
        assert_eq!(resume_point(400, None, "u"), None);
        assert_eq!(
            meta_path(Path::new(r"C:\d\a.cab")),
            Path::new(r"C:\d\a.cab.part.meta")
        );
    }

    /// Descarga real (red): corta a la mitad y comprueba que sigue desde ahi.
    /// `cargo test -- --ignored reanuda_descarga_real`
    #[test]
    #[ignore = "descarga de verdad un fichero de Internet"]
    fn reanuda_descarga_real() {
        let url = "https://raw.githubusercontent.com/DavidXanatos/wumgr/master/LICENSE";
        let dir = std::env::temp_dir().join(format!("ferreupd_resume_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let full = dir.join("completo.txt");
        let no = AtomicBool::new(false);
        let n = download(url, &full, &no, &mut |_, _| {}).unwrap();
        let bytes = std::fs::read(&full).unwrap();
        assert_eq!(n as usize, bytes.len());
        assert!(!part_path(&full).exists() && !meta_path(&full).exists());

        // Simula un corte: cancelar en cuanto haya llegado algo deja .part y .part.meta.
        let dest = dir.join("reanudado.txt");
        let stop = AtomicBool::new(false);
        let r = download(url, &dest, &stop, &mut |got, _| {
            if got > 0 {
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(r, Err(CANCELLED.to_string()));
        assert!(!dest.exists());
        // El parcial se corta a la mitad (como si la red hubiera fallado ahi).
        let half = bytes.len() as u64 / 2;
        let part = part_path(&dest);
        let f = OpenOptions::new().write(true).open(&part).unwrap();
        f.set_len(half).unwrap();
        drop(f);
        std::fs::write(&part, &bytes[..half as usize]).unwrap();
        assert!(meta_path(&dest).exists(), "falta el .part.meta");

        let mut first = None;
        let n = download(url, &dest, &no, &mut |got, _| {
            first.get_or_insert(got);
        })
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
        assert_eq!(n as usize, bytes.len());
        assert!(
            first.unwrap() > half,
            "no ha seguido desde la mitad: {first:?}"
        );
        assert!(!part_path(&dest).exists() && !meta_path(&dest).exists());

        // Parcial con un validador que ya no coincide: If-Range hace que llegue entero.
        std::fs::write(&part, &bytes[..half as usize]).unwrap();
        std::fs::write(
            meta_path(&dest),
            format_meta(&PartMeta {
                url: url.into(),
                validator: "\"otro\"".into(),
                total: bytes.len() as u64,
            }),
        )
        .unwrap();
        download(url, &dest, &no, &mut |_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_baja_de_https_a_http() {
        let https = parse_url("https://a.example/x").unwrap();
        let http = parse_url("http://a.example/x").unwrap();
        assert!(!redirect_allowed(&https, "http://b.example/y"));
        assert!(!redirect_allowed(&https, "HTTP://b.example/y"));
        assert!(redirect_allowed(&https, "https://b.example/y"));
        assert!(redirect_allowed(&https, "/relativa"));
        assert!(redirect_allowed(&http, "https://b.example/y"));
        assert!(redirect_allowed(&http, "http://b.example/y"));
    }

    #[test]
    fn ruta_parcial() {
        assert_eq!(
            part_path(Path::new(r"C:\x\a.msu")),
            Path::new(r"C:\x\a.msu.part")
        );
    }

    #[test]
    fn nombre_carpeta_seguro() {
        assert_eq!(safe_dir_name("KB5031234"), "KB5031234");
        assert_eq!(safe_dir_name("2026-12 / KB1"), "2026-12 _ KB1");
        assert_eq!(safe_dir_name("???"), "update");
    }
}
