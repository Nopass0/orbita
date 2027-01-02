//! Sensor access is bound to a live foreground Activity and one device
//! session. Only the latest authorized motion and environment readings
//! cross this boundary. Listeners never receive bus handles or pointers.
use super::*;
use crate::dex::{SensorField, SensorOp};

const FLOOR_MS: u64 = 100;
const GRAVITY: f32 = 9.80665;
const CHANNELS: usize = 8;

/// Supported Android Sensor.TYPE_* identifiers. Channels requiring
/// location or physical activity permissions are deliberately excluded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum SensorKind {
    /// Device acceleration including gravity, in m/s².
    Acceleration = 1,
    /// Magnetic flux density in microteslas.
    MagneticField = 2,
    /// Angular velocity in radians per second.
    Gyroscope = 4,
    /// Ambient light in lux.
    Light = 5,
    /// Atmospheric pressure in hectopascals.
    Pressure = 6,
    /// Proximity in centimetres.
    Proximity = 8,
    /// Relative humidity in percent.
    Humidity = 12,
    /// Air temperature in degrees Celsius.
    Temperature = 13,
}

use SensorKind as Kind;

impl Kind {
    const ALL: [Kind; CHANNELS] = [
        Self::Acceleration,
        Self::Light,
        Self::Gyroscope,
        Self::MagneticField,
        Self::Proximity,
        Self::Pressure,
        Self::Humidity,
        Self::Temperature,
    ];

    fn slot(self) -> usize {
        match self {
            Self::Acceleration => 0,
            Self::Light => 1,
            Self::Gyroscope => 2,
            Self::MagneticField => 3,
            Self::Proximity => 4,
            Self::Pressure => 5,
            Self::Humidity => 6,
            Self::Temperature => 7,
        }
    }

    // Names identify the Orbita logical channels. Do not reveal a physical
    // device identifier or claim that a virtual channel is a named chip.
    fn name(self) -> &'static str {
        match self {
            Self::Acceleration => "Orbita accelerometer",
            Self::Light => "Orbita ambient light",
            Self::Gyroscope => "Orbita gyroscope",
            Self::MagneticField => "Orbita magnetic field",
            Self::Proximity => "Orbita proximity",
            Self::Pressure => "Orbita barometer",
            Self::Humidity => "Orbita relative humidity",
            Self::Temperature => "Orbita ambient temperature",
        }
    }

    fn string_type(self) -> &'static str {
        match self {
            Self::Acceleration => "android.sensor.accelerometer",
            Self::Light => "android.sensor.light",
            Self::Gyroscope => "android.sensor.gyroscope",
            Self::MagneticField => "android.sensor.magnetic_field",
            Self::Proximity => "android.sensor.proximity",
            Self::Pressure => "android.sensor.pressure",
            Self::Humidity => "android.sensor.relative_humidity",
            Self::Temperature => "android.sensor.ambient_temperature",
        }
    }

    fn on_change(self) -> bool {
        matches!(
            self,
            Self::Light | Self::Proximity | Self::Humidity | Self::Temperature
        )
    }
}

/// Capability description for the system consent sheet. It contains no
/// measurements or location data. An old grant cannot bind a new device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SensorSource {
    session: u64,
    ms: u64,
    available: [bool; CHANNELS],
}

impl SensorSource {
    /// List only the channels currently supplied by the device.
    pub fn channels(self) -> impl Iterator<Item = SensorKind> {
        Kind::ALL
            .into_iter()
            .filter(move |kind| self.available[kind.slot()])
    }

    /// Verify the same channels, a continuous session and monotonic time.
    pub fn continues(self, previous: Self) -> bool {
        self.session == previous.session
            && self.available == previous.available
            && self.ms >= previous.ms
    }
}

/// Subset of native readings eligible for ordinary foreground access.
/// No positional fix, key events or step counter can be represented.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SensorChannels {
    /// Three acceleration components in milli-g.
    pub acceleration: Option<[i16; 3]>,
    /// Angular speed in tenths of a degree per second.
    pub gyro: Option<[i16; 3]>,
    /// Magnetic flux density in tenths of a microtesla.
    pub magnetic: Option<[i16; 3]>,
    /// Illuminance in lux.
    pub lux: Option<u32>,
    /// Proximity in millimetres.
    pub distance_mm: Option<u16>,
    /// Ambient temperature in tenths of a degree Celsius.
    pub temperature: Option<i16>,
    /// Air pressure in pascals.
    pub pressure: Option<u32>,
    /// Relative humidity in permille.
    pub humidity: Option<u16>,
}

impl SensorChannels {
    fn available(self, kind: Kind) -> bool {
        match kind {
            Kind::Acceleration => self.acceleration.is_some(),
            Kind::Light => self.lux.is_some(),
            Kind::Gyroscope => self.gyro.is_some(),
            Kind::MagneticField => self.magnetic.is_some(),
            Kind::Pressure => self.pressure.is_some(),
            Kind::Proximity => self.distance_mm.is_some(),
            Kind::Humidity => self.humidity.is_some(),
            Kind::Temperature => self.temperature.is_some(),
        }
    }
    fn valid(self) -> bool {
        let axis = |v: [i16; 3], limit: u16| v.iter().all(|a| a.unsigned_abs() <= limit);
        self.acceleration.is_none_or(|v| axis(v, 16_000))
            && self.gyro.is_none_or(|v| axis(v, 20_000))
            && self.magnetic.is_none_or(|v| axis(v, 20_000))
            && self.lux.is_none_or(|x| x <= 250_000)
            && self.distance_mm.is_none_or(|x| x <= 30_000)
            && self.temperature.is_none_or(|x| (-800..=1200).contains(&x))
            && self
                .pressure
                .is_none_or(|x| (10_000..=120_000).contains(&x))
            && self.humidity.is_none_or(|x| x <= 1000)
    }
}

/// A driver-timestamped sample. Values are validated at the APK boundary
/// even when the platform has already checked them on receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SensorSample {
    source: SensorSource,
    readings: SensorChannels,
}

impl SensorSample {
    /// Construct a two-channel sample from acceleration in mg and light in lux.
    pub fn new(
        session: u64,
        ms: u64,
        acceleration: Option<[i16; 3]>,
        lux: Option<u32>,
    ) -> Option<Self> {
        Self::from_channels(
            session,
            ms,
            SensorChannels {
                acceleration,
                lux,
                ..Default::default()
            },
        )
    }

    /// Bind the guest reception time in ms and a non-zero device session.
    /// Invalid values reject the sample. Missing channels stay absent.
    pub fn from_channels(session: u64, ms: u64, readings: SensorChannels) -> Option<Self> {
        let available = Kind::ALL.map(|kind| readings.available(kind));
        if session == 0
            || ms > i64::MAX as u64 / 1_000_000
            || !available.contains(&true)
            || !readings.valid()
        {
            return None;
        }
        Some(Self {
            source: SensorSource {
                session,
                ms,
                available,
            },
            readings,
        })
    }

    /// Return only the channel inventory, identity and time.
    pub fn source(self) -> SensorSource {
        self.source
    }

    fn event(self, kind: Kind) -> Option<Event> {
        let r = self.readings;
        let scalar = |v| [v, 0.0, 0.0];
        let values = match kind {
            Kind::Acceleration => r.acceleration?.map(|v| f32::from(v) * (GRAVITY / 1000.0)),
            Kind::Gyroscope => r
                .gyro?
                .map(|v| f32::from(v) * (core::f32::consts::PI / 1800.0)),
            Kind::MagneticField => r.magnetic?.map(|v| f32::from(v) / 10.0),
            Kind::Light => scalar(r.lux? as f32),
            Kind::Proximity => scalar(f32::from(r.distance_mm?) / 10.0),
            Kind::Pressure => scalar(r.pressure? as f32 / 100.0),
            Kind::Humidity => scalar(f32::from(r.humidity?) / 10.0),
            Kind::Temperature => scalar(f32::from(r.temperature?) / 10.0),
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
            Kind::Acceleration | Kind::Gyroscope | Kind::MagneticField => 3,
            _ => 1,
        }
    }

    pub(super) fn values(&self) -> &[f32] {
        &self.values[..self.len()]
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
            // The driver does not report calibrated accuracy for any channel.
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
    previous_value: Option<u32>,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Session {
    source: Option<SensorSource>,
    slots: [Option<Slot>; CHANNELS],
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
            previous_value: None,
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
            if at < slot.ready_at {
                continue;
            }
            let event = sample.event(kind)?;
            if kind.on_change() {
                let bits = event.values[0].to_bits();
                if slot.previous_value == Some(bits) {
                    continue;
                }
                slot.previous_value = Some(bits);
            }
            slot.ready_at = at.saturating_add(slot.period);
            self.next = at.saturating_add(FLOOR_MS);
            self.turn = (i + 1) % CHANNELS;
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
            (Name, [Sensor(k)]) => Value::Platform(k.name()),
            (StringType, [Sensor(k)]) => Value::Platform(k.string_type()),
            (ReportingMode, [Sensor(k)]) => Int(i32::from(k.on_change())),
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
                self.sensors.slots = [None; CHANNELS];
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
    fn channel_names_describe_the_logical_device_without_exposing_its_session() {
        let mut app = launch(true);
        let mut names = alloc::collections::BTreeSet::new();
        for kind in Kind::ALL {
            let channel = Value::Sensor(kind);
            let Some(Value::Platform(name)) =
                app.state.sensor_call(SensorOp::Name, &[channel]).unwrap()
            else {
                panic!()
            };
            assert!(name.starts_with("Orbita ") && !name.contains('7'));
            assert!(names.insert(name));
        }
        assert!(
            app.state
                .sensor_call(SensorOp::Name, &[Value::SensorManager])
                .is_err()
        );
        assert!(
            app.state
                .sensor_call(SensorOp::Name, &[Value::Int(0)])
                .is_err()
        );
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

#[cfg(test)]
mod channels;
