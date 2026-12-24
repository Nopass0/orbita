//! The shell observes call transitions even when Phone is closed. A notice
//! can only bring up history, never redial an arbitrary caller.
use super::*;
use crate::apps::phone::Record;
use orbita_mobile::{Devices, Phase};

impl Desktop {
    pub(super) fn call_in_foreground(&self) -> bool {
        self.stats.devices.radio.is_some_and(|r| r.call.is_some())
            && self.focused_index().is_some_and(|i| matches!(self.windows[i].app, App::Phone(_)))
    }

    pub(super) fn background_call(&self) -> bool {
        self.stats.devices.radio.is_some_and(|r| r.call.is_some())
            && !self
                .focused_index()
                .is_some_and(|i| matches!(self.windows[i].app, App::Phone(_)))
    }

    pub(super) fn observe_devices(&mut self, next: Devices) {
        let old = core::mem::replace(&mut self.stats.devices, next);
        let prev = old.radio.and_then(|r| r.call);
        let call = next.radio.and_then(|r| r.call);
        let key = |c: orbita_mobile::Call| (c.sequence, c.began, c.incoming);
        if prev.map(key) == call.map(key) {
            return;
        }
        if let Some(done) = prev {
            let entry = Record {
                call: done,
                end: next.radio.and_then(|r| r.ended),
                finished: (self.stats.uptime * 1000.) as u64,
                clock: self.sys.clock().map(|c| self.settings.local_clock(c)),
            };
            self.stats.recent_calls.truncate(31);
            self.stats.recent_calls.insert(0, entry);
            if entry.missed() {
                let lang = self.settings.language;
                let mut n = Notice::new(
                    lang.text("Пропущенный вызов", "Missed call"),
                    entry.number(lang),
                    Status::Warning,
                )
                .from_app(AppKind::Phone);
                n.icon = Icon::IPhone;
                self.notify(n);
            }
        }
        if call.is_some_and(|c| c.phase == Phase::Incoming) && !self.settings.dnd {
            // Never transfer a press already in progress to Answer or Decline.
            self.ui.interrupt_contact();
            self.ui.popup = None;
            self.notice_drag = None;
            if let Some(phone) = &mut self.phone {
                phone.interrupt_for_call();
            }
            if let Some(editor) = &mut self.center_layout.editor {
                editor.suspend_grab();
            }
            self.launcher.open = false;
            self.center_open = false;
            self.calendar = false;
            self.open(AppKind::Phone, None);
        }
        self.ui.anims.mark_active();
    }

    pub(super) fn clear_recents(&mut self) {
        self.stats.recent_calls.clear();
        self.notices.retain(|n| n.sender != Some(AppKind::Phone));
        self.toasts
            .retain(|id| self.notices.iter().any(|n| n.id == *id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_mobile::{Call, End, Number, Radio};

    fn ring(sequence: u64) -> Devices {
        Devices {
            radio: Some(Radio {
                call: Some(Call {
                    sequence,
                    began: sequence * 100,
                    number: Number::parse("55501"),
                    incoming: true,
                    phase: Phase::Incoming,
                    connected: None,
                }),
                ..Default::default()
            }),
            battery: None,
            sensors: None,
        }
    }

    #[test]
    fn only_new_rings_take_focus_and_recents_and_notices_can_be_cleared() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let browser = d.open(AppKind::Browser, None);
        d.observe_devices(ring(1));
        let phone = d.focused.unwrap();
        assert_ne!(phone, browser);
        assert_eq!(phone, d.open(AppKind::Phone, None));
        d.focus(browser);
        d.observe_devices(ring(1));
        assert_eq!(d.focused, Some(browser));
        assert!(d.background_call());
        d.observe_devices(Devices::default());
        assert_eq!(d.stats.recent_calls.len(), 1);
        assert_eq!(d.notices[0].sender, Some(AppKind::Phone));
        assert_eq!(d.notices[0].text, "55501");
        d.settings.dnd = true;
        for i in 2..40 {
            d.observe_devices(ring(i));
            d.observe_devices(Devices::default());
        }
        assert_eq!(d.focused, Some(browser));
        assert_eq!(d.stats.recent_calls.len(), 32);
        assert_eq!(d.stats.recent_calls.last().unwrap().call.sequence, 8);
        d.notify(Notice::new("Test", "Unrelated", Status::Info));
        d.clear_recents();
        assert_eq!(d.notices.len(), 1);
        assert!(d.stats.recent_calls.is_empty());
    }

    #[test]
    fn incoming_interrupts_a_live_pull_and_cannot_inherit_the_release_or_a_press() {
        use crate::input::MouseButtons;
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.enable_phone();
        let input = |time, x, y, held| FrameInput {
            time, mouse: Some(Vec2::new(x, y)),
            buttons: MouseButtons(if held { MouseButtons::LEFT } else { 0 }),
            width: 480, height: 1040, scale: 1., ..Default::default()
        };
        d.ui.begin(&input(1., 411., 13., true));
        assert!(d.route_panel());
        d.ui.end();
        d.ui.begin(&input(1.15, 359., 736., true));
        assert!(d.route_panel());
        assert!(d.phone.as_ref().unwrap().panel.visible());
        d.observe_devices(ring(1));
        assert!(!d.route_panel());
        assert!(d.call_in_foreground());
        assert!(!d.center_open && !d.phone.as_ref().unwrap().panel.visible());
        d.ui.end();

        let target = Rect::new(284., 795., 113., 118.);
        let answer = id("call-interruption-answer");
        d.ui.begin(&input(1.2, 336., 851., false));
        assert!(!d.route_panel());
        assert!(!d.center_open);
        assert!(!d.ui.interact(answer, target).clicked);
        d.ui.end();
        d.ui.begin(&input(2., 336., 851., true));
        assert!(d.ui.left_pressed());
        d.observe_devices(ring(2));
        assert!(!d.ui.left_pressed());
        assert!(!d.ui.interact(answer, target).pressed);
        d.ui.end();
        d.ui.begin(&input(2.1, 336., 851., false));
        assert!(!d.ui.interact(answer, target).clicked);
        d.ui.end();
        d.ui.begin(&input(2.2, 336., 851., true));
        assert!(d.ui.interact(answer, target).pressed);
        d.ui.end();
        d.ui.begin(&input(2.3, 336., 851., false));
        assert!(d.ui.interact(answer, target).clicked);
        d.ui.end();
    }

    #[test]
    fn interruption_keeps_layout_draft_and_obeys_do_not_disturb() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.enable_phone();
        assert!(d.customize_center(false));
        d.settings.dnd = true;
        d.observe_devices(ring(1));
        assert!(d.center_open && d.center_layout.editor.is_some());
        assert!(!d.call_in_foreground());
        d.settings.dnd = false;
        d.observe_devices(ring(2));
        assert!(!d.center_open && d.center_layout.editor.is_some());
        assert!(d.call_in_foreground());
        d.observe_devices(Devices::default());
        assert!(!d.call_in_foreground());
        assert!(d.center_layout.editor.is_some());
    }

    #[test]
    fn declined_and_connected_calls_never_create_missed_notifications() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let mut state = ring(1);
        d.observe_devices(state);
        state.radio.as_mut().unwrap().call = None;
        state.radio.as_mut().unwrap().ended = Some(End::Local);
        d.observe_devices(state);
        d.observe_devices(ring(2));
        let mut state = ring(2);
        let call = state.radio.as_mut().unwrap().call.as_mut().unwrap();
        call.phase = Phase::Active;
        call.connected = Some(1000);
        d.observe_devices(state);
        d.stats.uptime = 11.;
        d.observe_devices(Devices::default());
        assert_eq!(d.stats.recent_calls[0].duration(), Some(10));
        assert_eq!(d.stats.recent_calls[1].end, Some(End::Local));
        assert!(d.notices.is_empty());
    }
}
