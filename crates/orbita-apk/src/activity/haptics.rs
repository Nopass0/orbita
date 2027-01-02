//! A vibrator handle is a capability query only. A request becomes visible
//! to the shell after the foreground event has committed successfully.
use super::*;
use crate::dex::{HapticKind, HapticOp};

pub(crate) const PERMISSION: &str = "android.permission.VIBRATE";

/// Public capabilities of the default motor. No device ID or host handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Vibrator {
    /// True only for a driver that accepts specific amplitudes.
    pub variable: bool,
}

/// Most recent foreground haptic request. The platform must still enforce
/// focus, ownership, permissions, device liveness and its rate limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Vibration {
    /// A bounded, non-repeating pulse. None selects the device's default.
    OneShot {
        /// Between 1 and 250 milliseconds, inclusive.
        ms: u16,
        /// A specific requested Android amplitude, from 1 through 255.
        amplitude: Option<u8>,
    },
    /// Stop this Activity's effect, never another client's pulse.
    Cancel,
}

impl Vibration {
    // Orbita's one-shot driver offers duration and optional amplitude only.
    // Provide native fallbacks for the three Android single-click presets.
    fn predefined(id: i32) -> Result<Self> {
        let (ms, amplitude) = match id {
            0 => (20, 160),                    // EFFECT_CLICK
            2 => (12, 90),                     // EFFECT_TICK
            5 => (32, 230),                    // EFFECT_HEAVY_CLICK
            1 => return Err(Error::Framework), // No double-click scheduler.
            _ => return Err(Bad),
        };
        Ok(Self::OneShot {
            ms,
            amplitude: Some(amplitude),
        })
    }

    fn pulse(duration: &[Value], amplitude: i32) -> Result<Self> {
        let ms = match wide::value(duration)? {
            n @ 1..=250 => n as u16,
            _ => return Err(Error::Limit),
        };
        let amplitude = match amplitude {
            -1 => None, // VibrationEffect.DEFAULT_AMPLITUDE
            a @ 1..=255 => Some(a as u8),
            _ => return Err(Bad),
        };
        Ok(Self::OneShot { ms, amplitude })
    }
}

impl crate::Package {
    /// Bind the public motor capabilities before launching the Activity.
    pub fn set_vibrator(&mut self, device: Option<Vibrator>) {
        if let Ok(p) = &mut self.program {
            p.vibrator = device;
        }
    }
}

impl Activity {
    /// Refresh availability, invalidating any undelivered request.
    pub fn set_vibrator(&mut self, device: Option<Vibrator>) {
        self.program.vibrator = device;
        self.state.vibration = None;
    }

    /// The app declares VIBRATE, a motor exists and this screen can request a
    /// pulse. System settings and focus are still enforced by the shell.
    pub fn vibration_access(&self) -> bool {
        !self.closed
            && !self.state.intent.incoming_text
            && self.program.vibration_declared
            && self.program.vibrator.is_some()
            && self.camera_request().is_none()
            && self.notification_request().is_none()
            && self.media_request().is_none()
            && self.web_request().is_none()
    }

    /// Consume a committed foreground action exactly once. No action belongs
    /// to a finished, obscured or suspended Activity.
    pub fn take_vibration(&mut self) -> Option<Vibration> {
        self.state
            .vibration
            .take()
            .filter(|_| self.vibration_access())
    }
}

impl State {
    fn effect(&mut self, pulse: Vibration) -> Result<Option<Value>> {
        // Equal parameters still produce distinct Java object references.
        self.effect_serial = self.effect_serial.checked_add(1).ok_or(Error::Limit)?;
        Ok(Some(Value::VibrationEffect(self.effect_serial, pulse)))
    }

    pub(super) fn haptic_call(
        &mut self,
        p: &Program,
        op: HapticOp,
        args: &[Value],
        b: &Budget,
    ) -> Result<Option<Value>> {
        use HapticKind::{Manager, Motor};
        use HapticOp::*;
        use Value::{Haptic, Int};

        let action = match (op, args) {
            (DefaultMotor, [Haptic(Manager)]) => return Ok(Some(Haptic(Motor))),
            (Present, [Haptic(Motor)]) => return Ok(Some(Int(i32::from(p.vibrator.is_some())))),
            (Variable, [Haptic(Motor)]) => {
                return Ok(Some(Int(i32::from(p.vibrator.is_some_and(|v| v.variable)))));
            }
            (OneShot, [low, high, Int(amplitude)]) => {
                return self.effect(Vibration::pulse(&[*low, *high], *amplitude)?);
            }
            (Predefined, [Int(id)]) => return self.effect(Vibration::predefined(*id)?),
            (Legacy, [Haptic(Motor), low, high]) => Vibration::pulse(&[*low, *high], -1)?,
            (
                Play,
                [
                    Haptic(Motor),
                    Value::VibrationEffect(_, pulse @ Vibration::OneShot { .. }),
                ],
            ) => *pulse,
            (Cancel(expected), [Haptic(actual)]) if expected == *actual => Vibration::Cancel,
            _ => return Err(Bad),
        };
        if !p.vibration_declared {
            return Err(Error::Framework);
        }
        // No hidden or delayed pulse. Consecutive calls in a single event
        // replace each other, including an explicit cancel before publication.
        if p.vibrator.is_some() && b.has_foreground_gesture() && !self.intent.incoming_text {
            self.vibration = Some(action);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    use HapticKind::{Manager, Motor};
    use Value::{Haptic, Int};

    fn package(variable: Option<bool>) -> Package {
        let mut package =
            Package::inspect(include_bytes!("../../tests/haptics/Haptics.apk").to_vec()).unwrap();
        package.installable().unwrap();
        assert_eq!(package.info().permissions, [PERMISSION]);
        package.set_vibrator(variable.map(|variable| Vibrator { variable }));
        package
    }

    #[test]
    fn signed_activity_observes_absence_amplitude_default_cancel_and_disconnect() {
        let mut app = package(None).launch().unwrap();
        assert_eq!(app.views()[0].text, "No vibrator");
        app.click(1).unwrap();
        assert!(app.take_vibration().is_none());
        for (variable, amplitude) in [(true, Some(150)), (false, None)] {
            app.set_vibrator(Some(Vibrator { variable }));
            app.click(3).unwrap();
            assert_eq!(app.views()[0].text, "Vibrator ready");
            app.click(1).unwrap();
            assert_eq!(app.views()[0].text, "Pulse requested");
            assert_eq!(
                app.take_vibration(),
                Some(Vibration::OneShot { ms: 80, amplitude })
            );
            assert!(app.take_vibration().is_none());
            app.click(2).unwrap();
            assert_eq!(app.take_vibration(), Some(Vibration::Cancel));
            app.click(1).unwrap();
            app.set_vibrator(None);
            assert!(app.take_vibration().is_none());
            app.click(3).unwrap();
            assert_eq!(app.views()[0].text, "No vibrator");
        }
    }

    #[test]
    fn undeclared_permission_fails_the_whole_event_and_never_submits() {
        let mut app = package(Some(true)).launch().unwrap();
        assert!(app.vibration_access());
        app.program.vibration_declared = false;
        assert!(!app.vibration_access());
        for button in [1, 2] {
            assert_eq!(app.click(button), Err(Error::Framework));
            assert!(app.take_vibration().is_none());
            assert_eq!(app.views()[0].text, "Vibrator ready");
        }
    }

    #[test]
    fn haptic_service_rejects_wrong_receivers_and_stale_or_ambient_authority() {
        use HapticOp::*;
        let mut app = package(Some(true)).launch().unwrap();
        let mut budget = Budget::new(&app.state).unwrap();
        let p = &app.program;
        let s = &mut app.state;
        let [lo, hi] = wide::words(12);
        let motor = Haptic(Motor);
        assert_eq!(
            s.haptic_call(p, DefaultMotor, &[Haptic(Manager)], &budget),
            Ok(Some(motor))
        );
        assert!(
            s.haptic_call(p, Present, &[Haptic(Manager)], &budget)
                .is_err()
        );
        assert!(
            s.haptic_call(p, Cancel(Manager), &[motor], &budget)
                .is_err()
        );
        let shot = s
            .haptic_call(p, OneShot, &[lo, hi, Int(-1)], &budget)
            .unwrap()
            .unwrap();
        let other = s
            .haptic_call(p, OneShot, &[lo, hi, Int(-1)], &budget)
            .unwrap()
            .unwrap();
        assert_ne!(shot, other);
        s.haptic_call(p, Play, &[motor, shot], &budget).unwrap();
        assert!(s.vibration.is_none());
        budget.gesture = true;
        budget.watching = true;
        s.haptic_call(p, Play, &[motor, shot], &budget).unwrap();
        assert!(s.vibration.is_none());
        budget.watching = false;
        s.haptic_call(p, Play, &[motor, shot], &budget).unwrap();
        assert_eq!(
            s.vibration,
            Some(Vibration::OneShot {
                ms: 12,
                amplitude: None
            })
        );
        s.haptic_call(p, Cancel(Manager), &[Haptic(Manager)], &budget)
            .unwrap();
        assert_eq!(app.take_vibration(), Some(Vibration::Cancel));
    }

    #[test]
    fn cached_references_are_typed_and_permission_is_independent_of_device_presence() {
        let mut app = package(None).launch().unwrap();
        let mut budget = Budget::new(&app.state).unwrap();
        for granted in [true, false] {
            app.program.vibration_declared = granted;
            let permission = app.state.camera_call(
                &app.program,
                crate::dex::CameraOp::Check,
                &[Value::This, Value::Platform(PERMISSION)],
                &mut budget,
            );
            assert_eq!(permission, Ok(Some(Int(if granted { 0 } else { -1 }))));
        }
        assert!(Haptic(Motor).matches(Field::Haptic(Motor)));
        assert!(Haptic(Manager).matches(Field::Haptic(Manager)));
        assert!(!Haptic(Manager).matches(Field::Haptic(Motor)));
        assert!(!Haptic(Motor).matches(Field::VibrationEffect));
        let shot = Value::VibrationEffect(
            1,
            Vibration::OneShot {
                ms: 1,
                amplitude: None,
            },
        );
        assert!(shot.matches(Field::VibrationEffect));
        assert!(!shot.matches(Field::Haptic(Manager)));
        // The same motor reference rediscovers capabilities at the next call.
        app.set_vibrator(Some(Vibrator { variable: true }));
        assert_eq!(
            app.state
                .haptic_call(&app.program, HapticOp::Present, &[Haptic(Motor)], &budget),
            Ok(Some(Int(1)))
        );
        app.set_vibrator(None);
        assert_eq!(
            app.state
                .haptic_call(&app.program, HapticOp::Present, &[Haptic(Motor)], &budget),
            Ok(Some(Int(0)))
        );
    }

    #[test]
    fn predefined_effects_use_the_same_permission_gesture_and_motor_checks() {
        use HapticOp::*;
        let mut app = package(Some(true)).launch().unwrap();
        let mut budget = Budget::new(&app.state).unwrap();
        let p = &mut app.program;
        let s = &mut app.state;
        for (id, ms, strength) in [(0, 20, 160), (2, 12, 90), (5, 32, 230)] {
            let effect = s
                .haptic_call(p, Predefined, &[Int(id)], &budget)
                .unwrap()
                .unwrap();
            let args = [Haptic(Motor), effect];
            budget.gesture = false;
            s.haptic_call(p, Play, &args, &budget).unwrap();
            assert!(s.vibration.is_none());
            budget.gesture = true;
            p.vibration_declared = false;
            assert_eq!(
                s.haptic_call(p, Play, &args, &budget),
                Err(Error::Framework)
            );
            assert!(s.vibration.is_none());
            p.vibration_declared = true;
            s.haptic_call(p, Play, &args, &budget).unwrap();
            assert_eq!(
                s.vibration.take(),
                Some(Vibration::OneShot {
                    ms,
                    amplitude: Some(strength),
                })
            );
        }
        p.vibrator = None;
        let click = s
            .haptic_call(p, Predefined, &[Int(0)], &budget)
            .unwrap()
            .unwrap();
        s.haptic_call(p, Play, &[Haptic(Motor), click], &budget)
            .unwrap();
        for invalid in [-1, 1, 3, 4, i32::MAX] {
            assert!(
                s.haptic_call(p, Predefined, &[Int(invalid)], &budget)
                    .is_err()
            );
        }
        assert!(
            s.haptic_call(p, Predefined, &[Haptic(Motor)], &budget)
                .is_err()
        );
        assert!(s.vibration.is_none());
    }

    #[test]
    fn durations_and_amplitudes_are_never_truncated_or_wrapped() {
        for n in [0, -1, 251, (1_i64 << 32) + 1, i64::MAX] {
            assert_eq!(Vibration::pulse(&wide::words(n), -1), Err(Error::Limit));
        }
        let words = wide::words(250);
        for a in [i32::MIN, -2, 0, 256] {
            assert!(Vibration::pulse(&words, a).is_err());
        }
        for a in [-1, 1, 255] {
            assert!(Vibration::pulse(&words, a).is_ok());
        }
        assert!(Vibration::pulse(&[Int(1), Int(0)], 1).is_err());
    }
}
