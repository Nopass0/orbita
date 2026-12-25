//! Explicit virtual sensor hub. There is no host GPS, camera or microphone
//! access here. Only local console input can change these readings.
use crate::endpoint::{Channel, Link};
use orbita_mobile::sensors::{Button, Fix, QUERY, Query, Snapshot};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    thread,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Portrait,
    Left,
    Right,
    Desk,
    Night,
}

impl Mode {
    pub(super) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "portrait" => Ok(Self::Portrait),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "desk" => Ok(Self::Desk),
            "night" => Ok(Self::Night),
            _ => Err("sensors expects portrait, left, right, desk or night".into()),
        }
    }
    fn initial(self) -> Snapshot {
        Snapshot {
            acceleration: Some(match self {
                Self::Left => [-1000, 0, 0],
                Self::Right => [1000, 0, 0],
                Self::Desk => [0, 0, 1000],
                _ => [0, 1000, 0],
            }),
            gyro: Some([0; 3]),
            magnetic: Some([175, 314, -190]),
            lux: Some(if self == Self::Night { 3 } else { 430 }),
            distance_mm: Some(900),
            temperature: Some(218),
            humidity: Some(465),
            pressure: Some(101325),
            steps: Some(0),
            ..Default::default()
        }
    }

    pub(super) fn attach(
        self,
        cmd: &mut Command,
        session: &Path,
        has_bus: bool,
    ) -> Result<Device, String> {
        if !has_bus {
            cmd.args(["-device", "virtio-serial-pci,id=handset,max_ports=4"]);
        }
        let link = Link::prepare(cmd, session, Channel::Sensors)
            .map_err(|e| format!("sensor channel: {e}"))?;
        cmd.args([
            "-device",
            "virtserialport,bus=handset.0,nr=2,name=org.orbita.sensors.v1,chardev=sensor",
        ]);
        Ok(Device { link, mode: self })
    }
}

struct State {
    data: Snapshot,
    queue: VecDeque<Button>,
    ticket: u8,
}

impl State {
    fn new(mode: Mode) -> Self {
        Self {
            data: mode.initial(),
            queue: VecDeque::new(),
            ticket: 0,
        }
    }

    fn sample(&mut self) -> Snapshot {
        let mut sample = self.data;
        sample.button = self.queue.pop_front().map(|b| {
            self.ticket = self.ticket.wrapping_add(1);
            (self.ticket, b)
        });
        sample
    }

    fn update(&mut self, args: &[&str]) -> Option<()> {
        let mut data = self.data;
        let vector = |x: &str, y: &str, z: &str| -> Option<[i16; 3]> {
            Some([x.parse().ok()?, y.parse().ok()?, z.parse().ok()?])
        };
        match args {
            ["reset"] => {
                data = Mode::Portrait.initial();
                self.queue.clear();
            }
            ["none"] => {
                data = Snapshot::default();
                self.queue.clear();
            }
            ["pose", pose] => {
                data.acceleration = Mode::parse(pose).ok()?.initial().acceleration;
            }
            ["tilt", side, forward] => {
                let angle = |arg: &str, limit: i16| -> Option<f64> {
                    let a = arg.parse::<i16>().ok()?;
                    (-limit..=limit)
                        .contains(&a)
                        .then(|| f64::from(a).to_radians())
                };
                let (x, z) = (angle(side, 180)?, angle(forward, 90)?);
                let along = 1000. * z.cos();
                data.acceleration = Some([
                    (along * x.sin()).round() as i16,
                    (along * x.cos()).round() as i16,
                    (1000. * z.sin()).round() as i16,
                ]);
            }
            ["accel", x, y, z] => data.acceleration = Some(vector(x, y, z)?),
            ["gyro", x, y, z] => data.gyro = Some(vector(x, y, z)?),
            ["magnetic", x, y, z] => data.magnetic = Some(vector(x, y, z)?),
            ["light", v] => data.lux = Some(v.parse().ok()?),
            ["proximity", v] => data.distance_mm = Some(v.parse().ok()?),
            ["temperature", v] => data.temperature = Some(v.parse().ok()?),
            ["pressure", v] => data.pressure = Some(v.parse().ok()?),
            ["humidity", v] => data.humidity = Some(v.parse().ok()?),
            ["steps", v] => data.steps = Some(v.parse().ok()?),
            ["location", "off"] => data.position = None,
            ["location", lat, lon, alt] => {
                let coordinate = |s: &str, limit: f64| -> Option<i32> {
                    let n = s.parse::<f64>().ok()?;
                    (n.is_finite() && n.abs() <= limit).then(|| (n * 1e6).round() as i32)
                };
                data.position = Some(Fix {
                    north: coordinate(lat, 90.)?,
                    east: coordinate(lon, 180.)?,
                    altitude_dm: alt.parse().ok()?,
                });
            }
            ["button", cmd] if self.queue.len() < 16 => {
                self.queue.push_back(match *cmd {
                    "lock" => Button::Lock,
                    "up" => Button::Louder,
                    "down" => Button::Quieter,
                    _ => return None,
                });
                return Some(());
            }
            _ => return None,
        }
        // Use the guest wire validator for identical value bounds.
        Query::parse(*b"OSQ1\x01\0\0\0")?.answer(data)?;
        self.data = data;
        Some(())
    }
}

#[derive(Clone)]
pub(super) struct Controls(Arc<Mutex<State>>);

impl Controls {
    fn new(mode: Mode) -> Self {
        Self(Arc::new(Mutex::new(State::new(mode))))
    }
    pub(super) fn command(&self, line: &str) -> bool {
        let Some(command) = line.strip_prefix("sensor ") else {
            return false;
        };
        let success = command.len() <= 128
            && self.0.lock().is_ok_and(|mut state| {
                let words: Vec<_> = command.split_ascii_whitespace().collect();
                state.update(&words).is_some()
            });
        eprintln!(
            "{}",
            if success {
                "Sensor updated"
            } else {
                "Invalid or unavailable sensor setting"
            }
        );
        true
    }
}

pub(super) struct Device {
    link: Link,
    mode: Mode,
}
pub(super) struct Worker(thread::JoinHandle<io::Result<()>>);

impl Device {
    pub(super) fn start(self) -> Result<(Controls, Worker), String> {
        let channel = self
            .link
            .connect()
            .map_err(|e| format!("sensor handshake: {e}"))?;
        let control = Controls::new(self.mode);
        let device = control.clone();
        let handle = thread::Builder::new()
            .name("orbita-sensors".into())
            .spawn(move || serve(channel, device))
            .map_err(|e| format!("sensor worker: {e}"))?;
        println!("sensors=virtio-serial mode={:?}", self.mode);
        Ok((control, Worker(handle)))
    }
}

impl Worker {
    pub(super) fn finish(self) -> Result<(), String> {
        match self.0.join().map_err(|_| "sensor worker panicked")? {
            Ok(()) => Ok(()),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                ) =>
            {
                Ok(())
            }
            Err(e) => Err(format!("sensor transfer: {e}")),
        }
    }
}

fn serve(mut channel: impl Read + Write, control: Controls) -> io::Result<()> {
    let mut bytes = [0; QUERY];
    loop {
        if let Err(e) = channel.read_exact(&mut bytes) {
            return if e.kind() == io::ErrorKind::UnexpectedEof {
                Ok(())
            } else {
                Err(e)
            };
        }
        let request = Query::parse(bytes).ok_or(io::ErrorKind::InvalidData)?;
        let sample = control
            .0
            .lock()
            .map_err(|_| io::Error::other("sensor controls stopped"))?
            .sample();
        let reply = request.answer(sample).ok_or(io::ErrorKind::InvalidData)?;
        channel.write_all(&reply)?;
        channel.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Profile;
    use orbita_mobile::sensors::Orientation;

    #[test]
    fn opt_in_mode_is_separate_from_modem_and_rejects_duplicates() {
        for phone in [false, true] {
            let (p, _) = Profile::parse(&[], phone).unwrap();
            assert!(p.sensors.is_none());
            let (s, other) =
                Profile::parse(&["--sensors=left".into(), "--net".into()], phone).unwrap();
            assert_eq!(s.sensors, Some(Mode::Left));
            assert_eq!(s.enabled(), p.enabled());
            assert_eq!(other, ["--net"]);
            assert!(
                Profile::parse(&["--sensors".into(), "--sensors=night".into()], phone).is_err()
            );
            assert!(Profile::parse(&["--sensors=gyro".into()], phone).is_err());
        }
    }

    #[test]
    fn tilt_and_optional_location_change_only_the_requested_channel() {
        let mut state = State::new(Mode::Night);
        assert!(state.data.position.is_none());
        state.update(&["tilt", "-90", "0"]).unwrap();
        assert_eq!(
            state.data.orientation(Orientation::Portrait),
            Orientation::LeftUp
        );
        state
            .update(&["location", "-12.005839", "116.123456", "-20"])
            .unwrap();
        assert_eq!(
            state.data.position,
            Some(Fix {
                north: -12005839,
                east: 116123456,
                altitude_dm: -20
            })
        );
        state.update(&["tilt", "90", "90"]).unwrap();
        assert_eq!(state.data.acceleration, Some([0, 0, 1000]));
        assert_eq!(state.data.lux, Some(3));
        state.update(&["location", "off"]).unwrap();
        assert_eq!(state.data.position, None);
        state.update(&["none"]).unwrap();
        assert_eq!(state.data, Snapshot::default());
    }

    #[test]
    fn invalid_updates_are_atomic() {
        let mut state = State::new(Mode::Desk);
        for command in [
            "tilt 30 91",
            "light 250001",
            "proximity 30001",
            "temperature -801",
            "steps 1000000001",
            "humidity 1001",
            "gyro 0 1 -32768",
            "magnetic 0 -20001 1",
            "pressure 9999",
            "accel 0 0 18000",
            "location NaN 0 0",
            "location 0 inf 0",
            "location 91 0 0",
            "location 0 0 -12001",
            "button other",
            "reset all",
        ] {
            assert_eq!(
                state.update(&command.split_ascii_whitespace().collect::<Vec<_>>()),
                None,
                "{command}"
            );
            assert_eq!(state.sample(), Mode::Desk.initial(), "{command}");
        }
    }

    #[test]
    fn key_fifo_is_bounded_and_delivers_each_event_once_including_rollover() {
        let mut s = State::new(Mode::Desk);
        s.ticket = 254;
        for i in 0..16 {
            s.update(&["button", if i % 2 == 0 { "up" } else { "lock" }])
                .unwrap();
        }
        assert!(s.update(&["button", "down"]).is_none());
        for i in 0..16 {
            assert_eq!(
                s.sample().button,
                Some((
                    255u8.wrapping_add(i),
                    if i % 2 == 0 {
                        Button::Louder
                    } else {
                        Button::Lock
                    }
                ))
            );
        }
        assert_eq!(s.sample().button, None);
        s.update(&["button", "down"]).unwrap();
        s.update(&["reset"]).unwrap();
        assert_eq!(s.sample(), Mode::Portrait.initial());
    }

    #[cfg(unix)]
    #[test]
    fn full_duplex_host_and_guest_roundtrip_accepts_fragmented_io() {
        use orbita_mobile::sensors::{Hub, RECORD};
        use std::os::unix::net::UnixStream;
        let (host, mut guest) = UnixStream::pair().unwrap();
        guest
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let controls = Controls::new(Mode::Portrait);
        let device = controls.clone();
        let server = thread::spawn(move || serve(host, device));
        let mut hub = Hub::default();
        let mut read = |t| {
            hub.poll(t, |req| {
                guest.write_all(&req[..3]).unwrap();
                guest.write_all(&req[3..]).unwrap();
                true
            });
            let mut data = [0; RECORD];
            guest.read_exact(&mut data).unwrap();
            for slice in data.chunks(7) {
                hub.input(t, slice)
            }
            hub.poll(t, |_| panic!("sent before interval")).unwrap()
        };
        assert_eq!(read(0), Mode::Portrait.initial());
        assert!(!controls.command("light 2"));
        assert!(controls.command("sensor light 2"));
        assert!(controls.command("sensor button down"));
        let sample = read(60);
        assert_eq!(sample.lux, Some(2));
        assert_eq!(sample.button, Some((1, Button::Quieter)));
        assert_eq!(read(120).button, None);
        drop(guest);
        server.join().unwrap().unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn camera_and_sensors_share_a_single_bus_with_or_without_a_modem() {
        use crate::camera::Choice;
        let path = std::env::temp_dir().join(format!("orbita-sensor-test-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        for phone in [true, false] {
            let session = path.join(if phone { "phone" } else { "desktop" });
            std::fs::create_dir(&session).unwrap();
            let mut cmd = Command::new("qemu");
            let (profile, _) = Profile::parse(&["--sensors".into()], phone).unwrap();
            profile.configure(&mut cmd);
            let _s = profile
                .sensors
                .unwrap()
                .attach(&mut cmd, &session, profile.enabled())
                .unwrap();
            let _c = Choice::Demo.attach(&mut cmd, &session, true).unwrap();
            let args: Vec<_> = cmd.get_args().map(|s| s.to_string_lossy()).collect();
            for (needle, count) in [
                ("virtio-serial-pci,id=handset", 1),
                ("virtserialport,bus=handset.0,nr=1,", usize::from(phone)),
                ("virtserialport,bus=handset.0,nr=2,", 1),
                ("virtserialport,bus=handset.0,nr=3,", 1),
            ] {
                assert_eq!(args.iter().filter(|v| v.starts_with(needle)).count(), count);
            }
        }
        std::fs::remove_dir_all(&path).unwrap();
    }
}
