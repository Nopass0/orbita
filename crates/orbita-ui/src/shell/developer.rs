//! Local developer preferences. The visibility of developer tools is per
//! login, while an attached serial diagnostic session never survives a lock.
use super::*;
use crate::system::{DebugSample, DebugUsb};

const PREF: &str = "/home/user/.orbita-developer";
const ON: &[u8] = b"developer-v1 on\n";
const OFF: &[u8] = b"developer-v1 off\n";

#[derive(Default)]
pub(crate) struct Panel {
    pub enabled: bool,
    pub session: bool,
    pub usb: DebugUsb,
}

impl Panel {
    pub(super) fn load(sys: &mut dyn SystemPort) -> Self {
        Self {
            enabled: sys.read_limited(PREF, 32).as_deref() == Some(ON),
            session: false,
            usb: sys.debug_usb(None),
        }
    }
    fn set(&mut self, sys: &mut dyn SystemPort, on: bool) -> Result<(), String> {
        if !on {
            self.stop(sys)
        }
        if self.enabled != on {
            sys.write_file(PREF, if on { ON } else { OFF })?;
            self.enabled = on;
        }
        Ok(())
    }
    fn stop(&mut self, sys: &mut dyn SystemPort) {
        self.session = false;
        self.usb = sys.debug_usb(None);
    }

    fn poll(&mut self, sys: &mut dyn SystemPort, sample: DebugSample, permitted: bool) {
        if !self.session {
            return;
        }
        if !self.enabled || !permitted {
            self.stop(sys);
            return;
        }
        self.usb = sys.debug_usb(Some(sample));
        if !matches!(self.usb, DebugUsb::Connecting | DebugUsb::Online(_)) {
            self.session = false;
            sys.debug_usb(None);
        }
    }

    fn summary(&self) -> String {
        let state = match self.usb {
            DebugUsb::Off => "off".into(),
            DebugUsb::Missing => "unavailable".into(),
            DebugUsb::Connecting => "connecting".into(),
            DebugUsb::Online(count) => format!("active reports={count}"),
            DebugUsb::Disconnected => "disconnected".into(),
            DebugUsb::Denied => "denied".into(),
            DebugUsb::Failed => "failed".into(),
        };
        format!(
            "developer {} usb {state}",
            if self.enabled { "on" } else { "off" }
        )
    }
}

impl Desktop {
    pub(super) fn poll_developer(&mut self, locked: bool) {
        if !self.ui.developer.session {
            return;
        }
        let permitted = !locked && self.ui.can_administer();
        let sample = DebugSample {
            ms: (self.stats.uptime * 1000.) as u64,
            fps: (self.stats.fps + 0.5) as u16,
            ui_us: (self.stats.cpu_ms * 1000.) as u32,
            render_us: (self.stats.gpu_ms * 1000.) as u32,
        };
        self.ui.developer.poll(self.sys.as_mut(), sample, permitted);
        if self.ui.developer.usb == DebugUsb::Connecting {
            self.ui.anims.mark_active();
        }
    }

    fn developer_action(&mut self, args: &str) -> Result<String, String> {
        let words: Vec<_> = args.split_ascii_whitespace().collect();
        let allowed = self.ui.can_administer() && !self.sign_in_active();
        let d = &mut self.ui.developer;
        match words.as_slice() {
            [] | ["status"] => {}
            ["on"] => d.set(self.sys.as_mut(), true)?,
            ["off"] => d.set(self.sys.as_mut(), false)?,
            ["usb", "off"] => d.stop(self.sys.as_mut()),
            ["usb", "on"] if !d.enabled => return Err("developer mode is off".into()),
            ["usb", "on"] if !allowed => return Err("administrator required".into()),
            ["usb", "on"] => {
                if self.ui.developer.usb == DebugUsb::Missing {
                    return Err("USB diagnostics unavailable".into());
                }
                self.ui.developer.session = true;
                self.poll_developer(false);
                if !self.ui.developer.session {
                    return Err(self.ui.developer.summary());
                }
            }
            ["terminal"] if d.enabled => {
                if let Some(wid) = self
                    .windows
                    .iter()
                    .rev()
                    .find(|w| w.app.kind() == AppKind::Terminal && !w.closing)
                    .map(|w| w.id)
                {
                    self.set_minimized(wid, false);
                } else {
                    self.open(AppKind::Terminal, None);
                }
            }
            ["terminal"] => return Err("developer mode is off".into()),
            ["settings"] => {
                self.open(AppKind::Settings, Some("developer"));
            }
            _ => return Err("developer [status|on|off|settings|terminal|usb on|usb off]".into()),
        }
        self.ui.anims.mark_active();
        Ok(self.ui.developer.summary())
    }

    pub(super) fn developer_command(&mut self, owner: Option<u64>, args: &str) {
        let result = self.developer_action(args);
        if let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| Some(win_key(w.id, 0)) == owner)
            && let App::Terminal(t) = &mut w.app
        {
            let ok = result.is_ok();
            t.command_result(result.unwrap_or_else(|e| e), ok);
        } else if let Err(message) = result {
            self.notify(Notice::new(
                self.settings
                    .language
                    .text("Для разработчиков", "Developer"),
                &message,
                Status::Warning,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{DemoSystem, NullSystem};

    #[test]
    fn mobile_terminal_opens_preferences_first_and_stock_dock_is_compact() {
        let mut desk = Desktop::new(DemoSystem::boxed());
        desk.enable_phone();
        assert_eq!(desk.skin.phone_dock.len(), 4);
        assert!(
            desk.skin
                .phone
                .iter()
                .chain(&desk.skin.phone_dock)
                .all(|&i| chrome::LAUNCH[i].kind != AppKind::Terminal)
        );
        assert!(desk.developer_action("terminal").is_err());
        let settings = desk.open(AppKind::Terminal, None);
        let app = &desk.windows.iter().find(|w| w.id == settings).unwrap().app;
        assert_eq!(app.kind(), AppKind::Settings);
        assert_eq!(app.session_arg().as_deref(), Some("developer"));
    }

    #[test]
    fn desktop_terminal_stays_available_and_absent_disk_keeps_mode_disabled() {
        let mut desk = Desktop::new(Box::new(NullSystem));
        desk.open(AppKind::Terminal, None);
        assert_eq!(desk.windows.last().unwrap().app.kind(), AppKind::Terminal);
        assert!(desk.developer_action("on").is_err());
        assert!(desk.developer_action("usb on").is_err());
        assert!(!desk.ui.developer.enabled && !desk.ui.developer.session);
        assert!(desk.developer_action("on please").is_err());
    }

    #[test]
    fn lock_cancels_even_a_pending_usb_session() {
        let mut desk = Desktop::new(DemoSystem::boxed());
        desk.ui.developer.enabled = true;
        desk.ui.developer.usb = DebugUsb::Connecting;
        desk.ui.developer.session = true;
        desk.poll_developer(true);
        assert!(desk.ui.developer.enabled && !desk.ui.developer.session);
        assert_eq!(desk.ui.developer.usb, DebugUsb::Missing);
    }

    #[cfg(feature = "system")]
    #[test]
    fn mode_persists_independently_of_usb_and_rejects_corrupt_preferences() {
        let mut desk = Desktop::new(DemoSystem::boxed());
        desk.enable_phone();
        desk.developer_action("on").unwrap();
        let mut loaded = Panel::load(desk.sys.as_mut());
        assert!(loaded.enabled && !loaded.session);
        assert!(desk.developer_action("usb on").is_err());
        assert!(desk.developer_action("terminal").is_ok());
        assert_eq!(desk.windows.last().unwrap().app.kind(), AppKind::Terminal);
        desk.developer_action("terminal").unwrap();
        assert_eq!(desk.windows.len(), 1);
        loaded.set(desk.sys.as_mut(), false).unwrap();
        assert!(!Panel::load(desk.sys.as_mut()).enabled);
        desk.sys
            .write_file(PREF, b"developer-v1 on\nusb on\n")
            .unwrap();
        assert!(!Panel::load(desk.sys.as_mut()).enabled);
    }
}
