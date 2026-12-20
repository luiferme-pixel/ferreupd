//! Construccion de listas (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn add_column(list: HWND, idx: i32, text: &str, width: i32, right: bool) {
        let mut buf: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let mut col: LVCOLUMNW = std::mem::zeroed();
            col.mask = LVCOLUMNW_MASK(LVCF_FMT.0 | LVCF_WIDTH.0 | LVCF_TEXT.0 | LVCF_SUBITEM.0);
            col.fmt = if right { LVCFMT_RIGHT } else { LVCFMT_LEFT };
            col.cx = width;
            col.pszText = PWSTR(buf.as_mut_ptr());
            col.iSubItem = idx;
            send(
                list,
                LVM_INSERTCOLUMNW,
                idx as usize,
                &raw const col as isize,
            );
        }
    }

    pub(super) fn setup_update_list(&self) {
        let l = self.h_list_updates;
        let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_CHECKBOXES | LVS_EX_LABELTIP;
        send(l, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, ex as isize);
        Self::add_column(l, 0, t!("Actualización"), self.px(300), false);
        Self::add_column(l, 1, t!("Categoría"), self.px(142), false);
        Self::add_column(l, 2, "KB", self.px(98), false);
        Self::add_column(l, 3, t!("Fecha"), self.px(84), false);
        Self::add_column(l, 4, t!("Tamaño máx."), self.px(88), true);
        Self::add_column(l, 5, t!("Estado"), self.px(112), false);
    }

    pub(super) fn setup_history_list(&self) {
        let l = self.h_list_history;
        let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP;
        send(l, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, ex as isize);
        Self::add_column(l, 0, t!("Fecha"), self.px(136), false);
        Self::add_column(l, 1, t!("Operación"), self.px(112), false);
        Self::add_column(l, 2, t!("Resultado"), self.px(160), false);
        Self::add_column(l, 3, t!("Actualización"), self.px(300), false);
        Self::add_column(l, 4, t!("Cliente"), self.px(140), false);
    }

    pub(super) fn setup_black_list(&self) {
        let l = self.h_list_black;
        let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
        send(l, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, ex as isize);
        Self::add_column(l, 0, "KB", self.px(220), false);
    }

    pub(super) fn insert_row_generic(list: HWND, row: i32, cols: &[String]) {
        if cols.is_empty() {
            return;
        }
        let mut t0: Vec<u16> = cols[0].encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let mut it: LVITEMW = std::mem::zeroed();
            it.mask = LIST_VIEW_ITEM_FLAGS(LVIF_TEXT.0);
            it.iItem = row;
            it.iSubItem = 0;
            it.pszText = PWSTR(t0.as_mut_ptr());
            send(list, LVM_INSERTITEMW, 0, &raw const it as isize);
        }
        for (i, t) in cols.iter().enumerate().skip(1) {
            let mut buf: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let mut it: LVITEMW = std::mem::zeroed();
                it.mask = LIST_VIEW_ITEM_FLAGS(LVIF_TEXT.0);
                it.iItem = row;
                it.iSubItem = i as i32;
                it.pszText = PWSTR(buf.as_mut_ptr());
                send(list, LVM_SETITEMTEXTW, row as usize, &raw const it as isize);
            }
        }
    }

    pub(super) fn kb_blocked(&self, kbs: &[String]) -> bool {
        kbs.iter()
            .any(|kb| self.blacklist.iter().any(|b| b.eq_ignore_ascii_case(kb)))
    }

    pub(super) fn estado(&self, idx: usize) -> Option<UpdState> {
        let u = self.updates.get(idx)?;
        Some(match self.view {
            View::Installed => UpdState::Installed,
            View::Hidden => UpdState::Hidden,
            _ => {
                if self.kb_blocked(&u.kbs) {
                    UpdState::Blacklisted
                } else if u.beta {
                    UpdState::Beta
                } else if u.downloaded {
                    UpdState::Downloaded
                } else {
                    UpdState::Pending
                }
            }
        })
    }

    pub(super) fn estado_texto(&self, idx: usize) -> &'static str {
        match self.estado(idx) {
            None => "",
            Some(UpdState::Installed) => t!("Instalada"),
            Some(UpdState::Hidden) => t!("Oculta"),
            Some(UpdState::Blacklisted) => t!("En lista negra"),
            Some(UpdState::Beta) => "Beta",
            Some(UpdState::Downloaded) => t!("Descargada"),
            Some(UpdState::Pending) => t!("Pendiente"),
        }
    }

    pub(super) fn estado_color(&self, idx: usize) -> Option<COLORREF> {
        match self.estado(idx)? {
            UpdState::Installed => Some(col_green()),
            UpdState::Downloaded => Some(col_accent()),
            UpdState::Blacklisted => Some(col_red()),
            UpdState::Hidden => Some(col_muted()),
            UpdState::Beta | UpdState::Pending => None,
        }
    }

    pub(super) fn insert_update_row(&self, row: i32, idx: usize, group_id: i32) {
        let u = &self.updates[idx];
        let chk = self.checked.get(idx).copied().unwrap_or(false);
        // Con LVS_EX_CHECKBOXES la ListView ignora la casilla que se pasa al insertar y la
        // deja vacia: se inserta sin marcar y, si hace falta, se marca despues.
        let state = 1u32 << 12;
        let mut t0: Vec<u16> = u.title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let mut it: LVITEMW = std::mem::zeroed();
            let mut mask = LVIF_TEXT.0 | LVIF_STATE.0;
            if group_id > 0 {
                mask |= LVIF_GROUPID.0;
                it.iGroupId = group_id;
            }
            it.mask = LIST_VIEW_ITEM_FLAGS(mask);
            it.iItem = row;
            it.iSubItem = 0;
            it.state = LIST_VIEW_ITEM_STATE_FLAGS(state);
            it.stateMask = LVIS_STATEIMAGEMASK;
            it.pszText = PWSTR(t0.as_mut_ptr());
            let got = send(
                self.h_list_updates,
                LVM_INSERTITEMW,
                0,
                &raw const it as isize,
            )
            .0 as i32;
            if chk && got >= 0 {
                self.set_check_row(got, true);
            }
        }
        let cols = [
            u.category.clone(),
            if u.kbs.is_empty() {
                "—".to_string()
            } else {
                u.kbs.join(", ")
            },
            u.date.clone(),
            format_size(u.size_mb),
            self.estado_texto(idx).to_string(),
        ];
        for (i, txt) in cols.iter().enumerate() {
            let mut buf: Vec<u16> = txt.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let mut it: LVITEMW = std::mem::zeroed();
                it.mask = LIST_VIEW_ITEM_FLAGS(LVIF_TEXT.0);
                it.iItem = row;
                it.iSubItem = (i + 1) as i32;
                it.pszText = PWSTR(buf.as_mut_ptr());
                send(
                    self.h_list_updates,
                    LVM_SETITEMTEXTW,
                    row as usize,
                    &raw const it as isize,
                );
            }
        }
    }

    pub(super) fn rebuild_update_list(&mut self) {
        self.suppress_check = true;
        let l = self.h_list_updates;
        send(l, LVM_DELETEALLITEMS, 0, 0);
        let flt = self.filter.trim().to_lowercase();
        let kind = self.kind_filter;
        let mut order: Vec<usize> = (0..self.updates.len())
            .filter(|&i| {
                let u = &self.updates[i];
                matches_kind(u, kind)
                    && (flt.is_empty()
                        || u.title.to_lowercase().contains(&flt)
                        || u.kbs.iter().any(|k| k.to_lowercase().contains(&flt))
                        || u.category.to_lowercase().contains(&flt))
            })
            .collect();
        if self.sort_col >= 0 {
            let col = self.sort_col;
            let desc = self.sort_desc;
            let updates = &self.updates;
            order.sort_by(|&a, &b| {
                let ua = &updates[a];
                let ub = &updates[b];
                let ord = match col {
                    0 => ua.title.to_lowercase().cmp(&ub.title.to_lowercase()),
                    1 => ua.category.to_lowercase().cmp(&ub.category.to_lowercase()),
                    2 => ua.kbs.join(",").cmp(&ub.kbs.join(",")),
                    3 => ua.date.cmp(&ub.date),
                    4 => ua
                        .size_mb
                        .partial_cmp(&ub.size_mb)
                        .unwrap_or(Ordering::Equal),
                    5 => {
                        let ea = if self.kb_blocked(&ua.kbs) { "z" } else { "" };
                        let eb = if self.kb_blocked(&ub.kbs) { "z" } else { "" };
                        ea.cmp(eb)
                            .then(i32::from(ua.downloaded).cmp(&i32::from(ub.downloaded)))
                    }
                    _ => Ordering::Equal,
                };
                if desc { ord.reverse() } else { ord }
            });
        }
        self.visible = order;

        // Agrupacion por categoria (como "Group Updates" de WuMgr).
        let grouping = config::Config::load().get_int("GroupUpdates", 0) == 1
            && self.view.mode().is_some()
            && !self.visible.is_empty();
        if grouping {
            send(l, LVM_ENABLEGROUPVIEW, 1, 0);
            self.groups_on = true;
            send(l, LVM_REMOVEALLGROUPS, 0, 0);
        } else if self.groups_on {
            send(l, LVM_REMOVEALLGROUPS, 0, 0);
            send(l, LVM_ENABLEGROUPVIEW, 0, 0);
            self.groups_on = false;
        }
        let mut cats: Vec<(String, i32)> = Vec::new();
        if grouping {
            for &idx in &self.visible {
                let cat = self.updates[idx].category.clone();
                if !cats.iter().any(|(c, _)| *c == cat) {
                    let gid = cats.len() as i32 + 1;
                    cats.push((cat, gid));
                }
            }
            self.group_headers.clear();
            for (cat, _) in &cats {
                let hdr: Vec<u16> = cat.encode_utf16().chain(std::iter::once(0)).collect();
                self.group_headers.push(hdr);
            }
            for (i, (_, gid)) in cats.iter().enumerate() {
                let hdr = &mut self.group_headers[i];
                let mut g: LVGROUP = unsafe { std::mem::zeroed() };
                g.cbSize = size_of::<LVGROUP>() as u32;
                g.mask = LVGF_HEADER | LVGF_GROUPID | LVGF_STATE;
                g.pszHeader = PWSTR(hdr.as_mut_ptr());
                g.cchHeader = (hdr.len() - 1) as i32;
                g.iGroupId = *gid;
                g.stateMask = LVGS_COLLAPSIBLE;
                g.state = LVGS_COLLAPSIBLE;
                g.uAlign = LVGA_HEADER_LEFT;
                send(l, LVM_INSERTGROUP, usize::MAX, &raw const g as isize);
            }
        }
        let vis = self.visible.clone();
        for (row, &idx) in vis.iter().enumerate() {
            let gid = if grouping {
                let cat = &self.updates[idx].category;
                cats.iter().find(|(c, _)| c == cat).map_or(0, |(_, g)| *g)
            } else {
                0
            };
            self.insert_update_row(row as i32, idx, gid);
        }
        self.suppress_check = false;
        self.empty_msg = if self.updates.is_empty() {
            self.base_empty.clone()
        } else if self.visible.is_empty() {
            t!("Ninguna actualización coincide con el filtro.").to_string()
        } else {
            String::new()
        };
        self.refresh_check_all_state();
        self.update_enabled();
        let _ = unsafe { InvalidateRect(Some(self.h_list_updates), None, false) };
    }

    pub(super) fn rebuild_history_list(&mut self) {
        let l = self.h_list_history;
        send(l, LVM_DELETEALLITEMS, 0, 0);
        if self.hist_sort_col >= 0 {
            let col = self.hist_sort_col;
            let desc = self.hist_sort_desc;
            self.history.sort_by(|a, b| {
                let ord = match col {
                    0 => a.date.cmp(&b.date),
                    1 => a.operation.cmp(b.operation),
                    2 => a.result.cmp(&b.result).then(a.hr.cmp(&b.hr)),
                    3 => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    _ => a.client.to_lowercase().cmp(&b.client.to_lowercase()),
                };
                if desc { ord.reverse() } else { ord }
            });
        }
        for (row, h) in self.history.iter().enumerate() {
            let res = if h.hr != 0 {
                format!("{} (0x{:08X})", h.result, h.hr)
            } else {
                h.result.to_string()
            };
            let cols = [
                h.date.clone(),
                h.operation.to_string(),
                res,
                h.title.clone(),
                h.client.clone(),
            ];
            Self::insert_row_generic(l, row as i32, &cols);
        }
        let _ = unsafe { InvalidateRect(Some(l), None, false) };
    }

    pub(super) fn rebuild_black_list(&self) {
        let l = self.h_list_black;
        send(l, LVM_DELETEALLITEMS, 0, 0);
        let items = self.blacklist.clone();
        for (row, kb) in items.iter().enumerate() {
            let cols = [kb.clone()];
            Self::insert_row_generic(l, row as i32, &cols);
        }
        let _ = unsafe { InvalidateRect(Some(l), None, false) };
        self.invalidate_nav();
    }
}
