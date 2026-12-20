//! ferreupd — port a Rust de `WuMgr` (gestion de Windows Update via WUA COM API).
//!
//! Modulos:
//!   - `wu`     : envoltorio COM sobre `WUApiLib` (buscar, historial, descargar, instalar, desinstalar, ocultar)
//!   - `errors` : explicacion de codigos de error (+ pistas accionables)
//!   - `info`   : datos del sistema (version, reinicio pendiente)
//!   - `config` : lista negra de KB en %APPDATA%\ferreupd\config.ini
//!   - `diag`   : analisis de CBS.log
//!   - `gui`    : interfaz grafica nativa Win32
//!
//! Sin argumentos (doble clic) se abre la interfaz grafica; con argumentos funciona como CLI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
extern crate ferreupd_i18n;

mod agent;
mod config;
mod diag;
mod errors;
// Generado por tools/gen_errors.py: varios codigos comparten mensaje.
#[allow(clippy::match_same_arms)]
mod errors_table;
mod gui;
mod i18n;
mod info;
mod manual;
mod net;
mod theme;
mod trust;
mod tweaks;
mod wu;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use config::Config;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "ferreupd",
    version,
    about = "Gestor de Windows Update en Rust (port de WuMgr)",
    after_help = "Sin argumentos (o doble clic en el Explorador) se abre la interfaz gráfica.\nEjemplos CLI:\n  ferreupd search                  actualizaciones pendientes\n  ferreupd install --kb KB5143579 --yes\n  ferreupd diag                    diagnóstico de %SystemRoot%\\Logs\\CBS\\CBS.log"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Busca actualizaciones (por defecto, las pendientes: IsInstalled=0)
    Search {
        /// Lista las ya instaladas (IsInstalled=1)
        #[arg(long)]
        installed: bool,
        /// Usa la cache local en lugar de consultar Windows Update
        #[arg(long)]
        offline: bool,
        /// Filtra por texto en el titulo (sin distinguir mayusculas)
        #[arg(long)]
        filter: Option<String>,
    },
    /// Historial de actualizaciones (mas recientes primero)
    History {
        /// Numero de entradas a mostrar
        #[arg(short, long, default_value_t = 15)]
        count: usize,
    },
    /// Explica un codigo de error de Windows Update (p. ej. 0x800f081f)
    Errors {
        /// Codigo en hexadecimal (se acepta con o sin prefijo 0x)
        code: String,
    },
    /// Datos del sistema: version, edicion y reinicio pendiente
    Info,
    /// Descarga una actualizacion (o todas) sin instalarla. Requiere administrador
    Download {
        /// KB a descargar (p. ej. 5143579 o KB5143579)
        #[arg(long)]
        kb: Option<String>,
        /// Todas las pendientes
        #[arg(long)]
        all: bool,
        /// Incluye tambien las que estan en la lista negra
        #[arg(long)]
        force: bool,
    },
    /// Descarga (si hace falta) e instala una actualizacion (o todas). Requiere administrador
    Install {
        /// KB a instalar
        #[arg(long)]
        kb: Option<String>,
        /// Todas las pendientes
        #[arg(long)]
        all: bool,
        /// Incluye tambien las que estan en la lista negra
        #[arg(long)]
        force: bool,
        /// Confirma la operacion (sin esto solo muestra el plan)
        #[arg(long)]
        yes: bool,
    },
    /// Desinstala una actualizacion instalada. Requiere administrador
    Uninstall {
        /// KB a desinstalar
        #[arg(long)]
        kb: String,
        /// Confirma la operacion
        #[arg(long)]
        yes: bool,
    },
    /// Oculta una actualizacion pendiente (deja de ofrecerse)
    Hide {
        /// KB a ocultar
        #[arg(long)]
        kb: String,
    },
    /// Vuelve a mostrar una actualizacion oculta
    Unhide {
        /// KB a mostrar
        #[arg(long)]
        kb: String,
    },
    /// Lista negra de KB (config.ini)
    Blacklist {
        #[command(subcommand)]
        action: BlacklistCmd,
    },
    /// Analiza CBS.log y explica por que falla una actualizacion
    Diag {
        /// Ruta del registro (por defecto %SystemRoot%\Logs\CBS\CBS.log)
        #[arg(long)]
        log: Option<PathBuf>,
        /// MB a leer del final del registro (0 = entero)
        #[arg(long, default_value_t = 0)]
        tail_mb: u64,
    },
}

#[derive(Subcommand)]
enum BlacklistCmd {
    /// Muestra la lista negra
    List,
    /// Anade un KB a la lista negra
    Add { kb: String },
    /// Quita un KB de la lista negra
    Remove { kb: String },
}

// Argumentos estilo WuMgr: -tray, -update, -offline [download|no_download],
// -online <servicio>, -manual, -provisioned, -onclose <cmd>, -NoUAC.
const GUI_FLAGS: [&str; 9] = [
    "-tray",
    "-update",
    "-offline",
    "-online",
    "-manual",
    "-provisioned",
    "-onclose",
    "-nouac",
    "-silent",
];

/// Las DLL que se cargan en tiempo de ejecucion (`LoadLibraryW` y lo que estas carguen
/// a su vez) solo se buscan en System32, no junto al exe ni en el `PATH`: si ferreupd
/// esta en Descargas y se eleva, alli cualquier programa del usuario podria dejar una DLL
/// con el nombre de una de Windows. Las importaciones del propio exe las resuelve Windows
/// antes de `main`; para esas, la proteccion es tenerlo en Archivos de programa.
fn harden_dll_search() {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
    };
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

/// Valor de `-online` / `-onclose`: el argumento siguiente, salvo que sea otra opcion
/// (empieza por `-`), como `GetArg` de `WuMgr`. Asi `-online -tray` no guarda «-tray» como
/// origen (con el que todas las busquedas fallarian) ni se pierde `-tray`.
fn flag_value(next: Option<&String>) -> Option<String> {
    next.filter(|v| !v.starts_with('-') && !v.trim().is_empty())
        .cloned()
}

fn main() {
    harden_dll_search();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();

    // Primer arranque tras el cambio de nombre (wumgr-rs -> ferreupd): se conservan la
    // configuracion, las descargas y el "Arrancar con Windows".
    config::migrate_legacy_dirs();

    // Idioma: `-lang es|en` (solo para esta ejecucion), si no el de Opciones y, si es
    // "auto", el de Windows. Se fija antes de crear cualquier texto.
    let (lang_arg, args) = take_lang_arg(args);
    let saved = Config::load().get("Language", "auto");
    i18n::set_idx(i18n::resolve(lang_arg.as_deref(), &saved));
    // Idioma que no existe: se dice (en la consola o, en la ventana, en el registro de
    // actividad) en vez de ignorarlo.
    let bad_lang = lang_arg
        .filter(|l| !l.trim().eq_ignore_ascii_case("auto") && i18n::parse_pref(l).is_none());
    let lang_note = bad_lang.map(|l| {
        let codes = i18n::LANGS
            .iter()
            .map(|l| l.code)
            .collect::<Vec<_>>()
            .join(", ");
        if l.trim().is_empty() {
            tf!("aviso: falta el idioma tras -lang; se usa el de siempre. Disponibles: {codes}")
        } else {
            tf!("aviso: no hay idioma «{l}»; se usa el de siempre. Disponibles: {codes}")
        }
    });
    let notes: Vec<String> = lang_note.iter().cloned().collect();

    // Sin argumentos (doble clic en el Explorador): interfaz grafica.
    if args.is_empty() {
        gui_first_start();
        gui::run(&gui::GuiStart {
            notes,
            ..Default::default()
        });
        return;
    }

    let strs: Vec<String> = args
        .iter()
        .map(|s| s.to_string_lossy().to_string())
        .collect();
    let a0 = strs[0].to_ascii_lowercase();

    // Instancia elevada de la GUI (acciones o ajustes que requieren administrador).
    if a0 == "--elevated" {
        install_gui_panic_hook();
        let action = strs.get(1).cloned().unwrap_or_default();
        let items: Vec<String> = strs.iter().skip(2).cloned().collect();
        gui::run(&gui::GuiStart {
            elevated: Some(gui::ElevatedRequest { action, items }),
            notes,
            ..Default::default()
        });
        return;
    }

    if GUI_FLAGS.contains(&a0.as_str()) {
        gui_first_start();
        let mut start = gui::GuiStart::default();
        let mut i = 0;
        while i < strs.len() {
            let a = strs[i].to_ascii_lowercase();
            match a.as_str() {
                "-tray" | "-silent" => start.tray = true,
                "-update" => start.update = true,
                "-manual" => start.manual = true,
                "-provisioned" => start.provisioned = true,
                "-nouac" => start.no_uac = true,
                // Sin valor solo activa el modo offline; «Descargar wsusscn2.cab» queda
                // como estuviera (como en WuMgr).
                "-offline" => {
                    let mut val = String::new();
                    if let Some(next) = strs.get(i + 1) {
                        let n = next.to_ascii_lowercase();
                        if n == "download" || n == "no_download" {
                            val = n;
                            i += 1;
                        }
                    }
                    start.offline = Some(val);
                }
                "-online" => {
                    if let Some(v) = flag_value(strs.get(i + 1)) {
                        start.online = Some(v);
                        i += 1;
                    }
                }
                "-onclose" => {
                    if let Some(v) = flag_value(strs.get(i + 1)) {
                        start.onclose = Some(v);
                        i += 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        start.notes = notes;
        gui::run(&start);
        return;
    }

    // Con argumentos de CLI. En release el exe es de subsistema GUI, asi que hay que
    // engancharse a la consola del padre.
    #[cfg(not(debug_assertions))]
    attach_parent_console();
    if let Some(n) = lang_note {
        eprintln!("{n}");
    }

    let matches = cli_command()
        .get_matches_from(std::iter::once(std::ffi::OsString::from("ferreupd")).chain(args));
    if let Some(("help", m)) = matches.subcommand() {
        help_subcommand(m);
    }
    let cli =
        Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.format(&mut cli_command()).exit());
    let res: Result<(), String> = match cli.cmd {
        Cmd::Search {
            installed,
            offline,
            filter,
        } => cmd_search(installed, !offline, filter.as_deref()),
        Cmd::History { count } => cmd_history(count),
        Cmd::Errors { code } => cmd_errors(&code),
        Cmd::Info => {
            info::print();
            Ok(())
        }
        Cmd::Download { kb, all, force } => cmd_download(kb.as_deref(), all, force),
        Cmd::Install {
            kb,
            all,
            force,
            yes,
        } => cmd_install(kb.as_deref(), all, force, yes),
        Cmd::Uninstall { kb, yes } => cmd_uninstall(&kb, yes),
        Cmd::Hide { kb } => cmd_hide(&kb, true),
        Cmd::Unhide { kb } => cmd_hide(&kb, false),
        Cmd::Blacklist { action } => cmd_blacklist(action),
        Cmd::Diag { log, tail_mb } => cmd_diag(log, tail_mb),
    };
    if let Err(e) = res {
        eprintln!("error: {e}");
        if let Some(code) = extract_hr(&e)
            && let Some(h) = errors::hint(code)
        {
            let first = h.lines().next().unwrap_or("");
            eprintln!("{}", tf!("pista: {first}"));
        }
        std::process::exit(1);
    }
}

/// Definicion de clap del CLI. Los textos de ayuda de los atributos estan en español;
/// en otro idioma se traducen aqui con el catalogo de `lang/*.po` (los nombres de
/// ordenes y opciones no cambian).
fn cli_command() -> clap::Command {
    let cmd = Cli::command();
    let cmd = if i18n::idx() == 0 {
        cmd
    } else {
        translate_help(cmd, i18n::idx())
    };
    localize_chrome(cmd, true)
}

/// Lo que clap escribe por su cuenta en la ayuda («Usage», «Commands», «Options», «Print
/// help») en el idioma activo. La orden `help` de clap se cambia por una propia con el
/// texto traducido (ver [`help_subcommand`]); los mensajes de error de clap siguen en
/// ingles.
fn localize_chrome(mut cmd: clap::Command, root: bool) -> clap::Command {
    use clap::{Arg, ArgAction};
    cmd = cmd
        .help_template(format!(
            "{{before-help}}{{about-with-newline}}\n{} {{usage}}\n\n{{all-args}}{{after-help}}",
            t!("Uso:")
        ))
        .subcommand_help_heading(t!("Órdenes"))
        .disable_help_flag(true)
        .arg(
            Arg::new("help")
                .short('h')
                .long("help")
                .action(ArgAction::Help)
                .help(t!("Muestra la ayuda")),
        );
    let ids: Vec<(clap::Id, bool)> = cmd
        .get_arguments()
        .map(|a| (a.get_id().clone(), a.is_positional()))
        .collect();
    for (id, positional) in ids {
        cmd = cmd.mut_arg(id, |a| {
            a.help_heading(if positional {
                t!("Argumentos")
            } else {
                t!("Opciones")
            })
        });
    }
    let subs: Vec<String> = cmd
        .get_subcommands()
        .map(|s| s.get_name().to_string())
        .collect();
    for name in subs {
        cmd = cmd.mut_subcommand(name, |s| localize_chrome(s, false));
    }
    if root {
        cmd = cmd
            .disable_version_flag(true)
            .arg(
                Arg::new("version")
                    .short('V')
                    .long("version")
                    .action(ArgAction::Version)
                    .help(t!("Muestra la versión"))
                    .help_heading(t!("Opciones")),
            )
            .disable_help_subcommand(true)
            .subcommand(
                clap::Command::new("help")
                    .about(t!("Muestra la ayuda general o la de una orden"))
                    .arg(
                        Arg::new("orden")
                            .num_args(0..)
                            .help(t!("Orden (y subórdenes)")),
                    )
                    .help_template(format!(
                        "{{about-with-newline}}\n{} {{usage}}\n\n{{all-args}}",
                        t!("Uso:")
                    ))
                    .disable_help_flag(true),
            );
    }
    cmd
}

/// `ferreupd help [orden...]`: la ayuda de esa orden (o la general), como la de clap.
fn help_subcommand(m: &clap::ArgMatches) -> ! {
    let mut cmd = cli_command().bin_name("ferreupd");
    // Con el arbol construido, cada suborden sabe su nombre completo («ferreupd install»).
    cmd.build();
    let path: Vec<String> = m
        .get_many::<String>("orden")
        .map(|v| v.cloned().collect())
        .unwrap_or_default();
    let mut cur = &mut cmd;
    for p in &path {
        if let Some(s) = cur.find_subcommand_mut(p) {
            cur = s;
        } else {
            eprintln!("{}", tf!("error: no existe la orden «{p}»"));
            std::process::exit(2);
        }
    }
    let _ = cur.print_help();
    std::process::exit(0)
}

/// Traduce al idioma `lang` la ayuda de una orden y de sus subordenes y opciones. Un
/// texto sin traduccion se queda en español (lo detecta el test `ayuda_traducida`).
fn translate_help(mut cmd: clap::Command, lang: usize) -> clap::Command {
    let tr =
        |s: Option<&clap::builder::StyledStr>| s.and_then(|s| i18n::tr_in(lang, &s.to_string()));
    if let Some(t) = tr(cmd.get_about()) {
        cmd = cmd.about(t);
    }
    if let Some(t) = tr(cmd.get_long_about()) {
        cmd = cmd.long_about(t);
    }
    if let Some(t) = tr(cmd.get_before_help()) {
        cmd = cmd.before_help(t);
    }
    if let Some(t) = tr(cmd.get_after_help()) {
        cmd = cmd.after_help(t);
    }
    let ids: Vec<clap::Id> = cmd.get_arguments().map(|a| a.get_id().clone()).collect();
    for id in ids {
        cmd = cmd.mut_arg(id, |mut a| {
            if let Some(t) = tr(a.get_help()) {
                a = a.help(t);
            }
            if let Some(t) = tr(a.get_long_help()) {
                a = a.long_help(t);
            }
            a
        });
    }
    let subs: Vec<String> = cmd
        .get_subcommands()
        .map(|s| s.get_name().to_string())
        .collect();
    for name in subs {
        cmd = cmd.mut_subcommand(name, |s| translate_help(s, lang));
    }
    cmd
}

/// Arranque normal de la GUI (no la instancia elevada): gancho de panico y, la primera
/// vez tras el cambio de nombre, el «Arrancar con Windows» pasa a ferreupd. En las
/// ordenes de consola no se toca el autoarranque.
fn gui_first_start() {
    install_gui_panic_hook();
    tweaks::migrate_legacy_autostart();
}

/// Quita `-lang X` / `--lang X` / `/lang X` / `-lang=X` / `/lang=X` de los argumentos y
/// devuelve X. El valor separado solo se toma si no parece otra opcion ni una orden
/// (`ferreupd -lang search` no se come la orden).
fn take_lang_arg(args: Vec<std::ffi::OsString>) -> (Option<String>, Vec<std::ffi::OsString>) {
    let mut lang = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut it = args.into_iter().peekable();
    while let Some(a) = it.next() {
        let s = a.to_string_lossy().to_ascii_lowercase();
        if s == "-lang" || s == "--lang" || s == "/lang" {
            let next = it.peek().map(|v| v.to_string_lossy().to_string());
            match next {
                Some(v) if looks_like_lang(&v) => {
                    lang = Some(v);
                    it.next();
                }
                // Falta el valor: se avisa como idioma desconocido.
                _ => lang = Some(String::new()),
            }
        } else if let Some(v) = s
            .strip_prefix("-lang=")
            .or_else(|| s.strip_prefix("--lang="))
            .or_else(|| s.strip_prefix("/lang="))
        {
            lang = Some(v.to_string());
        } else {
            rest.push(a);
        }
    }
    (lang, rest)
}

/// Valor de `-lang`: un idioma conocido, `auto` o algo que no sea una opcion ni una
/// orden de la consola.
fn looks_like_lang(v: &str) -> bool {
    let l = v.trim().to_ascii_lowercase();
    if l == "auto" || i18n::parse_pref(&l).is_some() {
        return true;
    }
    !l.starts_with('-')
        && !l.starts_with('/')
        && !cli_command().get_subcommands().any(|c| c.get_name() == l)
}

/// En la GUI no hay consola: un panic (que dentro del procedimiento de ventana termina
/// el proceso) se mostraria sin ningun aviso. Se ensena en un cuadro de dialogo y se
/// guarda en `%LOCALAPPDATA%\ferreupd\panic.log`.
fn install_gui_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let text = tf!(
            "ferreupd ha encontrado un error interno y tiene que cerrarse.\n\n{info}\n\nVersión {}",
            env!("CARGO_PKG_VERSION")
        );
        // Como administrador, en la carpeta protegida: escribir en el perfil del usuario
        // se podria redirigir con una union.
        let dir = if trust::is_elevated() {
            trust::admin_work_dir().ok()
        } else {
            Some(config::data_dir())
        };
        if let Some(dir) = dir {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(
                dir.join("panic.log"),
                format!(
                    "{} {text}\n",
                    chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
                ),
            );
        }
        let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                None,
                windows::core::PCWSTR(w.as_ptr()),
                windows::core::w!("ferreupd"),
                windows::Win32::UI::WindowsAndMessaging::MB_OK
                    | windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
        // Si el panic es en un hilo de trabajo la ventana seguiria abierta con la
        // operacion marcada en curso para siempre: se cierra como dice el mensaje.
        std::process::exit(101);
    }));
}

/// En un exe de subsistema GUI lanzado desde una terminal, engancha stdout/stderr/stdin
/// a la consola del proceso padre para que la salida del CLI se vea. Si quien nos lanza
/// ya dejo los flujos redirigidos (tuberia, fichero, `$()`...), no se tocan.
#[cfg(not(debug_assertions))]
fn attach_parent_console() {
    use std::fs::OpenOptions;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };
    let usable = |h: windows::Win32::Foundation::HANDLE| !h.is_invalid() && !h.0.is_null();
    unsafe {
        let out_ok = GetStdHandle(STD_OUTPUT_HANDLE).map(usable).unwrap_or(false);
        let err_ok = GetStdHandle(STD_ERROR_HANDLE).map(usable).unwrap_or(false);
        let in_ok = GetStdHandle(STD_INPUT_HANDLE).map(usable).unwrap_or(false);
        if out_ok && err_ok && in_ok {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return;
        }
        // Solo se cambia el que falta: con `ferreupd search > out.txt` la salida sigue
        // yendo al fichero y solo los errores van a la consola.
        if (!out_ok || !err_ok)
            && let Ok(f) = OpenOptions::new().write(true).open("CONOUT$")
        {
            let h = HANDLE(f.as_raw_handle());
            if !out_ok {
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
            }
            if !err_ok {
                let _ = SetStdHandle(STD_ERROR_HANDLE, h);
            }
            std::mem::forget(f);
        }
        if !in_ok && let Ok(f) = OpenOptions::new().read(true).open("CONIN$") {
            let h = HANDLE(f.as_raw_handle());
            let _ = SetStdHandle(STD_INPUT_HANDLE, h);
            std::mem::forget(f);
        }
    }
}

/// Busca un HRESULT "0xXXXXXXXX" dentro de un texto.
pub(crate) fn extract_hr(s: &str) -> Option<u32> {
    let i = s.find("0x")? + 2;
    let hex: String = s[i..].chars().take(8).collect();
    u32::from_str_radix(&hex, 16).ok()
}

fn cmd_search(installed: bool, online: bool, filter: Option<&str>) -> Result<(), String> {
    let criteria = if installed {
        "IsInstalled=1"
    } else {
        "IsInstalled=0"
    };
    println!("{}", tf!("Consulta WUA: {criteria} (online={online})"));
    let cfg = Config::load();
    let mut list = wu::search(criteria, online).map_err(|e| e.to_string())?;
    if let Some(f) = filter {
        let f = f.to_lowercase();
        list.retain(|u| u.title.to_lowercase().contains(&f));
    }
    if list.is_empty() {
        println!("{}", t!("Sin resultados."));
        return Ok(());
    }
    println!("{}", tf!("{} actualizacion(es):", list.len()));
    for u in &list {
        let kbs = if u.kbs.is_empty() {
            "-".to_string()
        } else {
            u.kbs.join(",")
        };
        let blocked = if !installed && u.kbs.iter().any(|k| cfg.contains(k)) {
            t!(" | EN BLACKLIST")
        } else {
            ""
        };
        println!(
            "{}",
            tf!(
                "- {} | {} | {:.1} MB | descargada={} | oculta={} | obligatoria={}{}",
                u.title,
                kbs,
                u.size_mb,
                u.downloaded,
                u.hidden,
                u.mandatory,
                blocked
            )
        );
    }
    Ok(())
}

fn cmd_history(count: usize) -> Result<(), String> {
    let list = wu::history(count).map_err(|e| e.to_string())?;
    if list.is_empty() {
        println!("{}", t!("Historial vacio."));
        return Ok(());
    }
    for h in &list {
        let hr = if h.hr == 0 {
            String::new()
        } else {
            format!(" hr=0x{:08X}", h.hr)
        };
        println!(
            "{} | {} | {} | {}{} | {}",
            h.date, h.operation, h.result, h.title, hr, h.client
        );
    }
    Ok(())
}

fn cmd_errors(code: &str) -> Result<(), String> {
    let hex = code
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    let n = u32::from_str_radix(hex, 16).map_err(|_| tf!("codigo no valido: {code}"))?;
    if errors_table::lookup(n).is_some() {
        println!("0x{n:08X}: {}", errors::describe(n));
    } else {
        println!(
            "{}",
            tf!("0x{n:08X}: (sin descripcion en la tabla WU_E_* de WuMgr)")
        );
        if (n >> 16) == 0x800F {
            println!(
                "{}",
                t!(
                    "  origen probable: CBS (servicing del sistema; ver %SystemRoot%\\Logs\\CBS\\CBS.log)"
                )
            );
        }
    }
    if let Some(h) = errors::hint(n) {
        println!("{}", tf!("\nPista:\n{h}"));
    }
    Ok(())
}

/// Selecciona actualizaciones segun --kb / --all, saltando la lista negra salvo --force.
fn select(
    kb: Option<&str>,
    all: bool,
    force: bool,
    installed: bool,
) -> Result<Vec<wu::FoundUpdate>, String> {
    match (&kb, all) {
        (None, false) => {
            return Err(t!("indica --kb <KB> o --all").into());
        }
        (Some(_), true) => {
            return Err(t!("usa --kb o --all, no los dos").into());
        }
        _ => {}
    }
    let want = kb.map(config::normalize_kb).unwrap_or_default();
    if kb.is_some() && want.is_empty() {
        return Err(t!("KB no valido").into());
    }
    let criteria = if installed {
        "IsInstalled=1"
    } else {
        "IsInstalled=0"
    };
    let cfg = Config::load();
    let found = wu::find(criteria, true, |u| match &kb {
        Some(_) => u.kbs.iter().any(|k| k.eq_ignore_ascii_case(&want)),
        None => true,
    })
    .map_err(|e| e.to_string())?;
    let mut kept = Vec::new();
    for it in found {
        // Como en la ventana: lo oculto no se descarga ni se instala (con --all lo
        // incluiria sin avisar). Para usarla, primero `unhide`.
        if !installed && it.info.hidden {
            println!("{}", tf!("omitida (oculta): {}", it.info.title));
            continue;
        }
        let blocked = !force && it.info.kbs.iter().any(|k| cfg.contains(k));
        if blocked {
            println!("{}", tf!("omitida (blacklist): {}", it.info.title));
            continue;
        }
        kept.push(it);
    }
    if kept.is_empty() {
        return Err(t!("ninguna actualizacion coincide").into());
    }
    Ok(kept)
}

fn print_report(rep: &wu::OpReport) -> Result<(), String> {
    println!(
        "{}",
        tf!(
            "Resultado de la llamada: {} (hr=0x{:08X})",
            rep.call_result,
            rep.call_hr
        )
    );
    for it in &rep.items {
        let reboot = if it.reboot_required {
            t!(" | requiere reinicio")
        } else {
            ""
        };
        println!(
            "  - {} -> {} (hr=0x{:08X}){}",
            it.title, it.result, it.hr, reboot
        );
        if it.result != wu::OpResult::Succeeded
            && let Some(h) = errors::hint(it.hr)
        {
            let first = h.lines().next().unwrap_or("");
            println!("{}", tf!("      pista: {first}"));
        }
    }
    if rep.reboot_required {
        println!(
            "{}",
            t!("Windows pide reiniciar para completar la instalacion.")
        );
    }
    if rep.call_result == wu::OpResult::Succeeded {
        Ok(())
    } else {
        Err(tf!(
            "la operacion no se completo ({}, hr=0x{:08X})",
            rep.call_result,
            rep.call_hr
        ))
    }
}

fn cmd_download(kb: Option<&str>, all: bool, force: bool) -> Result<(), String> {
    let sel = select(kb, all, force, false)?;
    println!("{}", tf!("Descargando {} actualizacion(es)...", sel.len()));
    let rep = wu::download(&sel).map_err(|e| e.to_string())?;
    print_report(&rep)
}

fn cmd_install(kb: Option<&str>, all: bool, force: bool, yes: bool) -> Result<(), String> {
    let sel = select(kb, all, force, false)?;
    println!("{}", tf!("Plan ({} actualizacion(es)):", sel.len()));
    for it in &sel {
        println!("  - {}", it.info.title);
    }
    if !yes {
        println!(
            "{}",
            t!("Sin --yes no se instala nada (esto modifica el sistema y necesita administrador).")
        );
        return Ok(());
    }
    let rep = wu::install(&sel).map_err(|e| e.to_string())?;
    print_report(&rep)
}

fn cmd_uninstall(kb: &str, yes: bool) -> Result<(), String> {
    let want = config::normalize_kb(kb);
    if want.is_empty() {
        return Err(tf!("KB no valido: {kb}"));
    }
    if !yes {
        println!("{}", tf!("Sin --yes no se desinstala nada ({want})."));
        return Ok(());
    }
    match wu::uninstall(&want).map_err(|e| e.to_string())? {
        // Codigo de salida 1: un script que desinstala no debe darlo por hecho.
        None => Err(tf!("{want} no aparece como actualizacion instalada.")),
        Some(rep) => print_report(&rep),
    }
}

fn cmd_hide(kb: &str, hidden: bool) -> Result<(), String> {
    let titles = wu::set_hidden(kb, hidden).map_err(|e| e.to_string())?;
    let verb = if hidden {
        t!("Ocultada")
    } else {
        t!("Visible")
    };
    for title in titles {
        println!("{verb}: {title}");
    }
    Ok(())
}

fn cmd_blacklist(action: BlacklistCmd) -> Result<(), String> {
    let mut cfg = Config::load();
    match action {
        BlacklistCmd::List => {
            if cfg.blacklist.is_empty() {
                let p = config::config_path();
                let p = p.display();
                println!("{}", tf!("Lista negra vacia ({p})."));
            } else {
                for kb in &cfg.blacklist {
                    println!("{kb}");
                }
            }
        }
        BlacklistCmd::Add { kb } => {
            let k = config::normalize_kb(&kb);
            if k.is_empty() {
                return Err(tf!("KB no valido: {kb}"));
            }
            if cfg.add(&k) {
                let p = cfg.save().map_err(|e| e.to_string())?;
                let p = p.display();
                println!("{}", tf!("Anadido {k} -> {p}"));
            } else {
                println!("{}", tf!("{k} ya estaba en la lista negra."));
            }
        }
        BlacklistCmd::Remove { kb } => {
            let k = config::normalize_kb(&kb);
            if cfg.remove(&k) {
                let p = cfg.save().map_err(|e| e.to_string())?;
                let p = p.display();
                println!("{}", tf!("Quitado {k} de {p}"));
            } else {
                println!("{}", tf!("{k} no estaba en la lista negra."));
            }
        }
    }
    Ok(())
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n).collect();
        t.push_str("...");
        t
    }
}

fn cmd_diag(log: Option<PathBuf>, tail_mb: u64) -> Result<(), String> {
    let path = log.map_or_else(diag::default_log, |p| p.to_string_lossy().to_string());
    let r = diag::analyze(&path, tail_mb).map_err(|e| tf!("no se pudo leer {path}: {e}"))?;
    println!(
        "{}",
        tf!(
            "Registro : {} ({} MB analizados del final)",
            r.path,
            r.bytes_read / 1_048_576
        )
    );
    if let Some(s) = &r.last_started {
        println!("{}", tf!("Ultima fase iniciada    : {}", trunc(s, 170)));
    }
    if let Some(s) = &r.last_complete {
        let hr = match &r.last_hr {
            Some(h) => format!("  ->  {h}"),
            None => String::new(),
        };
        println!("{}", tf!("Ultima fase completada  : {}{hr}", trunc(s, 170)));
    }
    if r.not_found_total > 0 {
        let top: Vec<String> = r
            .not_found_components
            .iter()
            .map(|(n, c)| format!("{n} x{c}"))
            .collect();
        println!(
            "{}",
            tf!(
                "Componentes no encontrados: {} (top: {})",
                r.not_found_total,
                top.join(", ")
            )
        );
        let culs: Vec<String> = r
            .not_found_cultures
            .iter()
            .map(|(n, c)| format!("{n} x{c}"))
            .collect();
        println!("{}", tf!("Idiomas afectados       : {}", culs.join(", ")));
    }
    if r.corrupt_total() > 0 {
        let cats: Vec<String> = r
            .corrupt_categories
            .iter()
            .map(|(n, c)| format!("{n} x{c}"))
            .collect();
        println!(
            "{}",
            tf!(
                "Manifiestos marcados    : {} ({})",
                r.corrupt_total(),
                cats.join(", ")
            )
        );
    }
    if r.resolve_failed > 0 {
        println!("{}", tf!("Fallos de resolucion    : {}", r.resolve_failed));
    }
    if let Some(s) = &r.repair_line {
        println!("{}", tf!("Reparacion automatica   : {}", trunc(s, 190)));
    }
    if let Some(s) = &r.repair_detail {
        println!("{}", tf!("Detalle reparacion      : {s}"));
    }
    if let Some(s) = &r.detected {
        println!("{}", tf!("Corrupcion detectada    : {s}"));
    }
    if let Some(s) = &r.repaired {
        println!("{}", tf!("Reparado                : {s}"));
    }
    if r.sxs_assembly_not_found > 0 {
        println!("ERROR_SXS_ASSEMBLY_NOT_FOUND: {}", r.sxs_assembly_not_found);
    }
    println!();
    println!("{}", t!("Veredicto:"));
    for line in r.verdict() {
        println!("- {line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ayuda_traducida() {
        /// Textos de ayuda de una orden y de todo lo que cuelga de ella.
        fn texts(c: &clap::Command, out: &mut Vec<String>) {
            for s in [
                c.get_about(),
                c.get_long_about(),
                c.get_before_help(),
                c.get_after_help(),
            ]
            .into_iter()
            .flatten()
            {
                out.push(s.to_string());
            }
            for a in c.get_arguments() {
                for s in [a.get_help(), a.get_long_help()].into_iter().flatten() {
                    out.push(s.to_string());
                }
            }
            for s in c.get_subcommands() {
                texts(s, out);
            }
        }
        let mut all = Vec::new();
        texts(&Cli::command(), &mut all);
        assert!(all.len() > 20, "{all:?}");
        let en = i18n::parse_pref("en").unwrap();
        for (lang, l) in i18n::LANGS.iter().enumerate().skip(1) {
            // Todos los textos tienen traduccion (o respaldo en ingles) en cada idioma; en
            // ingles, la de verdad (sin respaldo seria el texto español).
            for s in &all {
                let t = i18n::tr_in(lang, s);
                assert!(t.is_some(), "{}: falta la ayuda {s:?} en lang/*.po", l.code);
                assert!(
                    lang != en || t != Some(s.as_str()),
                    "en: la ayuda {s:?} está sin traducir en lang/en.po"
                );
            }
            let mut cmd = translate_help(Cli::command(), lang);
            cmd.build();
            cmd.clone().debug_assert();
        }
        let help = translate_help(Cli::command(), en)
            .render_long_help()
            .to_string();
        assert!(help.contains("Windows Update manager"), "{help}");
    }

    #[test]
    fn quita_el_argumento_de_idioma() {
        let v = |x: &[&str]| x.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        let (l, r) = take_lang_arg(v(&["-tray", "-lang", "en", "-update"]));
        assert_eq!(l.as_deref(), Some("en"));
        assert_eq!(r, v(&["-tray", "-update"]));
        let (l, r) = take_lang_arg(v(&["search", "--lang=ES"]));
        assert_eq!(l.as_deref(), Some("es"));
        assert_eq!(r, v(&["search"]));
        let (l, r) = take_lang_arg(v(&["info"]));
        assert_eq!((l, r), (None, v(&["info"])));
        // No se come la orden ni otra opcion.
        let (l, r) = take_lang_arg(v(&["-lang", "search"]));
        assert_eq!((l.as_deref(), r), (Some(""), v(&["search"])));
        let (l, r) = take_lang_arg(v(&["-lang", "-tray"]));
        assert_eq!((l.as_deref(), r), (Some(""), v(&["-tray"])));
        let (l, r) = take_lang_arg(v(&["/lang=en", "info"]));
        assert_eq!((l.as_deref(), r), (Some("en"), v(&["info"])));
        let (l, _) = take_lang_arg(v(&["/LANG", "EN"]));
        assert_eq!(l.as_deref(), Some("EN"));
    }

    #[test]
    fn extrae_hresult() {
        assert_eq!(extract_hr("error: 0x80240044"), Some(0x8024_0044));
        assert_eq!(extract_hr("error 0x800F081F (CBS)"), Some(0x800F_081F));
        assert_eq!(extract_hr("sin codigo"), None);
    }

    #[test]
    fn recorta_texto() {
        assert_eq!(trunc("abcdef", 3), "abc...");
        assert_eq!(trunc("abc", 5), "abc");
        assert_eq!(trunc("ñandú", 2), "ña...");
    }

    #[test]
    fn valor_de_online_y_onclose() {
        let s = |v: &str| v.to_string();
        assert_eq!(
            flag_value(Some(&s("Microsoft Update"))),
            Some(s("Microsoft Update"))
        );
        assert_eq!(flag_value(Some(&s("-tray"))), None);
        assert_eq!(flag_value(Some(&s(""))), None);
        assert_eq!(flag_value(None), None);
    }

    #[test]
    fn kb_normalizado_en_mensaje_de_error() {
        let e = wu::WuError::Msg("no hay ninguna actualizacion pendiente con KB5143579".into());
        assert_eq!(
            e.to_string(),
            "no hay ninguna actualizacion pendiente con KB5143579"
        );
    }
}
