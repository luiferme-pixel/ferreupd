//! Eventos (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn on_command(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let id = (wparam.0 & 0xFFFF) as i32;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
        if lparam.0 == 0 {
            match id {
                ACC_REFRESH => self.action_refresh(),
                // Solo si el filtro se ve (vistas con lista de actualizaciones): en las demas
                // el foco se iria a un control oculto y el teclado dejaria de responder.
                ACC_FILTER => unsafe {
                    if windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.h_edit_filter)
                        .as_bool()
                    {
                        let _ = SetFocus(Some(self.h_edit_filter));
                    }
                },
                ACC_COPY => self.action_copy_rows(),
                _ => {}
            }
            return;
        }
        match id {
            ID_NAV_PENDING if code == BN_CLICKED => self.switch_view(View::Pending),
            ID_NAV_INSTALLED if code == BN_CLICKED => self.switch_view(View::Installed),
            ID_NAV_HIDDEN if code == BN_CLICKED => self.switch_view(View::Hidden),
            ID_NAV_HISTORY if code == BN_CLICKED => self.switch_view(View::History),
            ID_NAV_DIAG if code == BN_CLICKED => self.switch_view(View::Diag),
            ID_NAV_BLACKLIST if code == BN_CLICKED => self.switch_view(View::Blacklist),
            ID_NAV_OPTIONS if code == BN_CLICKED => self.switch_view(View::Options),
            ID_NAV_TOOLS if code == BN_CLICKED => self.switch_view(View::Tools),
            ID_BTN_SEARCH if code == BN_CLICKED => self.action_refresh(),
            ID_BTN_DOWNLOAD if code == BN_CLICKED => self.action_download(),
            ID_BTN_INSTALL if code == BN_CLICKED => self.action_install(),
            ID_BTN_UNINSTALL if code == BN_CLICKED => self.action_uninstall(),
            ID_BTN_HIDE if code == BN_CLICKED => self.action_hide_toggle(),
            ID_BTN_LINKS if code == BN_CLICKED => self.action_links(),
            ID_BTN_CANCEL if code == BN_CLICKED => self.action_cancel(),
            ID_CHK_ALL if code == BN_CLICKED => self.on_select_all(),
            ID_EDIT_FILTER if code == EN_CHANGE => self.on_filter_changed(),
            ID_BTN_HIST_REFRESH if code == BN_CLICKED => {
                if self.view == View::History {
                    self.start_history();
                }
            }
            ID_BTN_DIAG if code == BN_CLICKED => self.start_diag(),
            ID_BTN_KB_ADD if code == BN_CLICKED => self.action_kb_add(),
            ID_BTN_KB_DEL if code == BN_CLICKED => self.action_kb_del(),
            // Con una operacion en marcha no se cambia la configuracion (quitar Microsoft
            // Update en plena busqueda, pasar a modo manual antes de «Reintentar», parar
            // el servicio...): se deshace el cambio en la pantalla y se avisa.
            ID_CHK_OFFLINE | ID_CHK_CABDL | ID_CHK_MANUAL | ID_CHK_SUPERSEDED | ID_CHK_MSUPD
            | ID_CHK_DRIVERS | ID_CHK_STORE | ID_CHK_HIDEWU | ID_CHK_NOUAC | ID_CHK_DISABLEAU
            | ID_CHK_BLOCKMS | ID_RAD_AU_DEFAULT | ID_RAD_AU_DISABLE | ID_RAD_AU_NOTIFY
            | ID_RAD_AU_DOWNLOAD | ID_RAD_AU_SCHED | ID_BTN_WUAUSERV
                if self.is_busy() && code == BN_CLICKED =>
            {
                self.refuse_option_while_busy();
            }
            ID_CMB_DAY | ID_CMB_TIME | ID_CMB_SOURCE | ID_CMB_LANG
                if self.is_busy() && code == CBN_SELCHANGE =>
            {
                self.refuse_option_while_busy();
            }
            ID_BTN_CABDL if code == BN_CLICKED => self.action_download_cab(),
            ID_BTN_WUAUSERV if code == BN_CLICKED => self.action_wuauserv(),
            ID_BTN_TOOLS_REFRESH if code == BN_CLICKED => {
                self.refresh_tools_view();
                self.layout();
                self.invalidate();
            }
            ID_BTN_ABOUT if code == BN_CLICKED => self.action_about(),
            ID_BTN_GITHUB if code == BN_CLICKED => self.open_link(env!("CARGO_PKG_REPOSITORY")),
            ID_BTN_PATREON if code == BN_CLICKED => {
                self.open_link("https://www.patreon.com/DavidXanatos");
            }
            ID_CHK_OFFLINE | ID_CHK_CABDL | ID_CHK_MANUAL | ID_CHK_SUPERSEDED | ID_CHK_GROUP
            | ID_CHK_AUTOSTART
                if code == BN_CLICKED =>
            {
                self.on_option_checkbox(id);
            }
            ID_CHK_MSUPD | ID_CHK_DRIVERS | ID_CHK_STORE | ID_CHK_HIDEWU | ID_CHK_NOUAC
            | ID_CHK_DISABLEAU | ID_CHK_BLOCKMS
                if code == BN_CLICKED =>
            {
                self.on_option_tweak(id);
            }
            ID_RAD_AU_DEFAULT | ID_RAD_AU_DISABLE | ID_RAD_AU_NOTIFY | ID_RAD_AU_DOWNLOAD
            | ID_RAD_AU_SCHED
                if code == BN_CLICKED =>
            {
                self.on_au_radio(id);
            }
            ID_CMB_DAY | ID_CMB_TIME if code == CBN_SELCHANGE => self.on_au_sched_combo(),
            ID_CMB_SOURCE if code == CBN_SELCHANGE => self.on_source_changed(),
            ID_CMB_LANG if code == CBN_SELCHANGE => self.on_lang_change(),
            ID_CMB_THEME if code == CBN_SELCHANGE => self.on_theme_change(),
            ID_CMB_KIND if code == CBN_SELCHANGE => {
                let i = send(self.h_cmb_kind, CB_GETCURSEL, 0, 0).0;
                self.kind_filter = usize::try_from(i).unwrap_or(0).min(kind_labels().len() - 1);
                self.on_filter_changed();
            }
            ID_CMB_AUTOCHECK if code == CBN_SELCHANGE => self.on_autocheck_changed(),
            _ if code == BN_CLICKED
                && (ID_BTN_TOOL_FIRST..ID_BTN_TOOL_FIRST + TOOL_SLOTS as i32).contains(&id) =>
            {
                self.run_tool((id - ID_BTN_TOOL_FIRST) as usize);
            }
            _ => {}
        }
    }

    pub(super) fn on_notify(&mut self, lparam: LPARAM) -> LRESULT {
        let hdr_ptr = lparam.0 as *const NMHDR;
        if hdr_ptr.is_null() {
            return LRESULT(0);
        }
        let hdr = unsafe { &*hdr_ptr };
        match hdr.code {
            NM_CUSTOMDRAW => {
                if hdr.idFrom == ID_LIST_UPDATES as usize {
                    return self.custom_draw_updates(lparam);
                }
                if hdr.idFrom == ID_LIST_HISTORY as usize {
                    return self.custom_draw_history(lparam);
                }
                if hdr.idFrom == ID_LIST_BLACK as usize {
                    return self.custom_draw_blacklist(lparam);
                }
            }
            LVN_ITEMCHANGED if hdr.idFrom == ID_LIST_BLACK as usize => {
                self.update_enabled();
            }
            LVN_ITEMCHANGED if hdr.idFrom == ID_LIST_UPDATES as usize && !self.suppress_check => {
                let nmlv = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
                if (nmlv.uChanged.0 & LVIF_STATE.0) != 0 {
                    let old_img = (nmlv.uOldState & LVIS_STATEIMAGEMASK.0) >> 12;
                    let new_img = (nmlv.uNewState & LVIS_STATEIMAGEMASK.0) >> 12;
                    if old_img != new_img && new_img > 0 {
                        let row = nmlv.iItem;
                        if row >= 0
                            && let Some(&idx) = self.visible.get(row as usize)
                            && let Some(c) = self.checked.get_mut(idx)
                        {
                            *c = new_img == 2;
                        }
                        self.refresh_check_all_state();
                    }
                    self.update_enabled();
                    let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
                }
            }
            LVN_COLUMNCLICK => {
                let nmlv = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
                if hdr.idFrom == ID_LIST_UPDATES as usize {
                    self.on_column_click_updates(nmlv.iSubItem);
                } else if hdr.idFrom == ID_LIST_HISTORY as usize {
                    self.on_column_click_history(nmlv.iSubItem);
                }
            }
            _ => {}
        }
        LRESULT(0)
    }

    pub(super) fn custom_draw_updates(&mut self, lparam: LPARAM) -> LRESULT {
        let cd = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
        let stage = cd.nmcd.dwDrawStage.0;
        // Titulos de grupo (Agrupar por categoria): en oscuro, el tema los pinta en azul
        // oscuro sobre fondo oscuro; tras pintarlos se vuelve a escribir el texto en claro
        // (la linea y la flecha de plegar se quedan como estan).
        if cd.dwItemType == LVCDI_GROUP {
            if !theme::is_dark() {
                return LRESULT(CDRF_DODEFAULT as isize);
            }
            if stage & CDDS_POSTPAINT.0 == 0 {
                return LRESULT(CDRF_NOTIFYPOSTPAINT as isize);
            }
            let gid = cd.nmcd.dwItemSpec;
            if let Some(hdr) = gid.checked_sub(1).and_then(|i| self.group_headers.get(i)) {
                let text: Vec<u16> = hdr.iter().copied().take_while(|&c| c != 0).collect();
                let rc = cd.rcText;
                let text = String::from_utf16_lossy(&text);
                // Solo la zona del texto, con el mismo margen que deja el tema: la flecha
                // de plegar (a la derecha) no se toca.
                let pad = self.px(9);
                let (tw, _) = measure_text(cd.nmcd.hdc, self.fonts.ui, &text);
                let area = RECT {
                    right: (rc.left + pad + tw + self.px(6)).min(rc.right),
                    ..rc
                };
                if area.right > area.left {
                    fill_rect(cd.nmcd.hdc, &area, theme::pal().field);
                    let mut tr = RECT {
                        left: rc.left + pad,
                        ..area
                    };
                    draw_text_font(
                        cd.nmcd.hdc,
                        self.fonts.ui,
                        col_accent(),
                        &text,
                        &mut tr,
                        DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
                    );
                }
            }
            return LRESULT(CDRF_DODEFAULT as isize);
        }
        if stage == CDDS_PREPAINT.0 {
            let count = send(self.h_list_updates, LVM_GETITEMCOUNT, 0, 0).0;
            if count == 0 {
                unsafe {
                    let rc = cd.nmcd.rc;
                    fill_rect(cd.nmcd.hdc, &rc, theme::pal().field);
                    let old = SelectObject(cd.nmcd.hdc, HGDIOBJ(self.fonts.ui.0));
                    SetBkMode(cd.nmcd.hdc, TRANSPARENT);
                    SetTextColor(cd.nmcd.hdc, col_muted());
                    let mut measure = rc;
                    measure.left += self.px(20);
                    measure.right -= self.px(20);
                    let mut w: Vec<u16> = self.empty_msg.encode_utf16().collect();
                    if !w.is_empty() {
                        DrawTextW(
                            cd.nmcd.hdc,
                            &mut w,
                            &raw mut measure,
                            DRAW_TEXT_FORMAT(
                                DT_CALCRECT.0 | DT_CENTER.0 | DT_WORDBREAK.0 | DT_NOPREFIX.0,
                            ),
                        );
                    }
                    let th = measure.bottom - measure.top;
                    let mut draw = RECT {
                        left: rc.left + self.px(20),
                        top: rc.top + ((rc.bottom - rc.top - th) / 2).max(0),
                        right: rc.right - self.px(20),
                        bottom: rc.bottom,
                    };
                    if !w.is_empty() {
                        DrawTextW(
                            cd.nmcd.hdc,
                            &mut w,
                            &raw mut draw,
                            DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_WORDBREAK.0 | DT_NOPREFIX.0),
                        );
                    }
                    SelectObject(cd.nmcd.hdc, old);
                }
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
            return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
        }
        if stage == CDDS_ITEMPREPAINT.0 {
            return LRESULT(CDRF_NOTIFYSUBITEMDRAW as isize);
        }
        if (stage & CDDS_SUBITEM.0) != 0 {
            cd.clrText = col_text();
            let row = cd.nmcd.dwItemSpec as i32;
            if row >= 0
                && let Some(&idx) = self.visible.get(row as usize)
            {
                if cd.iSubItem == 5
                    && let Some(color) = self.estado_color(idx)
                {
                    cd.clrText = color;
                } else if cd.iSubItem == 0 && self.updates.get(idx).is_some_and(|u| u.hidden) {
                    cd.clrText = col_muted();
                }
            }
            return LRESULT(CDRF_DODEFAULT as isize);
        }
        LRESULT(CDRF_DODEFAULT as isize)
    }

    pub(super) fn custom_draw_history(&mut self, lparam: LPARAM) -> LRESULT {
        let cd = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
        let stage = cd.nmcd.dwDrawStage.0;
        if stage == CDDS_PREPAINT.0 {
            let count = send(self.h_list_history, LVM_GETITEMCOUNT, 0, 0).0;
            if count == 0 {
                unsafe {
                    let rc = cd.nmcd.rc;
                    fill_rect(cd.nmcd.hdc, &rc, theme::pal().field);
                    let old = SelectObject(cd.nmcd.hdc, HGDIOBJ(self.fonts.ui.0));
                    SetBkMode(cd.nmcd.hdc, TRANSPARENT);
                    SetTextColor(cd.nmcd.hdc, col_muted());
                    let mut w: Vec<u16> = self.history_msg.encode_utf16().collect();
                    let mut draw = RECT {
                        left: rc.left + self.px(20),
                        top: rc.top + (rc.bottom - rc.top) / 2 - self.px(10),
                        right: rc.right - self.px(20),
                        bottom: rc.bottom,
                    };
                    if !w.is_empty() {
                        DrawTextW(
                            cd.nmcd.hdc,
                            &mut w,
                            &raw mut draw,
                            DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_WORDBREAK.0 | DT_NOPREFIX.0),
                        );
                    }
                    SelectObject(cd.nmcd.hdc, old);
                }
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
            return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
        }
        if stage == CDDS_ITEMPREPAINT.0 {
            return LRESULT(CDRF_NOTIFYSUBITEMDRAW as isize);
        }
        if (stage & CDDS_SUBITEM.0) != 0 {
            cd.clrText = col_text();
            if cd.iSubItem == 2 {
                let row = cd.nmcd.dwItemSpec;
                if let Some(h) = self.history.get(row) {
                    cd.clrText = if h.result == OpResult::Succeeded {
                        col_green()
                    } else if h.result == OpResult::Failed {
                        col_red()
                    } else {
                        col_text()
                    };
                }
            }
            return LRESULT(CDRF_DODEFAULT as isize);
        }
        LRESULT(CDRF_DODEFAULT as isize)
    }

    pub(super) fn custom_draw_blacklist(&mut self, lparam: LPARAM) -> LRESULT {
        let cd = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
        let stage = cd.nmcd.dwDrawStage.0;
        if stage == CDDS_PREPAINT.0 {
            let count = send(self.h_list_black, LVM_GETITEMCOUNT, 0, 0).0;
            if count == 0 {
                unsafe {
                    let rc = cd.nmcd.rc;
                    fill_rect(cd.nmcd.hdc, &rc, theme::pal().field);
                    let old = SelectObject(cd.nmcd.hdc, HGDIOBJ(self.fonts.ui.0));
                    SetBkMode(cd.nmcd.hdc, TRANSPARENT);
                    SetTextColor(cd.nmcd.hdc, col_muted());
                    let msg = t!(
                        "No hay KB en la lista negra.\nAñade una KB arriba (por ejemplo 5143579)."
                    );
                    let mut w: Vec<u16> = msg.encode_utf16().collect();
                    let mut draw = RECT {
                        left: rc.left + self.px(20),
                        top: rc.top + (rc.bottom - rc.top) / 2 - self.px(18),
                        right: rc.right - self.px(20),
                        bottom: rc.bottom,
                    };
                    DrawTextW(
                        cd.nmcd.hdc,
                        &mut w,
                        &raw mut draw,
                        DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_WORDBREAK.0 | DT_NOPREFIX.0),
                    );
                    SelectObject(cd.nmcd.hdc, old);
                }
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
            return LRESULT(CDRF_DODEFAULT as isize);
        }
        LRESULT(CDRF_DODEFAULT as isize)
    }

    pub(super) fn on_filter_changed(&mut self) {
        self.filter = get_text(self.h_edit_filter);
        if self.view.mode().is_some() {
            self.rebuild_update_list();
            let total = self.updates.len();
            let shown = self.visible.len();
            let mut what = Vec::new();
            if self.kind_filter != 0 {
                what.push(kind_labels()[self.kind_filter].to_string());
            }
            if !self.filter.trim().is_empty() {
                what.push(tf!("«{}»", self.filter.trim()));
            }
            if total > 0 && !what.is_empty() {
                self.set_status(tf!(
                    "Mostrando {shown} de {total} actualizaciones (filtro: {})",
                    what.join(" + ")
                ));
            } else if total > 0 {
                self.set_status(tf!("{total} actualizaciones."));
            }
        }
    }

    pub(super) fn on_select_all(&mut self) {
        if self.view.mode().is_none() || self.is_busy() {
            return;
        }
        let checked = send(self.h_chk_all, BM_GETCHECK, 0, 0).0 != 0;
        self.suppress_check = true;
        let vis = self.visible.clone();
        for &idx in &vis {
            if let Some(c) = self.checked.get_mut(idx) {
                *c = checked;
            }
        }
        for row in 0..vis.len() {
            self.set_check_row(row as i32, checked);
        }
        self.suppress_check = false;
        self.update_enabled();
    }

    pub(super) fn set_check_row(&self, row: i32, chk: bool) {
        unsafe {
            let mut it: LVITEMW = std::mem::zeroed();
            it.stateMask = LVIS_STATEIMAGEMASK;
            it.state = LIST_VIEW_ITEM_STATE_FLAGS(if chk { 2u32 << 12 } else { 1u32 << 12 });
            send(
                self.h_list_updates,
                LVM_SETITEMSTATE,
                row as usize,
                &raw const it as isize,
            );
        }
    }

    pub(super) fn refresh_check_all_state(&self) {
        let all = !self.visible.is_empty()
            && self
                .visible
                .iter()
                .all(|&i| self.checked.get(i).copied().unwrap_or(false));
        let state = usize::from(all);
        send(self.h_chk_all, BM_SETCHECK, state, 0);
    }

    /// Marcadas que se ven en la lista: las que esconde el filtro conservan la marca
    /// (vuelven a verse marcadas al quitarlo) pero no cuentan para ninguna accion.
    pub(super) fn visible_checked(&self) -> impl Iterator<Item = usize> + '_ {
        self.visible
            .iter()
            .copied()
            .filter(|&i| self.checked.get(i).copied().unwrap_or(false))
    }

    pub(super) fn has_selection(&self) -> bool {
        if self.visible_checked().next().is_some() {
            return true;
        }
        let row = send(
            self.h_list_updates,
            LVM_GETNEXTITEM,
            usize::MAX,
            LVNI_SELECTED as isize,
        )
        .0 as i32;
        row >= 0 && (row as usize) < self.visible.len()
    }

    pub(super) fn update_enabled(&self) {
        self.update_enabled_inner();
        rescue_focus(self.hwnd);
    }

    pub(super) fn update_enabled_inner(&self) {
        let busy = self.is_busy();
        let any = self.has_selection();
        for nav in self.h_nav {
            unsafe {
                let _ = EnableWindow(nav, !busy);
            }
        }
        let set = |h: HWND, en: bool| unsafe {
            let _ = EnableWindow(h, en);
        };
        set(self.h_btn_search, !busy);
        set(self.h_btn_cancel, busy);
        set(self.h_btn_links, !busy && any && self.view.mode().is_some());
        set(self.h_chk_all, !busy && self.view.mode().is_some());
        set(self.h_btn_hist, !busy);
        set(self.h_btn_diag, !busy);
        set(self.h_chk_diag_full, !busy);
        set(self.h_btn_kb_add, !busy);
        let black_sel = send(
            self.h_list_black,
            LVM_GETNEXTITEM,
            usize::MAX,
            LVNI_SELECTED as isize,
        )
        .0 >= 0;
        set(self.h_btn_kb_del, !busy && black_sel);
        match self.view.mode() {
            Some(0) => {
                set(self.h_btn_download, !busy && any);
                set(self.h_btn_install, !busy && any);
                set(self.h_btn_uninstall, false);
                set(self.h_btn_hide, !busy && any);
            }
            Some(1) => {
                set(self.h_btn_download, false);
                set(self.h_btn_install, false);
                set(self.h_btn_uninstall, !busy && any);
                set(self.h_btn_hide, false);
            }
            Some(2) => {
                set(self.h_btn_download, false);
                set(self.h_btn_install, false);
                set(self.h_btn_uninstall, false);
                set(self.h_btn_hide, !busy && any);
            }
            _ => {
                set(self.h_btn_download, false);
                set(self.h_btn_install, false);
                set(self.h_btn_uninstall, false);
                set(self.h_btn_hide, false);
            }
        }
    }

    pub(super) fn set_busy(&mut self, busy: bool) {
        // Escritura volatil, pareja de `is_busy`: la otra `&mut App` del wndproc reentrante
        // tiene que verla.
        unsafe { std::ptr::write_volatile(&raw mut self.busy, busy) };
        self.busy_read_only = false;
        if !busy {
            // Si se pidio retrasar el apagado de Windows durante la operacion, ya no hace falta.
            let _ =
                unsafe { windows::Win32::System::Shutdown::ShutdownBlockReasonDestroy(self.hwnd) };
        }
        if busy {
            self.progress_mode = 1;
            unsafe {
                let style = GetWindowLongPtrW(self.h_progress, GWL_STYLE) as u32;
                if (style & PBS_MARQUEE) == 0 {
                    SetWindowLongPtrW(self.h_progress, GWL_STYLE, (style | PBS_MARQUEE) as isize);
                    let _ = SetWindowPos(
                        self.h_progress,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
                    );
                }
                let _ = SendMessageW(
                    self.h_progress,
                    PBM_SETMARQUEE,
                    Some(WPARAM(1)),
                    Some(LPARAM(0)),
                );
                let _ = ShowWindow(self.h_progress, SW_SHOW);
            }
        } else {
            self.progress_mode = 0;
            unsafe {
                let _ = SendMessageW(
                    self.h_progress,
                    PBM_SETMARQUEE,
                    Some(WPARAM(0)),
                    Some(LPARAM(0)),
                );
                let _ = ShowWindow(self.h_progress, SW_HIDE);
            }
        }
        self.update_enabled();
        self.layout();
        self.invalidate();
    }

    pub(super) fn set_progress_marquee(&mut self) {
        if self.progress_mode == 1 {
            return;
        }
        self.progress_mode = 1;
        unsafe {
            let style = GetWindowLongPtrW(self.h_progress, GWL_STYLE) as u32;
            if (style & PBS_MARQUEE) == 0 {
                SetWindowLongPtrW(self.h_progress, GWL_STYLE, (style | PBS_MARQUEE) as isize);
                let _ = SetWindowPos(
                    self.h_progress,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
                );
            }
            let _ = SendMessageW(
                self.h_progress,
                PBM_SETMARQUEE,
                Some(WPARAM(1)),
                Some(LPARAM(0)),
            );
            let _ = ShowWindow(self.h_progress, SW_SHOW);
        }
    }

    pub(super) fn set_progress_determinate(&mut self, percent: i32) {
        if self.progress_mode != 2 {
            self.progress_mode = 2;
            unsafe {
                let style = GetWindowLongPtrW(self.h_progress, GWL_STYLE) as u32;
                if (style & PBS_MARQUEE) != 0 {
                    SetWindowLongPtrW(self.h_progress, GWL_STYLE, (style & !PBS_MARQUEE) as isize);
                    let _ = SetWindowPos(
                        self.h_progress,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
                    );
                }
                let _ = SendMessageW(
                    self.h_progress,
                    PBM_SETRANGE,
                    Some(WPARAM(0)),
                    Some(LPARAM(100 << 16)),
                );
                let _ = ShowWindow(self.h_progress, SW_SHOW);
            }
        }
        let p = percent.clamp(0, 100) as usize;
        unsafe {
            let _ = SendMessageW(
                self.h_progress,
                PBM_SETPOS,
                Some(WPARAM(p)),
                Some(LPARAM(0)),
            );
        }
    }

    pub(super) fn set_status(&mut self, s: String) {
        self.status = s;
        // Toda la ventana: muchas llamadas van tras cambiar contadores, cabecera o estado de
        // servicios, que tambien pinta `on_paint`. Con WS_CLIPCHILDREN y el doble bufer ya
        // no se repintan los controles hijos.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub(super) fn active_keys(&self) -> Vec<wu::UpdateKey> {
        let mut keys = Vec::new();
        let mut idxs: Vec<usize> = self.visible_checked().collect();
        idxs.sort_unstable();
        for i in idxs {
            if let Some(u) = self.updates.get(i) {
                keys.push(u.key());
            }
        }
        // Sin casillas marcadas: todas las filas resaltadas (como Ctrl+C), no solo la primera.
        if keys.is_empty() {
            let mut row = -1i32;
            loop {
                row = send(
                    self.h_list_updates,
                    LVM_GETNEXTITEM,
                    row as isize as usize,
                    LVNI_SELECTED as isize,
                )
                .0 as i32;
                if row < 0 {
                    break;
                }
                if let Some(&idx) = self.visible.get(row as usize)
                    && let Some(u) = self.updates.get(idx)
                {
                    keys.push(u.key());
                }
            }
        }
        keys
    }

    pub(super) fn summarize(&self, keys: &[wu::UpdateKey]) -> String {
        let mut lines = Vec::new();
        for k in keys.iter().take(6) {
            if let Some(u) = self.updates.iter().find(|u| u.matches_key(k)) {
                let kb = if u.kbs.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", u.kbs.join(", "))
                };
                let mut extra = String::new();
                if u.beta {
                    extra.push_str(" · beta");
                }
                if u.exclusive {
                    extra.push_str(t!(" · exclusiva"));
                }
                if u.reboot {
                    extra.push_str(t!(" · requiere reinicio"));
                }
                if u.installed && !u.uninstallable {
                    extra.push_str(t!(" · no desinstalable"));
                }
                lines.push(format!("• {}{}{}", truncate(&u.title, 96), kb, extra));
            }
        }
        if keys.len() > 6 {
            lines.push(tf!("… y {} más", keys.len() - 6));
        }
        lines.join("\n")
    }
}
