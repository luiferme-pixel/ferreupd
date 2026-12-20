//! Tema claro / oscuro de la ventana.
//!
//! La ventana pinta casi todo ella misma con los colores de [`pal`]; los controles de
//! Windows (botones, casillas, cuadros de texto, listas y desplegables) se pasan a sus
//! variantes oscuras con `SetWindowTheme`. Las casillas y los botones de opcion no dejan
//! cambiar el color del texto con su tema, asi que en oscuro se pintan aqui (subclase).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush,
    DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_HIDEPREFIX, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawFocusRect, DrawTextW, EndPaint,
    FillRect, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::{
    CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_DODEFAULT, CDRF_NOTIFYITEMDRAW, COMBOBOXINFO,
    CloseThemeData, DrawThemeBackground, GetComboBoxInfo, GetThemePartSize, LVM_GETHEADER,
    LVM_GETTOOLTIPS, LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, NM_CUSTOMDRAW,
    NMCUSTOMDRAW, NMHDR, OpenThemeData, SetWindowTheme, TS_DRAW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETSTATE, GWL_STYLE, GetClassNameW, GetClientRect, GetWindowLongW, GetWindowTextLengthW,
    GetWindowTextW, SendMessageW, WM_ENABLE, WM_ERASEBKGND, WM_GETFONT, WM_NCDESTROY, WM_NOTIFY,
    WM_PAINT, WM_PRINTCLIENT, WM_QUERYUISTATE, WM_SETTEXT, WM_UPDATEUISTATE,
};
use windows::core::{PCSTR, PCWSTR, w};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// Lo que se guarda en `config.ini` (`Theme`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Igual que Windows (Configuracion > Personalizacion > Colores).
    Auto,
    Light,
    Dark,
}

impl Mode {
    pub fn from_config(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::Auto,
        }
    }
    pub fn as_config(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
    /// Posicion en el desplegable (Automatico, Claro, Oscuro).
    pub fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }
    pub fn from_index(i: isize) -> Self {
        match i {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::Auto,
        }
    }
    /// Si este modo pinta en oscuro ahora.
    pub fn is_dark(self) -> bool {
        // Con contraste alto manda el de Windows, no un tema oscuro propio.
        if high_contrast() {
            return false;
        }
        match self {
            Self::Auto => system_dark(),
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

/// Windows usa el modo oscuro para las aplicaciones.
pub fn system_dark() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .is_ok_and(|v| v == 0)
}

static DARK: AtomicBool = AtomicBool::new(false);

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

pub fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

/// Colores de la ventana. Los azules salen del logo.
pub struct Pal {
    /// Fondo del contenido.
    pub bg: COLORREF,
    /// Fondo de la cabecera (logo y nombre).
    pub header: COLORREF,
    pub sidebar: COLORREF,
    pub status_bg: COLORREF,
    /// Fondo de listas y cuadros de texto.
    pub field: COLORREF,
    /// Tarjetas (permisos).
    pub card: COLORREF,
    pub border: COLORREF,
    pub text: COLORREF,
    pub muted: COLORREF,
    pub status_text: COLORREF,
    pub disabled: COLORREF,
    /// Azul de la marca: secciones, seleccion, enlaces.
    pub accent: COLORREF,
    /// Los dos azules del logo, para la franja bajo la cabecera.
    pub brand_a: COLORREF,
    pub brand_b: COLORREF,
    pub nav_sel: COLORREF,
    pub nav_press: COLORREF,
    pub green: COLORREF,
    pub red: COLORREF,
    pub orange: COLORREF,
    pub pill_bg: COLORREF,
    pub pill_border: COLORREF,
    pub pill_text: COLORREF,
}

const LIGHT: Pal = Pal {
    bg: rgb(253, 253, 253),
    header: rgb(255, 255, 255),
    sidebar: rgb(246, 247, 249),
    status_bg: rgb(249, 250, 251),
    field: rgb(255, 255, 255),
    card: rgb(255, 255, 255),
    border: rgb(224, 226, 230),
    text: rgb(26, 26, 26),
    muted: rgb(96, 98, 104),
    status_text: rgb(70, 70, 76),
    disabled: rgb(160, 160, 165),
    accent: rgb(0, 106, 190),
    brand_a: rgb(0, 118, 209),
    brand_b: rgb(0, 163, 236),
    nav_sel: rgb(228, 240, 251),
    nav_press: rgb(233, 234, 238),
    green: rgb(16, 124, 16),
    red: rgb(196, 43, 28),
    orange: rgb(196, 120, 0),
    pill_bg: rgb(255, 244, 206),
    pill_border: rgb(226, 196, 120),
    pill_text: rgb(120, 75, 0),
};

const DARK_PAL: Pal = Pal {
    bg: rgb(32, 32, 32),
    header: rgb(25, 25, 27),
    sidebar: rgb(39, 39, 42),
    status_bg: rgb(27, 27, 29),
    field: rgb(38, 38, 40),
    card: rgb(46, 46, 49),
    border: rgb(60, 60, 65),
    text: rgb(236, 236, 238),
    muted: rgb(162, 162, 168),
    status_text: rgb(204, 204, 208),
    disabled: rgb(110, 110, 115),
    accent: rgb(76, 194, 255),
    brand_a: rgb(0, 118, 209),
    brand_b: rgb(0, 163, 236),
    nav_sel: rgb(29, 58, 82),
    nav_press: rgb(52, 52, 57),
    green: rgb(108, 203, 95),
    red: rgb(255, 153, 164),
    orange: rgb(252, 200, 80),
    pill_bg: rgb(74, 58, 22),
    pill_border: rgb(132, 102, 40),
    pill_text: rgb(252, 222, 140),
};

pub fn pal() -> &'static Pal {
    if is_dark() { &DARK_PAL } else { &LIGHT }
}

/// Mezcla `a` y `b` (t = 0 da `a`, t = 1 da `b`).
pub fn mix(a: COLORREF, b: COLORREF, t: f32) -> COLORREF {
    let ch = |c: COLORREF, s: u32| ((c.0 >> s) & 0xFF) as f32;
    let m = |s: u32| {
        (ch(a, s) + (ch(b, s) - ch(a, s)) * t)
            .round()
            .clamp(0.0, 255.0) as u32
    };
    COLORREF(m(0) | (m(8) << 8) | (m(16) << 16))
}

// ---------------------------------------------------------------------------
// Ventana y menus
// ---------------------------------------------------------------------------

/// Barra de titulo oscura: atributo 20 desde Windows 10 20H1; en 1903/1909 era el 19.
pub fn set_title_bar(hwnd: HWND, dark: bool) {
    let v: i32 = i32::from(dark);
    unsafe {
        let set = |attr| {
            DwmSetWindowAttribute(hwnd, attr, (&raw const v).cast(), size_of::<i32>() as u32)
        };
        if set(DWMWA_USE_IMMERSIVE_DARK_MODE).is_err() {
            let _ = set(windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(19));
        }
    }
}

/// Contraste alto activado: entonces no se pinta el tema oscuro propio.
pub fn high_contrast() -> bool {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast::<core::ffi::c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

/// Funciones de uxtheme.dll sin nombre publico (por ordinal) que usan Explorer y otros
/// programas para el modo oscuro. Solo desde Windows 10 1903 (build 18362), donde
/// existen con esta forma; antes no se cargan.
struct DarkApi {
    /// 135: 2 = siempre oscuro, 3 = siempre claro (menus y barras de desplazamiento).
    set_preferred_app_mode: Option<unsafe extern "system" fn(i32) -> i32>,
    /// 133: permite el tema oscuro en una ventana (los desplegables lo exigen).
    allow_dark_for_window: Option<unsafe extern "system" fn(HWND, i32) -> i32>,
    /// 136: vuelve a leer el tema de los menus.
    flush_menu_themes: Option<unsafe extern "system" fn()>,
}

static DARK_API: OnceLock<DarkApi> = OnceLock::new();
static BUILD: AtomicU32 = AtomicU32::new(0);

fn dark_api() -> &'static DarkApi {
    DARK_API.get_or_init(|| {
        let none = DarkApi {
            set_preferred_app_mode: None,
            allow_dark_for_window: None,
            flush_menu_themes: None,
        };
        // Build desconocida (0): se intenta igualmente (todo Windows con soporte es 1903 o
        // posterior); antes, una lectura fallida dejaba el modo oscuro sin menus para siempre.
        let b = BUILD.load(Ordering::Relaxed);
        if b != 0 && b < 18362 {
            return none;
        }
        unsafe {
            let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else {
                return none;
            };
            let ord = |n: usize| GetProcAddress(ux, PCSTR(n as *const u8));
            DarkApi {
                set_preferred_app_mode: ord(135).map(|f| std::mem::transmute(f)),
                allow_dark_for_window: ord(133).map(|f| std::mem::transmute(f)),
                flush_menu_themes: ord(136).map(|f| std::mem::transmute(f)),
            }
        }
    })
}

/// Menus (bandeja, menu contextual) y barras de desplazamiento oscuros. `build` es el
/// numero de compilacion de Windows: con uno anterior a 1903 no se hace nada.
pub fn set_app_mode(hwnd: HWND, dark: bool, build: u32) {
    if BUILD.load(Ordering::Relaxed) == 0 {
        BUILD.store(build, Ordering::Relaxed);
    }
    let api = dark_api();
    unsafe {
        if let Some(f) = api.set_preferred_app_mode {
            f(if dark { 2 } else { 3 });
        }
        if let Some(f) = api.flush_menu_themes {
            f();
        }
    }
    allow_dark(hwnd, dark);
}

fn allow_dark(hwnd: HWND, dark: bool) {
    if let Some(f) = dark_api().allow_dark_for_window {
        unsafe {
            f(hwnd, i32::from(dark));
        }
    }
}

// ---------------------------------------------------------------------------
// Controles
// ---------------------------------------------------------------------------

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize]).to_ascii_lowercase()
}

fn set_theme(h: HWND, name: Option<PCWSTR>) {
    unsafe {
        let _ = match name {
            Some(n) => SetWindowTheme(h, n, PCWSTR::null()),
            // Los dos nulos: vuelve al tema normal.
            None => SetWindowTheme(h, PCWSTR::null(), PCWSTR::null()),
        };
    }
}

/// Tipo de boton (`BS_TYPEMASK`).
fn button_type(h: HWND) -> u32 {
    (unsafe { GetWindowLongW(h, GWL_STYLE) } as u32) & 0xF
}

fn is_check_or_radio(kind: u32) -> bool {
    // BS_CHECKBOX, BS_AUTOCHECKBOX, BS_RADIOBUTTON, BS_3STATE, BS_AUTO3STATE,
    // BS_AUTORADIOBUTTON.
    matches!(kind, 2 | 3 | 4 | 5 | 6 | 9)
}

/// Aplica el tema a un control hijo de la ventana.
pub fn apply_to_control(h: HWND, dark: bool) {
    if h.0.is_null() {
        return;
    }
    let explorer = dark.then_some(w!("DarkMode_Explorer"));
    match class_name(h).as_str() {
        "button" => {
            let kind = button_type(h);
            if kind == 0xB {
                return; // BS_OWNERDRAW: lo pinta la ventana
            }
            set_theme(h, explorer);
            if is_check_or_radio(kind) {
                unsafe {
                    let _ = SetWindowSubclass(h, Some(check_subclass), 1, 0);
                }
            } else if matches!(kind, 0 | 1) {
                // BS_PUSHBUTTON / BS_DEFPUSHBUTTON
                unsafe {
                    let _ = SetWindowSubclass(h, Some(push_subclass), 2, 0);
                }
            }
        }
        "edit" => set_theme(h, explorer),
        "combobox" => {
            allow_dark(h, dark);
            set_theme(h, dark.then_some(w!("DarkMode_CFD")));
            let mut info = COMBOBOXINFO {
                cbSize: size_of::<COMBOBOXINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetComboBoxInfo(h, &raw mut info) }.is_ok() {
                set_theme(info.hwndList, explorer);
            }
        }
        "syslistview32" => {
            let p = pal();
            // DarkMode_Explorer da barras de desplazamiento oscuras (ItemsView no), pero
            // pinta en azul oscuro los titulos de grupo: `gui` los repinta en oscuro.
            allow_dark(h, dark);
            set_theme(h, explorer);
            let send = |m: u32, lp: isize| unsafe {
                SendMessageW(h, m, Some(WPARAM(0)), Some(LPARAM(lp)))
            };
            send(LVM_SETBKCOLOR, p.field.0 as isize);
            send(LVM_SETTEXTBKCOLOR, p.field.0 as isize);
            send(LVM_SETTEXTCOLOR, p.text.0 as isize);
            let header = HWND(send(LVM_GETHEADER, 0).0 as *mut _);
            if !header.0.is_null() {
                set_theme(header, dark.then_some(w!("DarkMode_ItemsView")));
            }
            let tips = HWND(send(LVM_GETTOOLTIPS, 0).0 as *mut _);
            if !tips.0.is_null() {
                set_theme(tips, explorer);
            }
            unsafe {
                let _ = SetWindowSubclass(h, Some(list_subclass), 2, 0);
            }
        }
        _ => {}
    }
}

/// Lista: en oscuro, el texto de la cabecera (sus avisos de pintado llegan a la lista,
/// no a la ventana).
unsafe extern "system" fn list_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(list_subclass), 2);
        }
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_NOTIFY && is_dark() && lparam.0 != 0 {
        let hdr = unsafe { &*(lparam.0 as *const NMHDR) };
        let header = HWND(
            unsafe { SendMessageW(hwnd, LVM_GETHEADER, Some(WPARAM(0)), Some(LPARAM(0))) }.0
                as *mut _,
        );
        if hdr.code == NM_CUSTOMDRAW && hdr.hwndFrom == header {
            let cd = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
            if cd.dwDrawStage == CDDS_PREPAINT {
                return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
            }
            if cd.dwDrawStage == CDDS_ITEMPREPAINT {
                unsafe {
                    SetTextColor(cd.hdc, pal().text);
                }
                return LRESULT(CDRF_DODEFAULT as isize);
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Casillas y botones de opcion: en oscuro se pintan aqui (cuadro del tema oscuro y
/// texto claro); en claro, como siempre.
/// Botones normales en tema oscuro: `DarkMode_Explorer` pinta igual uno desactivado que
/// uno activo (el texto apenas cambia). Desactivado se pinta plano, con borde y el texto
/// atenuado; activo, como siempre (el tema).
unsafe extern "system" fn push_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(push_subclass), 2);
        }
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    let flat = is_dark() && !unsafe { IsWindowEnabled(hwnd) }.as_bool();
    match msg {
        WM_PAINT if flat => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &raw mut ps) };
            paint_push_disabled(hwnd, hdc);
            let _ = unsafe { EndPaint(hwnd, &raw const ps) };
            LRESULT(0)
        }
        WM_PRINTCLIENT if flat => {
            paint_push_disabled(hwnd, HDC(wparam.0 as *mut _));
            LRESULT(0)
        }
        WM_ENABLE | WM_SETTEXT => {
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            let _ =
                unsafe { windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, true) };
            r
        }
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

fn paint_push_disabled(hwnd: HWND, hdc: HDC) {
    use windows::Win32::Graphics::Gdi::{
        CreatePen, GetStockObject, NULL_BRUSH, PS_SOLID, RoundRect,
    };
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &raw mut rc);
        let p = pal();
        let bg = CreateSolidBrush(p.bg);
        FillRect(hdc, &raw const rc, bg);
        let _ = DeleteObject(HGDIOBJ(bg.0));
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let r = 4 * dpi / 96;
        let pen = CreatePen(PS_SOLID, 1, p.border);
        let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
        let old_br = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r, r);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(HGDIOBJ(pen.0));
        let n = GetWindowTextLengthW(hwnd);
        if n > 0 {
            let mut buf = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
            let mut text: Vec<u16> = buf[..got].to_vec();
            let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut _);
            let old_font = SelectObject(hdc, HGDIOBJ(font.0));
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, p.disabled);
            let flags = DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_HIDEPREFIX.0;
            DrawTextW(
                hdc,
                &mut text,
                &raw mut rc,
                DRAW_TEXT_FORMAT(flags | DT_END_ELLIPSIS.0),
            );
            SelectObject(hdc, old_font);
        }
    }
}

unsafe extern "system" fn check_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(check_subclass), 1);
        }
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    if !is_dark() {
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &raw mut ps) };
            paint_check(hwnd, hdc);
            let _ = unsafe { EndPaint(hwnd, &raw const ps) };
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            paint_check(hwnd, HDC(wparam.0 as *mut _));
            LRESULT(0)
        }
        WM_UPDATEUISTATE | WM_ENABLE | WM_SETTEXT => {
            let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            let _ =
                unsafe { windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false) };
            r
        }
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

fn paint_check(hwnd: HWND, target: HDC) {
    const BP_RADIOBUTTON: i32 = 2;
    const BP_CHECKBOX: i32 = 3;
    const BST_CHECKED: u32 = 1;
    const BST_INDETERMINATE: u32 = 2;
    const BST_PUSHED: u32 = 4;
    const BST_FOCUS: u32 = 8;
    const BST_HOT: u32 = 0x200;
    const UISF_HIDEFOCUS: usize = 1;
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &raw mut rc);
        let (w, h) = (rc.right.max(1), rc.bottom.max(1));
        let mem = CreateCompatibleDC(Some(target));
        let bmp = CreateCompatibleBitmap(target, w, h);
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));
        let p = pal();
        let bg = CreateSolidBrush(p.bg);
        FillRect(mem, &raw const rc, bg);
        let _ = DeleteObject(HGDIOBJ(bg.0));

        let kind = button_type(hwnd);
        let radio = matches!(kind, 4 | 9);
        let part = if radio { BP_RADIOBUTTON } else { BP_CHECKBOX };
        let st = SendMessageW(hwnd, BM_GETSTATE, None, None).0 as u32;
        let enabled = IsWindowEnabled(hwnd).as_bool();
        // Estados del tema: normal, encima, pulsado, deshabilitado; por bloques de 4.
        let base = if st & BST_INDETERMINATE != 0 && !radio {
            8
        } else if st & BST_CHECKED != 0 {
            4
        } else {
            0
        };
        let step = if !enabled {
            4
        } else if st & BST_PUSHED != 0 {
            3
        } else if st & BST_HOT != 0 {
            2
        } else {
            1
        };
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let mut glyph = (13 * dpi / 96, 13 * dpi / 96);
        let theme = OpenThemeData(Some(hwnd), w!("Button"));
        if !theme.is_invalid()
            && let Ok(sz) = GetThemePartSize(theme, Some(mem), part, base + step, None, TS_DRAW)
        {
            glyph = (sz.cx, sz.cy);
        }
        let gr = RECT {
            left: 0,
            top: (h - glyph.1) / 2,
            right: glyph.0,
            bottom: (h - glyph.1) / 2 + glyph.1,
        };
        if !theme.is_invalid() {
            let _ = DrawThemeBackground(theme, mem, part, base + step, &raw const gr, None);
            let _ = CloseThemeData(theme);
        }

        let n = GetWindowTextLengthW(hwnd);
        if n > 0 {
            let mut buf = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
            let mut text: Vec<u16> = buf[..got].to_vec();
            let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut _);
            let old_font = SelectObject(mem, HGDIOBJ(font.0));
            SetBkMode(mem, TRANSPARENT);
            SetTextColor(mem, if enabled { p.text } else { p.disabled });
            let gap = (glyph.0 / 3).max(3);
            let mut tr = RECT {
                left: gr.right + gap,
                top: 0,
                right: w,
                bottom: h,
            };
            let flags = DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0;
            DrawTextW(
                mem,
                &mut text,
                &raw mut tr,
                DRAW_TEXT_FORMAT(flags | DT_END_ELLIPSIS.0),
            );
            let ui = SendMessageW(hwnd, WM_QUERYUISTATE, None, None).0 as usize;
            if st & BST_FOCUS != 0 && ui & UISF_HIDEFOCUS == 0 {
                let mut fr = RECT {
                    left: gr.right + gap,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                DrawTextW(
                    mem,
                    &mut text,
                    &raw mut fr,
                    DRAW_TEXT_FORMAT(flags | DT_CALCRECT.0),
                );
                let th = fr.bottom - fr.top;
                let fr = RECT {
                    left: fr.left - 1,
                    top: (h - th) / 2 - 1,
                    right: fr.right.min(w) + 1,
                    bottom: (h - th) / 2 + th + 1,
                };
                let _ = DrawFocusRect(mem, &raw const fr);
            }
            SelectObject(mem, old_font);
        }

        let _ = BitBlt(target, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modo_desde_config() {
        assert_eq!(Mode::from_config("Dark"), Mode::Dark);
        assert_eq!(Mode::from_config(" light "), Mode::Light);
        assert_eq!(Mode::from_config(""), Mode::Auto);
        assert_eq!(Mode::from_config("otro"), Mode::Auto);
        for m in [Mode::Auto, Mode::Light, Mode::Dark] {
            assert_eq!(Mode::from_config(m.as_config()), m);
            assert_eq!(Mode::from_index(m.index() as isize), m);
        }
    }

    #[test]
    fn mezcla_de_colores() {
        let a = rgb(0, 0, 0);
        let b = rgb(200, 100, 50);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), rgb(100, 50, 25));
    }
}
