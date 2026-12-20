//! Navegacion y carga de datos (metodos de `App`).

// Extiende `App` desde un submodulo: necesita todo lo de `gui`, tambien lo privado.
#![allow(clippy::wildcard_imports)]

use super::*;

impl App {
    pub(super) fn start_for_current(&mut self) {
        match self.view {
            View::Pending | View::Installed | View::Hidden => {
                let m = self.view.mode().unwrap();
                if let Some(c) = self.cache[m].clone() {
                    self.updates = c.updates;
                    self.checked = c.checked;
                    self.base_empty = empty_text(m).to_string();
                    self.rebuild_update_list();
                } else {
                    self.updates.clear();
                    self.checked.clear();
                    self.visible.clear();
                    self.start_search_all(false);
                }
            }
            View::History => {
                if self.history_loaded {
                    self.rebuild_history_list();
                } else {
                    self.start_history();
                }
            }
            View::Diag => set_multiline(self.h_edit_diag, &self.diag_text),
            View::Blacklist => {
                self.load_blacklist();
                self.rebuild_black_list();
            }
            View::Options => self.refresh_options_view(),
            View::Tools => self.refresh_tools_view(),
        }
    }

    pub(super) fn switch_view(&mut self, v: View) {
        if self.is_busy() || self.view == v {
            return;
        }
        if let Some(m) = self.view.mode() {
            self.cache[m] = Some(Cached {
                updates: self.updates.clone(),
                checked: self.checked.clone(),
            });
        }
        self.view = v;
        match v {
            View::Pending => set_text(self.h_btn_hide, t!("Ocultar")),
            View::Hidden => set_text(self.h_btn_hide, t!("Mostrar")),
            _ => {}
        }
        match v {
            View::Pending | View::Installed | View::Hidden => {
                let m = v.mode().unwrap();
                if let Some(c) = self.cache[m].clone() {
                    self.updates = c.updates;
                    self.checked = c.checked;
                    self.base_empty = empty_text(m).to_string();
                    self.rebuild_update_list();
                } else {
                    self.updates.clear();
                    self.checked.clear();
                    self.visible.clear();
                    self.base_empty = empty_text(m).to_string();
                    self.rebuild_update_list();
                    self.start_search_all(false);
                }
            }
            View::History => {
                if !self.history_loaded && !self.is_busy() {
                    self.start_history();
                } else {
                    self.rebuild_history_list();
                }
            }
            View::Diag => set_multiline(self.h_edit_diag, &self.diag_text),
            View::Blacklist => {
                self.load_blacklist();
                self.rebuild_black_list();
            }
            View::Options => self.refresh_options_view(),
            View::Tools => self.refresh_tools_view(),
        }
        self.layout();
        self.update_enabled();
        self.invalidate();
    }

    pub(super) fn action_refresh(&mut self) {
        if self.is_busy() {
            return;
        }
        match self.view {
            View::Pending | View::Installed | View::Hidden => {
                self.start_search_all(false);
            }
            View::History => self.start_history(),
            View::Diag => self.start_diag(),
            View::Blacklist => {
                self.load_blacklist();
                self.rebuild_black_list();
            }
            View::Options => self.refresh_options_view(),
            View::Tools => {
                self.refresh_tools_view();
                self.layout();
            }
        }
    }

    pub(super) fn start_search_all(&mut self, auto: bool) {
        if self.is_busy() {
            return;
        }
        self.search_silent = auto
            || !unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.hwnd).as_bool()
            };
        if tweaks::service_start_type("wuauserv") == Some(SERVICE_START_DISABLED)
            && !self.enable_wuauserv_for_search()
        {
            return;
        }
        let Some(ag) = self.agent.clone() else {
            return;
        };
        let cfg = config::Config::load();
        let offline = cfg.get_int("Offline", 0) == 1;
        let source = if offline {
            None
        } else {
            let s = cfg.get("Source", "");
            if s.is_empty() { None } else { Some(s) }
        };
        let cab_download = cfg.get_int("Download", 0) == 1;
        // Si hay que descargarlo, donde se descarga (como administrador, la carpeta
        // protegida); si no, el que haya.
        let cab = if offline && cab_download {
            match config::cab_download_path() {
                Ok(p) => p,
                Err(e) => {
                    // Como administrador no se descarga en otra carpeta (la del perfil la
                    // controla el usuario): se avisa y no se busca.
                    let msg = tf!("No se pudo descargar wsusscn2.cab: {e}");
                    self.log_line(&msg);
                    self.set_status(msg);
                    return;
                }
            }
        } else {
            config::cab_path()
        };
        let opts = wu::SearchOptions {
            offline,
            cab_path: cab.to_string_lossy().to_string(),
            source,
            include_superseded: cfg.get_int("IncludeOld", 0) == 1,
        };
        self.op_total = 0;
        self.op_label = if offline {
            t!("Buscando actualizaciones (offline)…").to_string()
        } else {
            t!("Buscando actualizaciones en Windows Update…").to_string()
        };
        self.set_busy(true);
        self.set_status(self.op_label.clone());
        if self.view.mode().is_some() && self.updates.is_empty() {
            self.base_empty = if offline {
                t!("Buscando actualizaciones en modo offline…").to_string()
            } else {
                t!("Buscando actualizaciones…").to_string()
            };
            self.rebuild_update_list();
        }
        if !ag.search(opts, cab_download) {
            self.set_busy(false);
            self.set_status(t!("El agente de Windows Update no está disponible.").to_string());
        }
    }

    pub(super) fn start_history(&mut self) {
        if self.is_busy() {
            return;
        }
        self.set_busy(true);
        self.busy_read_only = true;
        self.history_msg = t!("Cargando historial…").to_string();
        self.rebuild_history_list();
        self.set_status(t!("Leyendo el historial de Windows Update…").to_string());
        let hwnd_val = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = wu::history(500).map_err(|e| e.to_string());
            let r = JobResult::History(res);
            unsafe {
                let hwnd = HWND(hwnd_val as *mut c_void);
                let ptr = Box::into_raw(Box::new(r));
                if PostMessageW(
                    Some(hwnd),
                    WM_APP_RESULT,
                    WPARAM(agent::msg_key()),
                    LPARAM(ptr as isize),
                )
                .is_err()
                {
                    // La ventana ya no existe: nadie recogera el mensaje.
                    drop(Box::from_raw(ptr));
                }
            }
        });
    }

    pub(super) fn start_diag(&mut self) {
        if self.is_busy() {
            return;
        }
        let full = send(self.h_chk_diag_full, BM_GETCHECK, 0, 0).0 != 0;
        let tail_mb: u64 = if full { 0 } else { 16 };
        self.set_busy(true);
        self.busy_read_only = true;
        let msg = tf!(
            "Analizando {} …\n\n({})",
            diag::default_log(),
            if full {
                t!("registro completo; puede tardar")
            } else {
                t!("últimos 16 MB")
            }
        );
        set_multiline(self.h_edit_diag, &msg);
        self.set_status(t!("Analizando CBS.log…").to_string());
        let hwnd_val = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = match diag::analyze(&diag::default_log(), tail_mb) {
                Ok(r) => Ok(format_diag(&r)),
                Err(e) => Err(tf!("No se pudo leer {}: {e}", diag::default_log())),
            };
            let r = JobResult::Diag(res);
            unsafe {
                let hwnd = HWND(hwnd_val as *mut c_void);
                let ptr = Box::into_raw(Box::new(r));
                if PostMessageW(
                    Some(hwnd),
                    WM_APP_RESULT,
                    WPARAM(agent::msg_key()),
                    LPARAM(ptr as isize),
                )
                .is_err()
                {
                    drop(Box::from_raw(ptr));
                }
            }
        });
    }

    pub(super) fn start_op(&mut self, op: OpKind, keys: Vec<wu::UpdateKey>) {
        if self.is_busy() || keys.is_empty() {
            return;
        }
        let Some(ag) = self.agent.clone() else {
            return;
        };
        let manual = config::Config::load().get_int("Manual", 0) == 1;
        let label = match (op, manual) {
            (OpKind::Download, true) => OpKind::ManualDownload,
            (OpKind::Install, true) => OpKind::ManualInstall,
            (OpKind::Uninstall, true) => OpKind::ManualUninstall,
            (x, _) => x,
        };
        // Las claves que llegan a la instancia elevada son solo `id=`: se completan con el
        // titulo y las KB de la lista, porque el informe relaciona los fallos por titulo
        // (sin esto no salia «Reintentar» en la instancia elevada).
        self.last_op_keys = keys
            .iter()
            .map(|k| match self.updates.iter().find(|u| u.matches_key(k)) {
                Some(u) if k.title.is_empty() => u.key(),
                _ => k.clone(),
            })
            .collect();
        self.op_total = keys.len() as i32;
        self.op_label = match label {
            OpKind::Download => t!("Descargando actualizaciones"),
            OpKind::Install => t!("Instalando actualizaciones (puede tardar varios minutos)"),
            OpKind::Uninstall => t!("Desinstalando actualizaciones"),
            OpKind::ManualDownload => t!("Descargando actualizaciones (modo manual)"),
            OpKind::ManualInstall => t!("Instalando actualizaciones (modo manual)"),
            OpKind::ManualUninstall => t!("Desinstalando actualizaciones (wusa)"),
        }
        .to_string();
        self.set_busy(true);
        self.set_status(format!("{}…", self.op_label));
        let sent = match label {
            OpKind::Download | OpKind::Install => ag.download(keys, label == OpKind::Install),
            OpKind::Uninstall => ag.uninstall(keys),
            OpKind::ManualDownload | OpKind::ManualInstall | OpKind::ManualUninstall => {
                ag.manual(label, keys)
            }
        };
        if !sent {
            self.set_busy(false);
            self.set_status(t!("No se pudo enviar la orden al agente.").to_string());
        }
    }

    pub(super) fn start_hide(&mut self, hidden: bool, keys: Vec<wu::UpdateKey>) {
        if self.is_busy() || keys.is_empty() {
            return;
        }
        let Some(ag) = self.agent.clone() else {
            return;
        };
        self.op_total = keys.len() as i32;
        self.op_label = if hidden {
            t!("Ocultando actualizaciones").to_string()
        } else {
            t!("Mostrando actualizaciones").to_string()
        };
        self.set_busy(true);
        self.set_status(format!("{}…", self.op_label));
        if !ag.hide(keys, hidden) {
            self.set_busy(false);
            self.set_status(t!("No se pudo enviar la orden al agente.").to_string());
        }
    }

    pub(super) fn load_blacklist(&mut self) {
        self.blacklist = config::Config::load().blacklist;
    }
}
