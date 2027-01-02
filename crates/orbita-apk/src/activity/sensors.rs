//! Sensor access is bound to a live foreground Activity and one device
//! session. Only the latest accepted acceleration and light sample crosses
//! this boundary. A listener never gets the sensor bus or an array pointer.
use super::*;
use crate::dex::{SensorField, SensorOp};

const FLOOR_MS: u64 = 100;
const GRAVITY: f32 = 9.80665;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(super) enum Kind {
    Acceleration = 1,
    Light = 5,
}

impl Kind {
    const ALL: [Kind; 2] = [Self::Acceleration, Self::Light];
    fn slot(self) -> usize {
        usize::from(self == Self::Light)
    }
}

/// Capability description for the system consent sheet. It contains no
/// measurements or location data. An old grant cannot bind a new device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SensorSource {
    session: u64,
    ms: u64,
    available: [bool; 2],
}

impl SensorSource {
    /// The launch can access an accelerometer.
    pub fn acceleration(self) -> bool {
        self.available[0]
    }
    /// The launch can access ambient light.
    pub fn light(self) -> bool {
        self.available[1]
    }
    /// Verify the same channels, a continuous session and monotonic time.
    pub fn continues(self, previous: Self) -> bool {
        self.session == previous.session
            && self.available == previous.available
            && self.ms >= previous.ms
    }
}

/// A driver-timestamped sample. Values are validated at the APK boundary
/// even when the platform has already checked them on receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SensorSample {
    source: SensorSource,
    acceleration: Option<[i16; 3]>,
    lux: Option<u32>,
}

impl SensorSample {
    /// Construct from the guest reception clock (ms), acceleration in mg,
    /// and ambient light in lux. Never synthesize a missing channel as zero.
    pub fn new(
        session: u64,
        ms: u64,
        acceleration: Option<[i16; 3]>,
        lux: Option<u32>,
    ) -> Option<Self> {
        if session == 0
            || ms > i64::MAX as u64 / 1_000_000
            || (acceleration.is_none() && lux.is_none())
            || acceleration.is_some_and(|v| v.iter().any(|a| !(-16_000..=16_000).contains(a)))
            || lux.is_some_and(|x| x > 250_000)
        {
            return None;
        }
        Some(Self {
            source: SensorSource {
                session,
                ms,
                available: [acceleration.is_some(), lux.is_some()],
            },
            acceleration,
            lux,
        })
    }

    /// Return only the channel inventory, identity and time.
    pub fn source(self) -> SensorSource {
        self.source
    }

    fn event(self, kind: Kind) -> Option<Event> {
        let values = match kind {
            Kind::Acceleration => self
                .acceleration?
                .map(|v| f32::from(v) * (GRAVITY / 1000.0)),
            Kind::Light => [self.lux? as f32, 0.0, 0.0],
        };
        Some(Event {
            kind,
            values,
            ns: (self.source.ms * 1_000_000) as i64,
        })
    }
}

/// Single callback-local record. The DEX handle and values cannot be
/// constructed by app code or put into long-lived Activity fields.
#[derive(Clone, Copy)]
pub(super) struct Event {
    kind: Kind,
    values: [f32; 3],
    ns: i64,
}

impl Event {
    pub(super) fn len(self) -> usize {
        match self.kind {
            Kind::Acceleration => 3,
            Kind::Light => 1,
        }
    }

    pub(super) fn bits(self, index: i32) -> Result<i32> {
        let i = usize::try_from(index).map_err(|_| Bad)?;
        let value = self.values[..self.len()].get(i).ok_or(Bad)?;
        Ok(value.to_bits() as i32)
    }

    pub(super) fn read(
        self,
        frame: &mut Frame,
        dst: u8,
        actor: u8,
        field: SensorField,
    ) -> Result<()> {
        if frame.get(actor)? != Value::SensorEvent {
            return Err(Bad);
        }
        let v = match field {
            SensorField::Values => Value::SensorValues,
            SensorField::Sensor => Value::Sensor(self.kind),
            // Neither supported channel reports a calibrated accuracy.
            SensorField::Accuracy => Value::Int(0), // SENSOR_STATUS_UNRELIABLE
            SensorField::Timestamp => return frame.put_long(dst, self.ns),
        };
        frame.put(dst, v);
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Slot {
    period: u64,
    ready_at: u64,
    previous_lux: Option<u32>,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Session {
    source: Option<SensorSource>,
    slots: [Option<Slot>; 2],
    turn: usize,
    next: u64,
}

impl Session {
    pub(super) fn new(source: Option<SensorSource>) -> Self {
        Self {
            source,
            ..Default::default()
        }
    }

    fn present(&self, kind: Kind) -> bool {
        self.source.is_some_and(|s| s.available[kind.slot()])
    }

    fn register(&mut self, kind: Kind, delay: i32) -> bool {
        let Some(source) = self.source.filter(|s| s.available[kind.slot()]) else {
            return false;
        };
        let period = match delay {
            // FASTEST, GAME and UI are all capped at the shell's floor.
            0..=2 => FLOOR_MS,
            3 => 200, // SENSOR_DELAY_NORMAL
            4.. => (delay as u64).div_ceil(1000).max(FLOOR_MS),
            _ => return false,
        };
        self.slots[kind.slot()] = Some(Slot {
            period,
            ready_at: source.ms.saturating_add(1),
            previous_lux: None,
        });
        true
    }

    fn take(&mut self, sample: SensorSample) -> Option<Event> {
        let at = sample.source.ms;
        if at < self.next {
            return None;
        }
        for offset in 0..self.slots.len() {
            let i = (self.turn + offset) % self.slots.len();
            let Some(slot) = &mut self.slots[i] else {
                continue;
            };
            let kind = Kind::ALL[i];
            if at < slot.ready_at || (kind == Kind::Light && slot.previous_lux == sample.lux) {
                continue;
            }
            let event = sample.event(kind)?;
            slot.ready_at = at.saturating_add(slot.period);
            if kind == Kind::Light {
                slot.previous_lux = sample.lux;
            }
            self.next = at.saturating_add(FLOOR_MS);
            self.turn = 1 - i;
            return Some(event);
        }
        None
    }
}

impl crate::Package {
    /// Ask for consent only when a verified launcher can register an
    /// Android SensorEventListener. Merely importing a class does not ask.
    pub fn requests_sensors(&self) -> bool {
        !self.share_only()
            && self.program.as_ref().is_ok_and(|p| {
                p.screens
                    .get(&p.entry)
                    .is_some_and(|s| s.sensor_listener.is_some())
                    && p.methods.iter().flatten().any(|m| {
                        m.ops.iter().any(|op| {
                            matches!(
                                op,
                                Op::Invoke {
                                    target: Call::Sensor(SensorOp::Register),
                                    ..
                                }
                            )
                        })
                    })
            })
    }

    /// Supply a one-launch capability after the shell validates user consent.
    /// Omit it for denial, no device or an expired review.
    pub fn grant_sensors(&mut self, source: Option<SensorSource>) {
        if let Ok(p) = &mut self.program {
            p.sensor_source = source
        }
    }
}

impl Activity {
    /// A transient grant for this screen. Replacing the APK or losing focus
    /// must revoke it even if no listener is currently registered.
    pub fn sensor_access(&self) -> bool {
        !self.closed && self.state.sensors.source.is_some()
    }

    /// Drop every registration. No callback resumes on a later focus change.
    pub fn revoke_sensors(&mut self) {
        self.state.sensors = Session::default();
    }

    /// Update only inventory and clock. No DEX executes here. Retire a stale
    /// session before an application can register another listener.
    pub fn sync_sensors(&mut self, current: Option<SensorSource>) {
        if let Some(old) = self.state.sensors.source {
            if current.is_some_and(|s| s.continues(old)) {
                self.state.sensors.source = current;
            } else {
                self.revoke_sensors();
            }
        }
    }

    /// Whether a sample requires a callback. This performs no filesystem
    /// access and can avoid repeated ownership checks for a cached reading.
    pub fn sensor_due(&self, sample: SensorSample) -> bool {
        let mut session = self.state.sensors;
        self.sensor_access()
            && session.source.is_some_and(|s| sample.source.continues(s))
            && session.take(sample).is_some()
    }

    /// Deliver at most one fresh record to an authorized, foreground
    /// listener. Invocations must follow revalidation of the installed APK.
    /// A callback is transactional and does not count as a user gesture.
    pub fn sensor_changed(&mut self, sample: SensorSample) -> Result<bool> {
        self.sync_sensors(Some(sample.source()));
        if !self.sensor_access()
            || self.state.pending.is_some()
            || self.notification_request().is_some()
            || self.media_request().is_some()
            || self.camera_request().is_some()
            || self.web_request().is_some()
        {
            return Ok(false);
        }
        let mut session = self.state.sensors;
        let Some(event) = session.take(sample) else {
            return Ok(false);
        };
        let mut state = self.state.clone();
        state.sensors = session;
        let callback = state.screen.sensor_listener.ok_or(Bad)?;
        let frame = Frame::new(&self.program, callback, &[Value::This, Value::SensorEvent])?;
        let mut budget = Budget::new(&state)?;
        budget.sensor = Some(event);
        let result = state.run(&self.program, frame, &mut budget)?;
        if result.is_some()
            || state.pending.is_some()
            || state.camera.pending.is_some()
            || state.notices.prompt.is_some()
            || state.media.is_some()
            || state.vibration.is_some()
        {
            return Err(Bad);
        }
        self.publish(state)?;
        Ok(true)
    }
}

impl State {
    pub(super) fn sensor_call(&mut self, op: SensorOp, args: &[Value]) -> Result<Option<Value>> {
        use SensorOp::*;
        use Value::{Int, Sensor, SensorManager, This};
        let answer = match (op, args) {
            (Default, [SensorManager, Int(id)]) => Kind::ALL
                .into_iter()
                .find(|&k| k as i32 == *id && self.sensors.present(k))
                .map(Sensor)
                .unwrap_or(Int(0)),
            (Type, [Sensor(k)]) => Int(*k as i32),
            (Register, [SensorManager, This, Sensor(k), Int(delay)]) => Int(i32::from(
                self.screen.sensor_listener.is_some()
                    && !self.intent.incoming_text
                    && self.sensors.register(*k, *delay),
            )),
            (Register, [SensorManager, This, Int(0), Int(_)]) => Int(0),
            (Unregister, [SensorManager, This, Sensor(k)]) => {
                self.sensors.slots[k.slot()] = None;
                return Ok(None);
            }
            (UnregisterAll, [SensorManager, This]) => {
                self.sensors.slots = [None; 2];
                return Ok(None);
            }
            _ => return Err(Bad),
        };
        Ok(Some(answer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;

    fn sample(ms: u64, y: i16, lux: u32) -> SensorSample {
        SensorSample::new(7, ms, Some([0, y, 0]), Some(lux)).unwrap()
    }

    fn launch(allow: bool) -> Activity {
        let mut p =
            Package::inspect(include_bytes!("../../tests/sensors/Sensors.apk").to_vec()).unwrap();
        p.installable().unwrap();
        assert!(p.requests_sensors());
        if allow {
            p.grant_sensors(Some(sample(0, 1000, 430).source()));
        }
        let app = p.launch().unwrap();
        assert_eq!(app.views()[0].text, "Choose a sensor");
        app
    }

    #[test]
    fn signed_sensor_manager_observes_only_fresh_authorized_samples_and_unregisters() {
        let mut app = launch(true);
        assert!(app.sensor_access());
        assert!(!app.sensor_changed(sample(1, 1000, 430)).unwrap());
        app.click(1).unwrap();
        assert_eq!(app.views()[0].text, "Listening");
        assert!(!app.sensor_changed(sample(1, 1000, 430)).unwrap());
        assert!(app.sensor_changed(sample(21, 1000, 430)).unwrap());
        assert_eq!(app.views()[0].text, "Light 430 lx");
        assert!(!app.sensor_changed(sample(22, 0, 0)).unwrap());
        assert!(!app.sensor_changed(sample(321, 0, 430)).unwrap());
        assert!(app.sensor_changed(sample(322, 0, 0)).unwrap());
        assert_eq!(app.views()[0].text, "Light 0 lx");
        app.click(2).unwrap();
        assert!(app.sensor_changed(sample(431, 1000, 10)).unwrap());
        assert_eq!(app.views()[0].text, "Y 10 m/s²");
        assert!(!app.sensor_changed(sample(621, -1000, 450)).unwrap());
        assert!(app.sensor_changed(sample(631, -1000, 450)).unwrap());
        assert_eq!(app.views()[0].text, "Y -10 m/s²");
        app.click(3).unwrap();
        assert!(!app.sensor_changed(sample(932, 0, 900)).unwrap());
        assert_eq!(app.views()[0].text, "Stopped");
    }

    #[test]
    fn sensor_manager_fails_closed_without_approval_or_after_disconnect_blur_or_clock_reset() {
        let mut denied = launch(false);
        denied.click(1).unwrap();
        assert_eq!(denied.views()[0].text, "No sensor");
        assert!(!denied.sensor_changed(sample(12, 300, 22)).unwrap());
        for loss in 0..5 {
            let mut app = launch(true);
            app.click(1).unwrap();
            assert!(app.sensor_changed(sample(50, 0, 0)).unwrap());
            match loss {
                0 => app.revoke_sensors(),
                1 => app.sync_sensors(None),
                2 => app.sync_sensors(Some(
                    SensorSample::new(8, 65, Some([0; 3]), Some(1))
                        .unwrap()
                        .source(),
                )),
                3 => app.sync_sensors(Some(
                    SensorSample::new(7, 65, None, Some(1)).unwrap().source(),
                )),
                _ => app.sync_sensors(Some(sample(49, 0, 10).source())),
            }
            assert!(!app.sensor_access());
            assert!(!app.sensor_changed(sample(501, 0, 135)).unwrap());
            assert_eq!(app.views()[0].text, "Light 0 lx");
            app.click(2).unwrap();
            assert_eq!(app.views()[0].text, "No sensor");
        }
    }

    #[test]
    fn sensor_manager_bounds_rates_invalid_channels_indices_and_object_scope() {
        for source in [
            SensorSample::new(0, 1, Some([0; 3]), None),
            SensorSample::new(1, u64::MAX, None, Some(1)),
            SensorSample::new(1, 2, None, None),
            SensorSample::new(1, 3, None, Some(250001)),
            SensorSample::new(1, 4, Some([0, 16001, 0]), None),
        ] {
            assert!(source.is_none());
        }
        let data = sample(100, 1000, 0);
        let accel = data.event(Kind::Acceleration).unwrap();
        assert_eq!(accel.ns, 100_000_000);
        assert_eq!(accel.len(), 3);
        assert_eq!(accel.bits(1), Ok(GRAVITY.to_bits() as i32));
        assert!(accel.bits(-1).is_err() && accel.bits(3).is_err());
        let light = data.event(Kind::Light).unwrap();
        assert_eq!(light.bits(0), Ok(0));
        assert!(light.bits(1).is_err());
        assert!(!Value::SensorEvent.matches(Field::Sensor));
        assert!(!Value::SensorValues.matches(Field::View));
        let mut s = Session::new(Some(data.source()));
        assert!(!s.register(Kind::Light, -1));
        assert!(s.register(Kind::Light, 0));
        assert!(s.register(Kind::Acceleration, 1));
        assert_eq!(s.take(sample(101, 0, 2)).unwrap().kind, Kind::Acceleration);
        assert!(s.take(sample(200, 0, 2)).is_none());
        assert_eq!(s.take(sample(201, 0, 2)).unwrap().kind, Kind::Light);
        assert_eq!(s.take(sample(301, 0, 3)).unwrap().kind, Kind::Acceleration);
        assert_eq!(s.take(sample(401, 0, 3)).unwrap().kind, Kind::Light);
    }
}
