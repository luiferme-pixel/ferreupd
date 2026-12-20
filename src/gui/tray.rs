//! Bandeja del sistema, temporizador y clics en el enlace de soporte (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn tray_base(&self) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = windows::Win32::UI::Shell::NOTIFY_ICON_DATA_FLAGS(
            NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0,
        );
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = self.icon;
        put_wide(
            &mut nid.szTip,
            &tf!("{APP_TITLE} — Gestor de Windows Update"),
        );
        nid
    }

    pub(super) fn tray_add(&mut self) {
        if self.tray_added {
            return;
        }
        let nid = self.tray_base();
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &raw const nid).as_bool() };
        self.tray_added = ok;
        if ok {
            self.log_line(t!("Icono en la bandeja del sistema activado"));
        } else {
            self.tray_visible = false;
        }
    }

    pub(super) fn tray_remove(&mut self) {
        if !self.tray_added {
            return;
        }
        let nid = self.tray_base();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &raw const nid);
        }
        self.tray_added = false;
    }

    pub(super) fn tray_balloon(&self, title: &str, text: &str, warning: bool) {
        if !self.tray_added {
            return;
        }
        let mut nid = self.tray_base();
        nid.uFlags = NIF_INFO;
        put_wide(&mut nid.szInfoTitle, title);
        put_wide(&mut nid.szInfo, text);
        nid.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &raw const nid);
        }
    }

    pub(super) fn maybe_balloon_pending(&mut self, n: usize) {
        if self
            .pending_notified
            .is_some_and(|t| t.elapsed() < Duration::from_secs(4 * 3600))
        {
            return;
        }
        self.pending_notified = Some(Instant::now());
        self.tray_balloon(
            t!("Actualizaciones pendientes"),
            &tf!(
                "ferreupd ha encontrado {}.",
                count_label(
                    n,
                    t!("actualización pendiente"),
                    t!("actualizaciones pendientes")
                )
            ),
            false,
        );
    }

    pub(super) fn show_from_tray(&mut self) {
        unsafe {
            // Como estaba (maximizada tambien); solo si estaba minimizada se restaura.
            let cmd = if windows::Win32::UI::WindowsAndMessaging::IsIconic(self.hwnd).as_bool() {
                windows::Win32::UI::WindowsAndMessaging::SW_RESTORE
            } else {
                SW_SHOW
            };
            let _ = ShowWindow(self.hwnd, cmd);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub(super) fn on_tray(&mut self, _wparam: u32, event: u32) {
        let ev = event & 0xFFFF;
        if ev == WM_LBUTTONDBLCLK || ev == WM_LBUTTONUP {
            self.show_from_tray();
        } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
            self.tray_menu();
        }
    }

    pub(super) fn tray_menu(&mut self) {
        unsafe {
            // Con un dialogo abierto (la ventana esta desactivada mientras tanto) no se
            // ofrece el menu: «Salir» destruiria la ventana debajo del dialogo, y el codigo
            // que lo abrio seguiria despues con ella ya cerrada. Se trae delante.
            if !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(self.hwnd).as_bool() {
                self.show_from_tray();
                let popup = windows::Win32::UI::WindowsAndMessaging::GetLastActivePopup(self.hwnd);
                if !popup.0.is_null() && popup != self.hwnd {
                    let _ = SetForegroundWindow(popup);
                }
                return;
            }
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let m_show = HSTRING::from(t!("Mostrar"));
            let m_upd = HSTRING::from(t!("Buscar ahora"));
            let m_quit = HSTRING::from(t!("Salir"));
            let flags = windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(0);
            let _ = AppendMenuW(menu, flags, 901, &m_show);
            let _ = AppendMenuW(menu, flags, 902, &m_upd);
            let _ = AppendMenuW(menu, flags, 903, &m_quit);
            let mut pt = POINT::default();
            let _ = GetCursorPos(&raw mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            match cmd.0 {
                901 => self.show_from_tray(),
                902 => {
                    // «Actualizar ahora» busca actualizaciones, este en la vista que este.
                    self.show_from_tray();
                    if !self.is_busy() {
                        if !matches!(self.view, View::Pending | View::Installed | View::Hidden) {
                            self.switch_view(View::Pending);
                        }
                        self.start_search_all(false);
                    }
                }
                903 => {
                    if self.is_busy() {
                        // Como al cerrar la ventana: no se interrumpe una instalacion a medias.
                        self.show_from_tray();
                        msgbox(
                            Some(self.hwnd),
                            t!("Hay una operación en curso. Espera a que termine antes de salir."),
                            "ferreupd",
                            MB_OK | MB_ICONINFORMATION,
                        );
                    } else {
                        self.quitting = true;
                        let _ = DestroyWindow(self.hwnd);
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn on_timer(&mut self) {
        if self.is_busy() || !self.tray_visible || self.auto_check <= 0 {
            return;
        }
        if self.auto_retry_after.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let now = chrono::Local::now().naive_local();
        let days: i64 = match self.auto_check {
            1 => 1,
            2 => 7,
            3 => 30,
            _ => 0,
        };
        if days == 0 {
            return;
        }
        let due = match self.last_check {
            Some(last) => (now - last).num_seconds() >= days * 86400,
            None => true,
        };
        if !due {
            return;
        }
        let overdue_extra = match self.last_check {
            Some(last) => (now - last).num_seconds() > (days + 3) * 86400,
            None => false,
        };
        let idle_ok = idle_seconds() >= (self.idle_delay.max(1) as u64) * 60;
        if idle_ok {
            self.log_line(t!("Búsqueda automática programada iniciada"));
            self.start_search_all(true);
        } else if overdue_extra
            && self
                .overdue_notified
                .is_none_or(|t| t.elapsed() > Duration::from_secs(12 * 3600))
        {
            self.overdue_notified = Some(Instant::now());
            self.tray_balloon(
                t!("Búsqueda automática pendiente"),
                t!(
                    "El equipo no ha estado inactivo el tiempo configurado; la búsqueda de actualizaciones sigue pendiente."),
                true,
            );
        }
    }

    pub(super) fn on_main_click(&mut self, x: i32, y: i32) {
        if self.view.mode().is_some()
            && !self.support_url.is_empty()
            && x >= self.support_rect.left
            && x < self.support_rect.right
            && y >= self.support_rect.top
            && y < self.support_rect.bottom
        {
            let url = self.support_url.clone();
            self.open_link(&url);
        }
    }

    /// Abre un enlace; si no se ha podido, lo copia al portapapeles y lo dice en la barra
    /// de estado. Desde la ventana de administrador el navegador se abre a traves del
    /// Explorador, sin elevar (no se abre elevado).
    pub(super) fn open_link(&mut self, url: &str) {
        if !open_url(url) && is_web_url(url) && set_clipboard(self.hwnd, url) {
            self.set_status(if crate::trust::is_elevated() {
                tf!(
                    "No se pudo abrir el navegador sin permisos de administrador; dirección copiada: {url}"
                )
            } else {
                tf!("No se pudo abrir el navegador; dirección copiada: {url}")
            });
        }
    }

    pub(super) fn on_column_click_updates(&mut self, col: i32) {
        if !(0..=5).contains(&col) {
            return;
        }
        if self.sort_col == col {
            self.sort_desc = !self.sort_desc;
        } else {
            self.sort_col = col;
            self.sort_desc = false;
        }
        let names: [&str; 6] = [
            t!("Actualización"),
            t!("Categoría"),
            "KB",
            t!("Fecha"),
            t!("Tamaño"),
            t!("Estado"),
        ];
        let dir = if self.sort_desc {
            t!("descendente")
        } else {
            t!("ascendente")
        };
        self.log_line(&tf!("Lista ordenada por {} ({dir})", names[col as usize]));
        self.rebuild_update_list();
        set_sort_arrow(self.h_list_updates, self.sort_col, self.sort_desc, 6);
    }

    pub(super) fn on_column_click_history(&mut self, col: i32) {
        if !(0..=4).contains(&col) {
            return;
        }
        if self.hist_sort_col == col {
            self.hist_sort_desc = !self.hist_sort_desc;
        } else {
            self.hist_sort_col = col;
            self.hist_sort_desc = false;
        }
        self.rebuild_history_list();
        set_sort_arrow(
            self.h_list_history,
            self.hist_sort_col,
            self.hist_sort_desc,
            5,
        );
    }
}
