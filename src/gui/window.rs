//! Arranque: crea la ventana, ejecuta el bucle de mensajes y despacha los mensajes.

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

pub fn run(start: &GuiStart) {
    let elevated = start.elevated.clone();
    let _ = start.update; // la busqueda inicial se realiza siempre
    // "Ejecutarse siempre como administrador": la tarea programada arranca elevado sin UAC.
    if elevated.is_none()
        && !start.no_uac
        && !unsafe { IsUserAnAdmin().as_bool() }
        && tweaks::skipuac_installed()
        && tweaks::run_skipuac(&start.task_args()).is_ok()
    {
        return;
    }
    let mut mutex_h: Option<windows::Win32::Foundation::HANDLE> = None;
    // Instancia unica solo para arranques normales (las instancias elevadas conviven con la normal).
    if elevated.is_none() {
        let mname = wide(APP_MUTEX);
        unsafe {
            // Creado por una instancia elevada (arranque con la tarea «sin UAC»), una
            // normal no puede abrirlo (acceso denegado): tambien es que ya hay otra.
            let res = CreateMutexW(None, true, PCWSTR(mname.as_ptr()));
            let denied = matches!(&res, Err(e)
                if e.code() == windows::Win32::Foundation::ERROR_ACCESS_DENIED.to_hresult());
            if denied {
                show_existing_instance();
                return;
            }
            if let Ok(h) = res {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = windows::Win32::Foundation::CloseHandle(h);
                    show_existing_instance();
                    return;
                }
                mutex_h = Some(h);
            }
        }
        let mut cfg = config::Config::load();
        let mut changed = false;
        if let Some(v) = &start.offline {
            cfg.set("Offline", "1");
            match v.as_str() {
                "download" => cfg.set("Download", "1"),
                "no_download" => cfg.set("Download", "0"),
                _ => {}
            }
            changed = true;
        }
        if let Some(name) = &start.online {
            cfg.set("Offline", "0");
            cfg.set("Source", name);
            changed = true;
        }
        if start.manual {
            cfg.set("Manual", "1");
            changed = true;
        }
        if changed {
            let _ = cfg.save();
        }
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: INITCOMMONCONTROLSEX_ICC(
                ICC_LISTVIEW_CLASSES.0 | ICC_PROGRESS_CLASS.0 | ICC_STANDARD_CLASSES.0,
            ),
        };
        let _ = InitCommonControlsEx(&raw const icc);

        let cls = wide(APP_CLASS);
        let hinst = HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default());
        let icon = load_app_icon(hinst, GetSystemMetrics(SM_CXICON));
        // El pequeno (barra de titulo y bandeja) tambien se usa en App para la bandeja.
        let icon_sm = load_app_icon(hinst, GetSystemMetrics(SM_CXSMICON));
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR::from_raw(cls.as_ptr()),
            hIconSm: icon_sm,
        };
        let _ = RegisterClassExW(&raw const wc);

        let dpi = GetDpiForSystem().max(96);
        let scale = |v: f32| (v * dpi as f32 / 96.0).round() as i32;
        // WS_CLIPCHILDREN: el BitBlt de `on_paint` no pinta encima de los controles (que
        // despues se volvian a pintar: parpadeo).
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut work).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let work_w = (work.right - work.left).max(1);
        let work_h = (work.bottom - work.top).max(1);
        // Tamano logico deseado, recortado al area de trabajo (en unidades de 96 ppp).
        let logical_w = (work_w as f32 * 96.0 / dpi as f32) as i32;
        let logical_h = (work_h as f32 * 96.0 / dpi as f32) as i32;
        let req_w = 1140.min(logical_w - 40).max(720);
        // Sin minimo por encima del area de trabajo: con 1366×768 al 150 % (480 logicos)
        // la ventana no cabria; las Opciones se desplazan si no caben.
        let req_h = 760.min(logical_h - 40).max(360.min(logical_h));
        let mut wr = RECT {
            left: 0,
            top: 0,
            right: scale(req_w as f32),
            bottom: scale(req_h as f32),
        };
        let _ = AdjustWindowRectExForDpi(&raw mut wr, style, false, WINDOW_EX_STYLE(0), dpi);
        let ww = wr.right - wr.left;
        let wh = wr.bottom - wr.top;
        let x = work.left + ((work_w - ww) / 2).max(0);
        let y = work.top + ((work_h - wh) / 2).max(0);

        let title = HSTRING::from(tf!("{APP_TITLE} — Gestor de Windows Update"));
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR::from_raw(cls.as_ptr()),
            &title,
            style,
            x,
            y,
            ww,
            wh,
            None,
            None,
            Some(hinst),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                msgbox(
                    None,
                    &tf!("No se pudo crear la ventana: {e}"),
                    "ferreupd",
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
        };

        let initial_view = match elevated
            .as_ref()
            .map(|r| r.action.to_lowercase())
            .as_deref()
        {
            Some("uninstall") => View::Installed,
            Some("unhide") => View::Hidden,
            // Habilitar Windows Update para buscar (enable_wuauserv_for_search): la
            // instancia elevada aplica el ajuste y busca, como se prometio.
            Some("setting")
                if elevated
                    .as_ref()
                    .is_some_and(|r| r.items.iter().any(|t| t == "wuauserv=1")) =>
            {
                View::Pending
            }
            Some("setting") => View::Options,
            _ => View::Pending,
        };

        // El DPI del monitor donde ha quedado la ventana (el del sistema solo sirve para
        // calcular el tamano inicial; puede no coincidir si se cambio la escala tras iniciar
        // sesion).
        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
        let app = Box::new(App::new(hwnd, hinst, dpi, icon_sm, initial_view, start));
        let ptr = Box::into_raw(app);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        // Una instancia normal que se abre con esta elevada ya en marcha le pide que se
        // muestre (WM_APP_SHOW, sin datos); Windows bloquea por defecto los mensajes de
        // un proceso sin elevar a uno elevado.
        // Tambien «TaskbarCreated», que el Explorador (sin elevar) envia al reiniciarse: sin
        // el, una instancia elevada en la bandeja perderia el icono y no se podria abrir.
        for m in [WM_APP_SHOW, taskbar_created_msg()] {
            let _ = windows::Win32::UI::WindowsAndMessaging::ChangeWindowMessageFilterEx(
                hwnd,
                m,
                windows::Win32::UI::WindowsAndMessaging::MSGFLT_ALLOW,
                None,
            );
        }
        let app = &mut *ptr;
        app.h_mutex = mutex_h.take();
        app.init();
        app.layout();
        if !(app.tray_visible
            && app.start_tray
            && app.pending_elev.is_none()
            && app.pending_setting.is_none())
        {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = UpdateWindow(hwnd);
        // Los ajustes de la instancia elevada, antes de arrancar el agente: al abrir su
        // sesion, el cliente de Windows Update vuelve a habilitar wuauserv si lo encuentra
        // deshabilitado, y `wuauserv=0` quedaba deshecho al momento.
        app.apply_pending_setting();
        app.agent = Some(agent::spawn(hwnd.0 as isize));
        if app.tray_visible {
            app.tray_add();
            if !app.tray_added
                && !windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool()
            {
                // Sin icono (Explorer aun no esta) no se puede dejar la ventana oculta;
                // TaskbarCreated lo anadira cuando Explorer arranque.
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }
        app.refresh_cab_status();
        let _ = SetTimer(Some(hwnd), TIMER_AUTO, 60_000, None);
        app.start_for_current();

        let h_accel = app.h_accel;
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&raw mut msg, None, 0, 0);
            if r.0 <= 0 {
                break;
            }
            // Ctrl+C dentro de un cuadro de texto es copiar su texto, no las filas de la lista.
            let edit_copy = msg.message == windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN
                && msg.wParam.0 == b'C' as usize
                && focus_is_edit();
            if !edit_copy
                && !h_accel.0.is_null()
                && TranslateAcceleratorW(hwnd, h_accel, &raw const msg) != 0
            {
                continue;
            }
            // Tab / Mayus+Tab pasan el foco al siguiente control (los que tienen
            // WS_TABSTOP). Sin IsDialogMessage: Intro y Esc no deben convertirse en
            // ordenes de la ventana.
            // Si el foco esta en la propia ventana (al volver a ella sin control que lo
            // tuviera, o tras desactivarse el control que lo tenia), Tab va al primero.
            let in_window = msg.hwnd == hwnd;
            if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN
                && msg.wParam.0 == VK_TAB.0 as usize
                && (in_window
                    || windows::Win32::UI::WindowsAndMessaging::IsChild(hwnd, msg.hwnd).as_bool())
            {
                let back = GetKeyState(i32::from(VK_SHIFT.0)) < 0;
                // En Opciones, que el siguiente control no este oculto por quedar fuera.
                SendMessageW(hwnd, WM_APP_OPT_TAB, Some(WPARAM(usize::from(back))), None);
                let from = if in_window { None } else { Some(msg.hwnd) };
                if let Ok(next) =
                    windows::Win32::UI::WindowsAndMessaging::GetNextDlgTabItem(hwnd, from, back)
                    && !next.0.is_null()
                {
                    let _ = SetFocus(Some(next));
                    continue;
                }
            }
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
        let onclose = app.onclose.clone();
        let no_uac = start.no_uac;
        let restart = app.restart_after;
        drop(Box::from_raw(ptr));
        // La ventana ya no existe (ni el icono de la bandeja, que usaba el pequeno).
        let _ = windows::Win32::UI::WindowsAndMessaging::UnregisterClassW(
            PCWSTR::from_raw(cls.as_ptr()),
            Some(hinst),
        );
        for i in [icon, icon_sm] {
            if !i.0.is_null() {
                let _ = DestroyIcon(i);
            }
        }
        if restart {
            // Se suelta la instancia unica antes de abrir la nueva.
            if let Some(h) = mutex_h.take() {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
            if let Some(exe) = restart_exe() {
                let _ = std::process::Command::new(exe)
                    .args(start.restart_args())
                    .spawn();
            }
            return;
        }
        if let Some(cmd) = onclose
            && !no_uac
        {
            let _ = cmd_c(&cmd).creation_flags(0x0800_0000).status();
        }
    }
}

pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut App;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *ptr };
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        windows::Win32::UI::WindowsAndMessaging::WM_ACTIVATE => {
            if keep_focus_on_activate(hwnd, wparam) {
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_PAINT => {
            app.on_paint();
            LRESULT(0)
        }
        WM_SIZE => {
            if wparam.0 != 1 {
                app.on_resize();
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_MOUSEWHEEL if app.view == View::Options => {
            let delta = i32::from((wparam.0 >> 16) as u16 as i16);
            app.scroll_options(-delta * app.px(40) / 120);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi = lparam.0 as *mut MINMAXINFO;
            if !mmi.is_null() {
                let s = app.dpi as f32 / 96.0;
                let (mut w, mut h) = ((1040.0 * s) as i32, (672.0 * s) as i32);
                // Nunca mas grande que el area de trabajo del monitor: con 1366×768 al 125 %
                // el minimo pasaria del alto de la pantalla y la parte de abajo quedaria fuera.
                if let Some((aw, ah)) = work_area_size(hwnd) {
                    w = w.min(aw);
                    h = h.min(ah);
                }
                unsafe {
                    (*mmi).ptMinTrackSize.x = w;
                    (*mmi).ptMinTrackSize.y = h;
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = lparam.0 as *const RECT;
            app.set_dpi(new_dpi);
            if !suggested.is_null() {
                let r = unsafe { *suggested };
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            app.layout();
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_COMMAND => {
            app.on_command(wparam, lparam);
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let dis = lparam.0 as *const DRAWITEMSTRUCT;
            if !dis.is_null() {
                app.on_draw_item(unsafe { &*dis });
            }
            LRESULT(1)
        }
        WM_NOTIFY => app.on_notify(lparam),
        // Colores de los controles segun el tema. Los cuadros de texto de solo lectura
        // (diagnostico, registro) piden WM_CTLCOLORSTATIC; las casillas tambien, aunque
        // con su tema no usan el color del texto (en oscuro las pinta theme.rs).
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let ctl = HWND(lparam.0 as *mut c_void);
            let field = msg != WM_CTLCOLORSTATIC && msg != WM_CTLCOLORBTN
                || ctl == app.h_edit_diag
                || ctl == app.h_edit_log;
            let (color, brush) = if field {
                (theme::pal().field, app.field_brush)
            } else {
                (col_white(), app.bg_brush)
            };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::SetBkColor(hdc, color);
                let _ = SetTextColor(hdc, col_text());
            }
            LRESULT(brush.0 as isize)
        }
        // Las esquinas de los botones con tema piden el fondo de la ventana.
        WM_PRINTCLIENT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &raw mut rc) };
            fill_rect(hdc, &rc, col_white());
            LRESULT(0)
        }
        // Cambio de modo claro/oscuro en Windows: solo importa con el tema automatico.
        WM_SETTINGCHANGE => {
            let p = lparam.0 as *const u16;
            if !p.is_null()
                && app.theme_mode == theme::Mode::Auto
                && unsafe { PCWSTR::from_raw(p).to_string() }
                    .is_ok_and(|s| s == "ImmersiveColorSet")
                && theme::system_dark() != theme::is_dark()
            {
                app.apply_theme();
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // Sin la clave del proceso, `lparam` no es un puntero nuestro: se descarta.
        WM_APP_RESULT | agent::WM_APP_AGENT | agent::WM_APP_PROGRESS
            if wparam.0 != agent::msg_key() || lparam.0 == 0 =>
        {
            LRESULT(0)
        }
        WM_APP_RESULT => {
            let boxed = unsafe { Box::from_raw(lparam.0 as *mut JobResult) };
            app.on_job_done(*boxed);
            LRESULT(0)
        }
        agent::WM_APP_AGENT => {
            let boxed = unsafe { Box::from_raw(lparam.0 as *mut AgentEvent) };
            app.on_agent_event(*boxed);
            LRESULT(0)
        }
        agent::WM_APP_PROGRESS => {
            let msg = unsafe { Box::from_raw(lparam.0 as *mut ProgressMsg) };
            app.on_progress(&msg);
            LRESULT(0)
        }
        WM_APP_TRAY => {
            app.on_tray(wparam.0 as u32, lparam.0 as u32);
            LRESULT(0)
        }
        WM_APP_OPT_TAB => {
            app.opt_tab(wparam.0 != 0);
            LRESULT(0)
        }
        WM_APP_SHOW => {
            app.show_from_tray();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_AUTO {
                app.on_timer();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = i32::from((lparam.0 & 0xFFFF) as i16);
            let y = i32::from(((lparam.0 >> 16) & 0xFFFF) as i16);
            app.on_main_click(x, y);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            // Llega aqui (desde DefWindowProc del control) con el control bajo el raton.
            let mut over = HWND(wparam.0 as *mut c_void);
            if over == hwnd {
                // Un control deshabilitado no recibe el raton: el mensaje llega a nombre de
                // la ventana. Se busca la opcion que hay debajo para mostrar su ayuda igual.
                let mut pt = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&raw mut pt);
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &raw mut pt);
                    over = windows::Win32::UI::WindowsAndMessaging::ChildWindowFromPointEx(
                        hwnd,
                        pt,
                        windows::Win32::UI::WindowsAndMessaging::CWP_SKIPINVISIBLE,
                    );
                }
            }
            app.hover_option(over);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // Apagado o cierre de sesion con una operacion de Windows Update a medias: se pide
        // a Windows que espere, con el motivo (el usuario puede forzarlo igualmente).
        WM_QUERYENDSESSION if app.is_busy() && !app.busy_read_only => {
            let why = HSTRING::from(t!("ferreupd está instalando o descargando actualizaciones"));
            unsafe {
                let _ = windows::Win32::System::Shutdown::ShutdownBlockReasonCreate(hwnd, &why);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if app.is_busy() && !app.busy_read_only {
                // Cierre rechazado: no queda pendiente ni el reinicio por idioma ni la
                // salida, que si no se harian solos al siguiente cierre.
                app.restart_after = false;
                app.quitting = false;
                msgbox(
                    Some(hwnd),
                    t!("Hay una operación en curso. Espera a que termine antes de cerrar."),
                    "ferreupd",
                    MB_OK | MB_ICONINFORMATION,
                );
            } else if app.tray_visible && !app.quitting {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            } else {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // Los controles hijos aun existen: se destruyen despues que la ventana padre.
            app.save_column_widths();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        m if m != 0 && m == taskbar_created_msg() => {
            // Explorer se ha reiniciado: el icono de la bandeja ha desaparecido.
            if app.tray_wanted {
                app.tray_added = false;
                app.tray_visible = true;
                app.tray_add();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
