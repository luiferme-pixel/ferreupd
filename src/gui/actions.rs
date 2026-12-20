//! Acciones de la interfaz (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn require_admin(
        &mut self,
        verb: &str,
        action: &str,
        keys: &[wu::UpdateKey],
    ) -> bool {
        if self.is_admin {
            return false;
        }
        let text = tf!(
            "Para «{verb}» hacen falta permisos de administrador.\n\n¿Reiniciar ferreupd como administrador?"
        );
        if msgbox(
            Some(self.hwnd),
            &text,
            "ferreupd",
            MB_YESNO | MB_ICONQUESTION,
        )
        .0 != 6
        {
            return true;
        }
        if self.launch_elevated(action, keys) {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
        true
    }

    pub(super) fn require_admin_tokens(&mut self, verb: &str, tokens: &[String]) -> bool {
        if self.is_admin {
            return false;
        }
        if self.is_busy() {
            // Relanzar como administrador cierra esta ventana y cortaria lo que esta en curso.
            msgbox(
                Some(self.hwnd),
                t!("Hay una operación en curso. Espera a que termine para cambiar esta opción."),
                "ferreupd",
                MB_OK | MB_ICONINFORMATION,
            );
            return true;
        }
        let text = tf!(
            "Para «{verb}» hacen falta permisos de administrador.\n\n¿Reiniciar ferreupd como administrador para aplicar el cambio?"
        );
        if msgbox(
            Some(self.hwnd),
            &text,
            "ferreupd",
            MB_YESNO | MB_ICONQUESTION,
        )
        .0 != 6
        {
            return true;
        }
        if self.launch_elevated_args("setting", tokens) {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
        true
    }

    pub(super) fn apply_tokens(&mut self, verb: &str, tokens: &[String]) {
        if self.provisioned {
            self.refresh_options_view();
            return;
        }
        if tokens.is_empty() {
            return;
        }
        if self.require_admin_tokens(verb, tokens) {
            self.refresh_options_view();
            return;
        }
        if tokens.iter().any(|t| t.starts_with("skipuac")) {
            self.skipuac_state = None;
        }
        let mut errs = Vec::new();
        for t in tokens {
            match tweaks::apply_token(t) {
                Ok(()) => record_token(t),
                Err(e) => errs.push(format!("{t}: {e}")),
            }
        }
        if errs.is_empty() {
            self.log_line(&tf!("Opción aplicada: {verb} ({})", tokens.join(", ")));
            self.set_status(tf!("{verb}: aplicado."));
        } else {
            msgbox(
                Some(self.hwnd),
                &tf!("No se pudo aplicar:\n\n{}", errs.join("\n")),
                t!("ferreupd — Opciones"),
                MB_OK | MB_ICONERROR,
            );
            self.log_line(&tf!("Error en opción: {}", errs.join("; ")));
        }
        self.sys = info::get();
        self.refresh_options_view();
        self.refresh_tools_view();
    }

    pub(super) fn launch_elevated(&mut self, action: &str, keys: &[wu::UpdateKey]) -> bool {
        let mut items: Vec<String> = Vec::new();
        for k in keys {
            if !k.id.is_empty() {
                items.push(format!("id={}", k.id));
            } else if !k.kbs.is_empty() {
                items.push(k.kbs[0].clone());
            } else if !k.title.is_empty() {
                items.push(format!("title={}", k.title));
            }
        }
        self.launch_elevated_args(action, &items)
    }

    pub(super) fn launch_elevated_args(&mut self, action: &str, items: &[String]) -> bool {
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                msgbox(
                    Some(self.hwnd),
                    &tf!("No se pudo obtener la ruta del ejecutable: {e}"),
                    "ferreupd",
                    MB_OK | MB_ICONERROR,
                );
                return false;
            }
        };
        // El idioma va delante (lo quita take_lang_arg): la ventana elevada sale en el
        // mismo idioma aunque este se eligiera con -lang solo para esta ejecucion.
        let mut parts = vec![
            "-lang".to_string(),
            crate::i18n::current().code.to_string(),
            "--elevated".to_string(),
            action.to_string(),
        ];
        parts.extend(items.iter().cloned());
        let params = parts
            .iter()
            .map(|p| quote_arg(p))
            .collect::<Vec<_>>()
            .join(" ");
        let exe_s = exe.to_string_lossy().to_string();
        let verb = HSTRING::from("runas");
        let file = HSTRING::from(exe_s.as_str());
        let prm = HSTRING::from(params.as_str());
        let dir = HSTRING::from("");
        let r = unsafe { ShellExecuteW(Some(self.hwnd), &verb, &file, &prm, &dir, SW_SHOWNORMAL) };
        if r.0 as isize > 32 {
            true
        } else {
            msgbox(
                Some(self.hwnd),
                t!("No se pudo iniciar como administrador (UAC cancelado o denegado)."),
                "ferreupd",
                MB_OK | MB_ICONWARNING,
            );
            false
        }
    }

    /// Windows Update esta deshabilitado: la busqueda fallaria con 0x80070422. Como el
    /// servicio se puede parar a proposito desde Herramientas, no se habilita sin preguntar.
    /// Devuelve true si se puede seguir con la busqueda en esta instancia.
    pub(super) fn enable_wuauserv_for_search(&mut self) -> bool {
        if self.search_silent || self.provisioned {
            self.log_line(t!(
                "Búsqueda omitida: el servicio Windows Update (wuauserv) está deshabilitado"
            ));
            self.set_status(
                t!(
                    "Windows Update está deshabilitado: no se ha buscado. Puedes habilitarlo en Herramientas.")
                .to_string(),
            );
            if self.search_silent {
                // Sin esto el temporizador lo volveria a intentar cada minuto.
                self.auto_retry_after = Some(Instant::now() + Duration::from_secs(3600));
            }
            return false;
        }
        let relaunch = if self.is_admin {
            ""
        } else {
            t!(
                "\n\nHacen falta permisos de administrador: ferreupd se reiniciará como administrador y buscará después."
            )
        };
        let text = tf!(
            "El servicio Windows Update (wuauserv) está deshabilitado y la búsqueda fallaría.\n\n¿Habilitarlo (inicio manual) y buscar? Podrás volver a deshabilitarlo en Herramientas.{relaunch}"
        );
        if msgbox(
            Some(self.hwnd),
            &text,
            "ferreupd",
            MB_YESNO | MB_ICONQUESTION,
        )
        .0 != 6
        {
            self.set_status(
                t!("Búsqueda cancelada: Windows Update está deshabilitado.").to_string(),
            );
            return false;
        }
        let token = "wuauserv=1".to_string();
        if !self.is_admin {
            // La instancia elevada aplica el ajuste y despues busca (start_for_current).
            if self.launch_elevated_args("setting", std::slice::from_ref(&token)) {
                let _ = unsafe { DestroyWindow(self.hwnd) };
            }
            return false;
        }
        match tweaks::apply_token(&token) {
            Ok(()) => {
                self.log_line(t!(
                    "Servicio Windows Update habilitado (inicio manual) para buscar"
                ));
                self.refresh_tools_view();
                true
            }
            Err(e) => {
                msgbox(
                    Some(self.hwnd),
                    &tf!("No se pudo habilitar Windows Update:\n{e}"),
                    "ferreupd",
                    MB_OK | MB_ICONERROR,
                );
                false
            }
        }
    }

    /// Anchos de columna del usuario, en pixeles a 96 ppp (config.ini).
    pub(super) fn save_column_widths(&self) {
        let mut cfg = config::Config::load();
        for (list, key, n) in [
            (self.h_list_updates, COLS_UPDATES, 6),
            (self.h_list_history, COLS_HISTORY, 5),
        ] {
            let ws: Vec<i32> = (0..n)
                .map(|c| col_width(list, c) * 96 / self.dpi.max(96) as i32)
                .collect();
            if ws.iter().all(|&w| w > 0) {
                cfg.set(key, &format_widths(&ws));
            }
        }
        let _ = cfg.save();
    }

    /// Las columnas elasticas (titulo) las recalcula `layout()` con el espacio que sobra.
    pub(super) fn restore_column_widths(&self) {
        let cfg = config::Config::load();
        for (list, key, n, elastic) in [
            (self.h_list_updates, COLS_UPDATES, 6, 0),
            (self.h_list_history, COLS_HISTORY, 5, 3),
        ] {
            if let Some(ws) = parse_widths(&cfg.get(key, ""), n) {
                for (c, w) in ws.into_iter().enumerate() {
                    if c != elastic {
                        send(list, LVM_SETCOLUMNWIDTH, c, self.px(w) as isize);
                    }
                }
            }
        }
    }

    /// Texto completo para "Copiar diagnóstico": sistema, opciones, resultado por
    /// actualizacion con la explicacion del codigo y el final del registro de actividad.
    pub(super) fn op_diagnostic(
        &self,
        label: &str,
        rep: Option<&wu::OpReport>,
        err: Option<&str>,
    ) -> String {
        let cfg = config::Config::load();
        let ctx = DiagContext {
            when: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            windows: format!(
                "{} {} ({}.{}), {}",
                self.sys.product,
                self.sys.display_version,
                self.sys.build,
                self.sys.ubr,
                self.sys.edition
            ),
            mode: if cfg.get_int("Manual", 0) == 1 {
                "manual (wusa/msiexec/DISM)".to_string()
            } else if cfg.get_int("Offline", 0) == 1 {
                "Windows Update Agent, offline (wsusscn2.cab)".to_string()
            } else {
                let src = cfg.get("Source", "");
                tf!(
                    "Windows Update Agent, origen {}",
                    if src.is_empty() {
                        t!("predeterminado").to_string()
                    } else {
                        src
                    }
                )
            },
            admin: self.is_admin,
            reboot_pending: self.sys.reboot_pending(),
        };
        let tail: Vec<&str> = self
            .log
            .iter()
            .rev()
            .take(30)
            .rev()
            .map(String::as_str)
            .collect();
        format_op_diagnostic(label, &ctx, rep, err, &self.last_op_keys, &tail)
    }

    /// `busy` leido de memoria. Mientras hay un dialogo abierto (confirmacion, error,
    /// menu de la bandeja) la ventana sigue atendiendo mensajes con otro `&mut App`
    /// (wndproc), que puede haber empezado una operacion: con una lectura normal el
    /// compilador podria reutilizar el valor de antes del dialogo. Todas las lecturas de
    /// `busy` pasan por aqui (y la escritura por `set_busy`).
    pub(super) fn is_busy(&self) -> bool {
        unsafe { std::ptr::read_volatile(&raw const self.busy) }
    }

    pub(super) fn still_idle(&mut self) -> bool {
        if self.is_busy() {
            self.set_status(
                t!("Hay una operación en curso; vuelve a intentarlo cuando termine.").to_string(),
            );
            false
        } else {
            true
        }
    }

    pub(super) fn split_blacklist(
        &self,
        keys: Vec<wu::UpdateKey>,
    ) -> (Vec<wu::UpdateKey>, Vec<wu::UpdateKey>) {
        keys.into_iter().partition(|k| self.kb_blocked(&k.kbs))
    }

    pub(super) fn action_download(&mut self) {
        if self.is_busy() || self.view.mode() != Some(0) {
            return;
        }
        let keys = self.active_keys();
        if keys.is_empty() {
            self.set_status(t!("Marca al menos una actualización.").to_string());
            return;
        }
        let (blocked, allowed) = self.split_blacklist(keys);
        if allowed.is_empty() {
            msgbox(
                Some(self.hwnd),
                t!(
                    "Las actualizaciones seleccionadas están en la lista negra.\nQuítalas de la lista negra para poder descargarlas."
                ),
                "ferreupd",
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        }
        let mut text = tf!(
            "¿Descargar {}?\n\n{}",
            n_updates(allowed.len()),
            self.summarize(&allowed)
        );
        if !blocked.is_empty() {
            text.push_str(&tf!(
                "\n\nSe omiten las que están en la lista negra: {}.",
                n_updates(blocked.len())
            ));
        }
        let manual = config::Config::load().get_int("Manual", 0) == 1;
        if manual && self.is_admin {
            text.push_str(t!(
                "\n\nModo manual: se descargarán las URL por HTTP en %ProgramData%\\ferreupd\\Updates, una carpeta que solo pueden cambiar los administradores."));
        } else if manual {
            text.push_str(t!(
                "\n\nModo manual: se descargarán las URL por HTTP en %LOCALAPPDATA%\\ferreupd\\Updates (no requiere administrador). Para instalar, la ventana de administrador las vuelve a descargar en una carpeta protegida."));
        } else {
            text.push_str(t!("\n\nSe descargan en segundo plano sin instalar nada."));
        }
        // Mientras el dialogo estaba abierto pudo empezar otra operacion (busqueda automatica).
        if !confirm(self.hwnd, &text, t!("Descargar actualizaciones")) || !self.still_idle() {
            return;
        }
        if !manual && self.require_admin(t!("Descargar"), "download", &allowed) {
            return;
        }
        self.start_op(OpKind::Download, allowed);
    }

    pub(super) fn action_install(&mut self) {
        if self.is_busy() || self.view.mode() != Some(0) {
            return;
        }
        let keys = self.active_keys();
        if keys.is_empty() {
            self.set_status(t!("Marca al menos una actualización.").to_string());
            return;
        }
        let (blocked, allowed) = self.split_blacklist(keys);
        if allowed.is_empty() {
            msgbox(
                Some(self.hwnd),
                t!(
                    "Las actualizaciones seleccionadas están en la lista negra.\nQuítalas de la lista negra para poder instalarlas."
                ),
                "ferreupd",
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        }
        let mut text = tf!(
            "¿Instalar {}?\n\n{}",
            n_updates(allowed.len()),
            self.summarize(&allowed)
        );
        if !blocked.is_empty() {
            text.push_str(&tf!(
                "\n\nSe omiten las que están en la lista negra: {}.",
                n_updates(blocked.len())
            ));
        }
        let manual = config::Config::load().get_int("Manual", 0) == 1;
        if manual {
            text.push_str(t!(
                "\n\nModo manual: se descargará lo que falte por HTTP en una carpeta que solo pueden cambiar los administradores y se ejecutará wusa/msiexec/DISM. Windows puede pedir reiniciar al terminar."));
        } else {
            text.push_str(t!(
                "\n\nSe descargará lo que falte y puede tardar varios minutos. Windows puede pedir reiniciar al terminar. No apagues el equipo."));
        }
        // Mientras el dialogo estaba abierto pudo empezar otra operacion (busqueda automatica).
        if !confirm(self.hwnd, &text, t!("Instalar actualizaciones")) || !self.still_idle() {
            return;
        }
        if self.require_admin(t!("Instalar"), "install", &allowed) {
            return;
        }
        self.start_op(OpKind::Install, allowed);
    }

    pub(super) fn action_uninstall(&mut self) {
        if self.is_busy() || self.view.mode() != Some(1) {
            return;
        }
        let keys = self.active_keys();
        if keys.is_empty() {
            self.set_status(t!("Marca al menos una actualización.").to_string());
            return;
        }
        let text = tf!(
            "¿Desinstalar {}?\n\n{}\n\nSe revertirán en el equipo y puede requerir reinicio.",
            n_updates(keys.len()),
            self.summarize(&keys)
        );
        // Mientras el dialogo estaba abierto pudo empezar otra operacion (busqueda automatica).
        if !confirm(self.hwnd, &text, t!("Desinstalar actualizaciones")) || !self.still_idle() {
            return;
        }
        if self.require_admin(t!("Desinstalar"), "uninstall", &keys) {
            return;
        }
        self.start_op(OpKind::Uninstall, keys);
    }

    pub(super) fn action_hide_toggle(&mut self) {
        if self.is_busy() {
            return;
        }
        let hidden = match self.view {
            View::Pending => true,
            View::Hidden => false,
            _ => return,
        };
        let keys = self.active_keys();
        if keys.is_empty() {
            self.set_status(t!("Marca al menos una actualización.").to_string());
            return;
        }
        let (verb, action) = if hidden {
            (t!("Ocultar"), "hide")
        } else {
            (t!("Mostrar", ctx = "unhide"), "unhide")
        };
        if self.require_admin(verb, action, &keys) {
            return;
        }
        self.start_hide(hidden, keys);
    }

    pub(super) fn action_kb_add(&mut self) {
        if self.is_busy() {
            return;
        }
        let raw = get_text(self.h_edit_kb);
        let k = config::normalize_kb(&raw);
        if k.is_empty() {
            msgbox(
                Some(self.hwnd),
                t!("Escribe un número de KB válido (por ejemplo 5143579)."),
                "ferreupd",
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        }
        let mut cfg = config::Config::load();
        if cfg.add(&k) {
            match cfg.save() {
                Ok(_) => {
                    set_text(self.h_edit_kb, "");
                    self.load_blacklist();
                    self.rebuild_black_list();
                    self.rebuild_update_list();
                    self.update_enabled();
                    self.set_status(tf!("Añadido {k} a la lista negra"));
                }
                Err(e) => self.set_status(tf!("No se pudo guardar config.ini: {e}")),
            }
        } else {
            self.set_status(tf!("{k} ya estaba en la lista negra"));
        }
    }

    pub(super) fn action_kb_del(&mut self) {
        if self.is_busy() {
            return;
        }
        let row = send(
            self.h_list_black,
            LVM_GETNEXTITEM,
            usize::MAX,
            LVNI_SELECTED as isize,
        )
        .0 as i32;
        if row < 0 || row as usize >= self.blacklist.len() {
            self.set_status(t!("Selecciona una KB de la lista.").to_string());
            return;
        }
        let kb = self.blacklist[row as usize].clone();
        let mut cfg = config::Config::load();
        if cfg.remove(&kb) {
            match cfg.save() {
                Ok(_) => {
                    self.load_blacklist();
                    self.rebuild_black_list();
                    self.rebuild_update_list();
                    self.update_enabled();
                    self.set_status(tf!("Quitado {kb} de la lista negra"));
                }
                Err(e) => self.set_status(tf!("No se pudo guardar config.ini: {e}")),
            }
        }
    }
}
