//! Disposicion y pintado (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn on_resize(&mut self) {
        self.layout();
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub(super) fn apply_view_visibility(&self) {
        let upd = self.view.mode().is_some();
        let show = |h: HWND, v: bool| {
            let _ = unsafe { ShowWindow(h, if v { SW_SHOW } else { SW_HIDE }) };
        };
        for h in [
            self.h_btn_search,
            self.h_btn_download,
            self.h_btn_install,
            self.h_btn_uninstall,
            self.h_btn_hide,
            self.h_btn_links,
            self.h_chk_all,
            self.h_edit_filter,
            self.h_cmb_kind,
            self.h_list_updates,
        ] {
            show(h, upd);
        }
        let opt = self.view == View::Options;
        show(
            self.h_btn_cancel,
            self.is_busy() && (upd || (opt && self.in_opt_band(self.h_btn_cancel))),
        );
        show(self.h_btn_hist, self.view == View::History);
        show(self.h_list_history, self.view == View::History);
        show(self.h_btn_diag, self.view == View::Diag);
        show(self.h_chk_diag_full, self.view == View::Diag);
        show(self.h_edit_diag, self.view == View::Diag);
        show(self.h_edit_kb, self.view == View::Blacklist);
        show(self.h_btn_kb_add, self.view == View::Blacklist);
        show(self.h_btn_kb_del, self.view == View::Blacklist);
        show(self.h_list_black, self.view == View::Blacklist);
        for h in self.opt_controls() {
            // Si no caben, los que quedan fuera de la franja visible se ocultan.
            show(h, opt && self.in_opt_band(h));
        }
        let tools = self.view == View::Tools;
        for h in [
            self.h_btn_wuauserv,
            self.h_btn_tools_refresh,
            self.h_btn_about,
            self.h_btn_github,
            self.h_btn_patreon,
            self.h_edit_log,
        ] {
            show(h, tools);
        }
        for (i, h) in self.tool_btns.iter().enumerate() {
            show(*h, tools && i < self.tools_visible);
        }
    }

    pub(super) fn layout(&mut self) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &raw mut rc) };
        let w = rc.right;
        let h = rc.bottom;
        if w < self.px(400) || h < self.px(300) {
            return;
        }
        let px = |v: i32| self.px(v);
        let header_h = px(64);
        let status_h = px(30);
        let sbw = px(208);

        // Botones de navegacion.
        let bx = px(10);
        let bw = sbw - px(20);
        let bh = px(36);
        let mut y = header_h + px(14) + px(22);
        for h in &self.h_nav[..3] {
            let _ = unsafe { MoveWindow(*h, bx, y, bw, bh, true) };
            y += bh + px(2);
        }
        y += px(10) + px(22);
        for h in &self.h_nav[3..] {
            let _ = unsafe { MoveWindow(*h, bx, y, bw, bh, true) };
            y += bh + px(2);
        }

        // Barra de progreso (marquesina) dentro de la barra de estado.
        let _ = unsafe {
            MoveWindow(
                self.h_progress,
                w - px(24) - px(170),
                h - status_h + px(9),
                px(170),
                px(12),
                true,
            )
        };

        // Contenido.
        let cx = sbw + px(24);
        let cw = w - sbw - px(48);
        let top = header_h;
        let ty = top + px(76);
        let btn_h = px(30);

        let mut x = cx;
        for (b, width) in [
            (self.h_btn_search, px(100)),
            (self.h_btn_download, px(86)),
            (self.h_btn_install, px(70)),
            (self.h_btn_uninstall, px(92)),
            (self.h_btn_hide, px(80)),
            (self.h_btn_links, px(74)),
            (self.h_btn_cancel, px(80)),
        ] {
            let _ = unsafe { MoveWindow(b, x, ty, width, btn_h, true) };
            x += width + px(6);
        }

        let _ = unsafe {
            MoveWindow(
                self.h_edit_filter,
                w - px(24) - px(220),
                top + px(16),
                px(220),
                px(28),
                true,
            )
        };
        // Alto de un COMBOBOX = campo + lista desplegada.
        let _ = unsafe {
            MoveWindow(
                self.h_cmb_kind,
                w - px(24) - px(220) - px(8) - px(180),
                top + px(17),
                px(180),
                px(220),
                true,
            )
        };
        let _ = unsafe {
            MoveWindow(
                self.h_chk_all,
                w - px(24) - px(124),
                ty + px(6),
                px(124),
                px(20),
                true,
            )
        };

        let list_y = top + px(120);
        let list_h = (h - status_h - list_y - px(12)).max(px(80));
        let _ = unsafe { MoveWindow(self.h_list_updates, cx, list_y, cw, list_h, true) };
        let others: i32 = (1..6).map(|c| col_width(self.h_list_updates, c)).sum();
        let title_w = (cw - others - px(20)).max(px(180));
        send(self.h_list_updates, LVM_SETCOLUMNWIDTH, 0, title_w as isize);

        // Historial.
        let _ = unsafe { MoveWindow(self.h_btn_hist, cx, ty, px(150), btn_h, true) };
        let _ = unsafe { MoveWindow(self.h_list_history, cx, list_y, cw, list_h, true) };
        let others: i32 = [0, 1, 2, 4]
            .iter()
            .map(|&c| col_width(self.h_list_history, c))
            .sum();
        let hist_w = (cw - others - px(28)).max(px(180));
        send(self.h_list_history, LVM_SETCOLUMNWIDTH, 3, hist_w as isize);

        // Diagnostico.
        let _ = unsafe { MoveWindow(self.h_btn_diag, cx, ty, px(150), btn_h, true) };
        let _ = unsafe {
            MoveWindow(
                self.h_chk_diag_full,
                w - px(24) - px(210),
                ty + px(6),
                px(210),
                px(20),
                true,
            )
        };
        let _ = unsafe { MoveWindow(self.h_edit_diag, cx, list_y, cw, list_h, true) };

        // Lista negra.
        let _ = unsafe { MoveWindow(self.h_edit_kb, cx, ty + px(2), px(150), px(26), true) };
        let _ = unsafe { MoveWindow(self.h_btn_kb_add, cx + px(158), ty, px(84), btn_h, true) };
        let _ = unsafe {
            MoveWindow(
                self.h_btn_kb_del,
                cx + px(158) + px(92),
                ty,
                px(148),
                btn_h,
                true,
            )
        };
        let _ = unsafe { MoveWindow(self.h_list_black, cx, list_y, cw, list_h, true) };
        send(self.h_list_black, LVM_SETCOLUMNWIDTH, 0, px(240) as isize);

        if self.view == View::Options {
            self.opt_scroll = self.opt_scroll.clamp(0, self.opt_scroll_max(h));
            self.layout_options(cx, top, cw);
        }
        if self.view == View::Tools {
            self.layout_tools(cx, top, cw, list_y, list_h);
        }

        self.apply_view_visibility();
    }

    /// Franja (cliente) donde se ven las Opciones: debajo del titulo y encima de la barra
    /// de estado. Lo que se sale se recorta (pintado) o se oculta (controles).
    pub(super) fn opt_band(&self, h: i32) -> (i32, i32) {
        (self.px(64) + self.px(74), h - self.px(30) - self.px(4))
    }

    /// Cuanto se pueden desplazar las Opciones: lo que mide su contenido (las dos columnas
    /// y el texto de la edicion) menos lo que cabe.
    pub(super) fn opt_scroll_max(&self, h: i32) -> i32 {
        const OPT_CONTENT_H: i32 = 490;
        let (top, bottom) = self.opt_band(h);
        (top + self.px(OPT_CONTENT_H) - bottom).max(0)
    }

    /// Rueda del raton en Opciones.
    pub(super) fn scroll_options(&mut self, delta: i32) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &raw mut rc) };
        let next = (self.opt_scroll + delta).clamp(0, self.opt_scroll_max(rc.bottom));
        if next != self.opt_scroll {
            self.opt_scroll = next;
            self.layout();
            self.invalidate();
        }
    }

    /// Tab (o Mayus+Tab) en Opciones: si el control al que iria el foco esta fuera de la
    /// franja (oculto, y Tab se lo saltaria), se desplaza hasta que se vea. Recorre los
    /// controles en el orden de Tab, como `GetNextDlgTabItem`, pero sin saltarse los ocultos
    /// de Opciones.
    pub(super) fn opt_tab(&mut self, back: bool) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled};
        use windows::Win32::UI::WindowsAndMessaging::{
            GW_CHILD, GW_HWNDLAST, GW_HWNDNEXT, GW_HWNDPREV, GetWindow, IsChild, IsWindowVisible,
        };
        if self.view != View::Options {
            return;
        }
        let opts = self.opt_controls();
        let first = || unsafe {
            let c = GetWindow(self.hwnd, GW_CHILD).ok()?;
            if back {
                GetWindow(c, GW_HWNDLAST).ok()
            } else {
                Some(c)
            }
        };
        let focus = unsafe { GetFocus() };
        let mut cur = if unsafe { IsChild(self.hwnd, focus).as_bool() } {
            Some(focus)
        } else {
            None
        };
        let mut wrapped = false;
        for _ in 0..512 {
            let next = match cur {
                Some(c) => unsafe {
                    GetWindow(c, if back { GW_HWNDPREV } else { GW_HWNDNEXT }).ok()
                },
                None => first(),
            };
            let Some(c) = next.filter(|c| !c.0.is_null()) else {
                // Al final de la lista Tab vuelve al principio (una vez).
                if wrapped {
                    return;
                }
                wrapped = true;
                cur = None;
                continue;
            };
            cur = Some(c);
            let style = unsafe { GetWindowLongPtrW(c, GWL_STYLE) } as u32;
            if style & WS_TABSTOP.0 == 0 || !unsafe { IsWindowEnabled(c) }.as_bool() {
                continue;
            }
            if opts.contains(&c) {
                if !self.in_opt_band(c) {
                    self.scroll_to_show(c);
                }
                return;
            }
            if unsafe { IsWindowVisible(c) }.as_bool() {
                return;
            }
        }
    }

    /// Desplaza las Opciones lo justo para que se vea el control `h`.
    pub(super) fn scroll_to_show(&mut self, h: HWND) {
        let mut rc = RECT::default();
        let mut cl = RECT::default();
        unsafe {
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(h, &raw mut rc).is_err()
                || GetClientRect(self.hwnd, &raw mut cl).is_err()
            {
                return;
            }
        }
        let mut pt = [
            POINT {
                x: rc.left,
                y: rc.top,
            },
            POINT {
                x: rc.right,
                y: rc.bottom,
            },
        ];
        for p in &mut pt {
            let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, p) };
        }
        let (top, bottom) = self.opt_band(cl.bottom);
        let margin = self.px(8);
        if pt[1].y > bottom {
            self.scroll_options(pt[1].y - bottom + margin);
        } else if pt[0].y < top {
            self.scroll_options(pt[0].y - top - margin);
        }
    }

    /// Controles de la vista Opciones (los que se desplazan con la franja).
    pub(super) fn opt_controls(&self) -> [HWND; 25] {
        [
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
        ]
    }

    /// ¿Cabe el control entero en la franja de Opciones?
    pub(super) fn in_opt_band(&self, h: HWND) -> bool {
        let mut rc = RECT::default();
        let mut cl = RECT::default();
        unsafe {
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(h, &raw mut rc).is_err()
                || GetClientRect(self.hwnd, &raw mut cl).is_err()
            {
                return true;
            }
            let mut pt = [
                POINT {
                    x: rc.left,
                    y: rc.top,
                },
                POINT {
                    x: rc.right,
                    y: rc.bottom,
                },
            ];
            for p in &mut pt {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, p);
            }
            let (top, bottom) = self.opt_band(cl.bottom);
            pt[0].y >= top && pt[1].y <= bottom
        }
    }

    pub(super) fn layout_options(&self, cx: i32, top: i32, cw: i32) {
        let px = |v: i32| self.px(v);
        let oy = top + px(74) - self.opt_scroll;
        let colw = (cw - px(24)) / 2;
        let x1 = cx;
        let x2 = cx + colw + px(24);
        let mut y = oy + px(22);
        let mv = |h: HWND, x: i32, y: i32, w: i32, hh: i32| {
            let _ = unsafe { MoveWindow(h, x, y, w, hh, true) };
        };
        // Columna 1: BUSQUEDA
        mv(self.h_chk_offline, x1, y, colw - 4, px(20));
        y += px(24);
        mv(self.h_chk_cabdl, x1 + px(16), y, colw - 20, px(20));
        y += px(24);
        mv(self.h_btn_cabdl, x1 + px(16), y, px(200), px(26));
        if self.is_busy() {
            mv(self.h_btn_cancel, x1 + px(224), y, px(92), px(26));
        }
        y += px(32);
        y += px(36); // estado del catalogo (pintado)
        mv(
            self.h_cmb_source,
            x1 + px(128),
            y - px(2),
            (colw - 132).min(px(220)),
            px(200),
        );
        y += px(26);
        for h in [self.h_chk_manual, self.h_chk_superseded, self.h_chk_msupd] {
            mv(h, x1, y, colw - 4, px(20));
            y += px(26);
        }
        mv(self.h_chk_drivers, x1, y, colw - 4, px(20));
        y += px(26);
        for h in [self.h_chk_store, self.h_chk_hidewu, self.h_chk_group] {
            mv(h, x1, y, colw - 4, px(20));
            y += px(26);
        }
        // Columna 2: INICIO + AUTO UPDATE
        let mut y = oy + px(22);
        mv(
            self.h_cmb_lang,
            x2 + px(148),
            y - px(2),
            (colw - px(152)).min(px(240)),
            px(200),
        );
        y += px(30);
        mv(
            self.h_cmb_theme,
            x2 + px(148),
            y - px(2),
            (colw - px(152)).min(px(240)),
            px(200),
        );
        y += px(30);
        mv(self.h_chk_autostart, x2, y, colw - 4, px(20));
        y += px(26);
        mv(
            self.h_cmb_autocheck,
            x2 + px(148),
            y - px(2),
            (colw - px(152)).min(px(240)),
            px(200),
        );
        y += px(28);
        mv(self.h_chk_nouac, x2, y, colw - 4, px(20));
        y += px(34);
        // cabecera AUTO UPDATE pintada en y
        y += px(24);
        for h in [
            self.h_rad_default,
            self.h_rad_disable,
            self.h_rad_notify,
            self.h_rad_download,
            self.h_rad_sched,
        ] {
            mv(h, x2, y, colw - 4, px(20));
            y += px(23);
        }
        y += px(4);
        mv(self.h_cmb_day, x2 + px(56), y - px(2), px(110), px(200));
        mv(self.h_cmb_time, x2 + px(232), y - px(2), px(84), px(200));
        y += px(28);
        mv(self.h_chk_disableau, x2, y, colw - 4, px(22));
        y += px(28);
        mv(self.h_chk_blockms, x2, y, colw - 4, px(20));
    }

    /// Botones de arriba de Herramientas con su ancho, y su posicion: los que no caben en
    /// una fila pasan a la siguiente. Devuelve tambien el numero de filas.
    pub(super) fn tools_top_buttons(&self, cx: i32, cw: i32) -> (Vec<(HWND, i32, i32, i32)>, i32) {
        let px = |v: i32| self.px(v);
        let mut out = Vec::new();
        let (mut x, mut row) = (cx, 0);
        for (b, w) in [
            (self.h_btn_wuauserv, px(226)),
            (self.h_btn_tools_refresh, px(158)),
            (self.h_btn_about, px(96)),
            (self.h_btn_github, px(128)),
            (self.h_btn_patreon, px(118)),
        ] {
            if x > cx && x + w > cx + cw {
                x = cx;
                row += 1;
            }
            out.push((b, x, row, w));
            x += w + px(6);
        }
        (out, row + 1)
    }

    pub(super) fn layout_tools(&self, cx: i32, top: i32, cw: i32, list_y: i32, list_h: i32) {
        let px = |v: i32| self.px(v);
        let mut y = top + px(74);
        let bh = px(30);
        let (buttons, rows) = self.tools_top_buttons(cx, cw);
        for (b, x, row, w) in buttons {
            let _ = unsafe { MoveWindow(b, x, y + row * px(36), w, bh, true) };
        }
        y += rows * px(36);
        y += px(26); // linea de estado del servicio (pintada)
        let per_row = ((cw + px(6)) / (px(178) + px(6))).max(1) as usize;
        for (i, b) in self.tool_btns.iter().enumerate() {
            if i < self.tools_visible {
                let row = (i / per_row) as i32;
                let col = (i % per_row) as i32;
                let bx = cx + col * (px(178) + px(6));
                let by = y + row * (px(28) + px(4));
                let _ = unsafe { MoveWindow(*b, bx, by, px(178), px(28), true) };
            }
        }
        let rows = self.tools_visible.div_ceil(per_row) as i32;
        y += rows * (px(28) + px(4)) + px(10);
        let log_y = y + px(18);
        let bottom = list_y + list_h;
        let log_h = (bottom - log_y - px(8)).max(px(60));
        let _ = unsafe { MoveWindow(self.h_edit_log, cx, log_y, cw, log_h, true) };
    }

    pub(super) fn on_paint(&mut self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &raw mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &raw mut rc);
            let w = rc.right.max(1);
            let h = rc.bottom.max(1);
            let mem = CreateCompatibleDC(Some(hdc));
            let bmp = CreateCompatibleBitmap(hdc, w, h);
            let old = SelectObject(mem, HGDIOBJ(bmp.0));
            fill_rect(mem, &rc, col_white());
            self.draw_header(mem, w);
            self.draw_sidebar(mem, h);
            self.draw_content_header(mem, w);
            if self.view == View::Options {
                self.draw_options(mem, w, h);
            }
            if self.view == View::Tools {
                self.draw_tools(mem, w, h);
            }
            self.draw_status(mem, w, h);
            let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
            SelectObject(mem, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(mem);
            let _ = EndPaint(self.hwnd, &raw const ps);
        }
    }

    pub(super) fn os_line(&self) -> String {
        let mut s = self.sys.product_name();
        if !self.sys.display_version.is_empty() {
            s.push(' ');
            s.push_str(&self.sys.display_version);
        }
        if !self.sys.build.is_empty() {
            let _ = write!(s, " · build {}.{}", self.sys.build, self.sys.ubr);
        }
        s
    }

    pub(super) fn draw_header(&self, hdc: HDC, w: i32) {
        let p = theme::pal();
        let h = self.px(64);
        let strip = self.px(3);
        let rc = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h - strip,
        };
        fill_rect(hdc, &rc, p.header);
        // Franja con los azules del logo: separa la cabecera del resto.
        fill_brand_strip(
            hdc,
            &RECT {
                left: 0,
                top: h - strip,
                right: w,
                bottom: h,
            },
        );
        let icon_sz = self.px(40);
        let icon = if self.logo.0.is_null() {
            self.icon
        } else {
            self.logo
        };
        unsafe {
            let _ = DrawIconEx(
                hdc,
                self.px(16),
                (h - strip - icon_sz) / 2,
                icon,
                icon_sz,
                icon_sz,
                0,
                None,
                DI_NORMAL,
            );
        }
        let mut r = RECT {
            left: self.px(66),
            top: self.px(7),
            right: w - self.px(20),
            bottom: self.px(33),
        };
        draw_text_font(
            hdc,
            self.fonts.title,
            p.text,
            "ferreupd",
            &mut r,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
        let mut r = RECT {
            left: self.px(67),
            top: self.px(33),
            right: w - self.px(20),
            bottom: self.px(53),
        };
        draw_text_font(
            hdc,
            self.fonts.small,
            p.muted,
            &tf!(
                "Versión {} · Gestor de Windows Update · inspirado en WuMgr",
                env!("CARGO_PKG_VERSION")
            ),
            &mut r,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );

        let os = self.os_line();
        let mut r = RECT {
            left: w / 2,
            top: self.px(9),
            right: w - self.px(20),
            bottom: self.px(29),
        };
        draw_text_font(
            hdc,
            self.fonts.ui,
            p.text,
            &os,
            &mut r,
            DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        if self.sys.reboot_pending() {
            let text = t!("Reinicio pendiente");
            let (tw, _) = measure_text(hdc, self.fonts.bold, text);
            let pw = tw + self.px(22);
            let ph = self.px(21);
            let pill = RECT {
                left: w - self.px(20) - pw,
                top: self.px(33),
                right: w - self.px(20),
                bottom: self.px(33) + ph,
            };
            fill_round_rect(hdc, &pill, ph, p.pill_bg, p.pill_border);
            let mut tr = pill;
            draw_text_font(
                hdc,
                self.fonts.bold,
                p.pill_text,
                text,
                &mut tr,
                DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
            );
        } else {
            let mut r = RECT {
                left: w / 2,
                top: self.px(32),
                right: w - self.px(20),
                bottom: self.px(52),
            };
            draw_text_font(
                hdc,
                self.fonts.small,
                p.muted,
                t!("Sin reinicio pendiente"),
                &mut r,
                DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
            );
        }
    }

    pub(super) fn draw_sidebar(&self, hdc: HDC, h: i32) {
        let sbw = self.px(208);
        let top = self.px(64);
        let bottom = h - self.px(30);
        if bottom <= top {
            return;
        }
        let rc = RECT {
            left: 0,
            top,
            right: sbw,
            bottom,
        };
        fill_rect(hdc, &rc, col_sidebar());
        let brd = RECT {
            left: sbw - 1,
            top,
            right: sbw,
            bottom,
        };
        fill_rect(hdc, &brd, col_border());

        let mut y = top + self.px(14);
        let mut lbl = RECT {
            left: self.px(18),
            top: y,
            right: sbw - self.px(8),
            bottom: y + self.px(20),
        };
        draw_text_font(
            hdc,
            self.fonts.section,
            col_muted(),
            t!("ACTUALIZACIONES"),
            &mut lbl,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
        y += self.px(22) + 3 * (self.px(36) + self.px(2)) + self.px(12);
        let mut lbl2 = RECT {
            left: self.px(18),
            top: y,
            right: sbw - self.px(8),
            bottom: y + self.px(20),
        };
        draw_text_font(
            hdc,
            self.fonts.section,
            col_muted(),
            t!("HERRAMIENTAS"),
            &mut lbl2,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );

        // Tarjeta de permisos (abajo).
        let card_h = self.px(62);
        let card = RECT {
            left: self.px(12),
            top: bottom - card_h - self.px(12),
            right: sbw - self.px(12),
            bottom: bottom - self.px(12),
        };
        if card.top > top + self.px(250) {
            fill_round_rect(hdc, &card, self.px(8), theme::pal().card, col_border());
            let dot = if self.is_admin {
                col_green()
            } else {
                theme::pal().orange
            };
            unsafe {
                let br = CreateSolidBrush(dot);
                let old = SelectObject(hdc, HGDIOBJ(br.0));
                let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
                let d = self.px(9);
                let _ = Ellipse(
                    hdc,
                    card.left + self.px(12),
                    card.top + self.px(13),
                    card.left + self.px(12) + d,
                    card.top + self.px(13) + d,
                );
                SelectObject(hdc, old_pen);
                SelectObject(hdc, old);
                let _ = DeleteObject(HGDIOBJ(br.0));
            }
            let title = if self.is_admin {
                t!("Administrador")
            } else {
                t!("Modo estándar")
            };
            let sub = if self.is_admin {
                t!("Permisos completos")
            } else {
                t!("Las acciones pedirán UAC")
            };
            let mut r1 = RECT {
                left: card.left + self.px(28),
                top: card.top + self.px(7),
                right: card.right - self.px(6),
                bottom: card.top + self.px(27),
            };
            draw_text_font(
                hdc,
                self.fonts.bold,
                col_text(),
                title,
                &mut r1,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
            );
            let mut r2 = RECT {
                left: card.left + self.px(12),
                top: card.top + self.px(30),
                right: card.right - self.px(8),
                bottom: card.bottom - self.px(4),
            };
            draw_text_font(
                hdc,
                self.fonts.small,
                col_muted(),
                sub,
                &mut r2,
                DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
            );
        }
    }

    pub(super) fn draw_content_header(&mut self, hdc: HDC, w: i32) {
        let x0 = self.px(208) + self.px(24);
        let top = self.px(64);
        let (title, sub) = self.view.titles();
        let right = if self.view.mode().is_some() {
            w - self.px(24) - self.px(280)
        } else {
            w - self.px(24)
        };
        let right = right.max(x0 + self.px(120));
        let mut r = RECT {
            left: x0,
            top: top + self.px(12),
            right,
            bottom: top + self.px(40),
        };
        draw_text_font(
            hdc,
            self.fonts.view_title,
            col_text(),
            title,
            &mut r,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        let mut r2 = RECT {
            left: x0,
            top: top + self.px(43),
            right,
            bottom: top + self.px(63),
        };
        draw_text_font(
            hdc,
            self.fonts.small,
            col_muted(),
            sub,
            &mut r2,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        // Enlace a la pagina de soporte de la actualizacion seleccionada (como lblSupport de WuMgr).
        if self.view.mode().is_some() {
            let row = send(
                self.h_list_updates,
                LVM_GETNEXTITEM,
                usize::MAX,
                LVNI_SELECTED as isize,
            )
            .0 as i32;
            let mut url = String::new();
            if row >= 0
                && let Some(&idx) = self.visible.get(row as usize)
                && let Some(u) = self.updates.get(idx)
            {
                if !u.support_url.is_empty() {
                    url.clone_from(&u.support_url);
                } else if let Some(kb) = u.kbs.first() {
                    let digits: String = kb.chars().filter(char::is_ascii_digit).collect();
                    if !digits.is_empty() {
                        url = format!("https://support.microsoft.com/help/{digits}");
                    }
                }
            }
            self.support_url = url;
            if self.support_url.is_empty() {
                self.support_rect = RECT::default();
            } else {
                let mut lr = RECT {
                    left: w - self.px(24) - self.px(280),
                    top: top + self.px(45),
                    right: w - self.px(24),
                    bottom: top + self.px(63),
                };
                draw_text_font(
                    hdc,
                    self.fonts.small,
                    col_accent(),
                    t!("Abrir página de soporte de esta actualización"),
                    &mut lr,
                    DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
                );
                self.support_rect = lr;
            }
        } else {
            self.support_url.clear();
            self.support_rect = RECT::default();
        }
    }

    pub(super) fn draw_section(&self, hdc: HDC, text: &str, x: i32, y: i32, w: i32) {
        let mut r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + self.px(18),
        };
        draw_text_font(
            hdc,
            self.fonts.section,
            col_accent(),
            text,
            &mut r,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
    }

    /// Opciones recortadas a su franja y, si no caben, con una barra que indica la parte
    /// que se ve (se desplazan con la rueda del raton).
    pub(super) fn draw_options(&self, hdc: HDC, w: i32, h: i32) {
        use windows::Win32::Graphics::Gdi::{IntersectClipRect, SelectClipRgn};
        let (top, bottom) = self.opt_band(h);
        unsafe {
            IntersectClipRect(hdc, 0, top, w, bottom);
        }
        self.draw_options_inner(hdc, w, h);
        unsafe {
            SelectClipRgn(hdc, None);
        }
        let max = self.opt_scroll_max(h);
        if max > 0 {
            let track = bottom - top;
            let thumb = (track * track / (track + max)).max(self.px(24));
            let y = top + (track - thumb) * self.opt_scroll / max;
            let x = w - self.px(10);
            let rc = RECT {
                left: x,
                top: y,
                right: x + self.px(4),
                bottom: y + thumb,
            };
            fill_rect(hdc, &rc, col_muted());
        }
    }

    pub(super) fn draw_options_inner(&self, hdc: HDC, w: i32, h: i32) {
        let px = |v: i32| self.px(v);
        let top = self.px(64);
        let cx = self.px(208) + self.px(24);
        let cw = w - self.px(208) - self.px(48);
        let oy = top + px(74) - self.opt_scroll;
        let colw = (cw - px(24)) / 2;
        let x1 = cx;
        let x2 = cx + colw + px(24);
        self.draw_section(hdc, t!("BÚSQUEDA"), x1, oy, colw);
        self.draw_section(hdc, t!("INICIO"), x2, oy, colw);

        // Columna 1 (mismo avance que layout_options).
        let mut y = oy + px(22);
        y += px(24); // chk_offline
        y += px(24); // chk_cabdl
        y += px(32); // btn_cabdl
        let mut cr = RECT {
            left: x1 + px(16),
            top: y,
            right: x1 + colw - px(4),
            bottom: y + px(36),
        };
        draw_text_font(
            hdc,
            self.fonts.small,
            col_muted(),
            &self.cab_status,
            &mut cr,
            DT_LEFT.0 | DT_TOP.0 | DT_WORDBREAK.0 | DT_NOPREFIX.0,
        );
        y += px(36);
        let mut lr = RECT {
            left: x1,
            top: y,
            right: x1 + px(126),
            bottom: y + px(22),
        };
        draw_text_font(
            hdc,
            self.fonts.ui,
            col_text(),
            t!("Origen en línea:"),
            &mut lr,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
        y += px(26);
        y += px(26) * 7; // manual, superseded, msupd, drivers, store, hidewu, group
        // Recuadro "¿Qué hace esta opción?" (se rellena al pasar el raton por una opcion).
        let mut bx = RECT {
            left: x1,
            top: y + px(10),
            right: x1 + colw,
            bottom: (y + px(122)).min(h - px(40)),
        };
        if bx.bottom > bx.top + px(40) {
            self.help_rect.set(bx);
            fill_rect(hdc, &bx, col_sidebar());
            let bar = RECT {
                left: bx.left,
                top: bx.top,
                right: bx.left + px(3),
                bottom: bx.bottom,
            };
            fill_rect(hdc, &bar, col_accent());
            bx.left += px(14);
            bx.right -= px(10);
            bx.top += px(8);
            bx.bottom -= px(6);
            let (title, body) = self.option_help(self.help_for);
            let mut tr = RECT {
                bottom: bx.top + px(20),
                ..bx
            };
            draw_text_font(
                hdc,
                self.fonts.bold,
                col_text(),
                title,
                &mut tr,
                DT_LEFT.0 | DT_TOP.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
            );
            let mut br = RECT {
                top: bx.top + px(22),
                ..bx
            };
            draw_text_font(
                hdc,
                self.fonts.small,
                col_text(),
                body,
                &mut br,
                DT_LEFT.0 | DT_TOP.0 | DT_WORDBREAK.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
            );
        }

        // Columna 2.
        let mut y = oy + px(22);
        let mut lr = RECT {
            left: x2,
            top: y,
            right: x2 + px(146),
            bottom: y + px(22),
        };
        draw_text_font(
            hdc,
            self.fonts.ui,
            col_text(),
            "Idioma / Language:",
            &mut lr,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        y += px(30); // idioma
        let mut lr = RECT {
            left: x2,
            top: y,
            right: x2 + px(146),
            bottom: y + px(22),
        };
        draw_text_font(
            hdc,
            self.fonts.ui,
            col_text(),
            t!("Tema:"),
            &mut lr,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        y += px(30); // tema
        y += px(26); // autostart
        let mut lr = RECT {
            left: x2,
            top: y,
            right: x2 + px(146),
            bottom: y + px(22),
        };
        draw_text_font(
            hdc,
            self.fonts.ui,
            col_text(),
            t!("Búsqueda automática:"),
            &mut lr,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        y += px(28); // combo
        y += px(34); // nouac
        self.draw_section(hdc, t!("ACTUALIZACIÓN AUTOMÁTICA DE WINDOWS"), x2, y, colw);
        y += px(24);
        y += px(23) * 5; // radios
        y += px(4);
        let mut d = RECT {
            left: x2 + px(16),
            top: y - px(2),
            right: x2 + px(54),
            bottom: y + px(20),
        };
        draw_text_font(
            hdc,
            self.fonts.ui,
            col_text(),
            t!("Día:"),
            &mut d,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
        let mut t = RECT {
            left: x2 + px(192),
            top: y - px(2),
            right: x2 + px(230),
            bottom: y + px(20),
        };
        draw_text_font(
            hdc,
            self.fonts.ui,
            col_text(),
            t!("Hora:"),
            &mut t,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
        y += px(28); // row
        y += px(28); // disableau
        y += px(28); // blockms
        let respect_txt = match self.respect {
            tweaks::Respect::Full => t!("Esta edición respeta todas las políticas de Auto Update."),
            tweaks::Respect::Partial => t!(
                "Windows Pro respeta solo en parte las políticas: «Solo notificar», «Solo descargar» e «Instalación programada» quedan deshabilitadas; «Deshabilitar» requiere desactivar antes los facilitadores."
            ),
            tweaks::Respect::None => t!(
                "Windows Home no respeta estas políticas: «Deshabilitar» se apoya en desactivar los facilitadores de actualización."
            ),
            tweaks::Respect::Unknown => {
                t!("Edición de Windows no reconocida para estas políticas.")
            }
        };
        let mut rr = RECT {
            left: x2,
            top: y + px(6),
            right: x2 + colw,
            bottom: y + px(90),
        };
        draw_text_font(
            hdc,
            self.fonts.small,
            col_muted(),
            respect_txt,
            &mut rr,
            DT_LEFT.0 | DT_TOP.0 | DT_WORDBREAK.0 | DT_NOPREFIX.0,
        );
    }

    /// Explicacion sencilla de cada opcion (para quien no conoce Windows Update).
    /// Devuelve (titulo, texto); sin opcion elegida, una indicacion de como verla.
    pub(super) fn option_help(&self, h: HWND) -> (&'static str, &'static str) {
        let title = t!("¿Qué hace esta opción?");
        if h.0.is_null() {
            return (
                title,
                t!(
                    "Pasa el ratón por encima de cualquier opción y aquí verás, en pocas palabras, para qué sirve. Si no estás seguro, deja las opciones como están: los valores de fábrica son los recomendados."
                ),
            );
        }
        let body = if h == self.h_chk_offline {
            t!(
                "Busca actualizaciones sin conectarse a Windows Update, con un catálogo de Microsoft (el archivo wsusscn2.cab) descargado antes. Sirve para equipos sin Internet. Lo normal es dejarlo desactivado."
            )
        } else if h == self.h_chk_cabdl {
            t!(
                "Al buscar sin conexión, descarga antes la versión más reciente del catálogo de Microsoft (unos 700 MB). Si lo desactivas, se usa el catálogo que ya tengas."
            )
        } else if h == self.h_btn_cabdl {
            t!(
                "Descarga ahora el catálogo de Microsoft (wsusscn2.cab, unos 700 MB) para poder buscar actualizaciones más tarde sin conexión."
            )
        } else if h == self.h_cmb_source {
            t!(
                "Dónde se buscan las actualizaciones. «Microsoft Update» incluye Windows y también Office y otros programas de Microsoft; «Windows Update», solo Windows. Si dudas, elige Microsoft Update."
            )
        } else if h == self.h_chk_manual {
            t!(
                "En lugar de pedírselo a Windows Update, ferreupd descarga los archivos de la actualización directamente de Microsoft y los instala él mismo. Úsalo solo si Windows Update falla una y otra vez."
            )
        } else if h == self.h_chk_superseded {
            t!(
                "Muestra también actualizaciones antiguas que ya han sido sustituidas por otras más nuevas. Normalmente no hacen falta; actívalo solo si buscas una actualización antigua concreta."
            )
        } else if h == self.h_chk_msupd {
            t!(
                "Hace que Windows reciba también actualizaciones de otros productos de Microsoft, como Office. Recomendado si usas programas de Microsoft."
            )
        } else if h == self.h_chk_drivers {
            t!(
                "Decide si Windows Update instala controladores (drivers: los programas que hacen funcionar la impresora, la tarjeta gráfica, etc.). Marcado: sí. Vacío: no. Con un cuadrado relleno: lo decide Windows, que es lo normal."
            )
        } else if h == self.h_chk_store {
            t!(
                "Impide que la Microsoft Store actualice sola las aplicaciones instaladas desde ella. Podrás seguir actualizándolas a mano desde la Store."
            )
        } else if h == self.h_chk_hidewu {
            t!(
                "Esconde la página de Windows Update dentro de la Configuración de Windows, para que nadie la use por error. No detiene las actualizaciones: solo oculta la página."
            )
        } else if h == self.h_chk_group {
            t!(
                "Agrupa la lista de actualizaciones por tipo (seguridad, controladores, etc.) para verla más ordenada. Solo cambia cómo se ve la lista."
            )
        } else if h == self.h_cmb_lang {
            t!(
                "Idioma de ferreupd. «Automático» usa el mismo idioma que Windows. Para aplicar el cambio, ferreupd se reinicia."
            )
        } else if h == self.h_cmb_theme {
            t!(
                "Colores de ferreupd: claro, oscuro o «Automático», que sigue el modo claro u oscuro de Windows. El cambio se ve al momento."
            )
        } else if h == self.h_chk_autostart {
            t!(
                "Abre ferreupd al encender el equipo, como un icono junto al reloj, para avisarte cuando haya actualizaciones nuevas."
            )
        } else if h == self.h_cmb_autocheck {
            t!(
                "Cada cuánto busca ferreupd actualizaciones por su cuenta mientras está en segundo plano (icono junto al reloj). Si encuentra alguna, te avisa; no instala nada sin ti."
            )
        } else if h == self.h_chk_nouac {
            t!(
                "ferreupd se abre siempre con permisos de administrador, sin que Windows te pregunte cada vez. Más cómodo pero menos seguro: actívalo solo en tu propio equipo. Exige tener ferreupd instalado en Archivos de programa."
            )
        } else if h == self.h_rad_default {
            t!(
                "Windows se actualiza solo, como viene de fábrica. Es la opción recomendada para la mayoría de personas."
            )
        } else if h == self.h_rad_disable {
            t!(
                "Windows deja de buscar e instalar actualizaciones por su cuenta; tendrás que hacerlo tú con ferreupd. Cuidado: si te olvidas, el equipo se queda sin parches de seguridad."
            )
        } else if h == self.h_rad_notify {
            t!(
                "Windows te avisa cuando hay actualizaciones, pero no descarga ni instala nada hasta que tú lo decidas."
            )
        } else if h == self.h_rad_download {
            t!(
                "Windows descarga las actualizaciones solo, pero espera a que tú decidas cuándo instalarlas."
            )
        } else if h == self.h_rad_sched || h == self.h_cmb_day || h == self.h_cmb_time {
            t!(
                "Windows instala las actualizaciones solo, el día y a la hora que elijas en «Día» y «Hora»."
            )
        } else if h == self.h_chk_disableau {
            t!(
                "Apaga los servicios de Windows que vuelven a encender las actualizaciones automáticas aunque las hayas desactivado. Hace falta en Windows Home para que «Deshabilitar» funcione. Úsalo solo si quieres controlar tú las actualizaciones."
            )
        } else if h == self.h_chk_blockms {
            t!(
                "Impide que Windows se conecte por su cuenta a los servidores de actualizaciones de Microsoft. Es una medida fuerte: úsala solo si quieres controlar tú todas las actualizaciones, y desactívala si algo deja de actualizarse."
            )
        } else {
            return self.option_help(HWND::default());
        };
        (title, body)
    }

    /// El raton esta sobre `h`: si es una opcion, muestra su explicacion.
    pub(super) fn hover_option(&mut self, h: HWND) {
        if self.view != View::Options || h == self.help_for || h == self.hwnd || h.0.is_null() {
            return;
        }
        if self.option_help(h).1 == self.option_help(HWND::default()).1 {
            return; // no es una de las opciones
        }
        self.help_for = h;
        let r = self.help_rect.get();
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), Some(&raw const r), false);
        }
    }

    /// Aplica el tema elegido (o el de Windows, en automatico) a la ventana y a sus
    /// controles, y lo repinta todo.
    pub(super) fn apply_theme(&mut self) {
        let dark = self.theme_mode.is_dark();
        theme::set_dark(dark);
        let build = self.sys.build.trim().parse().unwrap_or(0);
        theme::set_app_mode(self.hwnd, dark, build);
        theme::set_title_bar(self.hwnd, dark);
        unsafe {
            for b in [self.bg_brush, self.field_brush] {
                if !b.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(b.0));
                }
            }
            self.bg_brush = CreateSolidBrush(col_white());
            self.field_brush = CreateSolidBrush(theme::pal().field);
        }
        for h in self.all_controls() {
            theme::apply_to_control(h, dark);
        }
        unsafe {
            let _ = RedrawWindow(
                Some(self.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN,
            );
        }
    }

    /// Cambio de tema: se guarda y se aplica al momento.
    pub(super) fn on_theme_change(&mut self) {
        let sel = send(self.h_cmb_theme, CB_GETCURSEL, 0, 0).0;
        let mode = theme::Mode::from_index(sel);
        let mut cfg = config::Config::load();
        cfg.set("Theme", mode.as_config());
        let _ = cfg.save();
        if mode != self.theme_mode {
            self.theme_mode = mode;
            self.apply_theme();
        }
    }

    /// Cambio de idioma: se guarda y, como los textos se crean al arrancar, se reinicia.
    pub(super) fn on_lang_change(&mut self) {
        let sel = send(self.h_cmb_lang, CB_GETCURSEL, 0, 0).0;
        // CB_GETCURSEL: -1 si no hay nada elegido; 0 = automatico.
        let lang = usize::try_from(sel - 1).ok();
        let v = match lang.and_then(|i| crate::i18n::LANGS.get(i)) {
            Some(l) => l.code,
            None => "auto",
        };
        let mut cfg = config::Config::load();
        cfg.set("Language", v);
        let _ = cfg.save();
        let target = crate::i18n::resolve(None, v);
        if target == crate::i18n::idx() {
            return;
        }
        // En el idioma activo y en el nuevo, que todavia no esta activo.
        let later = |me: &Self| {
            msgbox(
                Some(me.hwnd),
                &in_both_langs(
                    t!("El nuevo idioma se aplicará la próxima vez que abras ferreupd."),
                    "El nuevo idioma se aplicará la próxima vez que abras ferreupd.",
                    target,
                ),
                "ferreupd",
                MB_OK | MB_ICONINFORMATION,
            );
        };
        // Como administrador solo se relanza un exe que nadie mas puede cambiar (ver
        // `restart_is_safe`); si no, el idioma se aplica al volver a abrirlo.
        if self.is_busy() || !restart_is_safe() {
            later(self);
            return;
        }
        if confirm(
            self.hwnd,
            &in_both_langs(
                t!("Para cambiar el idioma hay que reiniciar ferreupd. ¿Reiniciar ahora?"),
                "Para cambiar el idioma hay que reiniciar ferreupd. ¿Reiniciar ahora?",
                target,
            ),
            "ferreupd",
        ) {
            // Mientras estaba abierta la pregunta pudo empezar una busqueda automatica:
            // entonces no se cierra (WM_CLOSE lo rechazaria y el reinicio quedaria pendiente).
            if self.is_busy() {
                later(self);
                return;
            }
            self.restart_after = true;
            self.quitting = true;
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub(super) fn draw_tools(&self, hdc: HDC, w: i32, _h: i32) {
        let px = |v: i32| self.px(v);
        let top = self.px(64);
        let cx = self.px(208) + self.px(24);
        let cw = w - self.px(208) - self.px(48);
        let (_, top_rows) = self.tools_top_buttons(cx, cw);
        let mut y = top + px(74) + top_rows * px(36);
        let mut sr = RECT {
            left: cx,
            top: y,
            right: cx + cw,
            bottom: y + px(22),
        };
        draw_text_font(
            hdc,
            self.fonts.small,
            col_text(),
            &self.tool_status,
            &mut sr,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        y += px(26);
        let per_row = ((cw + px(6)) / (px(178) + px(6))).max(1) as usize;
        let rows = self.tools_visible.div_ceil(per_row) as i32;
        y += rows * (px(28) + px(4)) + px(10);
        let mut lr = RECT {
            left: cx,
            top: y,
            right: cx + cw,
            bottom: y + px(18),
        };
        draw_text_font(
            hdc,
            self.fonts.section,
            col_accent(),
            t!("REGISTRO DE ACTIVIDAD"),
            &mut lr,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
    }

    pub(super) fn draw_status(&self, hdc: HDC, w: i32, h: i32) {
        let sh = self.px(30);
        let top = h - sh;
        let rc = RECT {
            left: 0,
            top,
            right: w,
            bottom: h,
        };
        fill_rect(hdc, &rc, theme::pal().status_bg);
        let line = RECT {
            left: 0,
            top,
            right: w,
            bottom: top + 1,
        };
        fill_rect(hdc, &line, col_border());
        let mut r = RECT {
            left: self.px(16),
            top: top + 1,
            right: w - self.px(16) - self.px(190),
            bottom: h,
        };
        draw_text_font(
            hdc,
            self.fonts.small,
            theme::pal().status_text,
            &self.status,
            &mut r,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
    }

    pub(super) fn nav_label(idx: usize) -> &'static str {
        match idx {
            0 => t!("Pendientes"),
            1 => t!("Instaladas"),
            2 => t!("Ocultas"),
            3 => t!("Historial"),
            4 => t!("Diagnóstico CBS"),
            5 => t!("Lista negra"),
            6 => t!("Opciones"),
            _ => t!("Herramientas"),
        }
    }

    pub(super) fn nav_badge(&self, idx: usize) -> Option<usize> {
        match idx {
            0 => self.counts[0],
            1 => self.counts[1],
            2 => self.counts[2],
            3 => {
                if self.history_loaded {
                    Some(self.history.len())
                } else {
                    None
                }
            }
            5 => Some(self.blacklist.len()),
            _ => None,
        }
    }

    pub(super) fn invalidate_nav(&self) {
        for h in self.h_nav {
            let _ = unsafe { InvalidateRect(Some(h), None, false) };
        }
    }

    pub(super) fn on_draw_item(&self, dis: &DRAWITEMSTRUCT) {
        let id = dis.CtlID as i32;
        if !(ID_NAV_PENDING..=ID_NAV_TOOLS).contains(&id) {
            return;
        }
        let idx = (id - ID_NAV_PENDING) as usize;
        let selected = self.view.idx() == idx;
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let disabled = (dis.itemState.0 & ODS_DISABLED.0) != 0;
        let rc = dis.rcItem;
        let bg = if selected {
            theme::pal().nav_sel
        } else if pressed {
            theme::pal().nav_press
        } else {
            col_sidebar()
        };
        fill_rect(dis.hDC, &rc, bg);
        if selected {
            let bar = RECT {
                left: rc.left,
                top: rc.top + self.px(5),
                right: rc.left + self.px(3),
                bottom: rc.bottom - self.px(5),
            };
            fill_rect(dis.hDC, &bar, col_accent());
        }
        let (font, color) = if disabled {
            (self.fonts.ui, theme::pal().disabled)
        } else if selected {
            (self.fonts.bold, col_accent())
        } else {
            (self.fonts.ui, col_text())
        };
        let mut tr = RECT {
            left: rc.left + self.px(16),
            top: rc.top,
            right: rc.right - self.px(44),
            bottom: rc.bottom,
        };
        draw_text_font(
            dis.hDC,
            font,
            color,
            Self::nav_label(idx),
            &mut tr,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
        );
        if let Some(n) = self.nav_badge(idx) {
            let text = n.to_string();
            let mut br = RECT {
                left: rc.right - self.px(46),
                top: rc.top,
                right: rc.right - self.px(12),
                bottom: rc.bottom,
            };
            draw_text_font(
                dis.hDC,
                self.fonts.small,
                if selected { col_accent() } else { col_muted() },
                &text,
                &mut br,
                DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
            );
        }
        if !selected && (dis.itemState.0 & ODS_FOCUS.0) != 0 {
            let fr = RECT {
                left: rc.left + 2,
                top: rc.top + 2,
                right: rc.right - 2,
                bottom: rc.bottom - 2,
            };
            unsafe {
                let _ = DrawFocusRect(dis.hDC, &raw const fr);
            }
        }
    }
}
