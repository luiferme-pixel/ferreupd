//! Traducciones de ferreupd incrustadas al compilar.
//!
//! Los textos se escriben en español (idioma base) en el código: `t!("Buscar")`,
//! `tf!("{n} entradas")`. Cada fichero `lang/<código>.po` del paquete aporta un idioma:
//! al compilar, cada llamada se convierte en un `match` sobre el idioma activo
//! (`crate::i18n::idx()`) con un literal por idioma. Así `t!` sigue siendo
//! `&'static str` y un marcador `{...}` mal escrito en una traducción es un error de
//! compilación.
//!
//! `lang/es.po` solo tiene la cabecera (los textos están en el código). Toda frase debe
//! estar traducida en `lang/en.po` (si no, error de compilación); en los demás idiomas,
//! una frase sin traducir se muestra en inglés.

use proc_macro::TokenStream;
use proc_macro2::{Literal, Span, TokenStream as Ts, TokenTree};
use quote::quote;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use syn::LitStr;

const BASE: &str = "es";

struct Lang {
    code: String,
    name: String,
    lcid: u32,
    decimal: char,
    path: PathBuf,
    /// (contexto, texto español) -> traducción (no vacía).
    entries: HashMap<(String, String), String>,
}

struct Catalog {
    /// El idioma base primero; el resto por código.
    langs: Vec<Lang>,
}

impl Catalog {
    /// Texto en el idioma `i` con la cadena de respaldo idioma -> inglés -> español.
    fn text(&self, i: usize, ctx: &str, es: &str) -> String {
        if i == 0 {
            return es.to_string();
        }
        let key = (ctx.to_string(), es.to_string());
        if let Some(s) = self.langs[i].entries.get(&key) {
            return s.clone();
        }
        if let Some(s) = self
            .langs
            .iter()
            .find(|l| l.code == "en")
            .and_then(|en| en.entries.get(&key))
        {
            return s.clone();
        }
        es.to_string()
    }
}

fn po_unescape(s: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            other => return Err(format!("escape no admitido: \\{other:?}")),
        }
    }
    Ok(out)
}

/// Lee un .po sencillo: `msgctxt`, `msgid`, `msgstr` y líneas de continuación `"..."`.
/// Las líneas que empiezan por `#` son comentarios.
fn parse_po(path: &PathBuf) -> Result<Lang, String> {
    let txt = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Un editor que guarda «UTF-8 con BOM» no debe romper la compilacion.
    let txt = txt.strip_prefix('\u{feff}').unwrap_or(&txt);
    let code = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();
    let mut entries = HashMap::new();
    let mut header = String::new();
    let (mut ctx, mut id, mut st) = (None::<String>, None::<String>, None::<String>);
    let mut cur: u8 = 0; // 1 ctx, 2 id, 3 str
    // `#, fuzzy`: traduccion por revisar; se trata como sin traducir (sale en ingles).
    let mut fuzzy = false;
    let mut dup: Option<String> = None;
    let mut flush = |ctx: &mut Option<String>,
                     id: &mut Option<String>,
                     st: &mut Option<String>,
                     header: &mut String,
                     fuzzy: &mut bool| {
        if let (Some(i), Some(s)) = (id.take(), st.take()) {
            let c = ctx.take().unwrap_or_default();
            if i.is_empty() && c.is_empty() {
                *header = s;
            } else if entries.contains_key(&(c.clone(), i.clone())) {
                dup.get_or_insert(i);
            } else if !s.is_empty() && !*fuzzy {
                entries.insert((c, i), s);
            }
            // La marca es de la entrada que se acaba de cerrar.
            *fuzzy = false;
        }
        *ctx = None;
    };
    for (n, raw) in txt.lines().enumerate() {
        let line = raw.trim();
        let err = |m: &str| format!("{}:{}: {m}", path.display(), n + 1);
        if let Some(flags) = line.strip_prefix("#,") {
            if st.is_some() {
                flush(&mut ctx, &mut id, &mut st, &mut header, &mut fuzzy);
                cur = 0;
            }
            fuzzy |= flags.split(',').any(|f| f.trim() == "fuzzy");
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (kw, rest) = match line.find(' ') {
            Some(p) if !line.starts_with('"') => (&line[..p], line[p + 1..].trim()),
            _ => ("", line),
        };
        if !(rest.starts_with('"') && rest.ends_with('"') && rest.len() >= 2) {
            return Err(err("se esperaba un texto entre comillas"));
        }
        let val = po_unescape(&rest[1..rest.len() - 1]).map_err(|e| err(&e))?;
        match kw {
            "msgctxt" => {
                flush(&mut ctx, &mut id, &mut st, &mut header, &mut fuzzy);
                ctx = Some(val);
                cur = 1;
            }
            "msgid" => {
                if cur != 1 {
                    flush(&mut ctx, &mut id, &mut st, &mut header, &mut fuzzy);
                }
                id = Some(val);
                cur = 2;
            }
            "msgstr" => {
                st = Some(val);
                cur = 3;
            }
            "" => match cur {
                1 => ctx.get_or_insert_default().push_str(&val),
                2 => id.get_or_insert_default().push_str(&val),
                3 => st.get_or_insert_default().push_str(&val),
                _ => return Err(err("continuación sin msgid/msgstr")),
            },
            other => return Err(err(&format!("palabra clave desconocida: {other}"))),
        }
    }
    flush(&mut ctx, &mut id, &mut st, &mut header, &mut fuzzy);
    if let Some(d) = dup {
        return Err(format!(
            "{}: la frase {d:?} está dos veces (borra una)",
            path.display()
        ));
    }
    let meta = |k: &str| {
        header.lines().find_map(|l| {
            let (a, b) = l.split_once(':')?;
            (a.trim() == k).then(|| b.trim().to_string())
        })
    };
    let name = meta("X-Language-Name")
        .ok_or_else(|| format!("{}: falta X-Language-Name", path.display()))?;
    let lcid_s = meta("X-Windows-LCID")
        .ok_or_else(|| format!("{}: falta X-Windows-LCID", path.display()))?;
    // `0x040C` en hexadecimal; solo cifras (`1036`), en decimal.
    let lcid_t = lcid_s.trim();
    let lcid = match lcid_t
        .strip_prefix("0x")
        .or_else(|| lcid_t.strip_prefix("0X"))
    {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None if lcid_t.bytes().all(|b| b.is_ascii_digit()) => lcid_t.parse().ok(),
        None => u32::from_str_radix(lcid_t, 16).ok(),
    }
    .ok_or_else(|| format!("{}: X-Windows-LCID no válido", path.display()))?;
    // Separador decimal: el de `X-Decimal-Separator`; si no esta (ficheros de antes), el
    // que no sea el de miles de `X-Thousands-Separator`, y si tampoco, el punto.
    let unquote = |s: String| s.trim().trim_matches('\'').chars().next();
    let decimal = match meta("X-Decimal-Separator").and_then(unquote) {
        Some(c) => c,
        None => match meta("X-Thousands-Separator").and_then(unquote) {
            Some('.') => ',',
            _ => '.',
        },
    };
    Ok(Lang {
        code,
        name,
        lcid,
        decimal,
        path: path.clone(),
        entries,
    })
}

fn load() -> Result<Catalog, String> {
    let dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?).join("lang");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "po"))
        .collect();
    files.sort();
    let mut langs = files.iter().map(parse_po).collect::<Result<Vec<_>, _>>()?;
    let base = langs
        .iter()
        .position(|l| l.code == BASE)
        .ok_or_else(|| format!("falta {}/{BASE}.po", dir.display()))?;
    let b = langs.remove(base);
    langs.insert(0, b);
    Ok(Catalog { langs })
}

fn catalog() -> Result<&'static Catalog, String> {
    static C: OnceLock<Result<Catalog, String>> = OnceLock::new();
    C.get_or_init(load).as_ref().map_err(Clone::clone)
}

fn split_top(ts: Ts) -> Vec<Ts> {
    let mut parts = vec![Ts::new()];
    for tt in ts {
        if let TokenTree::Punct(p) = &tt
            && p.as_char() == ','
        {
            parts.push(Ts::new());
            continue;
        }
        parts.last_mut().unwrap().extend([tt]);
    }
    if parts.last().is_some_and(proc_macro2::TokenStream::is_empty) {
        parts.pop();
    }
    parts
}

/// `ctx = "texto"`.
fn parse_ctx(ts: &Ts) -> Option<String> {
    let v: Vec<TokenTree> = ts.clone().into_iter().collect();
    match v.as_slice() {
        [TokenTree::Ident(i), TokenTree::Punct(p), lit] if i == "ctx" && p.as_char() == '=' => {
            syn::parse2::<LitStr>(lit.clone().into())
                .ok()
                .map(|l| l.value())
        }
        _ => None,
    }
}

fn error(span: Span, msg: &str) -> TokenStream {
    syn::Error::new(span, msg).to_compile_error().into()
}

/// Literal con el texto `s` y el mismo span que el original (para que `format!` pueda
/// capturar variables del código que llama).
fn lit_like(s: &str, orig: &LitStr) -> Literal {
    let mut l = Literal::string(s);
    l.set_span(orig.span());
    l
}

/// Marcadores `{...}` de un texto de `format!`, como los ve `tools/i18n.py check`: los
/// `{}` sin nombre se numeran en orden (`{0}`, `{1}`...), asi una traduccion los puede
/// reordenar con `{1} … {0}`. `Err` si hay una llave suelta (sin cerrar o sin abrir).
fn placeholders(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut n = 0;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' if it.peek() == Some(&'{') => {
                it.next();
            }
            '}' if it.peek() == Some(&'}') => {
                it.next();
            }
            '{' => {
                let mut inner = String::new();
                loop {
                    match it.next() {
                        Some('}') => break,
                        Some('{') | None => return Err("una llave «{» sin cerrar".into()),
                        Some(c) => inner.push(c),
                    }
                }
                let (name, fmt) = match inner.split_once(':') {
                    Some((a, b)) => (a.to_string(), format!(":{b}")),
                    None => (inner, String::new()),
                };
                let name = if name.is_empty() {
                    n += 1;
                    (n - 1).to_string()
                } else {
                    name
                };
                out.push(format!("{{{name}{fmt}}}"));
            }
            '}' => return Err("una llave «}» sin abrir".into()),
            _ => {}
        }
    }
    out.sort();
    Ok(out)
}

/// Expande a `match crate::i18n::idx() { 1 => <expr en idioma 1>, ..., _ => <español> }`.
fn expand(input: TokenStream, format: bool) -> TokenStream {
    let input: Ts = input.into();
    let whole = input.clone().into_iter().next().map(|t| t.span());
    let mut parts = split_top(input);
    if parts.is_empty() {
        return error(Span::call_site(), "falta el texto en español");
    }
    let first = parts.remove(0);
    let lit: LitStr = match syn::parse2(first) {
        Ok(l) => l,
        Err(_) => {
            return error(
                whole.unwrap_or_else(Span::call_site),
                "el primer argumento debe ser un texto literal en español",
            );
        }
    };
    let mut ctx = String::new();
    if let Some(c) = parts.first().and_then(parse_ctx) {
        ctx = c;
        parts.remove(0);
    }
    if !format && !parts.is_empty() {
        return error(
            lit.span(),
            "t! solo admite el texto (y `ctx = \"...\"`); usa tf! para formatear",
        );
    }
    let cat = match catalog() {
        Ok(c) => c,
        Err(e) => return error(lit.span(), &format!("traducciones: {e}")),
    };
    let es = lit.value();
    // El inglés es el idioma de respaldo: toda frase del código debe tenerlo, así una
    // frase nueva (o un texto que no coincide con el .po) no compila sin traducción.
    if let Some(en) = cat.langs.iter().find(|l| l.code == "en")
        && !en.entries.contains_key(&(ctx.clone(), es.clone()))
    {
        return error(
            lit.span(),
            &format!(
                "falta la traducción inglesa de {es:?}{} en lang/en.po \
                 (python tools/i18n.py update la añade para traducirla)",
                if ctx.is_empty() {
                    String::new()
                } else {
                    format!(" (ctx = {ctx:?})")
                }
            ),
        );
    }
    let mut args = Ts::new();
    for p in parts {
        args.extend(quote!(, #p));
    }
    let make = |l: Literal| -> Ts {
        if format {
            quote!(::std::format!(#l #args))
        } else {
            quote!(#l)
        }
    };
    // Con tf!, cada traduccion tiene que traer los mismos marcadores que el original:
    // si no, `format!` daria un error poco claro (llaves) o, peor, compilaria con otra
    // variable del codigo que llama (`{e}` en vez de `{n}`).
    if format {
        let want = match placeholders(&es) {
            Ok(p) => p,
            Err(e) => return error(lit.span(), &format!("texto de formato no válido: {e}")),
        };
        for l in cat.langs.iter().skip(1) {
            let Some(t) = l.entries.get(&(ctx.clone(), es.clone())) else {
                continue;
            };
            let file = l
                .path
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            match placeholders(t) {
                Err(e) => {
                    return error(
                        lit.span(),
                        &format!("lang/{file}: la traducción de {es:?} tiene {e}: {t:?}"),
                    );
                }
                Ok(got) if got != want => {
                    return error(
                        lit.span(),
                        &format!(
                            "lang/{file}: la traducción de {es:?} tiene otros marcadores \
                             ({} en vez de {}): {t:?}",
                            got.join(" "),
                            want.join(" ")
                        ),
                    );
                }
                Ok(_) => {}
            }
        }
    }
    let mut arms = Ts::new();
    for i in 1..cat.langs.len() {
        let t = cat.text(i, &ctx, &es);
        let body = make(lit_like(&t, &lit));
        arms.extend(quote!(#i => #body,));
    }
    let base_lit = lit_like(&es, &lit);
    let base = make(base_lit);
    if arms.is_empty() {
        return base.into();
    }
    quote!(match crate::i18n::idx() { #arms _ => #base }).into()
}

/// Texto en el idioma activo (`&'static str`): `t!("Buscar")`; con contexto, para un
/// texto español que se traduce distinto según el sitio: `t!("Mostrar", ctx = "unhide")`.
#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    expand(input, false)
}

/// `format!` en el idioma activo: `tf!("{n} entradas")`, `tf!("{} de {}", a, b)`.
#[proc_macro]
pub fn tf(input: TokenStream) -> TokenStream {
    expand(input, true)
}

/// Idiomas disponibles: `&[crate::i18n::LangMeta]`, el español primero. Incluye los .po
/// con `include_bytes!` para que cambiar una traducción vuelva a compilar el programa.
#[proc_macro]
pub fn languages(_input: TokenStream) -> TokenStream {
    let cat = match catalog() {
        Ok(c) => c,
        Err(e) => return error(Span::call_site(), &format!("traducciones: {e}")),
    };
    let mut items = Ts::new();
    let mut deps = Ts::new();
    for l in &cat.langs {
        let (code, name, lcid, dec) = (&l.code, &l.name, l.lcid, l.decimal);
        items.extend(
            quote!(crate::i18n::LangMeta { code: #code, name: #name, lcid: #lcid, decimal: #dec },),
        );
        let p = l.path.to_string_lossy().to_string();
        deps.extend(quote!(
            const _: &[u8] = include_bytes!(#p);
        ));
    }
    quote!({ #deps &[#items] }).into()
}

/// Todas las frases: `&[(contexto, español, &[traducción por idioma, español incluido])]`.
/// Sirve para traducir en tiempo de ejecución textos que no pasan por `t!` (la ayuda
/// de la línea de órdenes de clap) o para mostrar un texto en otro idioma.
#[proc_macro]
pub fn catalog_entries(_input: TokenStream) -> TokenStream {
    let cat = match catalog() {
        Ok(c) => c,
        Err(e) => return error(Span::call_site(), &format!("traducciones: {e}")),
    };
    let mut keys: Vec<&(String, String)> =
        cat.langs.iter().flat_map(|l| l.entries.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut items = Ts::new();
    for (ctx, es) in keys {
        let texts: Vec<String> = (0..cat.langs.len()).map(|i| cat.text(i, ctx, es)).collect();
        items.extend(quote!((#ctx, #es, &[#(#texts),*]),));
    }
    quote!(&[#items]).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn po(name: &str, body: &str) -> Result<Lang, String> {
        // Una carpeta por llamada: los tests van en paralelo y no deben borrarse la suya.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ferreupd-po-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        let r = parse_po(&p);
        let _ = std::fs::remove_dir_all(&dir);
        r
    }

    const HEAD: &str = "msgid \"\"\nmsgstr \"\"\n\"X-Language-Name: Test\\n\"\n";

    #[test]
    fn bom_fuzzy_y_lcid() {
        let body = format!(
            "\u{feff}{HEAD}\"X-Windows-LCID: 1036\\n\"\n\n\
             msgid \"a\"\nmsgstr \"A\"\n\n#, fuzzy\nmsgid \"b\"\nmsgstr \"B\"\n\n\
             msgid \"c\"\nmsgstr \"C\"\n"
        );
        let l = po("fr.po", &body).unwrap();
        assert_eq!(l.lcid, 1036);
        assert!(l.entries.contains_key(&(String::new(), "a".into())));
        // La marca fuzzy es solo de «b».
        assert!(!l.entries.contains_key(&(String::new(), "b".into())));
        assert!(l.entries.contains_key(&(String::new(), "c".into())));
        let hex = format!("{HEAD}\"X-Windows-LCID: 0x040C\\n\"\n");
        assert_eq!(po("fr.po", &hex).unwrap().lcid, 0x040C);
    }

    #[test]
    fn marcadores_de_formato() {
        let p = |s: &str| placeholders(s).unwrap();
        assert_eq!(p("{} de {}"), ["{0}", "{1}"]);
        assert_eq!(p("{1} … {0}"), p("{} de {}"));
        assert_eq!(p("{n} entradas {{literal}}"), ["{n}"]);
        assert_eq!(p("{code:#010X} {:>8}"), ["{0:>8}", "{code:#010X}"]);
        assert_ne!(p("Historial: {n} entradas"), p("History: {e} entries"));
        assert!(placeholders("abre { sin cerrar").is_err());
        assert!(placeholders("cierra } sin abrir").is_err());
    }

    #[test]
    fn frase_repetida_es_error() {
        let body = format!(
            "{HEAD}\"X-Windows-LCID: 0x0409\\n\"\n\nmsgid \"a\"\nmsgstr \"A\"\n\nmsgid \"a\"\nmsgstr \"B\"\n"
        );
        let Err(e) = po("en.po", &body) else {
            panic!("se esperaba un error");
        };
        assert!(e.contains("dos veces"), "{e}");
    }
}
