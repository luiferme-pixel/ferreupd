//! Idioma de la interfaz.
//!
//! Los textos se escriben en español en el código: `t!("Buscar")` devuelve el texto en
//! el idioma activo (`&'static str`) y `tf!("{n} entradas")` hace un `format!` en el
//! idioma activo. Las traducciones están en `lang/<código>.po` y se incrustan al
//! compilar (macros de `i18n-macros`): no hace falta ningún fichero junto al `.exe`.
//!
//! El idioma se fija al arrancar (`main`) y no cambia durante la ejecución: cambiarlo
//! en Opciones reinicia la aplicación. Por eso los textos se pueden comparar entre sí
//! dentro de un mismo proceso. El idioma por defecto (y el de los tests) es el español.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Datos de un idioma (cabecera de su `.po`).
#[derive(Debug)]
pub struct LangMeta {
    /// Código ISO 639-1 (`es`, `en`, ...): nombre del fichero y valor de `Language`.
    pub code: &'static str,
    /// Nombre del idioma en ese idioma (`Español`, `English`, ...).
    pub name: &'static str,
    /// LCID de Windows: idioma en que se piden a Windows Update los títulos de las
    /// actualizaciones; su parte baja (idioma principal) decide el modo automático.
    pub lcid: u32,
    /// Separador decimal de los tamaños («1,5 GB» en español).
    pub decimal: char,
}

/// Idiomas disponibles: el español primero; el resto, por código.
pub static LANGS: &[LangMeta] = ferreupd_i18n::languages!();

/// Todas las frases traducidas: (contexto, español, texto en cada idioma de `LANGS`).
static CATALOG: &[(&str, &str, &[&str])] = ferreupd_i18n::catalog_entries!();

static IDX: AtomicUsize = AtomicUsize::new(0);

/// Posición del idioma activo en `LANGS` (la usan las macros `t!`/`tf!`).
#[inline]
pub fn idx() -> usize {
    IDX.load(Ordering::Relaxed)
}

/// Fija el idioma activo (posición en `LANGS`; fuera de rango, español).
pub fn set_idx(i: usize) {
    IDX.store(if i < LANGS.len() { i } else { 0 }, Ordering::Relaxed);
}

/// Datos del idioma activo.
pub fn current() -> &'static LangMeta {
    &LANGS[idx()]
}

/// Separador decimal del idioma activo.
pub fn decimal() -> char {
    current().decimal
}

/// Numero con un decimal y el separador del idioma activo («1,5» en español).
pub fn num1(x: f64) -> String {
    format!("{x:.1}").replace('.', &decimal().to_string())
}

/// Preferencia guardada en `config.ini` (`Language`) o dada con `-lang`: el código del
/// idioma (`es`, `en`, ...) o su nombre. `auto` (o cualquier otra cosa) da `None`.
pub fn parse_pref(v: &str) -> Option<usize> {
    let v = v.trim().to_lowercase();
    if v.is_empty() {
        return None;
    }
    LANGS
        .iter()
        .position(|l| l.code.to_lowercase() == v || l.name.to_lowercase() == v)
}

/// Idioma de la interfaz de Windows: el que coincida en el idioma principal (cualquier
/// variante regional); si no hay ninguno, inglés (o español si no hubiera inglés).
pub fn system_lang() -> usize {
    let id = u32::from(unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() });
    by_langid(id)
}

fn by_langid(id: u32) -> usize {
    LANGS
        .iter()
        .position(|l| l.lcid & 0x3FF == id & 0x3FF)
        .or_else(|| parse_pref("en"))
        .unwrap_or(0)
}

/// Idioma a usar: el de la línea de órdenes (`-lang`), si no el guardado y, si es
/// `auto`, el de Windows. `-lang auto` también es el de Windows (no el guardado); uno
/// que no existe, el guardado.
pub fn resolve(cli: Option<&str>, saved: &str) -> usize {
    match cli.map(str::trim) {
        Some(c) if c.eq_ignore_ascii_case("auto") => system_lang(),
        cli => cli
            .and_then(parse_pref)
            .or_else(|| parse_pref(saved))
            .unwrap_or_else(system_lang),
    }
}

/// Traducción al idioma `lang` de un texto español sin contexto, si está en el catálogo
/// (para textos que no pasan por `t!`, como la ayuda de clap).
pub fn tr_in(lang: usize, es: &str) -> Option<&'static str> {
    CATALOG
        .iter()
        .find(|(ctx, k, _)| ctx.is_empty() && *k == es)
        .and_then(|(_, _, v)| v.get(lang).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idiomas_y_macros() {
        assert_eq!(LANGS[0].code, "es");
        let en = parse_pref("en").expect("falta lang/en.po");
        assert_eq!(parse_pref("EN"), Some(en));
        assert_eq!(parse_pref("English"), Some(en));
        assert_eq!(parse_pref(" es "), Some(0));
        assert_eq!(parse_pref("auto"), None);
        assert_eq!(resolve(Some("en"), "es"), en);
        assert_eq!(resolve(None, "es"), 0);
        assert_eq!(resolve(Some("xx"), "en"), en);
        assert_eq!(resolve(Some("auto"), "es"), system_lang());
        assert_eq!(resolve(Some("AUTO"), "en"), system_lang());
        // Modo automático: español de México (0x080A) -> español; japonés -> inglés.
        assert_eq!(by_langid(0x080A), 0);
        assert_eq!(by_langid(0x0411), en);
        // Los tests corren en español (valor por defecto).
        assert_eq!(idx(), 0);
        assert_eq!(decimal(), ',');
        assert_eq!(LANGS[en].decimal, '.');
        let first = "x";
        assert_eq!(t!("Descargar"), "Descargar");
        assert_eq!(tf!("pista: {first}"), "pista: x");
        assert_eq!(tr_in(en, "Descargar"), Some("Download"));
        assert_eq!(tr_in(0, "Descargar"), Some("Descargar"));
        assert_eq!(tr_in(en, "texto que no existe"), None);
    }

    /// Cada idioma tiene nombre, código distinto y sus traducciones conservan los
    /// saltos de línea finales del original (la interfaz los usa para maquetar).
    #[test]
    fn catalogo_coherente() {
        let mut codes: Vec<_> = LANGS.iter().map(|l| l.code).collect();
        codes.dedup();
        assert_eq!(codes.len(), LANGS.len());
        for (ctx, es, v) in CATALOG {
            assert_eq!(v.len(), LANGS.len(), "{ctx}/{es}");
            for t in *v {
                assert_eq!(
                    es.ends_with('\n'),
                    t.ends_with('\n'),
                    "salto de línea final distinto: {es:?} -> {t:?}"
                );
            }
        }
    }
}
