//! Analisis de `C:\Windows\Logs\CBS\CBS.log`: resumen legible de por que falla una actualizacion.
//!
//! Lee el registro en streaming (por defecto entero; con `tail_mb > 0` solo la cola),
//! cuenta los sintomas y termina con un veredicto y los pasos recomendados.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// `%SystemRoot%\Logs\CBS\CBS.log` (Windows puede no estar en `C:\Windows`).
pub fn default_log() -> String {
    let sys = crate::trust::system_dir();
    let win = sys.parent().unwrap_or(&sys);
    win.join("Logs")
        .join("CBS")
        .join("CBS.log")
        .to_string_lossy()
        .into_owned()
}

#[derive(Default)]
pub struct DiagReport {
    pub path: String,
    pub bytes_read: u64,
    pub last_started: Option<String>,
    pub last_complete: Option<String>,
    pub last_hr: Option<String>,
    pub not_found_total: usize,
    pub not_found_components: Vec<(String, usize)>,
    pub not_found_cultures: Vec<(String, usize)>,
    pub corrupt_categories: Vec<(String, usize)>,
    pub resolve_failed: usize,
    pub repair_line: Option<String>,
    pub repair_detail: Option<String>,
    pub detected: Option<String>,
    pub repaired: Option<String>,
    pub sxs_assembly_not_found: usize,
    pub removal_candidates: Vec<String>,
}

impl DiagReport {
    pub fn corrupt_total(&self) -> usize {
        self.corrupt_categories.iter().map(|(_, n)| n).sum()
    }

    pub fn verdict(&self) -> Vec<String> {
        let mut v = Vec::new();
        if self.not_found_total > 0 || self.corrupt_total() > 0 {
            v.push(tf!(
                "El almacen de componentes no tiene piezas que la actualizacion necesita: {} componentes no encontrados ({} marcas de manifiesto corrupto). Causa habitual: una limpieza de componentes (DISM /StartComponentCleanup o cleanmgr 'Actualizaciones de Windows').",
                self.not_found_total,
                self.corrupt_total()
            ));
            v.push(
                t!(
                    "Pasos: mirar la ultima fase -> DISM /Online /Cleanup-Image /RestoreHealth y sfc /scannow (admin) -> si DISM devuelve 0x800F0915, restaurar con fuente (/Source:WIM:...) o reparacion in-place con ISO de la misma version.")
                .to_string(),
            );
        }
        if let Some(r) = &self.repair_line
            && r.to_lowercase().contains("800f0915")
        {
            v.push(
                t!(
                    "La reparacion automatica (Detect and repair) no encuentra contenido en Windows Update: reparacion online agotada.")
                .to_string(),
            );
        }
        if self.sxs_assembly_not_found > 0 {
            v.push(tf!(
                "Hay referencias a ensamblados inexistentes (ERROR_SXS_ASSEMBLY_NOT_FOUND x{}): suele ser un paquete a medio aplicar que no se puede desinstalar.",
                self.sxs_assembly_not_found
            ));
        }
        if !self.removal_candidates.is_empty() {
            v.push(tf!(
                "CBS tenia marcados para quitar: {}",
                self.removal_candidates.join(", ")
            ));
        }
        if v.is_empty() {
            v.push(
                t!("No se han encontrado errores conocidos en el registro analizado.").to_string(),
            );
        }
        v
    }
}

#[derive(Default)]
struct Acc {
    comps: BTreeMap<String, usize>,
    cultures: BTreeMap<String, usize>,
    cats: BTreeMap<String, usize>,
    removal: Vec<String>,
}

fn ts_of(line: &str) -> &str {
    let b = line.as_bytes();
    if b.len() >= 19
        && b[..19].is_ascii()
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b' '
        && b[13] == b':'
    {
        &line[..19]
    } else {
        ""
    }
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let rest = &s[i..];
    Some(match rest.find(end) {
        Some(j) => &rest[..j],
        None => rest,
    })
}

/// Primer trozo entre comillas simples de `s` (p. ej. `[l:15]'CorruptManifest'` -> `CorruptManifest`).
fn quoted(s: &str) -> Option<&str> {
    let q1 = s.find('\'')?;
    let rest = &s[q1 + 1..];
    let q2 = rest.find('\'')?;
    Some(&rest[..q2])
}

fn top(map: &BTreeMap<String, usize>, limit: usize) -> Vec<(String, usize)> {
    let mut v: Vec<(String, usize)> = map.iter().map(|(k, n)| (k.clone(), *n)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(limit);
    v
}

fn feed(line: &str, r: &mut DiagReport, a: &mut Acc) {
    let ts = ts_of(line);

    if let Some(rest) = line.split("Exec: Processing started.").nth(1) {
        r.last_started = Some(format!("{ts} {}", rest.trim()));
    }
    if line.contains("Exec: Processing complete") {
        r.last_complete = Some(line.trim().to_string());
        if let Some(h) = line.split("[HRESULT = ").nth(1) {
            r.last_hr = Some(h.trim_end_matches(']').trim().to_string());
        }
    }
    if let Some(rest) = line.split("Could not find ").nth(1) {
        r.not_found_total += 1;
        let comp = rest.split(',').next().unwrap_or("?").trim().to_string();
        *a.comps.entry(comp).or_insert(0) += 1;
        if let Some(c) = between(rest, "culture ", ",")
            && let Some(cul) = quoted(c)
        {
            *a.cultures.entry(cul.to_string()).or_insert(0) += 1;
        }
    }
    if let Some(rest) = line.split("mark store corrupt with category").nth(1)
        && let Some(cat) = quoted(rest)
    {
        *a.cats.entry(cat.to_string()).or_insert(0) += 1;
    }
    if line.contains("Failed to commit stager to resolve execution chain") {
        r.resolve_failed += 1;
    }
    if line.contains("Failed to run Detect and repair") {
        r.repair_line = Some(line.trim().to_string());
    }
    if let Some(d) = line.split("Repair failed:").nth(1) {
        r.repair_detail = Some(d.trim().to_string());
    }
    if let Some(d) = line.split("Total Detected Corruption:").nth(1) {
        r.detected = Some(d.trim().to_string());
    }
    if let Some(d) = line.split("Total Repaired:").nth(1) {
        r.repaired = Some(d.trim().to_string());
    }
    if line.contains("ERROR_SXS_ASSEMBLY_NOT_FOUND") {
        r.sxs_assembly_not_found += 1;
    }
    if line.contains("Repr: Adding package:")
        && let Some(p) = between(line, "Repr: Adding package:", " to removal")
    {
        let name = p.trim().to_string();
        if !a.removal.contains(&name) {
            a.removal.push(name);
        }
    }
}

/// Escanea el registro (todo, o solo los ultimos `tail_mb` MB si es > 0).
pub fn analyze(path: &str, tail_mb: u64) -> std::io::Result<DiagReport> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut r = DiagReport {
        path: path.to_string(),
        ..Default::default()
    };
    let mut a = Acc::default();

    // CBS.log es texto de 8 bits; una copia guardada en UTF-16 se lee como tal (si no,
    // ninguna linea coincidiria y saldria un falso «sin errores»).
    let mut head = [0u8; 512];
    let n = read_full(&mut f, &mut head)?;
    let utf16 = is_utf16(&head[..n]);
    let first = if utf16 && head[..n].starts_with(&[0xFF, 0xFE]) {
        2
    } else {
        0
    };
    let start = if tail_mb == 0 {
        first
    } else {
        // Se lee en bloques, sin reservar el tamaño pedido: un --tail-mb enorme no
        // reserva memoria de mas.
        let want = tail_mb.saturating_mul(1024 * 1024);
        let s = len.saturating_sub(want).max(first);
        if utf16 { s & !1 } else { s }
    };
    f.seek(SeekFrom::Start(start))?;
    let bytes = scan(f, utf16, &mut |line| feed(line, &mut r, &mut a))?;
    r.bytes_read = bytes;
    r.not_found_components = top(&a.comps, 5);
    r.not_found_cultures = top(&a.cultures, 6);
    r.corrupt_categories = top(&a.cats, 5);
    r.removal_candidates = a.removal;
    Ok(r)
}

/// Lineas mas largas se recortan: una zona enorme sin saltos (bytes NUL de un fichero
/// danado) no se carga entera en memoria.
const MAX_LINE: usize = 64 * 1024;

fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

/// UTF-16 LE: con BOM o, sin el, si casi todos los bytes impares son 0 y los pares no
/// (texto ASCII). Un fichero danado que empieza con ceros no cuenta como UTF-16.
fn is_utf16(head: &[u8]) -> bool {
    if head.starts_with(&[0xFF, 0xFE]) {
        return true;
    }
    let odd = head.iter().skip(1).step_by(2);
    let even = head.iter().step_by(2);
    let total = odd.clone().count();
    total >= 16
        && odd.filter(|&&b| b == 0).count() * 10 >= total * 9
        && even.filter(|&&b| b != 0).count() * 10 >= total * 9
}

/// Recorre `rd` linea a linea en bloques de 1 MB. Devuelve los bytes leidos.
fn scan(mut rd: impl Read, utf16: bool, on_line: &mut dyn FnMut(&str)) -> std::io::Result<u64> {
    let mut buf = vec![0u8; 1 << 20];
    let mut line: Vec<u8> = Vec::new();
    let mut units: Vec<u16> = Vec::new();
    let mut odd: Option<u8> = None;
    let mut total = 0u64;
    let flush8 = |line: &mut Vec<u8>, on_line: &mut dyn FnMut(&str)| {
        // Como bytes: CBS.log puede traer texto que no es UTF-8 (rutas en ANSI).
        on_line(String::from_utf8_lossy(line).trim_end_matches('\r'));
        line.clear();
    };
    loop {
        let n = rd.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        let data = &buf[..n];
        if utf16 {
            let mut i = 0;
            while i < data.len() {
                let (lo, hi) = match odd.take() {
                    Some(lo) => {
                        i += 1;
                        (lo, data[i - 1])
                    }
                    None if i + 1 < data.len() => {
                        i += 2;
                        (data[i - 2], data[i - 1])
                    }
                    None => {
                        odd = Some(data[i]);
                        i += 1;
                        continue;
                    }
                };
                let u = u16::from_le_bytes([lo, hi]);
                if u == u16::from(b'\n') {
                    on_line(String::from_utf16_lossy(&units).trim_end_matches('\r'));
                    units.clear();
                } else if units.len() < MAX_LINE {
                    units.push(u);
                }
            }
        } else {
            let mut rest = data;
            while let Some(p) = rest.iter().position(|&b| b == b'\n') {
                let room = MAX_LINE.saturating_sub(line.len());
                line.extend_from_slice(&rest[..p.min(room)]);
                flush8(&mut line, on_line);
                rest = &rest[p + 1..];
            }
            let room = MAX_LINE.saturating_sub(line.len());
            line.extend_from_slice(&rest[..rest.len().min(room)]);
        }
    }
    if !line.is_empty() {
        flush8(&mut line, on_line);
    }
    if !units.is_empty() {
        on_line(String::from_utf16_lossy(&units).trim_end_matches('\r'));
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    const L_NOT_FOUND: &str = "2026-12-17 14:44:36, Error                 SXS    Could not find Microsoft-Windows-IE-RuntimeUtilities.Resources, version 11.0.26100.1, arch amd64, culture [l:5]'en-US', nonSxS, pkt {l:8 b:31bf3856ad364e35} in package: 800f081f";
    const L_CORRUPT: &str = "2026-12-17 14:44:36, Error                 CSI    0000000a@2026/12/17:13:44:36.642 (F) Attempting to mark store corrupt with category [l:15 ml:16]'CorruptManifest'[gle=0x80004005]";

    #[test]
    fn lee_utf16_y_corta_lineas_largas() {
        let txt = format!("x\r\n{L_NOT_FOUND}\r\n");
        let mut b = vec![0xFF, 0xFE];
        for u in txt.encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        assert!(is_utf16(&b));
        let mut lines = Vec::new();
        scan(&b[2..], true, &mut |l| lines.push(l.to_string())).unwrap();
        assert_eq!(lines, vec!["x".to_string(), L_NOT_FOUND.to_string()]);
        // Una linea enorme sin saltos: se recorta, y la siguiente se lee bien.
        let mut big = vec![0u8; 3 << 20];
        big.extend_from_slice(b"\nfin\n");
        let mut lines = Vec::new();
        scan(&big[..], false, &mut |l| lines.push(l.len())).unwrap();
        assert_eq!(lines, vec![MAX_LINE, 3]);
        assert!(!is_utf16(L_NOT_FOUND.as_bytes()));
        assert!(!is_utf16(&[0u8; 512]));
    }

    #[test]
    fn extrae_componente_idioma_y_categoria() {
        let mut r = DiagReport::default();
        let mut a = Acc::default();
        feed(L_NOT_FOUND, &mut r, &mut a);
        feed(L_NOT_FOUND, &mut r, &mut a);
        feed(L_CORRUPT, &mut r, &mut a);
        assert_eq!(r.not_found_total, 2);
        assert_eq!(
            a.comps
                .get("Microsoft-Windows-IE-RuntimeUtilities.Resources"),
            Some(&2)
        );
        assert_eq!(a.cultures.get("en-US"), Some(&2));
        assert_eq!(a.cats.get("CorruptManifest"), Some(&1));
    }

    #[test]
    fn veredicto_con_componentes_ausentes() {
        let r = DiagReport {
            not_found_total: 953,
            corrupt_categories: vec![("CorruptManifest".into(), 1249)],
            ..Default::default()
        };
        let v = r.verdict().join(" ");
        assert!(v.contains("953"));
        assert!(v.contains("1249"));
        assert!(v.contains("RestoreHealth"));
    }

    #[test]
    fn veredicto_limpio() {
        let r = DiagReport::default();
        assert!(r.verdict()[0].contains("No se han encontrado"));
    }

    #[test]
    fn tolera_bytes_no_utf8_y_multibyte() {
        let p = std::env::temp_dir().join(format!("ferreupd_diag_ansi_{}.log", std::process::id()));
        let mut bytes = Vec::new();
        // Ruta en ANSI (0xF1 = ñ en cp1252): no es UTF-8 valido.
        bytes.extend_from_slice(b"2026-12-17 14:44:36, Info CBS C:\\Espa\xF1a\\x\r\n");
        bytes.extend_from_slice(L_NOT_FOUND.as_bytes());
        bytes.extend_from_slice(b"\r\n");
        // Caracter multibyte justo donde acabaria la marca de tiempo.
        bytes.extend_from_slice("2026-12-17 14:44:3\u{f1}6 resto".as_bytes());
        std::fs::write(&p, &bytes).unwrap();
        for tail in [0, 1] {
            let r = analyze(p.to_str().unwrap(), tail).unwrap();
            assert_eq!(r.not_found_total, 1);
        }
        assert_eq!(ts_of("2026-12-17 14:44:3\u{f1}6 resto"), "");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn analiza_fichero_pequeno() {
        let p = std::env::temp_dir().join("ferreupd_diag_test.log");
        let content = format!(
            "{L_NOT_FOUND}\n{L_CORRUPT}\n2026-12-17 14:43:32, Info CBS Exec: Processing started.  Client: UpdateAgentLCU, Session: 1, Package: P, Identifier: KB5043080\n2026-12-17 14:43:32, Info CBS Exec: Processing complete.  Session: 1, Package: P, Identifier: KB5043080 [HRESULT = 0x800f081f - CBS_E_SOURCE_MISSING]\n"
        );
        std::fs::write(&p, content).unwrap();
        let r = analyze(p.to_str().unwrap(), 0).unwrap();
        assert_eq!(r.not_found_total, 1);
        assert_eq!(r.corrupt_total(), 1);
        assert!(
            r.last_started
                .as_deref()
                .unwrap()
                .contains("UpdateAgentLCU")
        );
        assert_eq!(
            r.last_hr.as_deref(),
            Some("0x800f081f - CBS_E_SOURCE_MISSING")
        );
        let _ = std::fs::remove_file(&p);
    }
}
