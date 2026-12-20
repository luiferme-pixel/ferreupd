//! Opciones (pestana Options + Auto Update) (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn refresh_options_view(&mut self) {
        self.options_loading = true;
        let cfg = config::Config::load();
        let set_chk = |h: HWND, v: bool| unsafe {
            SendMessageW(
                h,
                BM_SETCHECK,
                Some(WPARAM(usize::from(v))),
                Some(LPARAM(0)),
            );
        };
        let chk = |h: HWND| send(h, BM_GETCHECK, 0, 0).0 != 0;
        let offline = cfg.get_int("Offline", 0) == 1;
        set_chk(self.h_chk_offline, offline);
        set_chk(self.h_chk_cabdl, cfg.get_int("Download", 0) == 1);
        set_chk(self.h_chk_manual, cfg.get_int("Manual", 0) == 1);
        set_chk(self.h_chk_superseded, cfg.get_int("IncludeOld", 0) == 1);
        set_chk(self.h_chk_group, cfg.get_int("GroupUpdates", 0) == 1);
        set_chk(self.h_chk_autostart, cfg.get_int("AutoRun", 0) == 1);
        let au_idx = cfg.get_int("AutoUpdate", 0).clamp(0, 3);
        send(self.h_cmb_autocheck, CB_SETCURSEL, au_idx as usize, 0);
        let lang_idx = crate::i18n::parse_pref(&cfg.get("Language", "auto")).map_or(0, |i| i + 1);
        send(self.h_cmb_lang, CB_SETCURSEL, lang_idx, 0);
        send(self.h_cmb_theme, CB_SETCURSEL, self.theme_mode.index(), 0);
        // `schtasks` tarda; se consulta una vez y despues de cambiar la opcion.
        let skipuac = *self
            .skipuac_state
            .get_or_insert_with(tweaks::skipuac_installed);
        set_chk(self.h_chk_nouac, skipuac);
        self.refresh_source_combo();
        // Lo ultimo que se aplico manda; si no consta, lo que dijo la ultima busqueda.
        let ms = match cfg.get("MSUpdate", "").as_str() {
            "1" => true,
            "0" => false,
            _ => self.available_services.iter().any(|s| is_ms_update(s)),
        };
        set_chk(self.h_chk_msupd, ms);
        let drv = tweaks::get_drivers();
        unsafe {
            SendMessageW(
                self.h_chk_drivers,
                BM_SETCHECK,
                Some(WPARAM(drv as usize)),
                Some(LPARAM(0)),
            );
        }
        set_chk(self.h_chk_store, tweaks::get_store_au());
        let (au, day, time) = tweaks::get_au();
        // Todos desmarcados primero: si se cancela el UAC tras pulsar otro radio, este
        // seguiria marcado junto al que dice el registro.
        for h in [
            self.h_rad_default,
            self.h_rad_disable,
            self.h_rad_notify,
            self.h_rad_download,
            self.h_rad_sched,
        ] {
            send(h, BM_SETCHECK, 0, 0);
        }
        let rad = match au {
            tweaks::AuOption::Disabled => self.h_rad_disable,
            tweaks::AuOption::Notification => self.h_rad_notify,
            tweaks::AuOption::Download => self.h_rad_download,
            tweaks::AuOption::Scheduled => self.h_rad_sched,
            _ => self.h_rad_default,
        };
        send(rad, BM_SETCHECK, 1, 0);
        send(self.h_cmb_day, CB_SETCURSEL, day as usize, 0);
        send(self.h_cmb_time, CB_SETCURSEL, time as usize, 0);
        let dis_au = au == tweaks::AuOption::Disabled;
        let dis_fac = tweaks::get_disable_au() == 1;
        let blk = tweaks::get_block_ms() == 1;
        let hidewu = tweaks::get_hide_page();
        set_chk(self.h_chk_disableau, dis_fac);
        set_chk(self.h_chk_blockms, blk);
        set_chk(self.h_chk_hidewu, hidewu || (dis_au && dis_fac));
        let r = self.respect;
        let prov = self.provisioned;
        unsafe {
            let en = |h: HWND, v: bool| {
                let _ = EnableWindow(h, v && !prov);
            };
            en(self.h_chk_offline, true);
            en(self.h_chk_cabdl, offline);
            en(self.h_btn_cabdl, true);
            en(self.h_cmb_source, !offline);
            en(self.h_chk_manual, true);
            en(self.h_chk_superseded, true);
            en(self.h_chk_msupd, true);
            en(self.h_chk_drivers, true);
            en(self.h_chk_store, true);
            en(self.h_chk_autostart, true);
            en(self.h_cmb_autocheck, true);
            en(self.h_chk_nouac, true);
            en(self.h_chk_group, true);
            en(self.h_chk_blockms, true);
            en(self.h_cmb_lang, true);
            en(self.h_cmb_theme, true);
            en(self.h_rad_default, true);
            en(self.h_rad_disable, true);
            let full = r == tweaks::Respect::Full;
            en(self.h_rad_notify, full);
            en(self.h_rad_download, full);
            en(self.h_rad_sched, full);
            // Dia y hora solo tienen sentido con "instalacion programada" (como WuMgr).
            let sched = au == tweaks::AuOption::Scheduled;
            en(self.h_cmb_day, full && sched);
            en(self.h_cmb_time, full && sched);
            let fac_en = match r {
                tweaks::Respect::Full => dis_au,
                tweaks::Respect::Partial => dis_au && blk,
                _ => false,
            };
            en(self.h_chk_disableau, fac_en);
            en(self.h_chk_hidewu, !dis_fac);
        }
        // Si el check visual de hidewu quedo forzado, evitar que se desmarque por accidente.
        if dis_au && dis_fac && !chk(self.h_chk_hidewu) {
            set_chk(self.h_chk_hidewu, true);
        }
        self.options_loading = false;
        self.refresh_cab_status();
        if self.view == View::Options {
            self.invalidate();
        }
    }

    pub(super) fn refresh_source_combo(&self) {
        let cfg = config::Config::load();
        let offline = cfg.get_int("Offline", 0) == 1;
        let current = if offline {
            String::new()
        } else {
            cfg.get("Source", "")
        };
        let mut services = source_services(&self.available_services, &cfg);
        if services.is_empty() {
            services = vec!["Windows Update".to_string()];
        }
        // El origen guardado aunque ya no este registrado: la casilla tiene que mostrar el
        // que usara la busqueda (que dira que no existe), no otro que no se ha elegido.
        if !current.is_empty() && !services.iter().any(|s| s.eq_ignore_ascii_case(&current)) {
            services.push(current.clone());
        }
        send(self.h_cmb_source, CB_RESETCONTENT, 0, 0);
        let mut sel = 0usize;
        for (i, s) in services.iter().enumerate() {
            add_combo_string(self.h_cmb_source, s);
            if !current.is_empty() && s.eq_ignore_ascii_case(&current) {
                sel = i;
            }
        }
        send(self.h_cmb_source, CB_SETCURSEL, sel, 0);
    }

    pub(super) fn refresh_cab_status(&mut self) {
        let p = config::cab_path();
        self.cab_status = match std::fs::metadata(&p) {
            Ok(m) => format!(
                "wsusscn2.cab: {} MB · {}",
                crate::i18n::num1(m.len() as f64 / 1_048_576.0),
                m.modified()
                    .ok()
                    .map(|t| {
                        chrono::DateTime::<chrono::Local>::from(t)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default()
            ),
            Err(_) => t!("wsusscn2.cab: no descargado").to_string(),
        };
        if self.view == View::Options {
            self.invalidate();
        }
    }

    pub(super) fn on_option_checkbox(&mut self, id: i32) {
        if self.options_loading {
            return;
        }
        let h = match id {
            ID_CHK_OFFLINE => self.h_chk_offline,
            ID_CHK_CABDL => self.h_chk_cabdl,
            ID_CHK_MANUAL => self.h_chk_manual,
            ID_CHK_SUPERSEDED => self.h_chk_superseded,
            ID_CHK_GROUP => self.h_chk_group,
            ID_CHK_AUTOSTART => self.h_chk_autostart,
            _ => return,
        };
        let on = send(h, BM_GETCHECK, 0, 0).0 != 0;
        let mut cfg = config::Config::load();
        let key = match id {
            ID_CHK_OFFLINE => "Offline",
            ID_CHK_CABDL => "Download",
            ID_CHK_MANUAL => "Manual",
            ID_CHK_SUPERSEDED => "IncludeOld",
            ID_CHK_GROUP => "GroupUpdates",
            _ => "AutoRun",
        };
        if id == ID_CHK_AUTOSTART
            && let Err(e) = tweaks::set_autostart(on)
        {
            // No se guarda ni se toca la bandeja: el autoarranque sigue como estaba.
            msgbox(
                Some(self.hwnd),
                &tf!("No se pudo cambiar el autoarranque:\n{e}"),
                t!("ferreupd — Opciones"),
                MB_OK | MB_ICONERROR,
            );
            self.refresh_options_view();
            return;
        }
        cfg.set(key, if on { "1" } else { "0" });
        let _ = cfg.save();
        match id {
            ID_CHK_GROUP => {
                self.rebuild_update_list();
            }
            ID_CHK_AUTOSTART => {
                self.tray_visible = on || self.start_tray;
                self.tray_wanted = self.tray_visible;
                if self.tray_visible {
                    self.tray_add();
                } else {
                    self.tray_remove();
                }
            }
            _ => {}
        }
        self.log_line(&tf!("Opción {key} = {}", i32::from(on)));
        self.refresh_options_view();
    }

    pub(super) fn on_option_tweak(&mut self, id: i32) {
        if self.options_loading {
            return;
        }
        let checked = |h: HWND| send(h, BM_GETCHECK, 0, 0).0 != 0;
        match id {
            ID_CHK_MSUPD => {
                // "MSUpdate" se guarda al aplicarse de verdad (record_token), no antes:
                // si se cancela el UAC no debe quedar marcado.
                let on = checked(self.h_chk_msupd);
                self.apply_tokens(
                    if on {
                        t!("Registrar Microsoft Update")
                    } else {
                        t!("Quitar Microsoft Update")
                    },
                    &[format!("msupdate={}", i32::from(on))],
                );
            }
            ID_CHK_DRIVERS => {
                let st = send(self.h_chk_drivers, BM_GETCHECK, 0, 0).0 as u32;
                self.apply_tokens(
                    t!("Cambiar la inclusión de controladores"),
                    &[format!("drivers={st}")],
                );
            }
            ID_CHK_STORE => {
                let on = checked(self.h_chk_store);
                self.apply_tokens(
                    t!("Cambiar la actualización automática de Store"),
                    &[format!("storeau={}", i32::from(on))],
                );
            }
            ID_CHK_HIDEWU => {
                let on = checked(self.h_chk_hidewu);
                if tweaks::get_disable_au() == 1 && !on {
                    // Como WuMgr: con los facilitadores desactivados no se puede volver a mostrar.
                    self.refresh_options_view();
                    return;
                }
                self.apply_tokens(
                    t!("Cambiar la visibilidad de la página de Windows Update"),
                    &[format!("hidewu={}", i32::from(on))],
                );
            }
            ID_CHK_NOUAC => {
                let on = checked(self.h_chk_nouac);
                self.apply_tokens(
                    if on {
                        t!("Crear la tarea programada sin UAC")
                    } else {
                        t!("Eliminar la tarea programada sin UAC")
                    },
                    &[format!("skipuac={}", i32::from(on))],
                );
            }
            ID_CHK_DISABLEAU => {
                let on = checked(self.h_chk_disableau);
                if on {
                    self.apply_tokens(
                        t!("Desactivar los facilitadores de actualización"),
                        &["disableau=1".to_string(), "hidewu=1".to_string()],
                    );
                } else {
                    self.apply_tokens(
                        t!("Reactivar los facilitadores de actualización"),
                        &["disableau=0".to_string()],
                    );
                }
            }
            ID_CHK_BLOCKMS => {
                let on = checked(self.h_chk_blockms);
                let rad_dis = checked(self.h_rad_disable);
                if !on
                    && self.respect == tweaks::Respect::Partial
                    && rad_dis
                    && !checked(self.h_chk_disableau)
                {
                    let r = msgbox(
                        Some(self.hwnd),
                        t!(
                            "En Windows Pro, «Deshabilitar actualización automática» solo es efectivo si también se desactivan los facilitadores de actualización.\n\nSí = desactivar los facilitadores\nNo = volver a «Automática (predeterminada)»\nCancelar = mantener el bloqueo"),
                        "ferreupd",
                        MB_YESNOCANCEL | MB_ICONQUESTION,
                    )
                    .0;
                    match r {
                        6 => {
                            self.apply_tokens(
                                t!("Bloquear servidores de Windows Update"),
                                &[
                                    "blockms=0".to_string(),
                                    "disableau=1".to_string(),
                                    "hidewu=1".to_string(),
                                ],
                            );
                        }
                        7 => {
                            self.apply_tokens(
                                t!("Volver a Auto Update automático"),
                                &["blockms=0".to_string(), "au=0".to_string()],
                            );
                        }
                        _ => {
                            self.refresh_options_view();
                        }
                    }
                } else {
                    self.apply_tokens(
                        t!("Bloquear acceso a servidores de Windows Update"),
                        &[format!("blockms={}", i32::from(on))],
                    );
                }
            }
            _ => {}
        }
    }

    pub(super) fn on_au_radio(&mut self, id: i32) {
        if self.options_loading {
            return;
        }
        // Solo el que ha quedado marcado (un clic o Espacio lo marcan antes de avisar).
        let h = match id {
            ID_RAD_AU_DEFAULT => self.h_rad_default,
            ID_RAD_AU_DISABLE => self.h_rad_disable,
            ID_RAD_AU_NOTIFY => self.h_rad_notify,
            ID_RAD_AU_DOWNLOAD => self.h_rad_download,
            _ => self.h_rad_sched,
        };
        if send(h, BM_GETCHECK, 0, 0).0 != 1 {
            return;
        }
        let day = send(self.h_cmb_day, CB_GETCURSEL, 0, 0).0.max(0) as u32;
        let time = send(self.h_cmb_time, CB_GETCURSEL, 0, 0).0.max(0) as u32;
        let fac_on = tweaks::get_disable_au() == 1;
        match id {
            ID_RAD_AU_DEFAULT => {
                let mut t = vec!["au=0".to_string()];
                if fac_on {
                    t.push("disableau=0".to_string());
                }
                self.apply_tokens(t!("Auto Update: automática"), &t);
            }
            ID_RAD_AU_DISABLE => {
                let blk = send(self.h_chk_blockms, BM_GETCHECK, 0, 0).0 != 0;
                let mut t = vec!["au=1".to_string()];
                let need_fac = match self.respect {
                    tweaks::Respect::Full => false,
                    tweaks::Respect::Partial => !blk,
                    _ => true,
                };
                if need_fac {
                    t.push("disableau=1".to_string());
                    t.push("hidewu=1".to_string());
                }
                self.apply_tokens(t!("Deshabilitar actualización automática"), &t);
            }
            ID_RAD_AU_NOTIFY => {
                let mut t = vec!["au=2".to_string()];
                if fac_on {
                    t.push("disableau=0".to_string());
                }
                self.apply_tokens(t!("Auto Update: solo notificar"), &t);
            }
            ID_RAD_AU_DOWNLOAD => {
                let mut t = vec!["au=3".to_string()];
                if fac_on {
                    t.push("disableau=0".to_string());
                }
                self.apply_tokens(t!("Auto Update: solo descargar"), &t);
            }
            ID_RAD_AU_SCHED => {
                let mut t = vec![format!("au=4,day={day},time={time}")];
                if fac_on {
                    t.push("disableau=0".to_string());
                }
                self.apply_tokens(t!("Auto Update: instalación programada"), &t);
            }
            _ => {}
        }
    }

    pub(super) fn on_au_sched_combo(&mut self) {
        if self.options_loading {
            return;
        }
        if send(self.h_rad_sched, BM_GETCHECK, 0, 0).0 == 0 {
            return;
        }
        let day = send(self.h_cmb_day, CB_GETCURSEL, 0, 0).0.max(0) as u32;
        let time = send(self.h_cmb_time, CB_GETCURSEL, 0, 0).0.max(0) as u32;
        self.apply_tokens(
            t!("Programar la instalación automática"),
            &[format!("au=4,day={day},time={time}")],
        );
    }

    pub(super) fn on_autocheck_changed(&mut self) {
        if self.options_loading {
            return;
        }
        let idx = send(self.h_cmb_autocheck, CB_GETCURSEL, 0, 0).0.clamp(0, 3) as i32;
        let mut cfg = config::Config::load();
        cfg.set("AutoUpdate", &idx.to_string());
        let _ = cfg.save();
        self.auto_check = idx;
        self.log_line(&tf!("Búsqueda automática: {idx}"));
    }

    pub(super) fn on_source_changed(&mut self) {
        if self.options_loading {
            return;
        }
        // El texto del elemento elegido, no su posicion en otra lista: el desplegable se
        // llena filtrado (sin Microsoft Update si se ha dado de baja) y la posicion en
        // `available_services` podria ser la de otro origen.
        let name = combo_selected_text(self.h_cmb_source);
        if name.is_empty() {
            return;
        }
        let mut cfg = config::Config::load();
        cfg.set("Source", &name);
        let _ = cfg.save();
        self.log_line(&tf!("Origen en línea: {name}"));
    }

    pub(super) fn action_download_cab(&mut self) {
        if self.is_busy() {
            return;
        }
        let Some(ag) = self.agent.clone() else {
            return;
        };
        self.op_total = 0;
        self.op_label = t!("Descargando wsusscn2.cab").to_string();
        self.set_busy(true);
        self.set_status(t!("Descargando wsusscn2.cab (catálogo offline)…").to_string());
        if !ag.download_cab() {
            self.set_busy(false);
            self.set_status(t!("No se pudo enviar la orden al agente.").to_string());
        }
    }

    pub(super) fn action_links(&mut self) {
        if self.view.mode().is_none() {
            return;
        }
        let keys = self.active_keys();
        if keys.is_empty() {
            self.set_status(t!("Marca al menos una actualización.").to_string());
            return;
        }
        let mut lines: Vec<String> = Vec::new();
        let mut con_enlaces = 0usize;
        for k in &keys {
            if let Some(u) = self.updates.iter().find(|u| u.matches_key(k)) {
                let kb = if u.kbs.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", u.kbs.join(", "))
                };
                lines.push(format!("{}{}", u.title, kb));
                if u.downloads.is_empty() {
                    lines.push(t!("  (sin enlaces de descarga)").to_string());
                } else {
                    con_enlaces += 1;
                    for d in &u.downloads {
                        lines.push(format!("  {d}"));
                    }
                }
                lines.push(String::new());
            }
        }
        let text = lines.join("\r\n");
        if set_clipboard(self.hwnd, &text) {
            let n_upd = count_label(keys.len(), t!("actualización"), t!("actualizaciones"));
            self.set_status(tf!(
                "Enlaces copiados al portapapeles ({}, {} con URL)",
                n_upd,
                con_enlaces
            ));
            self.log_line(&tf!("Enlaces copiados al portapapeles ({})", n_upd));
        } else {
            msgbox(
                Some(self.hwnd),
                t!("No se pudo acceder al portapapeles."),
                "ferreupd",
                MB_OK | MB_ICONERROR,
            );
        }
    }

    pub(super) fn action_copy_rows(&mut self) {
        if self.view.mode().is_none() {
            return;
        }
        let mut lines = Vec::new();
        // LVM_GETNEXTITEM busca DESPUES del indice dado (-1 = desde el principio).
        let mut row = -1i32;
        loop {
            let next = send(
                self.h_list_updates,
                LVM_GETNEXTITEM,
                row as isize as usize,
                LVNI_SELECTED as isize,
            )
            .0 as i32;
            if next < 0 {
                break;
            }
            row = next;
            if let Some(&idx) = self.visible.get(row as usize)
                && let Some(u) = self.updates.get(idx)
            {
                lines.push(format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    u.title,
                    u.category,
                    u.kbs.join(", "),
                    u.date,
                    format_size(u.size_mb),
                    self.estado_texto(idx)
                ));
            }
        }
        if lines.is_empty() {
            return;
        }
        if set_clipboard(self.hwnd, &lines.join("\r\n")) {
            self.set_status(tf!("{} fila(s) copiadas al portapapeles", lines.len()));
        }
    }

    pub(super) fn action_cancel(&mut self) {
        if !self.is_busy() {
            return;
        }
        if let Some(ag) = &self.agent {
            ag.request_cancel();
            self.set_status(t!("Cancelando…").to_string());
        }
    }

    pub(super) fn refuse_option_while_busy(&mut self) {
        self.set_status(
            t!("Espera a que termine la operación en curso para cambiar las opciones.").into(),
        );
        self.refresh_options_view();
        self.refresh_tools_view();
    }

    pub(super) fn action_wuauserv(&mut self) {
        if self.is_busy() {
            return;
        }
        let running = tweaks::service_state("wuauserv").is_ok_and(|s| s == 4);
        let (verb, token) = if running {
            (
                t!("Detener el servicio Windows Update"),
                "wuauserv=0".to_string(),
            )
        } else {
            (
                t!("Iniciar el servicio Windows Update"),
                "wuauserv=1".to_string(),
            )
        };
        self.apply_tokens(verb, &[token]);
        self.refresh_tools_view();
    }

    pub(super) fn action_about(&self) {
        let text = tf!(
            "ferreupd {}\n\nPort a Rust de WuMgr (© DavidXanatos 2018-2020), usando la API COM de Windows Update (WUA).\n\nLicencia: GPL-3.0, sin ninguna garantía.\nInterfaz Win32 nativa, sin dependencias externas.\n\nCapacidades: búsqueda en línea/offline (wsusscn2.cab), Microsoft Update, drivers, superseded, descarga/instalación manual (wusa/msiexec/DISM), Auto Update (notificar/descargar/programar/deshabilitar), facilitadores, bloqueo de servidores WU, lista negra, ocultar/mostrar, historial, diagnóstico CBS, bandeja del sistema, búsqueda automática, línea de comandos.",
            env!("CARGO_PKG_VERSION")
        );
        msgbox(
            Some(self.hwnd),
            &text,
            t!("Acerca de ferreupd"),
            MB_OK | MB_ICONINFORMATION,
        );
    }

    pub(super) fn load_tools(&mut self) {
        let mut tools: Vec<ToolDef> = Vec::new();
        let base = tweaks::exe_path()
            .parent()
            .map(|p| p.join("Tools"))
            .unwrap_or_default();
        if let Ok(rd) = std::fs::read_dir(&base) {
            let mut dirs: Vec<PathBuf> = rd
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.path())
                .collect();
            dirs.sort();
            for dir in dirs {
                let name_dir = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let ini_path = dir.join(format!("{name_dir}.ini"));
                // Como config.ini: UTF-8, UTF-16 o ANSI (los de WuMgr suelen ser ANSI).
                if let Ok(bytes) = std::fs::read(&ini_path) {
                    let txt = config::decode_text(&bytes);
                    for (label, name, exec, silent) in parse_tool_ini(&txt, &name_dir) {
                        tools.push(ToolDef {
                            label,
                            name,
                            dir: dir.clone(),
                            exec,
                            silent,
                        });
                    }
                }
            }
        }
        tools.truncate(TOOL_SLOTS);
        self.tools_visible = tools.len();
        let in_tools = self.view == View::Tools;
        for (i, h) in self.tool_btns.iter().enumerate() {
            let t = tools.get(i);
            let _ = unsafe {
                ShowWindow(
                    *h,
                    if in_tools && t.is_some() {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                )
            };
            let label = t.map(|x| truncate(&x.label, 26)).unwrap_or_default();
            set_text(*h, &label);
        }
        self.tools = tools;
    }

    pub(super) fn refresh_tools_view(&mut self) {
        let state = tweaks::service_state("wuauserv");
        // Se decide por el estado (4 = SERVICE_RUNNING), no por el texto mostrado.
        let running = matches!(state, Ok(4));
        let svc = match state {
            Ok(4) => t!("En ejecución").to_string(),
            Ok(_) => t!("Detenido").to_string(),
            Err(_) => t!("Desconocido").to_string(),
        };
        let start = match tweaks::service_start_type("wuauserv") {
            Some(2) => t!("Automático").to_string(),
            Some(3) => "Manual".to_string(),
            Some(4) => t!("Deshabilitado").to_string(),
            Some(x) => format!("{x}"),
            None => "?".to_string(),
        };
        set_text(
            self.h_btn_wuauserv,
            if running {
                t!("Detener servicio Windows Update")
            } else {
                t!("Iniciar servicio Windows Update")
            },
        );
        let tools_dir = tweaks::exe_path()
            .parent()
            .map(|p| p.join("Tools"))
            .unwrap_or_default();
        self.tool_status = tf!(
            "Servicio Windows Update (wuauserv): {svc} · inicio {start} · carpeta de herramientas: {}",
            tools_dir.display()
        );
        self.load_tools();
        let log_text = self.log.join("\n");
        set_multiline(self.h_edit_log, &log_text);
        if self.view == View::Tools {
            self.invalidate();
        }
    }

    pub(super) fn run_tool(&mut self, i: usize) {
        let Some(t) = self.tools.get(i).cloned() else {
            return;
        };
        // Como administrador solo se ejecuta lo que esta en una carpeta que solo pueden
        // cambiar los administradores: si no, cualquier programa del usuario podria
        // cambiar la herramienta (o su .ini) para que se ejecute con privilegios.
        let dir = if self.is_admin {
            crate::trust::admin_only_real(std::path::Path::new(&t.dir))
        } else {
            Some(t.dir.clone())
        };
        let Some(dir) = dir else {
            msgbox(
                Some(self.hwnd),
                &tf!(
                    "«{}» está en una carpeta que pueden modificar usuarios sin permisos de administrador ({}). Por seguridad, esta ventana de administrador no la ejecuta: ábrela desde una ventana normal o mueve ferreupd a Archivos de programa.",
                    t.name,
                    t.dir.display()
                ),
                t!("ferreupd — Herramientas"),
                MB_OK | MB_ICONWARNING,
            );
            return;
        };
        // La orden puede nombrar programas de la carpeta de la herramienta (comprobada arriba).
        let r = cmd_c(&t.exec)
            .env_remove("NoDefaultCurrentDirectoryInExePath")
            .current_dir(&dir)
            .creation_flags(if t.silent { CREATE_NO_WINDOW.0 } else { 0 })
            .spawn();
        match r {
            Ok(_) => {
                self.log_line(&tf!("Herramienta ejecutada: {} ({})", t.name, t.exec));
                self.set_status(tf!("Ejecutando herramienta: {}", t.name));
            }
            Err(e) => {
                msgbox(
                    Some(self.hwnd),
                    &tf!("No se pudo ejecutar «{}»:\n{e}", t.name),
                    t!("ferreupd — Herramientas"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }

    pub(super) fn log_line(&mut self, s: &str) {
        let line = format!("{} {}", chrono::Local::now().format("%H:%M:%S"), s);
        self.log.push(line);
        if self.log.len() > 300 {
            let excess = self.log.len() - 300;
            self.log.drain(0..excess);
        }
        if self.view == View::Tools {
            let txt = self.log.join("\n");
            set_multiline(self.h_edit_log, &txt);
        }
    }
}
