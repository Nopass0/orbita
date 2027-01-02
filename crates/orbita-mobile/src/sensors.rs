//! Snapshot protocol for the dedicated VirtIO sensor hub. A request
//! authorizes one reply. All values have explicit units and unavailable
//! channels stay absent. No device paths, commands or text cross this port.

/// Size in bytes of one request, in little-endian order.
pub const QUERY: usize = 8;
/// Size in bytes of one complete sensor frame, including the checksum.
pub const RECORD: usize = 64;
const RESPONSE: &[u8; 4] = b"OSN1";
const AGE_MS: u64 = 1600;
const RETRY_MS: u64 = 480;
const INTERVAL_MS: u64 = 50;

/// Geographic fix. Latitude and longitude are signed millionths of a degree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fix {
    /// Latitude, north positive, −90° to +90°.
    pub north: i32,
    /// Longitude, east positive, −180° to +180°.
    pub east: i32,
    /// Altitude in decimetres.
    pub altitude_dm: i32,
}

/// Physical-style keys supported by the phone shell. The device cannot
/// supply arbitrary key codes or command strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Button {
    /// Short press of the lock key.
    Lock = 1,
    /// Raise the master volume.
    Louder = 2,
    /// Lower the master volume.
    Quieter = 3,
}

/// A coherent reading, decoupled from the transport and host clock.
/// Vector axes point to the device's right, top, and out of the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Snapshot {
    /// Acceleration including gravity in milli-g, up to ±16 g.
    pub acceleration: Option<[i16; 3]>,
    /// Angular velocity in tenths of a degree per second.
    pub gyro: Option<[i16; 3]>,
    /// Magnetic flux density in tenths of a microtesla.
    pub magnetic: Option<[i16; 3]>,
    /// Incident illumination in lux.
    pub lux: Option<u32>,
    /// Distance to the nearest object in millimetres.
    pub distance_mm: Option<u16>,
    /// Ambient temperature in tenths of a degree Celsius.
    pub temperature: Option<i16>,
    /// Absolute pressure in pascals.
    pub pressure: Option<u32>,
    /// Relative humidity in permille.
    pub humidity: Option<u16>,
    /// Number of steps since reset.
    pub steps: Option<u32>,
    /// Optional simulated position, absent until explicitly supplied.
    pub position: Option<Fix>,
    /// One key event paired with a rolling event number.
    pub button: Option<(u8, Button)>,
}

/// Nonzero request number returned by the guest. The matching response must
/// copy the same number so late replies are not delivered to a new request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query(u32);

impl Query {
    /// Validate an entire request before generating a response.
    pub fn parse(bytes: [u8; QUERY]) -> Option<Self> {
        let id = u32::from_le_bytes(bytes[4..].try_into().ok()?);
        (&bytes[..4] == b"OSQ1" && id != 0).then_some(Self(id))
    }

    fn bytes(self) -> [u8; QUERY] {
        let mut b = *b"OSQ1\0\0\0\0";
        b[4..].copy_from_slice(&self.0.to_le_bytes());
        b
    }

    /// Validate all channels and encode a reply, with zeroed unused bytes.
    pub fn answer(self, data: Snapshot) -> Option<[u8; RECORD]> {
        let mut b = [0; RECORD];
        b[..4].copy_from_slice(RESPONSE);
        b[4..8].copy_from_slice(&self.0.to_le_bytes());
        let mut mask = 0u16;
        for (channel, (vector, limit)) in [
            (data.acceleration, 16000),
            (data.gyro, 20000),
            (data.magnetic, 20000),
        ]
        .into_iter()
        .enumerate()
        {
            let Some(v) = vector else { continue };
            mask |= 1 << channel;
            for (axis, value) in v.into_iter().enumerate() {
                if value.unsigned_abs() > limit {
                    return None;
                }
                let start = 10 + channel * 6 + axis * 2;
                b[start..start + 2].copy_from_slice(&value.to_le_bytes());
            }
        }
        macro_rules! channel {
            ($index:literal,$start:literal,$value:expr,$range:expr) => {
                if let Some(value) = $value {
                    if !($range).contains(&value) {
                        return None;
                    }
                    mask |= 1 << $index;
                    let bytes = value.to_le_bytes();
                    b[$start..$start + bytes.len()].copy_from_slice(&bytes);
                }
            };
        }
        channel!(3, 28, data.lux, 0..=250000);
        channel!(4, 32, data.distance_mm, 0..=30000);
        channel!(5, 34, data.temperature, -800..=1200);
        channel!(6, 36, data.pressure, 10000..=120000);
        channel!(7, 40, data.humidity, 0..=1000);
        if let Some((number, key)) = data.button {
            b[42] = number;
            b[43] = key as u8;
        }
        channel!(8, 44, data.steps, 0..=1_000_000_000);
        if let Some(loc) = data.position {
            if loc.north.unsigned_abs() > 90_000_000
                || loc.east.unsigned_abs() > 180_000_000
                || !(-12_000..=200_000).contains(&loc.altitude_dm)
            {
                return None;
            }
            mask |= 1 << 9;
            b[48..52].copy_from_slice(&loc.north.to_le_bytes());
            b[52..56].copy_from_slice(&loc.east.to_le_bytes());
            b[56..60].copy_from_slice(&loc.altitude_dm.to_le_bytes());
        }
        b[8..10].copy_from_slice(&mask.to_le_bytes());
        let check = crc(&b[..60]);
        b[60..].copy_from_slice(&check.to_le_bytes());
        Some(b)
    }

    fn read(self, b: &[u8; RECORD]) -> Option<Snapshot> {
        let byte_pair = |k: usize| [b[k], b[k + 1]];
        let word = |k: usize| [b[k], b[k + 1], b[k + 2], b[k + 3]];
        let mask = u16::from_le_bytes(byte_pair(8));
        let set = |i: u8| mask & (1 << i) != 0;
        let vector = |i: u8| {
            set(i).then(|| {
                core::array::from_fn(|axis| {
                    i16::from_le_bytes(byte_pair(10 + i as usize * 6 + axis * 2))
                })
            })
        };
        let data = Snapshot {
            acceleration: vector(0),
            gyro: vector(1),
            magnetic: vector(2),
            lux: set(3).then(|| u32::from_le_bytes(word(28))),
            distance_mm: set(4).then(|| u16::from_le_bytes(byte_pair(32))),
            temperature: set(5).then(|| i16::from_le_bytes(byte_pair(34))),
            pressure: set(6).then(|| u32::from_le_bytes(word(36))),
            humidity: set(7).then(|| u16::from_le_bytes(byte_pair(40))),
            button: match b[43] {
                0 => None,
                1 => Some((b[42], Button::Lock)),
                2 => Some((b[42], Button::Louder)),
                3 => Some((b[42], Button::Quieter)),
                _ => return None,
            },
            steps: set(8).then(|| u32::from_le_bytes(word(44))),
            position: set(9).then(|| Fix {
                north: i32::from_le_bytes(word(48)),
                east: i32::from_le_bytes(word(52)),
                altitude_dm: i32::from_le_bytes(word(56)),
            }),
        };
        // One canonical serializer covers both range and presence validation.
        // This also checks the version, request number, reserved bits and CRC.
        (self.answer(data).as_ref() == Some(b)).then_some(data)
    }
}

fn crc(bytes: &[u8]) -> u32 {
    let mut v = !0u32;
    for &b in bytes {
        v ^= u32::from(b);
        for _ in 0..8 {
            v = (v >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(v & 1));
        }
    }
    !v
}

/// Axis aligned orientation, independent of the current display transform.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// Normal portrait, top of phone points up.
    #[default]
    Portrait,
    /// Right edge of the phone is above the left edge.
    RightUp,
    /// Bottom edge points up.
    Inverted,
    /// Left edge is above the right edge.
    LeftUp,
}

impl Snapshot {
    /// A tilt needs both a minimum projected gravity and a dominant axis.
    /// Keep the previous rotation on a table, diagonal or during a jolt.
    pub fn orientation(&self, last: Orientation) -> Orientation {
        let Some([x, y, z]) = self.acceleration else {
            return last;
        };
        let sum = [x, y, z]
            .map(|v| i64::from(v) * i64::from(v))
            .iter()
            .sum::<i64>();
        if !(700 * 700..=1300 * 1300).contains(&sum) {
            return last;
        }
        let (ax, ay) = (i32::from(x).abs(), i32::from(y).abs());
        if ax.max(ay) < 580 || (ax - ay).abs() < 165 {
            return last;
        }
        if ax > ay {
            if x > 0 {
                Orientation::RightUp
            } else {
                Orientation::LeftUp
            }
        } else if y > 0 {
            Orientation::Portrait
        } else {
            Orientation::Inverted
        }
    }

    /// Hysteresis prevents flutter near a distance sensor's cutoff.
    pub fn near(&self, already_near: bool) -> bool {
        self.distance_mm
            .is_some_and(|v| v <= if already_near { 70 } else { 35 })
    }

    /// Percentage of the user's brightness setting, interpolated over the
    /// measured range. No light source leaves manual brightness unchanged.
    pub fn illumination(&self) -> u8 {
        let Some(lux) = self.lux else { return 100 };
        let mut prev = (0, 20);
        for point in [
            (5, 27),
            (30, 42),
            (100, 56),
            (350, 72),
            (1000, 88),
            (8000, 100),
        ] {
            if lux <= point.0 {
                return (prev.1 + (lux - prev.0) * (point.1 - prev.1) / (point.0 - prev.0)) as u8;
            }
            prev = point;
        }
        100
    }
}

/// Time of reception in the guest, independent of the host's wall clock.
/// A new source or a stale interval starts a distinct session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// Identity scoped to this Hub. This never comes from host payload bytes.
    pub session: u64,
    /// Guest monotonic time of the last accepted reply.
    pub ms: u64,
}

/// Nonblocking receiver used by the guest. There is at most one request
/// outstanding, one fixed reply buffer and one most recent reading.
pub struct Hub {
    session: u64,
    next: Query,
    pending: Option<(Query, u64)>,
    last: Option<(Snapshot, u64)>,
    data: [u8; RECORD],
    used: usize,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            session: 0,
            next: Query(1),
            pending: None,
            last: None,
            data: [0; RECORD],
            used: 0,
        }
    }
}

impl Hub {
    /// Discard a removed device's partial reply and last known values. Keep
    /// the sequence advancing so an old device cannot complete a new read.
    pub fn detach(&mut self) {
        self.pending = None;
        self.last = None;
        self.data.fill(0);
        self.used = 0;
    }

    /// Return the timestamp belonging to the snapshot just supplied by
    /// poll or service. Repainting does not change a cached sample's age.
    pub fn stamp(&self) -> Option<Stamp> {
        self.last.map(|(_, ms)| Stamp { session: self.session, ms })
    }

    /// Parse any number of partial deliveries. Only a complete and canonical
    /// record matching the current request can replace the last sample.
    pub fn input(&mut self, now: u64, bytes: &[u8]) {
        let Some((request, sent)) = self.pending else {
            return;
        };
        if now.saturating_sub(sent) > AGE_MS {
            return;
        }
        for &byte in bytes {
            if self.used < 4 && byte != RESPONSE[self.used] {
                self.used = 0;
                if byte != RESPONSE[0] {
                    continue;
                }
            }
            self.data[self.used] = byte;
            self.used += 1;
            if self.used == RECORD {
                if let Some(read) = request.read(&self.data) {
                    self.pending = None;
                    if self.last.is_none_or(|(_, t)| now < t || now - t > AGE_MS) {
                        self.session = self.session.wrapping_add(1).max(1);
                    }
                    self.last = Some((read, now));
                    self.used = 0;
                    return;
                }
                // If a partial or stale reply preceded this one, retain
                // the next prefix, including an incomplete trailing magic.
                let i = (1..RECORD)
                    .find(|&i| {
                        self.data[i..].starts_with(RESPONSE)
                            || RESPONSE.starts_with(&self.data[i..])
                    })
                    .unwrap_or(RECORD);
                self.data.copy_within(i.., 0);
                self.used = RECORD - i;
            }
        }
    }

    /// Service the bus between UI frames. Hold a fresh hardware button
    /// until the consumer takes it. The producer already queues subsequent
    /// presses, so this requires no unbounded event buffer in the guest.
    /// Time is in milliseconds. A full queue leaves the query uncommitted.
    pub fn service(&mut self, now: u64, send: impl FnOnce(&[u8]) -> bool) -> Option<Snapshot> {
        if self.last.is_some_and(|(_, t)| now < t || now - t > AGE_MS) {
            self.last = None
        }
        if self
            .pending
            .is_some_and(|(_, t)| now < t || now - t >= RETRY_MS)
        {
            self.pending = None;
            self.used = 0;
        }
        if self.pending.is_none()
            && self
                .last
                .is_none_or(|(s, t)| s.button.is_none() && now - t >= INTERVAL_MS)
            && send(&self.next.bytes())
        {
            self.pending = Some((self.next, now));
            self.next.0 = self.next.0.wrapping_add(1).max(1);
        }
        self.last.map(|(mut data, _)| {
            data.button = None;
            data
        })
    }

    /// Get a frame for the UI. Readings persist until stale, but each
    /// physical press belongs to at most one returned frame.
    pub fn poll(&mut self, now: u64, send: impl FnOnce(&[u8]) -> bool) -> Option<Snapshot> {
        let mut data = self.service(now, send)?;
        data.button = self.last.as_mut()?.0.button.take();
        Some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> Snapshot {
        Snapshot {
            acceleration: Some([12, 780, -25]),
            gyro: Some([-20000, 0, 20000]),
            magnetic: Some([-412, 10, 20]),
            lux: Some(0),
            distance_mm: Some(33),
            temperature: Some(-217),
            pressure: Some(101325),
            humidity: Some(1000),
            steps: Some(2034),
            position: Some(Fix {
                north: 59_894_000,
                east: 30_313_000,
                altitude_dm: 330,
            }),
            button: Some((255, Button::Quieter)),
        }
    }
    fn issue(hub: &mut Hub, ms: u64) -> Query {
        let mut q = None;
        hub.poll(ms, |b| {
            q = Query::parse(b.try_into().unwrap());
            true
        });
        q.unwrap()
    }

    #[test]
    fn sensor_timestamps_follow_valid_replies_and_change_session_after_disconnect() {
        let mut hub = Hub::default();
        let q = issue(&mut hub, 1);
        assert_eq!(hub.stamp(), None);
        let sample = Snapshot { lux: Some(300), ..Default::default() };
        let frame = q.answer(sample).unwrap();
        hub.input(2, &frame[..16]);
        assert_eq!(hub.stamp(), None);
        hub.input(3, &frame[16..]);
        let first = hub.stamp().unwrap();
        assert_eq!(first.ms, 3);
        assert_eq!(hub.poll(20, |_| panic!()), Some(sample));
        assert_eq!(hub.stamp(), Some(first));
        let q = issue(&mut hub, 60);
        hub.input(61, &q.answer(sample).unwrap());
        assert_eq!(hub.stamp(), Some(Stamp { ms: 61, ..first }));
        hub.detach();
        assert_eq!(hub.stamp(), None);
        let q = issue(&mut hub, 62);
        hub.input(63, &q.answer(sample).unwrap());
        assert_ne!(hub.stamp().unwrap().session, first.session);
        assert_eq!(hub.service(64 + AGE_MS, |_| false), None);
        assert_eq!(hub.stamp(), None);
    }

    #[test]
    fn unsigned_counters_and_negative_axes_round_trip_at_all_packet_splits() {
        for data in [demo(), Snapshot::default()] {
            for split in 0..=RECORD {
                let mut hub = Hub::default();
                let q = issue(&mut hub, 0);
                let bytes = q.answer(data).unwrap();
                hub.input(7, &bytes[..split]);
                if split < RECORD {
                    assert_eq!(hub.poll(8, |_| panic!()), None)
                }
                hub.input(9, &bytes[split..]);
                assert_eq!(hub.poll(10, |_| panic!()), Some(data));
            }
        }
        assert!(Query::parse(*b"OSQ1\0\0\0\0").is_none());
        assert!(Query::parse(*b"CAM1\0\0\0\x01").is_none());
    }

    #[test]
    fn corrupted_or_hidden_channels_and_foreign_replies_are_ignored() {
        let q = Query(654321);
        let valid = q.answer(demo()).unwrap();
        for i in 0..RECORD {
            let mut b = valid;
            b[i] ^= 2;
            assert_eq!(q.read(&b), None);
        }
        for i in [9, 10, 52, 43] {
            let mut b = q.answer(Snapshot::default()).unwrap();
            b[i] = 0xFF;
            let crc = crc(&b[..60]);
            b[60..].copy_from_slice(&crc.to_le_bytes());
            assert_eq!(q.read(&b), None);
        }
        assert_eq!(Query(11).read(&valid), None);
        assert!(
            q.answer(Snapshot {
                humidity: Some(1001),
                ..demo()
            })
            .is_none()
        );
        assert!(
            q.answer(Snapshot {
                acceleration: Some([i16::MIN, 0, 0]),
                ..demo()
            })
            .is_none()
        );
        assert!(
            q.answer(Snapshot {
                position: Some(Fix {
                    north: i32::MIN,
                    east: 0,
                    altitude_dm: 0
                }),
                ..demo()
            })
            .is_none()
        );
        assert!(
            q.answer(Snapshot {
                pressure: Some(0),
                ..demo()
            })
            .is_none()
        );
    }

    #[test]
    fn servicing_between_frames_keeps_a_button_until_consumed_or_expired() {
        let mut hub = Hub::default();
        let ticket = issue(&mut hub, 0);
        let mut data = demo();
        let pressed = data.button.take();
        hub.input(1, &ticket.answer(demo()).unwrap());
        for now in [8, 56, 145, 390] {
            assert_eq!(hub.service(now, |_| panic!()), Some(data));
        }
        assert_eq!(hub.poll(400, |_| panic!()).unwrap().button, pressed);
        let next = issue(&mut hub, 404);
        assert_eq!(hub.poll(405, |_| panic!()), Some(data));
        hub.input(406, &next.answer(demo()).unwrap());
        assert_eq!(hub.service(406 + AGE_MS + 1, |_| false), None);
        assert_eq!(hub.poll(408 + AGE_MS, |_| false), None);
        let final_ticket = issue(&mut hub, 2200);
        hub.input(2201, &final_ticket.answer(demo()).unwrap());
        hub.detach();
        assert_eq!(hub.poll(2202, |_| false), None);
    }

    #[test]
    fn resync_late_packet_retry_and_disconnect_never_repeat_button_presses() {
        let mut hub = Hub::default();
        assert_eq!(hub.poll(0, |_| false), None);
        let old = issue(&mut hub, 1);
        let next = issue(&mut hub, RETRY_MS + 2);
        let stale = old.answer(Snapshot::default()).unwrap();
        hub.input(490, &stale);
        assert_eq!(hub.poll(500, |_| panic!()), None);
        hub.input(530, b"OSOSOSN1bad");
        let good = next.answer(demo()).unwrap();
        hub.input(533, &good);
        assert_eq!(hub.poll(534, |_| panic!()), Some(demo()));
        let last = issue(&mut hub, 620);
        assert_eq!(hub.poll(2600, |_| false), None);
        hub.input(2602, &last.answer(demo()).unwrap());
        assert_eq!(hub.poll(2603, |_| false), None);
        hub.detach();
        hub.next.0 = u32::MAX;
        assert_eq!(issue(&mut hub, 2700), Query(u32::MAX));
        hub.detach();
        assert_eq!(issue(&mut hub, 2750), Query(1));
    }

    #[test]
    fn orientation_and_proximity_have_dead_bands_and_ambient_curve_is_monotonic() {
        use Orientation::*;
        let mut d = demo();
        for (v, expected) in [
            ([0, 998, 0], Portrait),
            ([815, 0, 0], RightUp),
            ([0, -970, 80], Inverted),
            ([-900, 30, 0], LeftUp),
            ([655, 695, 20], LeftUp),
            ([0, 0, 1000], LeftUp),
            ([0, 3000, 0], LeftUp),
            ([i16::MIN, i16::MIN, i16::MIN], LeftUp),
        ] {
            d.acceleration = Some(v);
            assert_eq!(d.orientation(LeftUp), expected);
        }
        d.distance_mm = Some(42);
        assert!(d.near(true));
        assert!(!d.near(false));
        d.distance_mm = None;
        assert!(!d.near(true));
        let mut previous = 0;
        for lux in 0..=10000 {
            d.lux = Some(lux);
            let gain = d.illumination();
            assert!((20..=100).contains(&gain) && gain >= previous);
            previous = gain;
        }
        assert_eq!(previous, 100);
    }
}
