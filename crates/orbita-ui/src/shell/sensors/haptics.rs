//! Foreground arbitration happens once per composition, including lock
//! screens and frames in which the APK no longer renders a view.
use super::{Desktop, win_key};
use orbita_mobile::haptics::{Action, Device};

type Owner = (u64, u64); // Window key and Activity sequence.

struct Pulse {
    owner: Owner,
    device: Device,
    until: u64,
    stopping: bool,
}

/// At most one offer from this frame and one unexpired hardware deadline.
/// A busy back end can defer a stop but never an old tap.
#[derive(Default)]
pub(crate) struct Queue {
    next: Option<(Owner, Device, Option<Action>)>,
    live: Option<Pulse>,
}

impl Queue {
    pub(crate) fn owns(&self, owner: Owner) -> bool {
        self.live.as_ref().is_some_and(|pulse| pulse.owner == owner)
    }

    /// A closing surface must not submit a tap that is still pending in
    /// this frame. Let finish() deliver or retry the stop to the live motor.
    pub(crate) fn revoke(&mut self, owner: Owner) {
        if self.next.is_some_and(|(id, _, _)| id == owner) {
            self.next = None;
        }
        if let Some(pulse) = &mut self.live
            && pulse.owner == owner
        {
            pulse.stopping = true;
        }
    }

    pub(crate) fn offer(&mut self, owner: Owner, device: Device, action: Option<Action>) {
        self.next = Some((owner, device, action));
    }

    pub(crate) fn finish(
        &mut self,
        now: u64,
        focused: Option<u64>,
        available: Option<Device>,
        mut submit: impl FnMut(Device, Action) -> bool,
    ) {
        let next = self
            .next
            .take()
            .filter(|((wid, _), motor, _)| Some(*wid) == focused && Some(*motor) == available);
        if let Some(pulse) = &mut self.live {
            if Some(pulse.device) != available || now >= pulse.until {
                self.live = None;
            } else if pulse.stopping
                || next.is_none_or(|(owner, _, action)| {
                    owner != pulse.owner || action == Some(Action::Cancel)
                })
            {
                pulse.stopping = true;
                if submit(pulse.device, Action::Cancel) {
                    self.live = None;
                }
                return;
            } else {
                // The one-shot cannot be extended by another tap.
                return;
            }
        }
        if let Some((owner, device, Some(action @ Action::Pulse { ms, .. }))) = next
            && submit(device, action)
        {
            self.live = Some(Pulse {
                owner,
                device,
                until: now.saturating_add(u64::from(ms)),
                stopping: false,
            });
        }
    }
}

impl super::Panel {
    pub(crate) fn accepts_haptics(&self) -> bool {
        self.preferences.haptics && !self.near && !self.wait_release
    }
}

impl Desktop {
    pub(super) fn finish_haptics(&mut self) {
        let queue = &self.ui.sensors.haptics;
        if queue.next.is_none() && queue.live.is_none() {
            return;
        }
        let now = (self.stats.uptime * 1000.) as u64;
        let allowed = self.ui.sensors.accepts_haptics()
            && !self.settings.dnd
            && !self.sign_in_active()
            && !self.launcher.open
            && !self.center_open
            && !self.phone.as_ref().is_some_and(|p| p.panel.visible())
            && self.ui.popup.is_none()
            && self.ui.accounts.pending.is_none();
        let focused = self
            .focused_index()
            .filter(|_| allowed)
            .map(|i| win_key(self.windows[i].id, 0));
        self.ui.sensors.haptics.finish(
            now,
            focused,
            self.stats.devices.vibrator,
            |device, action| self.sys.vibrate(now, device, action),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_mobile::haptics::Hub;

    const TAP: Action = Action::Pulse {
        ms: 80,
        amplitude: Some(150),
    };
    const OWNER: Owner = (11, 42);

    fn motor() -> Device {
        let mut hub = Hub::default();
        hub.poll(0, |_| true);
        hub.input(0, b"OHR1\x01\0\0\0\x01\x02\0\0");
        hub.device(0).unwrap()
    }

    #[test]
    fn busy_or_unfocused_taps_are_consumed_and_never_replayed() {
        let mut queue = Queue::default();
        let m = motor();
        for (available, focus) in [(None, Some(11)), (Some(m), Some(12)), (Some(m), None)] {
            queue.offer(OWNER, m, Some(TAP));
            queue.finish(0, focus, available, |_, _| panic!());
            queue.finish(1, Some(11), Some(m), |_, _| panic!());
        }
        queue.offer(OWNER, m, Some(TAP));
        queue.finish(2, Some(11), Some(m), |_, _| false);
        assert!(!queue.owns(OWNER));
        queue.finish(3, Some(11), Some(m), |_, _| panic!());
        queue.offer(OWNER, m, Some(Action::Cancel));
        queue.finish(4, Some(11), Some(m), |_, _| panic!());
    }

    #[test]
    fn only_owner_can_keep_a_pulse_and_a_busy_stop_retries_until_deadline() {
        let m = motor();
        for lost in [
            None,
            Some(((11, 43), None)),
            Some((OWNER, Some(Action::Cancel))),
        ] {
            let mut queue = Queue::default();
            queue.offer(OWNER, m, Some(TAP));
            queue.finish(1, Some(11), Some(m), |d, action| d == m && action == TAP);
            assert!(queue.owns(OWNER));
            queue.offer(OWNER, m, None);
            queue.finish(2, Some(11), Some(m), |_, _| panic!());
            if let Some((owner, action)) = lost {
                queue.offer(owner, m, action);
            }
            let mut stops = 0;
            for now in [3, 4] {
                queue.finish(now, Some(11), Some(m), |d, action| {
                    assert_eq!((d, action), (m, Action::Cancel));
                    stops += 1;
                    false
                });
                queue.offer(OWNER, m, None);
            }
            assert_eq!(stops, 2);
            queue.finish(81, Some(11), Some(m), |_, _| panic!());
            assert!(!queue.owns(OWNER));
        }
    }

    #[test]
    fn revoking_focus_stops_once_and_disconnect_never_sends_to_another_device() {
        let m = motor();
        for (now, available, expected) in [(1, Some(m), 1), (2, None, 0), (80, Some(m), 0)] {
            let mut queue = Queue::default();
            queue.offer(OWNER, m, Some(TAP));
            queue.finish(0, Some(11), Some(m), |_, _| true);
            let mut stops = 0;
            queue.offer(OWNER, m, None);
            queue.finish(now, None, available, |_, action| {
                assert_eq!(action, Action::Cancel);
                stops += 1;
                true
            });
            assert_eq!(stops, expected);
            queue.finish(now + 1, None, Some(m), |_, _| panic!());
            assert!(!queue.owns(OWNER));
        }
    }

    #[test]
    #[cfg(feature = "system")]
    fn haptics_preference_survives_restart_and_an_invalid_record_mutes_apps() {
        use super::super::{PREF, Panel};
        use crate::system::DemoSystem;
        let mut d = Desktop::new(DemoSystem::boxed());
        assert!(
            d.sensor_action("status")
                .unwrap()
                .contains("haptics=on vibrator=absent")
        );
        assert!(
            d.sensor_action("haptics off")
                .unwrap()
                .contains("haptics=off")
        );
        assert!(!Panel::load(d.sys.as_mut()).preferences.haptics);
        assert!(d.sensor_action("haptics start").is_err());
        assert!(d.sensor_action("haptics on").is_ok());
        assert!(Panel::load(d.sys.as_mut()).preferences.haptics);
        d.sys.write_file(PREF, b"damaged").unwrap();
        assert!(!Panel::load(d.sys.as_mut()).preferences.haptics);
    }
}
