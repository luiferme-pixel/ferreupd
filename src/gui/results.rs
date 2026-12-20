//! Resultados de hilos (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn on_job_done(&mut self, r: JobResult) {
        match r {
            JobResult::History(res) => {
                self.set_busy(false);
                self.handle_history(res);
            }
            JobResult::Diag(res) => {
                self.set_busy(false);
                match res {
                    Ok(txt) => {
                        self.diag_text = txt;
                        set_multiline(self.h_edit_diag, &self.diag_text);
                        self.set_status(t!("Análisis de CBS.log completado").to_string());
                        self.log_line(t!("Análisis de CBS.log completado"));
                    }
                    Err(e) => {
                        self.diag_text = tf!("No se pudo analizar CBS.log:\n{e}");
                        set_multiline(self.h_edit_diag, &self.diag_text);
                        self.set_status(t!("Error al analizar CBS.log").to_string());
                    }
                }
            }
        }
    }

    pub(super) fn handle_history(&mut self, res: Result<Vec<wu::HistoryEntry>, String>) {
        match res {
            Ok(list) => {
                let n = list.len();
                self.history = list;
                self.history_loaded = true;
                self.history_msg = if n == 0 {
                    t!("Sin entradas en el historial.").to_string()
                } else {
                    String::new()
                };
                self.rebuild_history_list();
                self.set_status(tf!(
                    "Historial: {}",
                    count_label(n, t!("entrada"), t!("entradas"))
                ));
                self.invalidate_nav();
            }
            Err(e) => {
                self.history_msg = tf!("No se pudo leer el historial:\n{e}");
                self.rebuild_history_list();
                self.set_status(tf!("Error al leer el historial: {e}"));
            }
        }
    }

    pub(super) fn on_agent_event(&mut self, ev: AgentEvent) {
        match ev {
            AgentEvent::Search {
                res,
                cancelled,
                ms,
                lists_lost,
            } => self.on_search_done(res, cancelled, ms, lists_lost),
            AgentEvent::Op {
                kind,
                res,
                cancelled,
                snapshot,
            } => self.on_op_done(kind, res, cancelled, snapshot),
            AgentEvent::Hide {
                hidden,
                res,
                snapshot,
            } => self.on_hide_done(hidden, res, snapshot),
            AgentEvent::Cab { res, cancelled } => self.on_cab_done(res, cancelled),
            AgentEvent::Note(n) => {
                self.log_line(&n);
                self.set_status(n);
            }
        }
    }

    pub(super) fn on_search_done(
        &mut self,
        res: Result<wu::SearchSnapshot, String>,
        cancelled: bool,
        ms: u128,
        lists_lost: bool,
    ) {
        self.set_busy(false);
        let now = chrono::Local::now();
        // El agente ya no tiene la lista anterior (p. ej. se dio de baja el catalogo offline
        // y la descarga del nuevo fallo): se vacia tambien aqui, para no ofrecer acciones
        // sobre actualizaciones que el agente ya no conoce.
        if res.is_err() && lists_lost {
            self.apply_snapshot(wu::SearchSnapshot::default());
            self.cache = Default::default();
            self.counts = [None, None, None];
            self.invalidate_nav();
        }
        match res {
            Ok(snap) => {
                if let Some(w) = &snap.warning {
                    self.log_line(w);
                }
                let np = snap.pending.len();
                let ni = snap.installed.len();
                let nh = snap.hidden.len();
                self.apply_snapshot(snap);
                let secs = crate::i18n::num1(ms as f64 / 1000.0);
                let pend = count_label(np, t!("pendiente"), t!("pendientes"));
                let inst = count_label(ni, t!("instalada"), t!("instaladas"));
                let hid = count_label(nh, t!("oculta"), t!("ocultas"));
                self.set_status(tf!(
                    "{} · {} · {} · {secs} s · actualizado {}",
                    pend,
                    inst,
                    hid,
                    now.format("%H:%M")
                ));
                self.log_line(&tf!(
                    "Búsqueda completada: {}, {}, {} ({secs} s)",
                    pend,
                    inst,
                    hid,
                ));
                let mut cfg = config::Config::load();
                cfg.set("LastCheck", &now.format("%Y-%m-%d %H:%M:%S").to_string());
                let _ = cfg.save();
                self.last_check = Some(now.naive_local());
                self.auto_retry_after = None;
                self.sys = info::get();
                self.refresh_options_view();
                if self.tray_visible && np > 0 {
                    self.maybe_balloon_pending(np);
                }
                self.maybe_run_elevated();
            }
            Err(_e) if cancelled => {
                self.set_status(t!("Búsqueda cancelada.").to_string());
                self.log_line(t!("Búsqueda cancelada"));
                // La accion elevada que esperaba esta busqueda se descarta: no debe
                // ejecutarse mas tarde, tras otra busqueda, sin volver a preguntar.
                if let Some(req) = self.pending_elev.take() {
                    self.log_line(&tf!("Acción «{}» cancelada", req.action));
                }
                if self.updates.is_empty()
                    && let Some(m) = self.view.mode()
                {
                    self.base_empty = empty_text(m).to_string();
                    self.rebuild_update_list();
                }
            }
            Err(e) => {
                self.log_line(&tf!("Error de búsqueda: {e}"));
                self.set_status(tf!("Error al buscar actualizaciones: {e}"));
                self.base_empty = tf!("No se pudo consultar Windows Update:\n{e}");
                if self.view.mode().is_some() && self.updates.is_empty() {
                    self.rebuild_update_list();
                }
                if let Some(req) = self.pending_elev.take() {
                    msgbox(
                        Some(self.hwnd),
                        &tf!(
                            "No se pudo completar la búsqueda necesaria para la acción «{}»:\n{e}",
                            req.action
                        ),
                        "ferreupd",
                        MB_OK | MB_ICONERROR,
                    );
                } else if self.search_silent {
                    // Busqueda automatica (o con la ventana en la bandeja): sin ventanas
                    // modales que se apilen mientras nadie mira; se reintenta en una hora.
                    self.auto_retry_after = Some(Instant::now() + Duration::from_secs(3600));
                } else {
                    msgbox(
                        Some(self.hwnd),
                        &tf!("No se pudo consultar Windows Update:\n\n{e}"),
                        "ferreupd",
                        MB_OK | MB_ICONERROR,
                    );
                }
                self.refresh_options_view();
            }
        }
    }

    pub(super) fn apply_snapshot(&mut self, snap: wu::SearchSnapshot) {
        let n0 = snap.pending.len();
        let n1 = snap.installed.len();
        let n2 = snap.hidden.len();
        self.counts = [Some(n0), Some(n1), Some(n2)];
        self.cache[0] = Some(Cached {
            updates: snap.pending,
            checked: vec![false; n0],
        });
        self.cache[1] = Some(Cached {
            updates: snap.installed,
            checked: vec![false; n1],
        });
        self.cache[2] = Some(Cached {
            updates: snap.hidden,
            checked: vec![false; n2],
        });
        if !snap.services.is_empty() {
            self.available_services = snap.services;
            // La lista nueva ya dice si Microsoft Update esta registrado (tambien si se
            // cambio fuera de ferreupd): lo guardado al aplicar la opcion deja de mandar.
            let mut cfg = config::Config::load();
            if !cfg.get("MSUpdate", "").is_empty() {
                cfg.set("MSUpdate", "");
                let _ = cfg.save();
            }
        }
        if let Some(m) = self.view.mode()
            && let Some(c) = self.cache[m].clone()
        {
            self.updates = c.updates;
            self.checked = c.checked;
            self.base_empty = empty_text(m).to_string();
            self.rebuild_update_list();
        }
        self.refresh_source_combo();
        self.invalidate_nav();
        self.layout();
    }

    pub(super) fn on_progress(&mut self, msg: &ProgressMsg) {
        if !self.is_busy() {
            return;
        }
        if msg.index < 0 {
            if msg.percent >= 0 {
                self.set_progress_determinate(msg.percent);
                self.set_status(tf!(
                    "Descargando catálogo offline wsusscn2.cab… {}%",
                    msg.percent
                ));
            } else {
                self.set_progress_marquee();
                self.set_status(self.op_label.clone());
            }
            return;
        }
        let label = if self.op_label.is_empty() {
            t!("Procesando").to_string()
        } else {
            self.op_label.clone()
        };
        let pct = if msg.percent >= 0 {
            self.set_progress_determinate(msg.percent);
            msg.percent
        } else {
            msg.cur_percent
        };
        let idx = msg.index + 1;
        let total = self.op_total.max(1);
        self.set_status(format!("{}… {}/{} · {}%", label, idx, total, pct.max(0)));
    }

    pub(super) fn on_op_done(
        &mut self,
        kind: OpKind,
        res: Result<wu::OpReport, String>,
        cancelled: bool,
        snapshot: Option<wu::SearchSnapshot>,
    ) {
        self.set_busy(false);
        if let Some(s) = snapshot {
            self.apply_snapshot(s);
        }
        let label = kind.label();
        let mut retry: Vec<wu::UpdateKey> = Vec::new();
        match res {
            // Cancelada sin nada que contar: basta con la barra de estado. Si alguna
            // actualizacion llego a completarse o hace falta reiniciar, se muestra el informe.
            Ok(rep)
                if (cancelled || rep.call_result == OpResult::Aborted)
                    && !rep.reboot_required
                    && !rep.items.iter().any(|i| i.result.succeeded()) =>
            {
                self.set_status(tf!("{label}: cancelada"));
                self.log_line(&tf!("{label}: operación cancelada"));
            }
            Ok(rep) => {
                let txt = format_op_report(label, &rep);
                if report_ok(&rep) {
                    msgbox(
                        Some(self.hwnd),
                        &txt,
                        &format!("ferreupd — {label}"),
                        MB_OK | MB_ICONINFORMATION,
                    );
                } else {
                    let again = failed_keys(&rep, &self.last_op_keys);
                    let details = self.op_diagnostic(label, Some(&rep), None);
                    let n_failed = rep.items.iter().filter(|i| item_failed(i)).count();
                    let instruction = if n_failed > 0 {
                        tf!("{label}: {n_failed} de {} con problemas", rep.items.len())
                    } else {
                        format!("{label}: {}", rep.call_result)
                    };
                    if show_error_report(
                        self.hwnd,
                        &format!("ferreupd — {label}"),
                        &instruction,
                        &clip_lines(&txt, REPORT_MAX_LINES),
                        &details,
                        again.len(),
                    ) == ReportChoice::Retry
                    {
                        retry = again;
                    }
                }
                self.set_status(format!("{label}: {}", rep.call_result));
                self.log_line(&tf!(
                    "{label}: {} ({} elemento(s))",
                    rep.call_result,
                    rep.items.len()
                ));
            }
            Err(_) if cancelled => {
                self.set_status(tf!("{label}: cancelada"));
                self.log_line(&tf!("{label}: operación cancelada"));
            }
            Err(e) => {
                self.set_status(format!("{label}: error"));
                self.log_line(&format!("{label}: error: {e}"));
                let details = self.op_diagnostic(label, None, Some(&e));
                let again = self.last_op_keys.clone();
                if show_error_report(
                    self.hwnd,
                    &format!("ferreupd — {label}"),
                    &tf!("{label}: no se pudo completar la operación"),
                    &e,
                    &details,
                    again.len(),
                ) == ReportChoice::Retry
                {
                    retry = again;
                }
            }
        }
        if !retry.is_empty() && self.is_busy() {
            // No deberia pasar (la operacion ya termino), pero si pasa se dice.
            self.set_status(
                t!("No se ha reintentado: hay otra operación en curso; vuelve a intentarlo cuando termine.")
                    .to_string(),
            );
        }
        if !retry.is_empty() && !self.is_busy() {
            // Solo las que fallaron, con el mismo modo (WUA o manual) que la primera vez.
            self.log_line(&tf!("{label}: reintentando {}", n_updates(retry.len())));
            self.sys = info::get();
            self.start_op(kind.base(), retry);
            self.layout();
            self.invalidate();
            return;
        }
        self.sys = info::get();
        if matches!(
            kind,
            OpKind::Install | OpKind::Uninstall | OpKind::ManualInstall | OpKind::ManualUninstall
        ) && !self.is_busy()
        {
            // Tras instalar/desinstalar hay que volver a consultar: WUA solo actualiza
            // IsInstalled al buscar, asi que los objetos de la busqueda anterior siguen
            // diciendo lo de antes y la actualizacion se quedaria en la lista equivocada.
            self.start_search_all(false);
        }
        self.layout();
        self.invalidate();
    }

    pub(super) fn on_hide_done(
        &mut self,
        hidden: bool,
        res: Result<(Vec<String>, Vec<String>), String>,
        snapshot: Option<wu::SearchSnapshot>,
    ) {
        self.set_busy(false);
        if let Some(s) = snapshot {
            self.apply_snapshot(s);
        }
        match res {
            Ok((titles, errs)) => {
                let verb = if hidden {
                    t!("Ocultada(s)")
                } else {
                    t!("Mostrada(s)")
                };
                let mut msg = format!("{verb}: {}", truncate(&titles.join(", "), 140));
                if !errs.is_empty() {
                    let _ = write!(
                        msg,
                        " · {}",
                        count_label(errs.len(), t!("con error"), t!("con errores"))
                    );
                }
                self.set_status(msg.clone());
                self.log_line(&msg);
                if !errs.is_empty() {
                    msgbox(
                        Some(self.hwnd),
                        &if hidden {
                            tf!(
                                "Algunas actualizaciones no se pudieron ocultar:\n\n{}",
                                errs.join("\n")
                            )
                        } else {
                            tf!(
                                "Algunas actualizaciones no se pudieron mostrar:\n\n{}",
                                errs.join("\n")
                            )
                        },
                        "ferreupd",
                        MB_OK | MB_ICONWARNING,
                    );
                }
            }
            Err(e) => {
                msgbox(
                    Some(self.hwnd),
                    &if hidden {
                        tf!("No se pudo ocultar la actualización.\n\n{e}")
                    } else {
                        tf!("No se pudo mostrar la actualización.\n\n{e}")
                    },
                    "ferreupd",
                    MB_OK | MB_ICONERROR,
                );
                self.set_status(t!("Error al ocultar/mostrar").to_string());
                self.log_line(&tf!("Error al ocultar/mostrar: {e}"));
            }
        }
        self.layout();
        self.invalidate();
    }

    pub(super) fn on_cab_done(&mut self, res: Result<(String, u64), String>, cancelled: bool) {
        self.set_busy(false);
        self.refresh_cab_status();
        match res {
            Ok((path, n)) if !cancelled => {
                let msg = tf!(
                    "wsusscn2.cab descargado ({} MB) en {}",
                    crate::i18n::num1(n as f64 / 1_048_576.0),
                    path
                );
                self.set_status(msg.clone());
                self.log_line(&msg);
            }
            Err(e) if cancelled || e == crate::net::CANCELLED => {
                self.set_status(t!("Descarga de wsusscn2.cab cancelada.").to_string());
                self.log_line(t!("Descarga de wsusscn2.cab cancelada"));
            }
            Ok(_) => {
                self.set_status(t!("Descarga de wsusscn2.cab cancelada.").to_string());
            }
            Err(e) => {
                msgbox(
                    Some(self.hwnd),
                    &tf!("No se pudo descargar wsusscn2.cab:\n\n{e}"),
                    "ferreupd",
                    MB_OK | MB_ICONERROR,
                );
                self.set_status(tf!("Error al descargar wsusscn2.cab: {e}"));
                self.log_line(&tf!("Error al descargar wsusscn2.cab: {e}"));
            }
        }
        if self.view == View::Options {
            self.invalidate();
        }
    }

    pub(super) fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub(super) fn maybe_run_elevated(&mut self) {
        if self.pending_elev.is_none() {
            return;
        }
        let Some(req) = self.pending_elev.take() else {
            return;
        };
        let keys = parse_keys(&req.items);
        let sel: Vec<wu::UpdateKey> = keys
            .into_iter()
            .filter(|k| self.updates.iter().any(|u| u.matches_key(k)))
            .collect();
        if sel.is_empty() {
            msgbox(
                Some(self.hwnd),
                t!(
                    "No se encontraron las actualizaciones indicadas (puede que ya se hayan aplicado)."
                ),
                "ferreupd",
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        match req.action.to_lowercase().as_str() {
            "download" => self.start_op(OpKind::Download, sel),
            "install" => self.start_op(OpKind::Install, sel),
            "uninstall" => self.start_op(OpKind::Uninstall, sel),
            "hide" => self.start_hide(true, sel),
            "unhide" => self.start_hide(false, sel),
            _ => {}
        }
    }

    pub(super) fn apply_pending_setting(&mut self) {
        let Some(tokens) = self.pending_setting.take() else {
            return;
        };
        let mut errs = Vec::new();
        for t in &tokens {
            match tweaks::apply_token(t) {
                Ok(()) => record_token(t),
                Err(e) => errs.push(format!("{t}: {e}")),
            }
        }
        self.log_line(&tf!("Ajustes aplicados: {}", tokens.join(", ")));
        self.sys = info::get();
        self.refresh_options_view();
        if errs.is_empty() {
            self.set_status(t!("Opciones aplicadas.").to_string());
        } else {
            msgbox(
                Some(self.hwnd),
                &tf!(
                    "Algunos ajustes no se pudieron aplicar:\n\n{}",
                    errs.join("\n")
                ),
                t!("ferreupd — Opciones"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
}
