//! Interfaz grafica nativa (Win32) de ferreupd, inspirada en la de `WuMgr`:
//! barra lateral de navegacion, lista de actualizaciones con casillas, historial,
//! diagnostico de CBS.log y lista negra.
//!
//! Todas las llamadas COM/WUA se ejecutan en un hilo de trabajo; la ventana solo
//! recibe el resultado por `PostMessageW` (`WM_APP_RESULT`), asi la UI nunca se
//! bloquea durante una busqueda, descarga o instalacion.

use std::cmp::Ordering;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::mem::size_of;
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH,
    DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_TOP, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawFocusRect,
    DrawTextW, Ellipse, EndPaint, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, FillRect, GetStockObject,
    HBRUSH, HDC, HFONT, HGDIOBJ, InvalidateRect, NULL_PEN, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_SOLID, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RedrawWindow, RoundRect,
    SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, UpdateWindow,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CreateMutexW};
use windows::Win32::UI::Controls::{
    CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDDS_SUBITEM, CDRF_DODEFAULT,
    CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYSUBITEMDRAW, CDRF_SKIPDEFAULT,
    DRAWITEMSTRUCT, EM_SETCUEBANNER, HDF_SORTDOWN, HDF_SORTUP, HDI_FORMAT, HDITEMW, HDM_GETITEMW,
    HDM_SETITEMW, ICC_LISTVIEW_CLASSES, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES,
    INITCOMMONCONTROLSEX, INITCOMMONCONTROLSEX_ICC, InitCommonControlsEx, LIST_VIEW_ITEM_FLAGS,
    LIST_VIEW_ITEM_STATE_FLAGS, LVCDI_GROUP, LVCF_FMT, LVCF_SUBITEM, LVCF_TEXT, LVCF_WIDTH,
    LVCFMT_LEFT, LVCFMT_RIGHT, LVCOLUMNW, LVCOLUMNW_MASK, LVGA_HEADER_LEFT, LVGF_GROUPID,
    LVGF_HEADER, LVGF_STATE, LVGROUP, LVGS_COLLAPSIBLE, LVIF_GROUPID, LVIF_STATE, LVIF_TEXT,
    LVIS_STATEIMAGEMASK, LVITEMW, LVM_DELETEALLITEMS, LVM_ENABLEGROUPVIEW, LVM_GETHEADER,
    LVM_GETITEMCOUNT, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTGROUP, LVM_INSERTITEMW,
    LVM_REMOVEALLGROUPS, LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE,
    LVM_SETITEMTEXTW, LVN_COLUMNCLICK, LVN_ITEMCHANGED, LVNI_SELECTED, LVS_EX_CHECKBOXES,
    LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_EX_LABELTIP, LVS_REPORT, LVS_SHOWSELALWAYS,
    NM_CUSTOMDRAW, NMHDR, NMLISTVIEW, NMLVCUSTOMDRAW, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED,
    PBM_SETMARQUEE, PBM_SETPOS, PBM_SETRANGE, PBS_MARQUEE,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, GetLastInputInfo, LASTINPUTINFO, SetFocus, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::Shell::{
    IsUserAnAdmin, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, ACCEL_VIRT_FLAGS, AppendMenuW, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTO3STATE,
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_OWNERDRAW, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL,
    CB_RESETCONTENT, CB_SETCURSEL, CBN_SELCHANGE, CS_HREDRAW, CS_VREDRAW, CreateAcceleratorTableW,
    CreatePopupMenu, CreateWindowExW, DI_NORMAL, DefWindowProcW, DestroyAcceleratorTable,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, DrawIconEx, EN_CHANGE,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_LEFT, ES_MULTILINE, ES_READONLY, FCONTROL, FVIRTKEY,
    FindWindowW, GWL_STYLE, GWLP_USERDATA, GetClientRect, GetCursorPos, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HACCEL, HICON,
    HMENU, IDC_ARROW, IMAGE_ICON, KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW,
    MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO,
    MB_YESNOCANCEL, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MINMAXINFO, MSG, MessageBoxW, MoveWindow,
    PostMessageW, PostQuitMessage, RegisterClassExW, SM_CXICON, SM_CXSMICON, SPI_GETWORKAREA,
    SW_HIDE, SW_SHOW, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, SystemParametersInfoW,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateAcceleratorW, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NOTIFY,
    WM_NULL, WM_PAINT, WM_PRINTCLIENT, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFONT,
    WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASS_STYLES, WNDCLASSEXW, WS_BORDER, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::agent::{self, AgentEvent, AgentHandle, OpKind, ProgressMsg};
use crate::errors;
use crate::theme;
use crate::tweaks;
use crate::wu::OpResult;
use crate::{config, diag, info, wu};

mod actions;
mod events;
mod lists;
mod nav;
mod options;
mod paint;
mod results;
mod tray;
mod window;

/// Que el foco del teclado no marque un boton de opcion (no esta en el crate windows).
const BM_SETDONTCLICK: u32 = 0x00F8;
const WM_APP_RESULT: u32 = WM_APP + 1;
const WM_APP_TRAY: u32 = WM_APP + 2;
const WM_APP_SHOW: u32 = WM_APP + 3;
/// Tab en Opciones: antes de mover el foco, se desplaza la franja si el siguiente control
/// esta fuera de ella (oculto, Tab se lo saltaria). `wparam` = 1 si es Mayus+Tab.
const WM_APP_OPT_TAB: u32 = WM_APP + 4;
const APP_CLASS: &str = "FerreupdMain";
/// Nombre y version visibles (titulo de la ventana, bandeja, Acerca de).
pub const APP_TITLE: &str = concat!("ferreupd ", env!("CARGO_PKG_VERSION"));
const APP_MUTEX: &str = "Local\\ferreupd-single";
const TIMER_AUTO: usize = 1;

// IDs de controles (hMenu de cada hijo = su ID).
const ID_NAV_PENDING: i32 = 101;
const ID_NAV_INSTALLED: i32 = 102;
const ID_NAV_HIDDEN: i32 = 103;
const ID_NAV_HISTORY: i32 = 104;
const ID_NAV_DIAG: i32 = 105;
const ID_NAV_BLACKLIST: i32 = 106;
const ID_NAV_OPTIONS: i32 = 107;
const ID_NAV_TOOLS: i32 = 108;
const ID_BTN_SEARCH: i32 = 201;
const ID_BTN_DOWNLOAD: i32 = 202;
const ID_BTN_INSTALL: i32 = 203;
const ID_BTN_UNINSTALL: i32 = 204;
const ID_BTN_HIDE: i32 = 205;
const ID_CHK_ALL: i32 = 206;
const ID_EDIT_FILTER: i32 = 207;
const ID_BTN_HIST_REFRESH: i32 = 208;
const ID_BTN_DIAG: i32 = 209;
const ID_CHK_DIAG_FULL: i32 = 210;
const ID_EDIT_DIAG: i32 = 211;
const ID_EDIT_KB: i32 = 212;
const ID_BTN_KB_ADD: i32 = 213;
const ID_BTN_KB_DEL: i32 = 214;
const ID_LIST_UPDATES: i32 = 215;
const ID_LIST_HISTORY: i32 = 216;
const ID_LIST_BLACK: i32 = 217;
const ID_PROGRESS: i32 = 218;
const ID_BTN_LINKS: i32 = 219;
const ID_BTN_CANCEL: i32 = 220;
const ID_BTN_WUAUSERV: i32 = 221;
const ID_BTN_TOOLS_REFRESH: i32 = 222;
const ID_BTN_ABOUT: i32 = 223;
const ID_BTN_GITHUB: i32 = 224;
const ID_BTN_PATREON: i32 = 225;
const ID_CHK_OFFLINE: i32 = 230;
const ID_CHK_CABDL: i32 = 231;
const ID_BTN_CABDL: i32 = 232;
const ID_CMB_SOURCE: i32 = 233;
// 300+: fuera del rango de los botones de Herramientas (260..260+TOOL_SLOTS).
const ID_CMB_KIND: i32 = 300;
const ID_CMB_LANG: i32 = 301;
const ID_CMB_THEME: i32 = 302;
const ID_CHK_MANUAL: i32 = 234;
const ID_CHK_SUPERSEDED: i32 = 235;
const ID_CHK_MSUPD: i32 = 236;
const ID_CHK_DRIVERS: i32 = 237;
const ID_CHK_STORE: i32 = 238;
const ID_CHK_HIDEWU: i32 = 239;
const ID_CHK_AUTOSTART: i32 = 240;
const ID_CMB_AUTOCHECK: i32 = 241;
const ID_CHK_NOUAC: i32 = 242;
const ID_RAD_AU_DEFAULT: i32 = 243;
const ID_RAD_AU_DISABLE: i32 = 244;
const ID_RAD_AU_NOTIFY: i32 = 245;
const ID_RAD_AU_DOWNLOAD: i32 = 246;
const ID_RAD_AU_SCHED: i32 = 247;
const ID_CMB_DAY: i32 = 248;
const ID_CMB_TIME: i32 = 249;
const ID_CHK_DISABLEAU: i32 = 250;
const ID_CHK_BLOCKMS: i32 = 251;
const ID_CHK_GROUP: i32 = 252;
const ID_EDIT_LOG: i32 = 253;
const ID_BTN_TOOL_FIRST: i32 = 260;
const TOOL_SLOTS: usize = 8;
const ACC_REFRESH: i32 = 301;
const ACC_COPY: i32 = 302;
const ACC_FILTER: i32 = 303;

/// Peticion de accion con elevacion (se pasa como `--elevated <accion> <items...>`).
#[derive(Clone)]
pub struct ElevatedRequest {
    pub action: String,
    pub items: Vec<String>,
}

/// Argumentos de arranque de la GUI (equivalentes a los de `WuMgr`).
#[derive(Default)]
pub struct GuiStart {
    pub elevated: Option<ElevatedRequest>,
    pub tray: bool,
    pub update: bool,
    pub offline: Option<String>,
    pub online: Option<String>,
    pub manual: bool,
    pub provisioned: bool,
    pub no_uac: bool,
    pub onclose: Option<String>,
    /// Avisos del arranque (p. ej. un `-lang` que no existe) para el registro de
    /// actividad: la ventana no tiene consola donde verlos.
    pub notes: Vec<String>,
}

impl GuiStart {
    /// Opciones de arranque para la instancia que lanza la tarea "sin UAC"
    /// (`-onclose` no se pasa: con `-NoUAC` no se ejecuta, igual que en `WuMgr`).
    fn task_args(&self) -> Vec<String> {
        // El idioma delante (lo quita `take_lang_arg`), como en el relanzamiento por UAC:
        // si se eligio con -lang solo para esta ejecucion, la ventana elevada sale igual.
        let mut a = vec!["-lang".to_string(), crate::i18n::current().code.to_string()];
        if self.tray {
            a.push("-tray".to_string());
        }
        if self.update {
            a.push("-update".to_string());
        }
        if let Some(o) = &self.offline {
            a.push("-offline".to_string());
            if !o.is_empty() {
                a.push(o.clone());
            }
        }
        if let Some(o) = &self.online {
            a.push("-online".to_string());
            a.push(o.clone());
        }
        if self.manual {
            a.push("-manual".to_string());
        }
        if self.provisioned {
            a.push("-provisioned".to_string());
        }
        a
    }

    /// Opciones para volver a abrir la ventana tras cambiar de idioma: las que fijan el
    /// modo de trabajo se conservan (sin `-provisioned`, las Opciones bloqueadas quedaban
    /// editables). No se repiten `-tray` (la ventana se esta usando), `-update` ni la
    /// descarga del catalogo offline, que ya se hicieron.
    fn restart_args(&self) -> Vec<String> {
        let mut a = Vec::new();
        // Solo `-offline`: con un valor se volveria a guardar «Download» y se perderia lo
        // que el usuario tuviera (sin `-update` no se descarga nada al arrancar).
        if self.offline.is_some() {
            a.push("-offline".to_string());
        }
        if let Some(o) = &self.online {
            a.push("-online".to_string());
            a.push(o.clone());
        }
        if self.manual {
            a.push("-manual".to_string());
        }
        if self.provisioned {
            a.push("-provisioned".to_string());
        }
        if let Some(c) = &self.onclose {
            a.push("-onclose".to_string());
            a.push(c.clone());
        }
        if self.no_uac {
            a.push("-NoUAC".to_string());
        }
        a
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Pending,
    Installed,
    Hidden,
    History,
    Diag,
    Blacklist,
    Options,
    Tools,
}

impl View {
    fn idx(self) -> usize {
        match self {
            Self::Pending => 0,
            Self::Installed => 1,
            Self::Hidden => 2,
            Self::History => 3,
            Self::Diag => 4,
            Self::Blacklist => 5,
            Self::Options => 6,
            Self::Tools => 7,
        }
    }
    fn mode(self) -> Option<usize> {
        match self {
            Self::Pending => Some(0),
            Self::Installed => Some(1),
            Self::Hidden => Some(2),
            _ => None,
        }
    }
    fn titles(self) -> (&'static str, &'static str) {
        match self {
            Self::Pending => (
                t!("Actualizaciones pendientes"),
                t!("Actualizaciones que Windows Update ofrece y todavía no están instaladas."),
            ),
            Self::Installed => (
                t!("Actualizaciones instaladas"),
                t!("Actualizaciones presentes en el equipo; marca las que quieras desinstalar."),
            ),
            Self::Hidden => (
                t!("Actualizaciones ocultas"),
                t!("Actualizaciones ocultas; márcalas para volver a mostrarlas."),
            ),
            Self::History => (
                t!("Historial de actualizaciones"),
                t!(
                    "Operaciones registradas por Windows Update (instalaciones y desinstalaciones)."
                ),
            ),
            Self::Diag => (
                t!("Diagnóstico de CBS.log"),
                t!(
                    "Analiza C:\\Windows\\Logs\\CBS\\CBS.log y explica por qué falla una actualización."
                ),
            ),
            Self::Blacklist => (
                t!("Lista negra"),
                t!(
                    "Las KB de esta lista se omiten al descargar o instalar y salen marcadas en la lista."
                ),
            ),
            Self::Options => (
                t!("Opciones"),
                t!(
                    "Equivalen a la pestaña Options y Auto Update de WuMgr: búsqueda, inicio y actualización automática."
                ),
            ),
            Self::Tools => (
                t!("Herramientas"),
                t!(
                    "Servicio Windows Update, utilidades de la carpeta Tools, enlaces y registro de actividad."
                ),
            ),
        }
    }
}

/// Estado de una actualizacion en la lista (texto y color de la columna Estado).
#[derive(Clone, Copy, PartialEq, Eq)]
enum UpdState {
    Installed,
    Hidden,
    Blacklisted,
    Beta,
    Downloaded,
    Pending,
}

#[derive(Clone)]
struct Cached {
    updates: Vec<wu::UpdateInfo>,
    checked: Vec<bool>,
}

enum JobResult {
    History(Result<Vec<wu::HistoryEntry>, String>),
    Diag(Result<String, String>),
}

#[derive(Clone)]
struct ToolDef {
    /// Texto del boton (la entrada, para que no se corte por el nombre comun).
    label: String,
    /// Nombre completo para el registro y los mensajes.
    name: String,
    dir: PathBuf,
    exec: String,
    silent: bool,
}

/// `cur` (texto en el idioma activo) y, debajo, el mismo texto (`es`, su original en
/// español) en el idioma `target`, que aun no esta activo: para los avisos del cambio
/// de idioma.
fn in_both_langs(cur: &str, es: &str, target: usize) -> String {
    match crate::i18n::tr_in(target, es) {
        Some(t) if t != cur => format!("{cur}\n\n{t}"),
        _ => cur.to_string(),
    }
}

/// Lee el `.ini` de una herramienta con el formato de `WuMgr`: `[Root]` con `Name` y
/// `Exec` (+ `Silent`), o `[Root] Entries=N` y secciones `[Entry1]..` con su propio
/// `Name`/`Exec`/`Silent`. Devuelve (boton, nombre completo, orden, silenciosa).
fn parse_tool_ini(txt: &str, dir_name: &str) -> Vec<(String, String, String, bool)> {
    let mut sections: Vec<(String, Vec<(String, String)>)> = vec![(String::new(), Vec::new())];
    for line in txt.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') {
            continue;
        }
        if l.starts_with('[') && l.ends_with(']') {
            sections.push((l[1..l.len() - 1].trim().to_ascii_lowercase(), Vec::new()));
        } else if let Some((k, v)) = l.split_once('=')
            && let Some(last) = sections.last_mut()
        {
            // Como GetPrivateProfileString: solo se quitan las comillas si envuelven todo el valor.
            let v = v.trim();
            let v = if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                &v[1..v.len() - 1]
            } else {
                v
            };
            last.1.push((k.trim().to_ascii_lowercase(), v.to_string()));
        }
    }
    let get = |sec: &str, key: &str| -> Option<String> {
        sections
            .iter()
            .filter(|(n, _)| n == sec)
            .flat_map(|(_, kv)| kv.iter())
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let silent = |sec: &str| get(sec, "silent").is_some_and(|v| v.trim() != "0");
    // Ficheros sin secciones: claves sueltas al principio (formato antiguo de ferreupd).
    let root = if sections.iter().any(|(n, _)| n == "root") {
        "root"
    } else {
        ""
    };
    let root_name = get(root, "name").unwrap_or_else(|| dir_name.to_string());
    if let Some(exec) = get(root, "exec").filter(|e| !e.is_empty()) {
        return vec![(root_name.clone(), root_name, exec, silent(root))];
    }
    // Tope: un `Entries=4000000000` no debe colgar la carga (solo caben TOOL_SLOTS).
    let declared: Option<usize> = get(root, "entries")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map(|n| n.min(99));
    let mut out = Vec::new();
    for i in 1..=declared.unwrap_or(99) {
        let sec = format!("entry{i}");
        let Some(name) = get(&sec, "name").filter(|n| !n.is_empty()) else {
            if declared.is_some() {
                continue;
            }
            break;
        };
        if let Some(exec) = get(&sec, "exec").filter(|e| !e.is_empty()) {
            out.push((
                name.clone(),
                format!("{root_name}: {name}"),
                exec,
                silent(&sec),
            ));
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Fonts {
    ui: HFONT,
    small: HFONT,
    bold: HFONT,
    title: HFONT,
    view_title: HFONT,
    section: HFONT,
    mono: HFONT,
}

// ---------------------------------------------------------------------------
// Utilidades
// ---------------------------------------------------------------------------

// Colores del tema activo (claro u oscuro): ver theme.rs.
fn col_text() -> COLORREF {
    theme::pal().text
}
fn col_muted() -> COLORREF {
    theme::pal().muted
}
fn col_border() -> COLORREF {
    theme::pal().border
}
fn col_sidebar() -> COLORREF {
    theme::pal().sidebar
}
/// Fondo del contenido.
fn col_white() -> COLORREF {
    theme::pal().bg
}
fn col_green() -> COLORREF {
    theme::pal().green
}
fn col_red() -> COLORREF {
    theme::pal().red
}
fn col_accent() -> COLORREF {
    theme::pal().accent
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn send(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> LRESULT {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(LPARAM(lp))) }
}

fn add_combo_string(h: HWND, s: &str) {
    let w = wide(s);
    unsafe {
        SendMessageW(
            h,
            CB_ADDSTRING,
            Some(WPARAM(0)),
            Some(LPARAM(w.as_ptr() as isize)),
        );
    }
}

fn msgbox(
    owner: Option<HWND>,
    text: &str,
    caption: &str,
    style: MESSAGEBOX_STYLE,
) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(owner, &HSTRING::from(text), &HSTRING::from(caption), style) }
}

fn confirm(owner: HWND, text: &str, caption: &str) -> bool {
    msgbox(Some(owner), text, caption, MB_YESNO | MB_ICONQUESTION).0 == 6
}

fn set_text(h: HWND, s: &str) {
    unsafe {
        let _ = SetWindowTextW(h, &HSTRING::from(s));
    }
}

/// Como `set_text` pero con saltos CRLF (los controles EDIT multilinea los exigen).
fn set_multiline(h: HWND, s: &str) {
    let t = s.replace("\r\n", "\n").replace('\n', "\r\n");
    unsafe {
        let _ = SetWindowTextW(h, &HSTRING::from(t));
    }
}

fn get_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (n + 1) as usize];
        let got = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn format_size(mb: f64) -> String {
    if !mb.is_finite() || mb <= 0.0 {
        return "—".to_string();
    }
    // Desde 1000 MB, en GB: «1.562 MB» (miles en español) se confundia con 1,5 MB.
    if mb >= 1000.0 {
        format!("{} GB", crate::i18n::num1(mb / 1024.0))
    } else {
        format!("{} MB", crate::i18n::num1(mb))
    }
}

fn fill_rect(hdc: HDC, rc: &RECT, color: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(color);
        FillRect(hdc, rc, br);
        let _ = DeleteObject(HGDIOBJ(br.0));
    }
}

fn fill_round_rect(hdc: HDC, rc: &RECT, radius: i32, fill: COLORREF, border: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_b = SelectObject(hdc, HGDIOBJ(br.0));
        let old_p = SelectObject(hdc, HGDIOBJ(pen.0));
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
        let _ = DeleteObject(HGDIOBJ(pen.0));
        let _ = DeleteObject(HGDIOBJ(br.0));
    }
}

fn draw_text_font(hdc: HDC, font: HFONT, color: COLORREF, text: &str, rc: &mut RECT, flags: u32) {
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let prev = SetTextColor(hdc, color);
        SetBkMode(hdc, TRANSPARENT);
        let mut w: Vec<u16> = text.encode_utf16().collect();
        if !w.is_empty() {
            DrawTextW(hdc, &mut w, rc, DRAW_TEXT_FORMAT(flags));
        }
        SetTextColor(hdc, prev);
        SelectObject(hdc, old);
    }
}

fn measure_text(hdc: HDC, font: HFONT, text: &str) -> (i32, i32) {
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let mut w: Vec<u16> = text.encode_utf16().collect();
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 2400,
            bottom: 300,
        };
        if !w.is_empty() {
            DrawTextW(
                hdc,
                &mut w,
                &raw mut rc,
                DRAW_TEXT_FORMAT(DT_CALCRECT.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0),
            );
        }
        SelectObject(hdc, old);
        (rc.right - rc.left, rc.bottom - rc.top)
    }
}

fn make_font(dpi: u32, pt: f32, weight: i32, face: &str) -> HFONT {
    let height = -(((pt * dpi as f32) / 72.0).round() as i32);
    let face_w = wide(face);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            u32::from(DEFAULT_PITCH.0),
            PCWSTR::from_raw(face_w.as_ptr()),
        )
    }
}

fn make_fonts(dpi: u32) -> Fonts {
    Fonts {
        ui: make_font(dpi, 9.0, FW_NORMAL.0 as i32, "Segoe UI"),
        small: make_font(dpi, 8.25, FW_NORMAL.0 as i32, "Segoe UI"),
        bold: make_font(dpi, 9.0, FW_SEMIBOLD.0 as i32, "Segoe UI"),
        title: make_font(dpi, 15.0, FW_SEMIBOLD.0 as i32, "Segoe UI"),
        view_title: make_font(dpi, 13.0, FW_SEMIBOLD.0 as i32, "Segoe UI"),
        section: make_font(dpi, 7.5, FW_BOLD.0 as i32, "Segoe UI"),
        mono: make_font(dpi, 9.0, FW_NORMAL.0 as i32, "Consolas"),
    }
}

fn delete_fonts(f: &Fonts) {
    unsafe {
        for h in [
            f.ui,
            f.small,
            f.bold,
            f.title,
            f.view_title,
            f.section,
            f.mono,
        ] {
            let _ = DeleteObject(HGDIOBJ(h.0));
        }
    }
}

/// Icono de la aplicacion (recurso 1) al tamano pedido, sin escalar uno de 32.
/// Desplegable de Opciones: con la lista cerrada, la rueda desplaza las Opciones (se pasa a
/// la ventana) en vez de cambiar el valor elegido sin querer (el de Idioma reinicia).
unsafe extern "system" fn combo_wheel_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::{GetParent, WM_MOUSEWHEEL};
    const CB_GETDROPPEDSTATE: u32 = 0x0157;
    if msg == WM_MOUSEWHEEL && send(hwnd, CB_GETDROPPEDSTATE, 0, 0).0 == 0 {
        if let Ok(parent) = unsafe { GetParent(hwnd) } {
            return unsafe { SendMessageW(parent, msg, Some(wparam), Some(lparam)) };
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn load_app_icon(hinst: HINSTANCE, size: i32) -> HICON {
    unsafe {
        LoadImageW(
            Some(hinst),
            PCWSTR::from_raw(std::ptr::without_provenance(1usize)), // MAKEINTRESOURCE(1)
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default()
    }
}

/// Franja con los dos azules del logo, de izquierda a derecha.
fn fill_brand_strip(hdc: HDC, rc: &RECT) {
    let p = theme::pal();
    let w = (rc.right - rc.left).max(1);
    let steps = 48;
    for i in 0..steps {
        let l = rc.left + w * i / steps;
        let r = rc.left + w * (i + 1) / steps;
        let c = theme::mix(p.brand_a, p.brand_b, i as f32 / (steps - 1) as f32);
        fill_rect(
            hdc,
            &RECT {
                left: l,
                top: rc.top,
                right: r,
                bottom: rc.bottom,
            },
            c,
        );
    }
}

/// `cmd.exe /S /C "<orden>"` con la orden tal cual (`raw_arg`: cmd no entiende el escapado
/// `\"` de los argumentos normales). Con `/S` cmd solo quita las comillas exteriores que
/// se anaden aqui; sin el, una orden con mas de dos comillas (`"C:\a b\x.exe" "arg"`)
/// perderia la primera y la ultima y no arrancaria.
///
/// `/D`: sin ejecutar antes el `AutoRun` de `HKCU\Software\Microsoft\Command Processor`,
/// que cualquier programa del usuario puede fijar (como administrador seria ejecutar lo
/// que ese programa quiera). Como administrador, ademas, `PATH` y `PATHEXT` son los del
/// sistema y no los heredados, y tampoco se busca en la carpeta actual
/// (`NoDefaultCurrentDirectoryInExePath`): una orden sin ruta no se puede buscar en una
/// carpeta que controle el usuario. `run_tool` vuelve a permitir la carpeta actual porque
/// antes comprueba que la de la herramienta es solo de administradores.
fn cmd_c(orden: &str) -> std::process::Command {
    let sys = crate::trust::system_dir();
    let mut c = std::process::Command::new(sys.join("cmd.exe"));
    c.raw_arg(format!("/D /S /C \"{orden}\""));
    if crate::trust::is_elevated() {
        let win = sys.parent().unwrap_or(&sys);
        // El resto del entorno heredado tampoco: `HKCU\Environment` lo puede cambiar el
        // usuario sin elevar (`SystemRoot`, `ComSpec`, `TEMP`...). Se rehace con las rutas
        // del sistema y unas pocas variables informativas.
        let heredadas: Vec<(std::ffi::OsString, std::ffi::OsString)> = [
            "COMPUTERNAME",
            "USERNAME",
            "USERDOMAIN",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
            "PROCESSOR_IDENTIFIER",
            "PROCESSOR_LEVEL",
            "PROCESSOR_REVISION",
            "OS",
        ]
        .iter()
        .filter_map(|k| std::env::var_os(k).map(|v| ((*k).into(), v)))
        .collect();
        c.env_clear().envs(heredadas);
        let drive = win.to_string_lossy().chars().take(2).collect::<String>();
        c.env("SystemRoot", win)
            .env("windir", win)
            .env("SystemDrive", drive)
            .env("ComSpec", sys.join("cmd.exe"));
        {
            use windows::Win32::UI::Shell::{
                FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData,
                FOLDERID_ProgramFiles, FOLDERID_ProgramFilesCommon, FOLDERID_ProgramFilesCommonX86,
                FOLDERID_ProgramFilesX86, FOLDERID_Public, FOLDERID_RoamingAppData,
            };
            for (k, id) in [
                ("ProgramFiles", FOLDERID_ProgramFiles),
                ("ProgramW6432", FOLDERID_ProgramFiles),
                ("ProgramFiles(x86)", FOLDERID_ProgramFilesX86),
                ("CommonProgramFiles", FOLDERID_ProgramFilesCommon),
                ("CommonProgramW6432", FOLDERID_ProgramFilesCommon),
                ("CommonProgramFiles(x86)", FOLDERID_ProgramFilesCommonX86),
                ("ProgramData", FOLDERID_ProgramData),
                ("ALLUSERSPROFILE", FOLDERID_ProgramData),
                ("PUBLIC", FOLDERID_Public),
                ("USERPROFILE", FOLDERID_Profile),
                ("APPDATA", FOLDERID_RoamingAppData),
                ("LOCALAPPDATA", FOLDERID_LocalAppData),
            ] {
                if let Some(p) = crate::trust::known_folder(&id) {
                    c.env(k, p);
                }
            }
        }
        // Temporales en la carpeta protegida: lo que deje ahi una herramienta no lo puede
        // cambiar otro programa del usuario antes de que se ejecute.
        if let Ok(dir) = crate::trust::admin_work_dir() {
            let tmp = dir.join("tmp");
            if std::fs::create_dir_all(&tmp).is_ok() {
                c.env("TEMP", &tmp).env("TMP", &tmp);
            }
        }
        c.env(
            "PATH",
            format!(
                "{s};{w};{s}\\Wbem;{s}\\WindowsPowerShell\\v1.0",
                s = sys.display(),
                w = win.display()
            ),
        )
        .env(
            "PATHEXT",
            ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC",
        )
        .env("NoDefaultCurrentDirectoryInExePath", "1");
    }
    c
}

/// ¿Se puede relanzar este exe (cambio de idioma)? Sin elevar, siempre. Como
/// administrador, solo si esta en Archivos de programa o Windows con permisos que solo
/// dejen cambiarlo a los administradores: si estuviera en Descargas, otro programa del
/// usuario podria renombrar el exe en marcha y poner el suyo con ese nombre, que se
/// lanzaria como administrador sin preguntar.
fn restart_is_safe() -> bool {
    restart_exe().is_some()
}

/// El exe que se relanza: sin elevar, el actual; como administrador, su ruta real si pasa
/// [`restart_is_safe`] (no la recibida, que podria pasar por una union del usuario).
fn restart_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if crate::trust::is_elevated() {
        tweaks::skipuac_exe_real(&exe)
    } else {
        Some(exe)
    }
}

/// Valor de `Start` de un servicio deshabilitado.
const SERVICE_START_DISABLED: u32 = 4;

const COLS_UPDATES: &str = "ColsUpdates";
const COLS_HISTORY: &str = "ColsHistory";

fn col_width(list: HWND, c: usize) -> i32 {
    send(list, windows::Win32::UI::Controls::LVM_GETCOLUMNWIDTH, c, 0).0 as i32
}

fn format_widths(ws: &[i32]) -> String {
    ws.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// Lista de `n` anchos razonables; si no, se ignora entera (config de otra version).
fn parse_widths(s: &str, n: usize) -> Option<Vec<i32>> {
    let ws: Vec<i32> = s
        .split(',')
        .map(|p| {
            p.trim()
                .parse::<i32>()
                .ok()
                .filter(|w| (16..=2000).contains(w))
        })
        .collect::<Option<_>>()?;
    (ws.len() == n).then_some(ws)
}

/// Opciones del filtro por tipo (indice = `App::kind_filter`).
fn kind_labels() -> [&'static str; 5] {
    [
        t!("Todos los tipos"),
        t!("Seguridad y críticas"),
        t!("Controladores"),
        ".NET Framework",
        t!("Defender y definiciones"),
    ]
}

/// ¿Encaja la actualizacion en el tipo elegido? Por `CategoryID` de la clasificacion
/// (independiente del idioma) y, si falta, por el nombre en ingles que da WUA.
fn matches_kind(u: &wu::UpdateInfo, kind: usize) -> bool {
    let cls = u.classification_id.as_str();
    let cat = u.category.to_ascii_lowercase();
    let title = u.title.to_lowercase();
    match kind {
        1 => {
            cls == wu::CLS_SECURITY
                || cls == wu::CLS_CRITICAL
                || cat.contains("security updates")
                || cat.contains("critical updates")
        }
        2 => cls == wu::CLS_DRIVERS || cat.contains("drivers"),
        3 => title.contains(".net") || cat.contains(".net"),
        4 => {
            cls == wu::CLS_DEFINITION
                || cat.contains("definition updates")
                || title.contains("defender")
                || title.contains("antimalware")
        }
        _ => true,
    }
}

/// Guarda en config.ini lo que hay que recordar de un ajuste ya aplicado.
fn is_ms_update(service: &str) -> bool {
    service.to_lowercase().contains("microsoft update")
}

fn record_token(t: &str) {
    if let Some(v) = t.strip_prefix("msupdate=") {
        let mut cfg = config::Config::load();
        let on = v == "1";
        cfg.set("MSUpdate", if on { "1" } else { "0" });
        // Si el origen elegido era Microsoft Update, la siguiente busqueda fallaria con
        // «origen desconocido»: se vuelve al origen por defecto.
        if !on && is_ms_update(&cfg.get("Source", "")) {
            cfg.set("Source", "");
        }
        let _ = cfg.save();
    }
}

/// Servicios que se ofrecen como origen: los de la ultima busqueda, salvo Microsoft
/// Update si se ha quitado despues (la lista no se renueva hasta buscar otra vez).
fn source_services(available: &[String], cfg: &config::Config) -> Vec<String> {
    let removed = cfg.get("MSUpdate", "") == "0";
    available
        .iter()
        .filter(|s| !(removed && is_ms_update(s)))
        .cloned()
        .collect()
}

fn parse_keys(items: &[String]) -> Vec<wu::UpdateKey> {
    let mut keys = Vec::new();
    for t in items {
        if let Some(id) = t.strip_prefix("id=") {
            keys.push(wu::UpdateKey {
                id: id.to_string(),
                ..Default::default()
            });
        } else if let Some(title) = t.strip_prefix("title=") {
            keys.push(wu::UpdateKey {
                title: title.to_string(),
                ..Default::default()
            });
        } else if !t.is_empty() {
            keys.push(wu::UpdateKey {
                kbs: vec![t.clone()],
                ..Default::default()
            });
        }
    }
    keys
}

/// Argumento para una linea de ordenes de Windows con las reglas de
/// `CommandLineToArgvW`: las barras invertidas solo se duplican delante de una
/// comilla o del cierre, y cualquier espacio, tabulador o salto de linea obliga a entrecomillar.
fn quote_arg(s: &str) -> String {
    if !s.is_empty()
        && !s
            .chars()
            .any(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '"'))
    {
        return s.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for c in s.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

fn empty_text(mode: usize) -> &'static str {
    match mode {
        0 => t!("No hay actualizaciones pendientes."),
        1 => t!("No hay actualizaciones instaladas."),
        _ => t!("No hay actualizaciones ocultas."),
    }
}

fn count_label(n: usize, sing: &str, plur: &str) -> String {
    format!("{n} {}", if n == 1 { sing } else { plur })
}

/// «1 actualización», «2 actualizaciones».
fn n_updates(n: usize) -> String {
    count_label(n, t!("actualización"), t!("actualizaciones"))
}

/// Muestra la flecha de ordenacion en la cabecera del `ListView`.
fn set_sort_arrow(l: HWND, col: i32, desc: bool, ncols: usize) {
    let hdr = HWND(send(l, LVM_GETHEADER, 0, 0).0 as *mut c_void);
    if hdr.0.is_null() {
        return;
    }
    for i in 0..ncols {
        unsafe {
            let mut item: HDITEMW = std::mem::zeroed();
            item.mask = HDI_FORMAT;
            if send(hdr, HDM_GETITEMW, i, &raw mut item as isize).0 == 0 {
                continue;
            }
            item.fmt.0 &= !(HDF_SORTUP.0 | HDF_SORTDOWN.0);
            if i as i32 == col {
                item.fmt.0 |= if desc { HDF_SORTDOWN.0 } else { HDF_SORTUP.0 };
            }
            send(hdr, HDM_SETITEMW, i, &raw const item as isize);
        }
    }
}

fn parse_last_check(s: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S").ok()
}

/// Copia texto al portapapeles (`CF_UNICODETEXT`).
fn set_clipboard(owner: HWND, text: &str) -> bool {
    unsafe {
        // Con propietario NULL, EmptyClipboard deja el portapapeles sin dueno y
        // SetClipboardData puede fallar (documentado por Microsoft).
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = w.len() * 2;
        let ok = if let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let p = GlobalLock(hg);
            if p.is_null() {
                let _ = windows::Win32::Foundation::GlobalFree(Some(hg));
                false
            } else {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p.cast::<u16>(), w.len());
                let _ = GlobalUnlock(hg);
                let set = SetClipboardData(
                    u32::from(CF_UNICODETEXT.0),
                    Some(windows::Win32::Foundation::HANDLE(hg.0)),
                )
                .is_ok();
                if !set {
                    // Solo si falla: si funciona, la memoria pasa a ser del sistema.
                    let _ = windows::Win32::Foundation::GlobalFree(Some(hg));
                }
                set
            }
        } else {
            false
        };
        let _ = CloseClipboard();
        ok
    }
}

/// Solo direcciones web: la URL de soporte viene de los metadatos de la actualizacion
/// (servidor WSUS o catalogo) y `ShellExecute` abriria igual un ejecutable local o UNC.
fn is_web_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://") || u.starts_with("http://")) && !u.contains(char::is_whitespace)
}

/// Abre una direccion web en el navegador. Desde la ventana de administrador el navegador
/// no debe arrancar elevado (todo lo que abriera tendria esos permisos): se le pide al
/// Explorador del escritorio, que no esta elevado, que la abra. Si eso falla no se abre;
/// devuelve `false` y el llamador ofrece copiarla.
fn open_url(url: &str) -> bool {
    if !is_web_url(url) {
        return false;
    }
    if crate::trust::is_elevated() {
        return shell_execute_unelevated(url).is_ok();
    }
    let verb = HSTRING::from("open");
    let file = HSTRING::from(url);
    let dir = HSTRING::from("");
    let r = unsafe { ShellExecuteW(None, &verb, &file, PCWSTR::null(), &dir, SW_SHOWNORMAL) };
    r.0 as isize > 32
}

/// `ShellExecute` a traves del Explorador del escritorio (`IShellDispatch2`), con sus
/// permisos y no con los de este proceso. En un hilo STA propio.
fn shell_execute_unelevated(target: &str) -> Result<(), String> {
    let target = target.to_string();
    with_desktop_shell(move |shell| unsafe {
        let none = windows::Win32::System::Variant::VARIANT::default();
        shell.ShellExecute(
            &windows::core::BSTR::from(target.as_str()),
            &none,
            &none,
            &none,
            &none,
        )
    })
}

/// Llama a `f` con el `IShellDispatch2` del Explorador del escritorio, en un hilo STA.
/// Se espera como mucho 10 s: con el Explorador colgado (o reiniciandose) la ventana no
/// debe quedarse congelada; el hilo sigue por su cuenta y su resultado se descarta.
fn with_desktop_shell<F>(f: F) -> Result<(), String>
where
    F: FnOnce(&windows::Win32::UI::Shell::IShellDispatch2) -> windows::core::Result<()>
        + Send
        + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || unsafe {
        use windows::Win32::System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
            IDispatch, IServiceProvider,
        };
        use windows::Win32::System::Variant::VARIANT;
        use windows::Win32::UI::Shell::{
            IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows,
            SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
        };
        use windows::core::Interface;
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = (|| -> windows::core::Result<()> {
            let wins: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
            let loc = VARIANT::from(0i32); // CSIDL_DESKTOP
            let root = VARIANT::default();
            let mut h = 0i32;
            let disp = wins.FindWindowSW(
                &raw const loc,
                &raw const root,
                SWC_DESKTOP,
                &raw mut h,
                SWFO_NEEDDISPATCH,
            )?;
            let sp: IServiceProvider = disp.cast()?;
            let browser: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser)?;
            let view = browser.QueryActiveShellView()?;
            let bg: IDispatch = view.GetItemObject(SVGIO_BACKGROUND)?;
            let folder_view: IShellFolderViewDual = bg.cast()?;
            let shell: IShellDispatch2 = folder_view.Application()?.cast()?;
            f(&shell)
        })();
        if init {
            CoUninitialize();
        }
        let _ = tx.send(r.map_err(|e| e.to_string()));
    });
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(r) => r,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            Err(t!("el Explorador no responde").to_string())
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err("ShellExecute".into()),
    }
}

/// Pide a la otra instancia (la que ya esta abierta) que se muestre. Se le cede antes el
/// derecho a ponerse delante: este proceso lo tiene (lo acaba de abrir el usuario) y el
/// otro no, y sin el `SetForegroundWindow` solo haria parpadear el boton de la barra.
fn show_existing_instance() {
    let cls = wide(APP_CLASS);
    unsafe {
        if let Ok(existing) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null())
            && !existing.0.is_null()
        {
            let mut pid = 0u32;
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                existing,
                Some(&raw mut pid),
            );
            if pid != 0 {
                let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
            }
            let _ = PostMessageW(Some(existing), WM_APP_SHOW, WPARAM(0), LPARAM(0));
        }
    }
}

/// ¿Tiene el foco un control EDIT?
fn focus_is_edit() -> bool {
    unsafe {
        let f = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
        if f.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 32];
        let n = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(f, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())]).eq_ignore_ascii_case("Edit")
    }
}

/// Si el control con el foco se ha desactivado u ocultado (empieza una operacion, cambio
/// de vista), el foco queda en un sitio donde Tab no hace nada: se pasa a la ventana, desde
/// la que Tab lleva al primer control. Solo con la ventana activa (no se le quita el foco a
/// otra aplicacion).
fn rescue_focus(hwnd: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus, IsWindowEnabled};
    use windows::Win32::UI::WindowsAndMessaging::{IsChild, IsWindowVisible};
    unsafe {
        if GetActiveWindow() != hwnd {
            return;
        }
        let f = GetFocus();
        let lost = f.0.is_null()
            || (IsChild(hwnd, f).as_bool()
                && (!IsWindowEnabled(f).as_bool() || !IsWindowVisible(f).as_bool()));
        if lost {
            let _ = SetFocus(Some(hwnd));
        }
    }
}

/// Texto del elemento elegido de un desplegable (vacio si no hay ninguno).
fn combo_selected_text(h: HWND) -> String {
    const CB_GETLBTEXT: u32 = 0x0148;
    const CB_GETLBTEXTLEN: u32 = 0x0149;
    let idx = send(h, CB_GETCURSEL, 0, 0).0;
    if idx < 0 {
        return String::new();
    }
    let len = send(h, CB_GETLBTEXTLEN, idx as usize, 0).0;
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = send(h, CB_GETLBTEXT, idx as usize, buf.as_mut_ptr() as isize).0;
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// Control que tenia el foco cuando la ventana dejo de estar activa.
static LAST_FOCUS: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// `WM_ACTIVATE`: al irse, recuerda el control con el foco; al volver (Alt+Tab, al cerrar un
/// mensaje...) se lo devuelve, como un dialogo de Windows. `true` si lo ha hecho; si no,
/// se deja a `DefWindowProc`, que pone el foco en la ventana (y Tab lleva al primer control).
fn keep_focus_on_activate(hwnd: HWND, wparam: WPARAM) -> bool {
    use std::sync::atomic::Ordering;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled};
    use windows::Win32::UI::WindowsAndMessaging::{IsChild, IsWindowVisible};
    let state = wparam.0 & 0xFFFF;
    let minimized = (wparam.0 >> 16) & 0xFFFF != 0;
    unsafe {
        if state == 0 {
            let f = GetFocus();
            if IsChild(hwnd, f).as_bool() {
                LAST_FOCUS.store(f.0 as isize, Ordering::Relaxed);
            }
            return false;
        }
        let f = HWND(LAST_FOCUS.load(Ordering::Relaxed) as *mut _);
        if minimized
            || f.0.is_null()
            || !IsChild(hwnd, f).as_bool()
            || !IsWindowVisible(f).as_bool()
            || !IsWindowEnabled(f).as_bool()
        {
            return false;
        }
        SetFocus(Some(f)).is_ok()
    }
}

/// Ancho y alto del area de trabajo (sin la barra de tareas) del monitor de la ventana.
fn work_area_size(hwnd: HWND) -> Option<(i32, i32)> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(mon, &raw mut mi).as_bool().then(|| {
            (
                mi.rcWork.right - mi.rcWork.left,
                mi.rcWork.bottom - mi.rcWork.top,
            )
        })
    }
}

/// Mensaje que Explorer difunde al recrear la barra de tareas (tras reiniciarse).
fn taskbar_created_msg() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe {
        windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!(
            "TaskbarCreated"
        ))
    })
}

fn idle_seconds() -> u64 {
    unsafe {
        let mut li = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&raw mut li).as_bool() {
            let now = GetTickCount();
            let diff = now.wrapping_sub(li.dwTime);
            u64::from(diff / 1000)
        } else {
            0
        }
    }
}

fn put_wide(dst: &mut [u16], s: &str) {
    let mut i = 0;
    for c in s.encode_utf16() {
        if i + 1 >= dst.len() {
            break;
        }
        dst[i] = c;
        i += 1;
    }
    if i < dst.len() {
        dst[i] = 0;
    }
}

fn format_op_report(kind: &str, rep: &wu::OpReport) -> String {
    let mut s = format!("{kind}: {}\n", rep.call_result);
    if !rep.items.is_empty() {
        s.push('\n');
    }
    for it in &rep.items {
        let mut line = format!("• {}", truncate(&it.title, 110));
        let _ = write!(line, "\n   → {}", it.result);
        if it.hr != 0 {
            let _ = write!(line, " (0x{:08X})", it.hr);
        }
        if it.reboot_required {
            line.push_str(t!(" · requiere reinicio"));
        }
        s.push_str(&line);
        s.push('\n');
        if !it.detail.is_empty() {
            let _ = writeln!(s, "   {}", truncate(&it.detail, 160));
        }
        if it.result != OpResult::Succeeded
            && it.hr != 0
            && let Some(h) = errors::hint(it.hr)
        {
            s.push_str(&tf!("   Pista: {}\n", h.lines().next().unwrap_or("")));
        }
    }
    if !matches!(rep.call_result, OpResult::Succeeded | OpResult::Aborted) {
        if rep.call_hr != 0 {
            s.push_str(&tf!(
                "\nResultado de la llamada: {} (0x{:08X})\n",
                rep.call_result,
                rep.call_hr
            ));
        } else {
            s.push_str(&tf!("\nResultado de la llamada: {}\n", rep.call_result));
        }
        if rep.call_hr != 0
            && let Some(h) = errors::hint(rep.call_hr)
        {
            s.push_str(&tf!("Pista: {}\n", h.lines().next().unwrap_or("")));
        }
    }
    if rep.reboot_required {
        s.push_str(t!(
            "\nWindows pide reiniciar para completar la operación.\n"
        ));
    }
    s
}

fn item_failed(i: &wu::OpOutcome) -> bool {
    !i.result.succeeded() && i.result != OpResult::Aborted
}

/// Sin nada que reintentar ni que mirar: basta el aviso normal.
fn report_ok(rep: &wu::OpReport) -> bool {
    rep.call_result == OpResult::Succeeded && !rep.items.iter().any(item_failed)
}

/// Claves de las actualizaciones que fallaron. El informe trae el titulo de cada una
/// (en el orden de la coleccion); si la llamada fallo sin resultados por elemento,
/// se reintentan todas.
fn failed_keys(rep: &wu::OpReport, keys: &[wu::UpdateKey]) -> Vec<wu::UpdateKey> {
    if rep.items.is_empty() {
        return if report_ok(rep) || rep.call_result == OpResult::Aborted {
            Vec::new()
        } else {
            keys.to_vec()
        };
    }
    // Los resultados van en el mismo orden que las actualizaciones de la operacion: el
    // n-esimo resultado con un titulo es la n-esima actualizacion con ese titulo. Con dos
    // del mismo titulo (un controlador para dos dispositivos) solo se reintenta la que fallo.
    let mut used = vec![false; keys.len()];
    let mut out = Vec::new();
    for it in &rep.items {
        let Some(k) = keys
            .iter()
            .enumerate()
            .position(|(j, k)| !used[j] && !k.title.is_empty() && k.title == it.title)
        else {
            continue;
        };
        used[k] = true;
        // Las que no admiten la accion (no se pueden desinstalar) no se reintentan.
        if item_failed(it) && it.hr != wu::WU_E_UH_DOESNOTSUPPORTACTION {
            out.push(keys[k].clone());
        }
    }
    out
}

struct DiagContext {
    when: String,
    windows: String,
    mode: String,
    admin: bool,
    reboot_pending: bool,
}

fn explain_code(code: u32) -> String {
    let desc = errors::describe(code);
    let hint = errors::hint(code);
    // La tabla de WuMgr no tiene los codigos CBS (0x800F08xx): si hay pista, ya dice cual es.
    // Por la tabla y no por el texto de `describe`, que podria traducirse.
    let mut s = if crate::errors_table::lookup(code).is_none() && hint.is_some() {
        format!("0x{code:08X}")
    } else {
        format!("0x{code:08X} — {desc}")
    };
    if let Some(h) = hint {
        for l in h.lines() {
            let _ = write!(s, "\n      {}", l.trim());
        }
    }
    s
}

fn format_op_diagnostic(
    label: &str,
    ctx: &DiagContext,
    rep: Option<&wu::OpReport>,
    err: Option<&str>,
    keys: &[wu::UpdateKey],
    log_tail: &[&str],
) -> String {
    let yes_no = |b: bool| if b { t!("sí") } else { "no" };
    let mut s = tf!(
        "ferreupd {} — diagnóstico de «{label}»\n\
         Fecha: {}\n\
         Windows: {}\n\
         Modo: {}\n\
         Administrador: {} · Reinicio pendiente: {}\n",
        env!("CARGO_PKG_VERSION"),
        ctx.when,
        ctx.windows,
        ctx.mode,
        yes_no(ctx.admin),
        yes_no(ctx.reboot_pending),
    );
    if let Some(e) = err {
        let _ = write!(s, "\nError: {e}\n");
    }
    if let Some(rep) = rep {
        s.push_str(&tf!("\nResultado global: {}", rep.call_result));
        if rep.call_hr != 0 {
            let _ = write!(s, "\n   {}", explain_code(rep.call_hr));
        }
        s.push('\n');
        if rep.reboot_required {
            s.push_str(t!("Windows pide reiniciar.\n"));
        }
        s.push_str(&tf!("\nActualizaciones ({}):\n", rep.items.len()));
        for (n, it) in rep.items.iter().enumerate() {
            let _ = writeln!(s, "{}. {}", n + 1, it.title);
            if let Some(k) = keys.iter().find(|k| k.title == it.title) {
                if !k.id.is_empty() {
                    let _ = writeln!(s, "   UpdateID: {}", k.id);
                }
                if !k.kbs.is_empty() {
                    let _ = writeln!(s, "   KB: {}", k.kbs.join(", "));
                }
            }
            s.push_str(&tf!("   Resultado: {}", it.result));
            if it.reboot_required {
                s.push_str(t!(" · requiere reinicio"));
            }
            s.push('\n');
            if it.hr != 0 {
                s.push_str(&tf!("   Código: {}\n", explain_code(it.hr)));
            }
            if !it.detail.is_empty() {
                s.push_str(&tf!("   Detalle: {}\n", it.detail));
            }
        }
    } else if !keys.is_empty() {
        s.push_str(&tf!("\nActualizaciones pedidas ({}):\n", keys.len()));
        for k in keys {
            let _ = writeln!(s, "- {} {}", k.title, k.kbs.join(", "));
        }
    }
    if !log_tail.is_empty() {
        s.push_str(t!("\nRegistro de actividad (últimas líneas):\n"));
        for l in log_tail {
            let _ = writeln!(s, "   {l}");
        }
    }
    s
}

/// Lineas del resumen en la ventana de error: con muchas actualizaciones fallidas no
/// cabria en la pantalla. El informe entero esta en los detalles tecnicos.
const REPORT_MAX_LINES: usize = 14;

fn clip_lines(s: &str, max: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    if lines.len() <= max {
        return s.to_string();
    }
    let mut out = lines[..max].join("\n");
    out.push('\n');
    out.push_str(&tf!(
        "… y {} línea(s) más (en «Ver detalles técnicos»)",
        lines.len() - max
    ));
    out
}

/// Texto del diagnostico para el portapapeles: saltos de linea de Windows (sin duplicar
/// los `\r` que ya hubiera) y la carpeta del usuario como `%USERPROFILE%`, para no
/// publicar el nombre de la cuenta al pedir ayuda.
fn clipboard_text(details: &str) -> String {
    let mut t = details.replace("\r\n", "\n");
    if let Ok(home) = std::env::var("USERPROFILE")
        && home.len() > 3
    {
        t = replace_ci(&t, &home, "%USERPROFILE%");
    }
    t.replace('\n', "\r\n")
}

/// Reemplaza sin distinguir mayusculas (ASCII), como las rutas de Windows.
fn replace_ci(s: &str, from: &str, to: &str) -> String {
    let low = s.to_ascii_lowercase();
    let pat = from.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(p) = low[i..].find(&pat) {
        out.push_str(&s[i..i + p]);
        out.push_str(to);
        i += p + pat.len();
    }
    out.push_str(&s[i..]);
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ReportChoice {
    Close,
    Retry,
}

const TD_BTN_RETRY: i32 = 1001;
const TD_BTN_COPY: i32 = 1002;

/// Datos del callback del dialogo: el diagnostico y los textos del pie (UTF-16 con nulo,
/// vivos mientras dure el dialogo).
struct ReportDlgData {
    details: String,
    copied: Vec<u16>,
    not_copied: Vec<u16>,
}

unsafe extern "system" fn report_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    _lparam: LPARAM,
    data: isize,
) -> windows::core::HRESULT {
    use windows::Win32::UI::Controls::{TDE_FOOTER, TDM_SET_ELEMENT_TEXT, TDN_BUTTON_CLICKED};
    if msg == TDN_BUTTON_CLICKED.0 as u32 && wparam.0 as i32 == TD_BTN_COPY && data != 0 {
        let d = unsafe { &*(data as *const ReportDlgData) };
        let txt = if set_clipboard(hwnd, &clipboard_text(&d.details)) {
            &d.copied
        } else {
            &d.not_copied
        };
        send(
            hwnd,
            TDM_SET_ELEMENT_TEXT.0 as u32,
            TDE_FOOTER.0 as usize,
            txt.as_ptr() as isize,
        );
        // S_FALSE: el boton no cierra el dialogo.
        return windows::Win32::Foundation::S_FALSE;
    }
    windows::Win32::Foundation::S_OK
}

type TaskDialogIndirectFn = unsafe extern "system" fn(
    *const windows::Win32::UI::Controls::TASKDIALOGCONFIG,
    *mut i32,
    *mut i32,
    *mut windows::core::BOOL,
) -> windows::core::HRESULT;

/// Se resuelve en tiempo de ejecucion: `TaskDialogIndirect` solo existe en comctl32 v6
/// (la del manifiesto). Importarla de forma estatica impediria arrancar un binario sin
/// manifiesto, como el de los tests.
fn task_dialog_indirect() -> Option<TaskDialogIndirectFn> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        // La que ya esta cargada (la v6 del manifiesto); si no, se carga (solo de System32,
        // ver `harden_dll_search` en main.rs).
        let h = GetModuleHandleW(windows::core::w!("comctl32.dll"))
            .or_else(|_| LoadLibraryW(windows::core::w!("comctl32.dll")))
            .ok()?;
        let p = GetProcAddress(h, windows::core::s!("TaskDialogIndirect"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            TaskDialogIndirectFn,
        >(p))
    }
}

/// Informe de una operacion con problemas: resumen, detalles tecnicos plegables y botones
/// "Copiar diagnóstico" (no cierra) y "Reintentar" (solo si hay algo que reintentar).
fn show_error_report(
    owner: HWND,
    caption: &str,
    instruction: &str,
    content: &str,
    details: &str,
    retry_count: usize,
) -> ReportChoice {
    use windows::Win32::UI::Controls::{
        TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TD_WARNING_ICON,
        TDCBF_CLOSE_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TDF_POSITION_RELATIVE_TO_WINDOW,
    };
    let Some(tdi) = task_dialog_indirect() else {
        msgbox(
            Some(owner),
            &format!("{instruction}\n\n{content}\n\n{details}"),
            caption,
            MB_OK | MB_ICONWARNING,
        );
        return ReportChoice::Close;
    };
    let w_caption = wide(caption);
    let w_instr = wide(instruction);
    let w_content = wide(content);
    let w_details = wide(details);
    let w_show = wide(t!("Ver detalles técnicos"));
    let w_hide = wide(t!("Ocultar detalles técnicos"));
    let w_footer = wide(t!(
        "«Copiar diagnóstico» copia todos los detalles para pedir ayuda."
    ));
    let retry_text = if retry_count == 1 {
        t!("Reintentar la que falló").to_string()
    } else {
        tf!("Reintentar las {retry_count} que fallaron")
    };
    let w_retry = wide(&retry_text);
    let w_copy = wide(t!("Copiar diagnóstico"));
    let mut buttons = Vec::new();
    if retry_count > 0 {
        buttons.push(TASKDIALOG_BUTTON {
            nButtonID: TD_BTN_RETRY,
            pszButtonText: PCWSTR(w_retry.as_ptr()),
        });
    }
    buttons.push(TASKDIALOG_BUTTON {
        nButtonID: TD_BTN_COPY,
        pszButtonText: PCWSTR(w_copy.as_ptr()),
    });
    let data = ReportDlgData {
        details: details.to_string(),
        copied: wide(t!("✔ Diagnóstico copiado al portapapeles.")),
        not_copied: wide(t!("No se pudo copiar al portapapeles.")),
    };
    let cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
        dwCommonButtons: TDCBF_CLOSE_BUTTON,
        pszWindowTitle: PCWSTR(w_caption.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 {
            pszMainIcon: TD_WARNING_ICON,
        },
        pszMainInstruction: PCWSTR(w_instr.as_ptr()),
        pszContent: PCWSTR(w_content.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        pszExpandedInformation: PCWSTR(w_details.as_ptr()),
        pszExpandedControlText: PCWSTR(w_hide.as_ptr()),
        pszCollapsedControlText: PCWSTR(w_show.as_ptr()),
        pszFooter: PCWSTR(w_footer.as_ptr()),
        pfCallback: Some(report_dlg_proc),
        lpCallbackData: &raw const data as isize,
        ..Default::default()
    };
    let mut pressed = 0i32;
    let r = unsafe {
        tdi(
            &raw const cfg,
            &raw mut pressed,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if r.is_err() {
        msgbox(
            Some(owner),
            &format!("{instruction}\n\n{content}"),
            caption,
            MB_OK | MB_ICONWARNING,
        );
        return ReportChoice::Close;
    }
    if pressed == TD_BTN_RETRY {
        ReportChoice::Retry
    } else {
        ReportChoice::Close
    }
}

fn format_diag(r: &diag::DiagReport) -> String {
    let mut s = String::new();
    s.push_str(&tf!("Registro : {}\n", r.path));
    s.push_str(&tf!(
        "Leídos   : {} MB del registro\n\n",
        crate::i18n::num1(r.bytes_read as f64 / 1_048_576.0)
    ));
    if let Some(x) = &r.last_started {
        s.push_str(&tf!("Última fase iniciada   : {}\n", truncate(x, 170)));
    }
    if let Some(x) = &r.last_complete {
        let hr = match &r.last_hr {
            Some(h) => format!("  ->  {h}"),
            None => String::new(),
        };
        s.push_str(&tf!(
            "Última fase completada : {}{}\n",
            truncate(x, 170),
            hr
        ));
    }
    if r.not_found_total > 0 {
        let top: Vec<String> = r
            .not_found_components
            .iter()
            .map(|(n, c)| format!("{n} x{c}"))
            .collect();
        s.push_str(&tf!(
            "Componentes no encontrados : {} (top: {})\n",
            r.not_found_total,
            top.join(", ")
        ));
        let culs: Vec<String> = r
            .not_found_cultures
            .iter()
            .map(|(n, c)| format!("{n} x{c}"))
            .collect();
        s.push_str(&tf!("Idiomas afectados          : {}\n", culs.join(", ")));
    }
    if r.corrupt_total() > 0 {
        let cats: Vec<String> = r
            .corrupt_categories
            .iter()
            .map(|(n, c)| format!("{n} x{c}"))
            .collect();
        s.push_str(&tf!(
            "Manifiestos marcados       : {} ({})\n",
            r.corrupt_total(),
            cats.join(", ")
        ));
    }
    if r.resolve_failed > 0 {
        s.push_str(&tf!("Fallos de resolución       : {}\n", r.resolve_failed));
    }
    if let Some(x) = &r.repair_line {
        s.push_str(&tf!("Reparación automática      : {}\n", truncate(x, 190)));
    }
    if let Some(x) = &r.repair_detail {
        s.push_str(&tf!("Detalle reparación         : {x}\n"));
    }
    if let Some(x) = &r.detected {
        s.push_str(&tf!("Corrupción detectada       : {x}\n"));
    }
    if let Some(x) = &r.repaired {
        s.push_str(&tf!("Reparado                   : {x}\n"));
    }
    if r.sxs_assembly_not_found > 0 {
        let _ = writeln!(
            s,
            "ERROR_SXS_ASSEMBLY_NOT_FOUND: {}",
            r.sxs_assembly_not_found
        );
    }
    s.push_str(t!("\nVEREDICTO\n─────────\n"));
    for line in r.verdict() {
        let _ = write!(s, "• {line}\n\n");
    }
    if let Some(hr) = &r.last_hr
        && let Some(code) = crate::extract_hr(hr)
    {
        s.push_str(&tf!("Código 0x{code:08X}: {}\n", errors::describe(code)));
        if let Some(h) = errors::hint(code) {
            s.push_str(&tf!("Pista: {h}\n"));
        }
    }
    s
}

pub use window::run;

// ---------------------------------------------------------------------------
// Estado de la aplicacion
// ---------------------------------------------------------------------------

struct App {
    hwnd: HWND,
    hinst: HINSTANCE,
    dpi: u32,
    icon: HICON,
    /// Logo de la cabecera, al tamano exacto para el ppp actual.
    logo: HICON,
    theme_mode: theme::Mode,
    fonts: Fonts,
    /// Fondo del contenido y de listas y cuadros de texto (segun el tema).
    bg_brush: HBRUSH,
    field_brush: HBRUSH,
    h_accel: HACCEL,
    sys: info::SysInfo,
    is_admin: bool,

    view: View,
    updates: Vec<wu::UpdateInfo>,
    checked: Vec<bool>,
    visible: Vec<usize>,
    cache: [Option<Cached>; 3],
    counts: [Option<usize>; 3],
    base_empty: String,
    empty_msg: String,
    filter: String,
    history: Vec<wu::HistoryEntry>,
    history_loaded: bool,
    history_msg: String,
    diag_text: String,
    blacklist: Vec<String>,
    suppress_check: bool,
    busy: bool,
    /// Lo que esta en marcha solo lee (historial, CBS.log): se puede cerrar sin esperar.
    busy_read_only: bool,
    status: String,
    quitting: bool,
    pending_elev: Option<ElevatedRequest>,
    pending_setting: Option<Vec<String>>,
    start_tray: bool,
    /// La bandeja deberia estar (autoarranque o -tray), aunque el ultimo `NIM_ADD` fallara.
    tray_wanted: bool,
    provisioned: bool,
    onclose: Option<String>,
    agent: Option<AgentHandle>,
    tray_visible: bool,
    tray_added: bool,
    pending_notified: Option<Instant>,
    overdue_notified: Option<Instant>,
    /// La busqueda en curso no debe abrir ventanas de error (automatica o sin ventana visible).
    search_silent: bool,
    /// Tras fallar una busqueda automatica, no reintentar antes de este instante.
    auto_retry_after: Option<Instant>,
    h_mutex: Option<windows::Win32::Foundation::HANDLE>,
    op_total: i32,
    op_label: String,
    progress_mode: i32,
    support_rect: RECT,
    support_url: String,
    sort_col: i32,
    sort_desc: bool,
    hist_sort_col: i32,
    hist_sort_desc: bool,
    groups_on: bool,
    group_headers: Vec<Vec<u16>>,
    log: Vec<String>,
    respect: tweaks::Respect,
    available_services: Vec<String>,
    cab_status: String,
    options_loading: bool,
    auto_check: i32,
    idle_delay: i32,
    last_check: Option<chrono::NaiveDateTime>,
    tool_status: String,
    tools: Vec<ToolDef>,
    tools_visible: usize,

    h_nav: [HWND; 8],
    h_btn_search: HWND,
    h_btn_download: HWND,
    h_btn_install: HWND,
    h_btn_uninstall: HWND,
    h_btn_hide: HWND,
    h_btn_links: HWND,
    h_btn_cancel: HWND,
    h_chk_all: HWND,
    h_edit_filter: HWND,
    h_cmb_kind: HWND,
    /// Claves de la ultima descarga/instalacion/desinstalacion (para "Reintentar").
    last_op_keys: Vec<wu::UpdateKey>,
    /// Indice de `KIND_LABELS` elegido en el filtro por tipo.
    kind_filter: usize,
    h_btn_hist: HWND,
    h_btn_diag: HWND,
    h_chk_diag_full: HWND,
    h_edit_diag: HWND,
    h_edit_kb: HWND,
    h_btn_kb_add: HWND,
    h_btn_kb_del: HWND,
    h_list_updates: HWND,
    h_list_history: HWND,
    h_list_black: HWND,
    h_progress: HWND,
    h_edit_log: HWND,
    h_chk_offline: HWND,
    h_chk_cabdl: HWND,
    h_btn_cabdl: HWND,
    h_cmb_source: HWND,
    h_chk_manual: HWND,
    h_chk_superseded: HWND,
    h_chk_msupd: HWND,
    h_chk_drivers: HWND,
    h_chk_store: HWND,
    h_chk_hidewu: HWND,
    h_chk_autostart: HWND,
    h_cmb_autocheck: HWND,
    h_cmb_lang: HWND,
    h_cmb_theme: HWND,
    /// Opcion bajo el raton en Opciones: su explicacion sale en el recuadro de ayuda.
    help_for: HWND,
    /// Recuadro de ayuda (para repintar solo esa zona).
    help_rect: std::cell::Cell<RECT>,
    /// Desplazamiento vertical de Opciones (px) cuando no caben en la ventana.
    opt_scroll: i32,
    /// Volver a abrir la aplicacion al cerrarse (cambio de idioma).
    restart_after: bool,
    h_chk_nouac: HWND,
    /// Si esta la tarea «sin UAC» (cache de `tweaks::skipuac_installed`).
    skipuac_state: Option<bool>,
    h_rad_default: HWND,
    h_rad_disable: HWND,
    h_rad_notify: HWND,
    h_rad_download: HWND,
    h_rad_sched: HWND,
    h_cmb_day: HWND,
    h_cmb_time: HWND,
    h_chk_disableau: HWND,
    h_chk_blockms: HWND,
    h_chk_group: HWND,
    h_btn_wuauserv: HWND,
    h_btn_tools_refresh: HWND,
    h_btn_about: HWND,
    h_btn_github: HWND,
    h_btn_patreon: HWND,
    tool_btns: [HWND; TOOL_SLOTS],
}

impl Drop for App {
    fn drop(&mut self) {
        if self.tray_added {
            self.tray_remove();
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_AUTO);
        }
        if let Some(a) = &self.agent {
            a.shutdown(Duration::from_secs(15));
        }
        if let Some(h) = self.h_mutex.take() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
        }
        delete_fonts(&self.fonts);
        unsafe {
            if !self.h_accel.0.is_null() {
                let _ = DestroyAcceleratorTable(self.h_accel);
            }
            for b in [self.bg_brush, self.field_brush] {
                if !b.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(b.0));
                }
            }
            if !self.logo.0.is_null() {
                let _ = DestroyIcon(self.logo);
            }
        }
    }
}

impl App {
    fn new(
        hwnd: HWND,
        hinst: HINSTANCE,
        dpi: u32,
        icon: HICON,
        initial_view: View,
        start: &GuiStart,
    ) -> Self {
        let empty_fonts = Fonts {
            ui: HFONT::default(),
            small: HFONT::default(),
            bold: HFONT::default(),
            title: HFONT::default(),
            view_title: HFONT::default(),
            section: HFONT::default(),
            mono: HFONT::default(),
        };
        let pending_elev = match &start.elevated {
            Some(r) if !r.action.eq_ignore_ascii_case("setting") => Some(r.clone()),
            _ => None,
        };
        let pending_setting = match &start.elevated {
            Some(r) if r.action.eq_ignore_ascii_case("setting") => Some(r.items.clone()),
            _ => None,
        };
        let cfg = config::Config::load();
        let tray_visible = start.tray || tweaks::get_autostart() || cfg.get_int("AutoRun", 0) == 1;
        Self {
            hwnd,
            hinst,
            dpi,
            icon,
            logo: HICON::default(),
            theme_mode: theme::Mode::from_config(&cfg.get("Theme", "auto")),
            fonts: empty_fonts,
            bg_brush: HBRUSH::default(),
            field_brush: HBRUSH::default(),
            h_accel: HACCEL::default(),
            sys: info::get(),
            is_admin: unsafe { IsUserAnAdmin().as_bool() },
            view: initial_view,
            updates: Vec::new(),
            checked: Vec::new(),
            visible: Vec::new(),
            cache: [None, None, None],
            counts: [None, None, None],
            base_empty: String::new(),
            empty_msg: String::new(),
            filter: String::new(),
            history: Vec::new(),
            history_loaded: false,
            history_msg: t!("Cargando historial…").to_string(),
            diag_text: String::new(),
            blacklist: Vec::new(),
            suppress_check: false,
            busy: false,
            busy_read_only: false,
            status: t!("Listo.").to_string(),
            quitting: false,
            pending_elev,
            pending_setting,
            start_tray: start.tray,
            tray_wanted: tray_visible,
            provisioned: start.provisioned,
            onclose: start.onclose.clone(),
            agent: None,
            tray_visible,
            tray_added: false,
            pending_notified: None,
            overdue_notified: None,
            search_silent: false,
            auto_retry_after: None,
            h_mutex: None,
            op_total: 0,
            op_label: String::new(),
            progress_mode: 0,
            support_rect: RECT::default(),
            support_url: String::new(),
            sort_col: -1,
            sort_desc: false,
            hist_sort_col: -1,
            hist_sort_desc: false,
            groups_on: false,
            group_headers: Vec::new(),
            log: start
                .notes
                .iter()
                .map(|n| format!("{} {n}", chrono::Local::now().format("%H:%M:%S")))
                .collect(),
            respect: tweaks::respect(),
            available_services: Vec::new(),
            cab_status: String::new(),
            options_loading: false,
            auto_check: cfg.get_int("AutoUpdate", 0),
            idle_delay: cfg.get_int("IdleDelay", 20),
            last_check: parse_last_check(&cfg.get("LastCheck", "")),
            tool_status: String::new(),
            tools: Vec::new(),
            tools_visible: 0,
            h_nav: [HWND::default(); 8],
            h_btn_search: HWND::default(),
            h_btn_download: HWND::default(),
            h_btn_install: HWND::default(),
            h_btn_uninstall: HWND::default(),
            h_btn_hide: HWND::default(),
            h_btn_links: HWND::default(),
            h_btn_cancel: HWND::default(),
            h_chk_all: HWND::default(),
            h_edit_filter: HWND::default(),
            h_cmb_kind: HWND::default(),
            last_op_keys: Vec::new(),
            kind_filter: 0,
            h_btn_hist: HWND::default(),
            h_btn_diag: HWND::default(),
            h_chk_diag_full: HWND::default(),
            h_edit_diag: HWND::default(),
            h_edit_kb: HWND::default(),
            h_btn_kb_add: HWND::default(),
            h_btn_kb_del: HWND::default(),
            h_list_updates: HWND::default(),
            h_list_history: HWND::default(),
            h_list_black: HWND::default(),
            h_progress: HWND::default(),
            h_edit_log: HWND::default(),
            h_chk_offline: HWND::default(),
            h_chk_cabdl: HWND::default(),
            h_btn_cabdl: HWND::default(),
            h_cmb_source: HWND::default(),
            h_chk_manual: HWND::default(),
            h_chk_superseded: HWND::default(),
            h_chk_msupd: HWND::default(),
            h_chk_drivers: HWND::default(),
            h_chk_store: HWND::default(),
            h_chk_hidewu: HWND::default(),
            h_chk_autostart: HWND::default(),
            h_cmb_autocheck: HWND::default(),
            h_cmb_lang: HWND::default(),
            h_cmb_theme: HWND::default(),
            help_for: HWND::default(),
            help_rect: std::cell::Cell::new(RECT::default()),
            opt_scroll: 0,
            restart_after: false,
            h_chk_nouac: HWND::default(),
            skipuac_state: None,
            h_rad_default: HWND::default(),
            h_rad_disable: HWND::default(),
            h_rad_notify: HWND::default(),
            h_rad_download: HWND::default(),
            h_rad_sched: HWND::default(),
            h_cmb_day: HWND::default(),
            h_cmb_time: HWND::default(),
            h_chk_disableau: HWND::default(),
            h_chk_blockms: HWND::default(),
            h_chk_group: HWND::default(),
            h_btn_wuauserv: HWND::default(),
            h_btn_tools_refresh: HWND::default(),
            h_btn_about: HWND::default(),
            h_btn_github: HWND::default(),
            h_btn_patreon: HWND::default(),
            tool_btns: [HWND::default(); TOOL_SLOTS],
        }
    }

    fn px(&self, v: i32) -> i32 {
        (v as f32 * self.dpi as f32 / 96.0).round() as i32
    }

    fn add_ctl(&self, class: &str, text: &str, style: u32, ex: u32, id: i32) -> HWND {
        let cls = wide(class);
        let txt = HSTRING::from(text);
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(ex),
                PCWSTR::from_raw(cls.as_ptr()),
                &txt,
                WINDOW_STYLE(style),
                0,
                0,
                10,
                10,
                Some(self.hwnd),
                Some(HMENU(id as isize as *mut c_void)),
                Some(self.hinst),
                None,
            )
            .unwrap_or_default()
        }
    }

    fn init(&mut self) {
        self.fonts = make_fonts(self.dpi);
        self.logo = load_app_icon(self.hinst, self.px(40));

        let accels = [
            ACCEL {
                fVirt: ACCEL_VIRT_FLAGS(FVIRTKEY.0),
                key: 0x74, // VK_F5
                cmd: ACC_REFRESH as u16,
            },
            ACCEL {
                fVirt: ACCEL_VIRT_FLAGS(FVIRTKEY.0 | FCONTROL.0),
                key: u16::from(b'F'),
                cmd: ACC_FILTER as u16,
            },
            ACCEL {
                fVirt: ACCEL_VIRT_FLAGS(FVIRTKEY.0 | FCONTROL.0),
                key: u16::from(b'C'),
                cmd: ACC_COPY as u16,
            },
        ];
        self.h_accel = unsafe { CreateAcceleratorTableW(&accels).unwrap_or_default() };

        // Navegacion lateral (botones owner-draw).
        let labels = [
            t!("Pendientes"),
            t!("Instaladas"),
            t!("Ocultas"),
            t!("Historial"),
            t!("Diagnóstico CBS"),
            t!("Lista negra"),
            t!("Opciones"),
            t!("Herramientas"),
        ];
        for (i, lbl) in labels.iter().enumerate() {
            self.h_nav[i] = self.add_ctl(
                "BUTTON",
                lbl,
                (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0) | BS_OWNERDRAW as u32,
                0,
                ID_NAV_PENDING + i as i32,
            );
        }

        let btn_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0) | BS_PUSHBUTTON as u32;
        let chk_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0) | BS_AUTOCHECKBOX as u32;
        let edit_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0)
            | (ES_LEFT | ES_AUTOHSCROLL) as u32;

        self.h_btn_search = self.add_ctl("BUTTON", t!("Buscar ahora"), btn_style, 0, ID_BTN_SEARCH);
        self.h_btn_download =
            self.add_ctl("BUTTON", t!("Descargar"), btn_style, 0, ID_BTN_DOWNLOAD);
        self.h_btn_install = self.add_ctl("BUTTON", t!("Instalar"), btn_style, 0, ID_BTN_INSTALL);
        self.h_btn_uninstall =
            self.add_ctl("BUTTON", t!("Desinstalar"), btn_style, 0, ID_BTN_UNINSTALL);
        // Al arrancar en la vista de ocultas (p. ej. la instancia elevada de «Mostrar»), el
        // boton ya dice «Mostrar».
        let hide_label = if self.view == View::Hidden {
            t!("Mostrar")
        } else {
            t!("Ocultar")
        };
        self.h_btn_hide = self.add_ctl("BUTTON", hide_label, btn_style, 0, ID_BTN_HIDE);
        self.h_btn_links = self.add_ctl("BUTTON", t!("Enlaces"), btn_style, 0, ID_BTN_LINKS);
        self.h_btn_cancel = self.add_ctl("BUTTON", t!("Cancelar"), btn_style, 0, ID_BTN_CANCEL);
        self.h_chk_all = self.add_ctl("BUTTON", t!("Seleccionar todo"), chk_style, 0, ID_CHK_ALL);
        self.h_edit_filter = self.add_ctl("EDIT", "", edit_style, 0, ID_EDIT_FILTER);

        self.h_btn_hist = self.add_ctl(
            "BUTTON",
            t!("Actualizar historial"),
            btn_style,
            0,
            ID_BTN_HIST_REFRESH,
        );
        self.h_btn_diag = self.add_ctl("BUTTON", t!("Analizar CBS.log"), btn_style, 0, ID_BTN_DIAG);
        self.h_chk_diag_full = self.add_ctl(
            "BUTTON",
            t!("Registro completo"),
            chk_style,
            0,
            ID_CHK_DIAG_FULL,
        );
        let diag_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0 | WS_VSCROLL.0)
            | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32;
        self.h_edit_diag = self.add_ctl("EDIT", "", diag_style, 0, ID_EDIT_DIAG);

        self.h_edit_kb = self.add_ctl("EDIT", "", edit_style, 0, ID_EDIT_KB);
        self.h_btn_kb_add = self.add_ctl("BUTTON", t!("Añadir KB"), btn_style, 0, ID_BTN_KB_ADD);
        self.h_btn_kb_del = self.add_ctl(
            "BUTTON",
            t!("Quitar seleccionada"),
            btn_style,
            0,
            ID_BTN_KB_DEL,
        );

        let list_style =
            (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0) | LVS_REPORT | LVS_SHOWSELALWAYS;
        self.h_list_updates = self.add_ctl(
            "SysListView32",
            "",
            list_style,
            WS_EX_CLIENTEDGE.0,
            ID_LIST_UPDATES,
        );
        self.h_list_history = self.add_ctl(
            "SysListView32",
            "",
            list_style,
            WS_EX_CLIENTEDGE.0,
            ID_LIST_HISTORY,
        );
        self.h_list_black = self.add_ctl(
            "SysListView32",
            "",
            list_style,
            WS_EX_CLIENTEDGE.0,
            ID_LIST_BLACK,
        );

        self.h_progress = self.add_ctl(
            "msctls_progress32",
            "",
            WS_CHILD.0 | PBS_MARQUEE,
            0,
            ID_PROGRESS,
        );

        // --- Pestana Opciones (Options + Auto Update de WuMgr) ---
        let chk3_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0) | BS_AUTO3STATE as u32;
        let radio_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0) | BS_AUTORADIOBUTTON as u32;
        let combo_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_VSCROLL.0) | 3; // CBS_DROPDOWNLIST
        self.h_cmb_kind = self.add_ctl("COMBOBOX", "", combo_style, 0, ID_CMB_KIND);
        for s in kind_labels() {
            add_combo_string(self.h_cmb_kind, s);
        }
        send(self.h_cmb_kind, CB_SETCURSEL, 0, 0);
        self.h_chk_offline = self.add_ctl(
            "BUTTON",
            t!("Modo offline (usar wsusscn2.cab)"),
            chk_style,
            0,
            ID_CHK_OFFLINE,
        );
        self.h_chk_cabdl = self.add_ctl(
            "BUTTON",
            t!("Descargar wsusscn2.cab al buscar offline"),
            chk_style,
            0,
            ID_CHK_CABDL,
        );
        self.h_btn_cabdl = self.add_ctl(
            "BUTTON",
            t!("Descargar wsusscn2.cab ahora"),
            btn_style,
            0,
            ID_BTN_CABDL,
        );
        self.h_cmb_source = self.add_ctl("COMBOBOX", "", combo_style, 0, ID_CMB_SOURCE);
        self.h_chk_manual = self.add_ctl(
            "BUTTON",
            t!("Descarga/instalación manual (sin WUA)"),
            chk_style,
            0,
            ID_CHK_MANUAL,
        );
        self.h_chk_superseded = self.add_ctl(
            "BUTTON",
            t!("Incluir actualizaciones reemplazadas (superseded)"),
            chk_style,
            0,
            ID_CHK_SUPERSEDED,
        );
        self.h_chk_msupd = self.add_ctl(
            "BUTTON",
            t!("Registrar Microsoft Update"),
            chk_style,
            0,
            ID_CHK_MSUPD,
        );
        self.h_chk_drivers = self.add_ctl(
            "BUTTON",
            t!("Incluir controladores en Windows Update"),
            chk3_style,
            0,
            ID_CHK_DRIVERS,
        );
        self.h_chk_store = self.add_ctl(
            "BUTTON",
            t!("Desactivar actualización automática de Store"),
            chk_style,
            0,
            ID_CHK_STORE,
        );
        self.h_chk_hidewu = self.add_ctl(
            "BUTTON",
            t!("Ocultar página de Windows Update en Configuración"),
            chk_style,
            0,
            ID_CHK_HIDEWU,
        );
        self.h_chk_autostart = self.add_ctl(
            "BUTTON",
            t!("Ejecutar en segundo plano (inicio con Windows)"),
            chk_style,
            0,
            ID_CHK_AUTOSTART,
        );
        self.h_cmb_autocheck = self.add_ctl("COMBOBOX", "", combo_style, 0, ID_CMB_AUTOCHECK);
        self.h_cmb_lang = self.add_ctl("COMBOBOX", "", combo_style, 0, ID_CMB_LANG);
        // 0 = automático; después, un elemento por idioma de lang/*.po (en su idioma).
        add_combo_string(self.h_cmb_lang, t!("Automático (idioma de Windows)"));
        for l in crate::i18n::LANGS {
            add_combo_string(self.h_cmb_lang, l.name);
        }
        self.h_cmb_theme = self.add_ctl("COMBOBOX", "", combo_style, 0, ID_CMB_THEME);
        // Mismo orden que theme::Mode::index.
        for s in [t!("Automático (como Windows)"), t!("Claro"), t!("Oscuro")] {
            add_combo_string(self.h_cmb_theme, s);
        }
        self.h_chk_nouac = self.add_ctl(
            "BUTTON",
            t!("Ejecutarse siempre como administrador (sin UAC)"),
            chk_style,
            0,
            ID_CHK_NOUAC,
        );
        self.h_rad_default = self.add_ctl(
            "BUTTON",
            t!("Automática (predeterminada)"),
            radio_style,
            0,
            ID_RAD_AU_DEFAULT,
        );
        self.h_rad_disable = self.add_ctl(
            "BUTTON",
            t!("Deshabilitar actualización automática"),
            radio_style,
            0,
            ID_RAD_AU_DISABLE,
        );
        self.h_rad_notify = self.add_ctl(
            "BUTTON",
            t!("Solo notificar"),
            radio_style,
            0,
            ID_RAD_AU_NOTIFY,
        );
        self.h_rad_download = self.add_ctl(
            "BUTTON",
            t!("Solo descargar"),
            radio_style,
            0,
            ID_RAD_AU_DOWNLOAD,
        );
        self.h_rad_sched = self.add_ctl(
            "BUTTON",
            t!("Instalación programada"),
            radio_style,
            0,
            ID_RAD_AU_SCHED,
        );
        // Un botón de opción automático que recibe el foco con el teclado (Tab) se marca y
        // envía BN_CLICKED: al pasar por ellos se cambiaría la política de Windows Update.
        // Con BM_SETDONTCLICK el foco no los activa; se eligen con un clic o con Espacio.
        for h in [
            self.h_rad_default,
            self.h_rad_disable,
            self.h_rad_notify,
            self.h_rad_download,
            self.h_rad_sched,
        ] {
            send(h, BM_SETDONTCLICK, 1, 0);
        }
        self.h_cmb_day = self.add_ctl("COMBOBOX", "", combo_style, 0, ID_CMB_DAY);
        self.h_cmb_time = self.add_ctl("COMBOBOX", "", combo_style, 0, ID_CMB_TIME);
        for h in [
            self.h_cmb_source,
            self.h_cmb_autocheck,
            self.h_cmb_lang,
            self.h_cmb_theme,
            self.h_cmb_day,
            self.h_cmb_time,
        ] {
            let _ = unsafe {
                windows::Win32::UI::Shell::SetWindowSubclass(h, Some(combo_wheel_subclass), 7, 0)
            };
        }
        self.h_chk_disableau = self.add_ctl(
            "BUTTON",
            t!("Desactivar facilitadores de actualización (UsoSvc/WaaSMedicSvc)"),
            chk_style,
            0,
            ID_CHK_DISABLEAU,
        );
        self.h_chk_blockms = self.add_ctl(
            "BUTTON",
            t!("Bloquear acceso a servidores de Windows Update"),
            chk_style,
            0,
            ID_CHK_BLOCKMS,
        );
        self.h_chk_group = self.add_ctl(
            "BUTTON",
            t!("Agrupar actualizaciones por categoría"),
            chk_style,
            0,
            ID_CHK_GROUP,
        );

        for s in [
            t!("Sin búsqueda automática"),
            t!("Buscar cada día"),
            t!("Buscar cada semana"),
            t!("Buscar cada mes"),
        ] {
            add_combo_string(self.h_cmb_autocheck, s);
        }
        for s in [
            t!("Diario"),
            t!("Domingo"),
            t!("Lunes"),
            t!("Martes"),
            t!("Miércoles"),
            t!("Jueves"),
            t!("Viernes"),
            t!("Sábado"),
        ] {
            add_combo_string(self.h_cmb_day, s);
        }
        for h in 0..24 {
            add_combo_string(self.h_cmb_time, &format!("{h:02}:00"));
        }

        // --- Pestana Herramientas ---
        self.h_btn_wuauserv = self.add_ctl(
            "BUTTON",
            t!("Iniciar servicio Windows Update"),
            btn_style,
            0,
            ID_BTN_WUAUSERV,
        );
        self.h_btn_tools_refresh = self.add_ctl(
            "BUTTON",
            t!("Actualizar herramientas"),
            btn_style,
            0,
            ID_BTN_TOOLS_REFRESH,
        );
        self.h_btn_about = self.add_ctl("BUTTON", t!("Acerca de"), btn_style, 0, ID_BTN_ABOUT);
        self.h_btn_github = self.add_ctl(
            "BUTTON",
            t!("Proyecto (GitHub)"),
            btn_style,
            0,
            ID_BTN_GITHUB,
        );
        self.h_btn_patreon =
            self.add_ctl("BUTTON", t!("Apoyar a WuMgr"), btn_style, 0, ID_BTN_PATREON);
        for i in 0..TOOL_SLOTS {
            self.tool_btns[i] =
                self.add_ctl("BUTTON", "", btn_style, 0, ID_BTN_TOOL_FIRST + i as i32);
        }
        let log_style = (WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0 | WS_VSCROLL.0)
            | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32;
        self.h_edit_log = self.add_ctl("EDIT", "", log_style, 0, ID_EDIT_LOG);

        // Antes de crear las columnas y las casillas de las listas, para que salgan ya con
        // el tema elegido.
        self.apply_theme();
        self.apply_fonts();
        self.setup_update_list();
        self.setup_history_list();
        self.setup_black_list();
        self.restore_column_widths();

        let cue = wide(t!("Filtrar por título o KB…"));
        let _ = send(
            self.h_edit_filter,
            EM_SETCUEBANNER,
            1,
            cue.as_ptr() as isize,
        );
        let cue_kb = wide(t!("p. ej. 5143579"));
        let _ = send(self.h_edit_kb, EM_SETCUEBANNER, 1, cue_kb.as_ptr() as isize);

        self.diag_text = t!(
            "Pulsa «Analizar CBS.log» para revisar C:\\Windows\\Logs\\CBS\\CBS.log y explicar por qué falla una actualización.\n\n• Sin marcar «Registro completo» se analizan los últimos 16 MB (rápido).\n• Marcado, se lee el registro entero (puede tardar).\n• El informe incluye componentes no encontrados, manifiestos corruptos, veredicto y pasos recomendados.")
        .to_string();
        set_multiline(self.h_edit_diag, &self.diag_text);
        self.load_blacklist();
        let _ = send(self.h_chk_all, BM_SETCHECK, 0, 0);
        self.refresh_options_view();
        self.refresh_tools_view();
    }

    fn apply_fonts(&self) {
        let ui = self.fonts.ui.0 as usize;
        for h in self.all_controls() {
            send(h, WM_SETFONT, ui, 1);
        }
        send(self.h_edit_diag, WM_SETFONT, self.fonts.mono.0 as usize, 1);
    }

    fn all_controls(&self) -> Vec<HWND> {
        let mut v: Vec<HWND> = self.h_nav.to_vec();
        v.extend([
            self.h_btn_search,
            self.h_btn_download,
            self.h_btn_install,
            self.h_btn_uninstall,
            self.h_btn_hide,
            self.h_btn_links,
            self.h_btn_cancel,
            self.h_chk_all,
            self.h_edit_filter,
            self.h_cmb_kind,
            self.h_btn_hist,
            self.h_btn_diag,
            self.h_chk_diag_full,
            self.h_edit_diag,
            self.h_edit_kb,
            self.h_btn_kb_add,
            self.h_btn_kb_del,
            self.h_list_updates,
            self.h_list_history,
            self.h_list_black,
            self.h_edit_log,
            self.h_chk_offline,
            self.h_chk_cabdl,
            self.h_btn_cabdl,
            self.h_cmb_source,
            self.h_chk_manual,
            self.h_chk_superseded,
            self.h_chk_msupd,
            self.h_chk_drivers,
            self.h_chk_store,
            self.h_chk_hidewu,
            self.h_chk_autostart,
            self.h_cmb_lang,
            self.h_cmb_theme,
            self.h_cmb_autocheck,
            self.h_chk_nouac,
            self.h_rad_default,
            self.h_rad_disable,
            self.h_rad_notify,
            self.h_rad_download,
            self.h_rad_sched,
            self.h_cmb_day,
            self.h_cmb_time,
            self.h_chk_disableau,
            self.h_chk_blockms,
            self.h_chk_group,
            self.h_btn_wuauserv,
            self.h_btn_tools_refresh,
            self.h_btn_about,
            self.h_btn_github,
            self.h_btn_patreon,
        ]);
        v.extend(self.tool_btns);
        v
    }

    fn set_dpi(&mut self, dpi: u32) {
        let old_dpi = self.dpi.max(96);
        self.dpi = dpi.max(96);
        if self.dpi != old_dpi {
            // Todas las columnas a la nueva escala (layout() solo recalcula las elasticas);
            // se escala el ancho actual para respetar lo que haya ajustado el usuario.
            for (list, cols) in [
                (self.h_list_updates, 6),
                (self.h_list_history, 5),
                (self.h_list_black, 1),
            ] {
                for c in 0..cols {
                    let w = send(list, windows::Win32::UI::Controls::LVM_GETCOLUMNWIDTH, c, 0).0;
                    if w > 0 {
                        let nw = (w as i64 * i64::from(self.dpi) / i64::from(old_dpi)) as isize;
                        send(list, LVM_SETCOLUMNWIDTH, c, nw);
                    }
                }
            }
        }
        let old = self.fonts;
        self.fonts = make_fonts(self.dpi);
        self.apply_fonts();
        delete_fonts(&old);
        let logo = load_app_icon(self.hinst, self.px(40));
        let old_logo = std::mem::replace(&mut self.logo, logo);
        if !old_logo.0.is_null() {
            let _ = unsafe { DestroyIcon(old_logo) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texto_para_copiar_y_resumen_recortado() {
        let home = std::env::var("USERPROFILE").unwrap();
        let d = format!("a\r\nb\nRuta: {}\\x.log", home.to_uppercase());
        let c = clipboard_text(&d);
        assert!(!c.contains("\r\r\n"));
        assert_eq!(c.matches("\r\n").count(), 2);
        assert!(c.contains("%USERPROFILE%\\x.log"), "{c}");
        let many = (0..30).fold(String::new(), |mut s, i| {
            let _ = writeln!(s, "l{i}");
            s
        });
        let clipped = clip_lines(&many, REPORT_MAX_LINES);
        assert_eq!(clipped.lines().count(), REPORT_MAX_LINES + 1);
        assert_eq!(clip_lines("a\nb", 5), "a\nb");
    }
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    /// Separa una linea de ordenes como lo hara el proceso elevado.
    fn argv(line: &str) -> Vec<String> {
        let w = wide(line);
        let mut n = 0i32;
        unsafe {
            let p = CommandLineToArgvW(PCWSTR(w.as_ptr()), &raw mut n);
            let v = std::slice::from_raw_parts(p, n as usize)
                .iter()
                .map(|s| s.to_string().unwrap_or_default())
                .collect();
            let _ = windows::Win32::Foundation::LocalFree(Some(
                windows::Win32::Foundation::HLOCAL(p.cast::<c_void>()),
            ));
            v
        }
    }

    #[test]
    fn comillas_de_argumentos_ida_y_vuelta() {
        let casos = [
            "KB5031234",
            "",
            "title=Actualización con espacios",
            r#"title=x\" KB999 \""#,
            r"title=acaba en barra\",
            r#"title=comillas "dentro" y \\ dobles"#,
            "title=salto\nde linea",
            r"C:\Program Files\x\",
        ];
        let mut line = String::from("ferreupd.exe");
        for c in casos {
            line.push(' ');
            line.push_str(&quote_arg(c));
        }
        let parsed = argv(&line);
        assert_eq!(parsed.len(), casos.len() + 1, "{line}");
        for (i, c) in casos.iter().enumerate() {
            assert_eq!(&parsed[i + 1], c, "{line}");
        }
    }

    #[test]
    fn ini_de_herramientas() {
        let defender = "[Root]\nName=Defender Update\nEntries=2\n\n[Entry1]\nName=Create Definition Update Task\nExec=CreateTask.cmd\n\n[Entry2]\nName=Remove Definition Update Task\nExec=DeleteTask.cmd\n";
        let t = parse_tool_ini(defender, "Defender Update");
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].0, "Create Definition Update Task");
        assert_eq!(t[0].1, "Defender Update: Create Definition Update Task");
        assert_eq!(t[0].2, "CreateTask.cmd");
        assert_eq!(t[1].2, "DeleteTask.cmd");
        assert!(!t[0].3);
        // Las etiquetas de las dos entradas siguen siendo distintas al recortarlas.
        assert_ne!(truncate(&t[0].0, 26), truncate(&t[1].0, 26));
        let simple = "[Root]\nName=Uno\nExec=\"C:\\x y\\a.exe\" -b\nSilent=1\n";
        let t = parse_tool_ini(simple, "dir");
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].0.as_str(), t[0].1.as_str()), ("Uno", "Uno"));
        assert_eq!(t[0].2, "\"C:\\x y\\a.exe\" -b");
        assert!(t[0].3);
        assert_eq!(
            parse_tool_ini("[Root]\nExec=\"a b.cmd\"\n", "d")[0].2,
            "a b.cmd"
        );
        let antiguo = "name=Viejo\nexec=run.cmd\n";
        assert_eq!(parse_tool_ini(antiguo, "d")[0].0, "Viejo");
    }

    #[test]
    fn quitar_microsoft_update_lo_saca_de_los_origenes() {
        let avail = vec!["Windows Update".to_string(), "Microsoft Update".to_string()];
        let mut cfg = config::Config::default();
        assert_eq!(source_services(&avail, &cfg).len(), 2);
        cfg.set("MSUpdate", "0");
        assert_eq!(
            source_services(&avail, &cfg),
            vec!["Windows Update".to_string()]
        );
        cfg.set("MSUpdate", "1");
        assert_eq!(source_services(&avail, &cfg).len(), 2);
    }

    #[test]
    fn reinicio_conserva_el_modo() {
        let s = GuiStart {
            tray: true,
            update: true,
            offline: Some("download".into()),
            provisioned: true,
            no_uac: true,
            onclose: Some("cmd /c x".into()),
            ..Default::default()
        };
        assert_eq!(
            s.restart_args(),
            vec!["-offline", "-provisioned", "-onclose", "cmd /c x", "-NoUAC"]
        );
        assert_eq!(GuiStart::default().restart_args(), [] as [String; 0]);
    }

    /// La tarea «sin UAC» recibe el idioma y `-offline` sin un valor vacio detras.
    #[test]
    fn argumentos_de_la_tarea() {
        let lang = crate::i18n::current().code;
        let s = GuiStart {
            tray: true,
            offline: Some(String::new()),
            ..Default::default()
        };
        assert_eq!(s.task_args(), vec!["-lang", lang, "-tray", "-offline"]);
        let s = GuiStart {
            offline: Some("download".into()),
            ..Default::default()
        };
        assert_eq!(s.task_args(), vec!["-lang", lang, "-offline", "download"]);
    }

    /// Tamaños con la coma decimal del español (los tests no cambian el idioma) y en GB
    /// desde 1000 MB: antes salia «1.562 MB» junto a «1.8 MB».
    /// Llega al `IShellDispatch2` del Explorador (sin ejecutar nada).
    #[test]
    fn localiza_el_explorador_del_escritorio() {
        with_desktop_shell(|_| Ok(())).unwrap();
    }

    #[test]
    fn tamanos_con_separador_del_idioma() {
        assert_eq!(format_size(1.8), "1,8 MB");
        assert_eq!(format_size(1562.0), "1,5 GB");
        assert_eq!(format_size(0.0), "—");
    }

    #[test]
    fn cmd_con_varias_comillas() {
        // Exe en una carpeta con espacio + argumento entre comillas: 4 comillas en total.
        let dir = std::env::temp_dir().join(format!("ferreupd cmd {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("who ami.exe");
        std::fs::copy(crate::trust::sys_exe("whoami.exe"), &exe).unwrap();
        let orden = format!("\"{}\" \"/USER\"", exe.display());
        let st = cmd_c(&orden)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(st.success(), "cmd no ejecuto {orden}: {st:?}");
    }

    #[test]
    fn filtro_por_tipo() {
        let mk = |title: &str, category: &str, cls: &str| wu::UpdateInfo {
            title: title.into(),
            category: category.into(),
            classification_id: cls.into(),
            ..Default::default()
        };
        let lcu = mk(
            "2026-12 Actualización acumulativa para Windows 11 (KB5050001)",
            "Windows 11; Actualizaciones de seguridad",
            wu::CLS_SECURITY,
        );
        let drv = mk(
            "Intel - Display - 31.0.101.5590",
            "Windows 11; Drivers",
            wu::CLS_DRIVERS,
        );
        let net = mk(
            "Actualización acumulativa de .NET Framework 3.5 y 4.8.1 (KB5050002)",
            "Windows 11; Actualizaciones",
            "cd5ffd1e-e932-4e3a-bf74-18bf0b1bbd83",
        );
        let def = mk(
            "Actualización de inteligencia de seguridad para Microsoft Defender Antivirus (KB2267602)",
            "Microsoft Defender Antivirus; Actualizaciones de definiciones",
            wu::CLS_DEFINITION,
        );
        // Sin CategoryID (p. ej. otra fuente): se usa el nombre en ingles.
        let sin_id = mk("Algo", "Windows 11; Security Updates", "");
        let todos = [&lcu, &drv, &net, &def, &sin_id];
        let pasa = |k: usize| todos.iter().map(|u| matches_kind(u, k)).collect::<Vec<_>>();
        assert_eq!(pasa(0), [true; 5]);
        assert_eq!(pasa(1), [true, false, false, false, true]);
        assert_eq!(pasa(2), [false, true, false, false, false]);
        assert_eq!(pasa(3), [false, false, true, false, false]);
        assert_eq!(pasa(4), [false, false, false, true, false]);
        assert_eq!(kind_labels().len(), 5);
    }

    #[test]
    fn anchos_de_columna() {
        assert_eq!(
            parse_widths("300,142,98,84,88,112", 6),
            Some(vec![300, 142, 98, 84, 88, 112])
        );
        assert_eq!(format_widths(&[1, 22, 333]), "1,22,333");
        assert_eq!(parse_widths("300,142", 6), None);
        assert_eq!(parse_widths("300,x,98,84,88,112", 6), None);
        assert_eq!(parse_widths("300,0,98,84,88,112", 6), None);
        assert_eq!(parse_widths("", 5), None);
    }

    /// Resultado a partir del texto en español (como se muestra), para escribir los tests.
    fn res(s: &str) -> OpResult {
        if s == "FALLADA" {
            // Lo que escribia antes el modo manual (ahora es el mismo valor que FALLIDA).
            return OpResult::Failed;
        }
        (0..=5)
            .map(OpResult::from_code)
            .find(|r| r.label() == s)
            .unwrap_or_else(|| panic!("resultado desconocido: {s}"))
    }

    fn rep_de(call: &'static str, items: &[(&str, &'static str, u32)]) -> wu::OpReport {
        wu::OpReport {
            call_result: res(call),
            call_hr: 0,
            items: items
                .iter()
                .map(|&(t, r, hr)| wu::OpOutcome {
                    title: t.into(),
                    result: res(r),
                    hr,
                    reboot_required: false,
                    detail: String::new(),
                })
                .collect(),
            reboot_required: false,
        }
    }

    fn clave(id: &str, title: &str) -> wu::UpdateKey {
        wu::UpdateKey {
            id: id.into(),
            kbs: vec![],
            title: title.into(),
        }
    }

    #[test]
    fn reintenta_solo_las_fallidas() {
        let keys = [clave("a", "Uno"), clave("b", "Dos"), clave("c", "Tres")];
        let rep = rep_de(
            "Correcta con errores",
            &[
                ("Uno", "Correcta", 0),
                ("Dos", "FALLIDA", 0x800f081f),
                ("Tres", "Cancelada", 0),
            ],
        );
        assert!(!report_ok(&rep));
        let ids: Vec<_> = failed_keys(&rep, &keys).into_iter().map(|k| k.id).collect();
        assert_eq!(ids, ["b"]);
        // Modo manual: "FALLADA"; "No iniciada" tambien se reintenta.
        let rep = rep_de(
            "FALLIDA",
            &[("Uno", "FALLADA", 0), ("Dos", "No iniciada", 0)],
        );
        assert_eq!(failed_keys(&rep, &keys).len(), 2);
        // Fallo global sin resultados por elemento: todas.
        let mut rep = rep_de("FALLIDA", &[]);
        rep.call_hr = 0x80240022;
        assert_eq!(failed_keys(&rep, &keys).len(), 3);
        // Todo bien o cancelado: nada.
        assert!(report_ok(&rep_de("Correcta", &[("Uno", "Correcta", 0)])));
        assert!(failed_keys(&rep_de("Correcta", &[("Uno", "Correcta", 0)]), &keys).is_empty());
        assert!(failed_keys(&rep_de("Cancelada", &[]), &keys).is_empty());
        // Dos con el mismo titulo: solo la que fallo (por orden), no las dos.
        let keys = [clave("a", "Driver"), clave("b", "Driver")];
        let rep = rep_de(
            "Correcta con errores",
            &[("Driver", "Correcta", 0), ("Driver", "FALLIDA", 0x80070005)],
        );
        let ids: Vec<_> = failed_keys(&rep, &keys).into_iter().map(|k| k.id).collect();
        assert_eq!(ids, ["b"]);
    }

    #[test]
    fn diagnostico_completo() {
        let ctx = DiagContext {
            when: "2026-12-20 10:00:00".into(),
            windows: "Windows 11 Pro 25H2 (26300.1000), Professional".into(),
            mode: "Windows Update Agent, origen predeterminado".into(),
            admin: true,
            reboot_pending: false,
        };
        let mut rep = rep_de(
            "FALLIDA",
            &[("Uno", "Correcta", 0), ("Dos", "FALLIDA", 0x800f081f)],
        );
        rep.call_hr = 0x80240022;
        let keys = [
            clave("id-uno", "Uno"),
            wu::UpdateKey {
                kbs: vec!["KB5050001".into()],
                ..clave("id-dos", "Dos")
            },
        ];
        let d = format_op_diagnostic(
            "Instalar",
            &ctx,
            Some(&rep),
            None,
            &keys,
            &["10:00 Instalando"],
        );
        for esperado in [
            "diagnóstico de «Instalar»",
            "Windows 11 Pro 25H2",
            "Administrador: sí · Reinicio pendiente: no",
            "Resultado global: FALLIDA",
            "0x80240022",
            "2. Dos",
            "UpdateID: id-dos",
            "KB: KB5050001",
            "Código: 0x800F081F\n",
            "CBS_E_SOURCE_MISSING",
            "DISM /Online /Cleanup-Image /RestoreHealth",
            "10:00 Instalando",
        ] {
            assert!(d.contains(esperado), "falta «{esperado}» en:\n{d}");
        }
        let e = format_op_diagnostic("Descargar", &ctx, None, Some("sin red"), &keys, &[]);
        assert!(e.contains("Error: sin red") && e.contains("Actualizaciones pedidas (2)"));
    }

    /// Abre la ventana de error de verdad y espera a que alguien pulse un boton:
    /// `cargo test -- --ignored ventana_de_error_interactiva` (se maneja con UI Automation).
    #[test]
    #[ignore = "abre una ventana y espera a que se pulse Reintentar"]
    fn ventana_de_error_interactiva() {
        let ctx = DiagContext {
            when: "2026-12-20 10:00:00".into(),
            windows: "Windows 11 Pro (prueba)".into(),
            mode: "Windows Update Agent, origen predeterminado".into(),
            admin: true,
            reboot_pending: false,
        };
        let mut rep = rep_de(
            "Correcta con errores",
            &[
                ("Actualización Uno", "Correcta", 0),
                ("Actualización Dos", "FALLIDA", 0x800f081f),
            ],
        );
        rep.call_hr = 0x80240022;
        let keys = [
            clave("id-uno", "Actualización Uno"),
            clave("id-dos", "Actualización Dos"),
        ];
        let again = failed_keys(&rep, &keys);
        let details =
            format_op_diagnostic("Instalar", &ctx, Some(&rep), None, &keys, &["10:00 prueba"]);
        let choice = show_error_report(
            HWND::default(),
            "ferreupd — Instalar (prueba)",
            "Instalar: 1 de 2 con problemas",
            &format_op_report("Instalar", &rep),
            &details,
            again.len(),
        );
        assert_eq!(choice, ReportChoice::Retry);
    }

    #[test]
    fn task_dialog_disponible() {
        // Sin manifiesto (binario de tests) puede no estar; lo importante es no fallar.
        let _ = task_dialog_indirect();
    }

    #[test]
    fn solo_enlaces_web() {
        assert!(is_web_url("https://support.microsoft.com/help/5031234"));
        assert!(is_web_url("HTTP://example.com/x"));
        assert!(!is_web_url(r"C:\Windows\System32\calc.exe"));
        assert!(!is_web_url(r"\\servidor\recurso\x.exe"));
        assert!(!is_web_url("file:///C:/x.exe"));
        assert!(!is_web_url("https://a.com/x calc.exe"));
    }

    #[test]
    fn claves_elevadas() {
        let k = parse_keys(&[
            "id=abc".to_string(),
            "title=T".to_string(),
            "KB1".to_string(),
        ]);
        assert_eq!(k[0].id, "abc");
        assert_eq!(k[1].title, "T");
        assert_eq!(k[2].kbs, vec!["KB1".to_string()]);
    }
}
