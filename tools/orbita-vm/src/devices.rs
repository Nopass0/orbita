//! Private virtual hardware. There is no network connection, sound, billing,
//! or route from this simulator to a phone provider. The named virtserialport
//! and the host control console are independent byte streams.
use orbita_mobile::{Number, Phase};
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    thread,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Off,
    Empty,
    Pin,
    Searching,
    Denied,
    Home(u8),
    Roaming,
}
impl Slot {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "off" => Self::Off,
            "none" => Self::Empty,
            "pin" => Self::Pin,
            "search" => Self::Searching,
            "denied" => Self::Denied,
            "2g" => Self::Home(0),
            "3g" => Self::Home(2),
            "4g" => Self::Home(7),
            "5g" => Self::Home(11),
            "roaming" => Self::Roaming,
            _ => return None,
        })
    }
    fn online(self) -> bool {
        matches!(self, Self::Home(_) | Self::Roaming)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    level: u8,
    charging: bool,
}
fn battery(s: &str) -> Result<Option<Cell>, String> {
    if s == "none" {
        return Ok(None);
    }
    let percent = s.strip_suffix('+').unwrap_or(s);
    if percent.bytes().all(|b| b.is_ascii_digit())
        && let Ok(level @ 0..=100) = percent.parse::<u8>()
    {
        return Ok(Some(Cell {
            level,
            charging: s.ends_with('+'),
        }));
    }
    Err("battery expects none, 0..100, or 0..100+ while charging".into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Profile {
    battery: Option<Cell>,
    slot: Slot,
    signal: u8,
    ring: Option<Number>,
    control: bool,
    pub(super) usb_debug: bool,
    pub(super) sensors: Option<crate::sensors::Mode>,
}
impl Profile {
    pub(super) fn parse(args: &[String], phone: bool) -> Result<(Self, Vec<String>), String> {
        let mut p = Self {
            battery: phone.then_some(Cell {
                level: 87,
                charging: false,
            }),
            slot: if phone { Slot::Home(7) } else { Slot::Off },
            signal: 18,
            ring: None,
            control: false,
            usb_debug: false,
            sensors: None,
        };
        let mut other = Vec::new();
        let mut used = 0u8;
        for arg in args {
            let flag = if let Some(v) = arg.strip_prefix("--sim=") {
                p.slot = Slot::parse(v)
                    .ok_or("sim expects off, none, pin, search, denied, 2g, 3g, 4g, 5g or roaming")?;
                1
            } else if let Some(v) = arg.strip_prefix("--battery=") {
                p.battery = battery(v)?;
                2
            } else if let Some(v) = arg.strip_prefix("--signal=") {
                p.signal = v
                    .parse::<u8>()
                    .ok()
                    .filter(|v| matches!(v, 0..=31 | 99))
                    .ok_or("signal expects 0..31 or 99")?;
                4
            } else if let Some(v) = arg.strip_prefix("--ring=") {
                p.ring = Some(Number::parse(v).ok_or("ring expects a virtual voice number")?);
                8
            } else if arg == "--sensors" {
                p.sensors = Some(crate::sensors::Mode::Portrait);
                64
            } else if let Some(mode) = arg.strip_prefix("--sensors=") {
                p.sensors = Some(crate::sensors::Mode::parse(mode)?);
                64
            } else if arg == "--usb-debug" {
                if !phone {
                    return Err("--usb-debug requires --phone".into());
                }
                p.usb_debug = true;
                32
            } else if arg == "--devices" {
                p.control = true;
                16
            } else {
                other.push(arg.clone());
                continue;
            };
            if used & flag != 0 {
                return Err("duplicate device option".into());
            }
            used |= flag;
        }
        if p.ring.is_some() && !p.slot.online() {
            return Err("ring requires an online virtual SIM".into());
        }
        if used & 4 != 0 && p.slot == Slot::Off {
            return Err("signal requires a modem".into());
        }
        Ok((p, other))
    }
    pub(super) fn enabled(self) -> bool {
        self.control || self.slot != Slot::Off || self.battery.is_some()
    }

    pub(super) fn configure(self, command: &mut Command) {
        if self.usb_debug {
            command.args([
                "-device",
                "qemu-xhci,id=debugusb,p2=1,p3=0",
                "-chardev",
                "file,id=diag,path=usb-debug.log",
                "-device",
                "usb-serial,bus=debugusb.0,port=1,chardev=diag,always-plugged=on",
            ]);
        }
        if self.enabled() {
            command.args(["-device", "virtio-serial-pci,id=handset,max_ports=4"]);
            self.attach_modem(command);
        }
    }

    pub(super) fn attach_modem(self, command: &mut Command) {
        if self.enabled() {
            command
                .args([
                    "-chardev",
                    "stdio,id=at,signal=off",
                    "-device",
                    "virtserialport,bus=handset.0,nr=1,name=org.orbita.modem.sim.v1,chardev=at",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
        }
    }
}

#[derive(Clone, Copy)]
struct Line {
    number: Number,
    incoming: bool,
    phase: Phase,
}

struct Station {
    p: Profile,
    airplane: bool,
    line: Option<Line>,
    sent_clip: bool,
}

impl Station {
    fn new(p: Profile) -> Self {
        Self {
            p,
            line: None,
            airplane: false,
            sent_clip: false,
        }
    }
    fn online(&self) -> bool {
        !self.airplane && self.p.slot.online()
    }
    fn status(&self) -> u8 {
        if self.airplane {
            return 0;
        }
        match self.p.slot {
            Slot::Home(_) => 1,
            Slot::Searching => 2,
            Slot::Denied => 3,
            Slot::Roaming => 5,
            _ => 0,
        }
    }

    fn power(&self) -> String {
        if let Some(c) = self.p.battery {
            format!(
                "+CBC: {},{},{}",
                u8::from(c.charging),
                c.level,
                3300 + u16::from(c.level) * 9
            )
        } else {
            "+CBC: 2,0,0".into()
        }
    }

    fn subscriber(&self) -> &'static str {
        match self.p.slot {
            Slot::Off => "ERROR",
            Slot::Pin => "+CPIN: SIM PIN",
            Slot::Empty => "+CPIN: NOT INSERTED",
            _ => "+CPIN: READY",
        }
    }
    fn network(&self) -> String {
        if !self.online() {
            return "+COPS: 0".into();
        }
        let code = match self.p.slot {
            Slot::Home(code) => code,
            _ => 7,
        };
        format!("+COPS: 0,0,\"Orbita VM\",{code}")
    }
    fn strength(&self) -> String {
        format!("+CSQ: {},99", if self.online() { self.p.signal } else { 99 })
    }
    fn incoming(&mut self, n: Number) -> String {
        if !self.online() || self.line.is_some() {
            return String::new();
        }
        self.line = Some(Line {
            number: n,
            incoming: true,
            phase: Phase::Incoming,
        });
        format!("RING\r\n+CLIP: \"{}\",145", n.as_str())
    }

    fn current_call(&mut self) -> String {
        let Some(line) = self.line.as_mut() else {
            return String::new();
        };
        let status = match line.phase {
            Phase::Incoming => 4,
            Phase::Dialing => 2,
            Phase::Alerting => 3,
            Phase::Active => 0,
            Phase::Held => 1,
        };
        let payload = format!(
            "+CLCC: 1,{},{status},0,0,\"{}\",145",
            u8::from(line.incoming),
            line.number.as_str()
        );
        line.phase = match line.phase {
            Phase::Dialing => Phase::Alerting,
            Phase::Alerting => Phase::Active,
            phase => phase,
        };
        payload
    }

    fn reply(&mut self, command: &str) -> String {
        let mut tail = String::new();
        let body = match command {
            "AT" | "ATE0" => String::new(),
            "AT+CBC" => self.power(),
            _ if self.p.slot == Slot::Off => return String::from("ERROR\r\n"),
            "AT+CPIN?" => self.subscriber().into(),
            "AT+CFUN?" => format!("+CFUN: {}", if self.airplane { 4 } else { 1 }),
            "AT+CREG?" => format!("+CREG: 0,{}", self.status()),
            "AT+CEREG?" => format!("+CEREG: 0,{}", self.status()),
            "AT+COPS?" => self.network(),
            "AT+CSQ" => self.strength(),
            "AT+CLIP=1" => {
                if !self.sent_clip
                    && let Some(n) = self.p.ring.take()
                {
                    tail = self.incoming(n);
                }
                self.sent_clip = true;
                String::new()
            }
            "AT+CLCC" => self.current_call(),
            "AT+CFUN=4" | "AT+CFUN=1" if self.line.is_none() => {
                self.airplane = command.ends_with('4');
                String::new()
            }
            "AT+CHUP" | "ATH" if self.line.is_some() => {
                self.line = None;
                String::new()
            }
            tone if self.line.is_some_and(|c| c.phase == Phase::Active)
                && tone.strip_prefix("AT+VTS=").is_some_and(|v| {
                    v.len() == 1 && v.chars().next().and_then(orbita_mobile::Tone::new).is_some()
                }) => String::new(),
            "ATA" if self.line.is_some_and(|c| c.phase == Phase::Incoming) => {
                self.line.as_mut().unwrap().phase = Phase::Active;
                String::new()
            }
            dial if self.online()
                && self.line.is_none()
                && let Some(number) = dial
                    .strip_prefix("ATD")
                    .and_then(|s| s.strip_suffix(';'))
                    .and_then(Number::parse) =>
            {
                self.line = Some(Line {
                    number,
                    incoming: false,
                    phase: Phase::Dialing,
                });
                String::new()
            }
            _ => return "ERROR\r\n".into(),
        };
        let mut answer = String::new();
        for s in [body.as_str(), "OK", tail.as_str()] {
            if !s.is_empty() {
                answer.push_str(s);
                answer.push_str("\r\n")
            }
        }
        answer
    }

    fn control(&mut self, cmd: &str) -> Option<String> {
        let (cmd, arg) = cmd.trim().split_once(' ').unwrap_or((cmd.trim(), ""));
        let data = match cmd {
            "battery" => {
                self.p.battery = battery(arg).ok()?;
                self.power()
            }
            "sim" => {
                let next = Slot::parse(arg)?;
                if next == Slot::Off {
                    return None;
                }
                self.p.slot = next;
                if !next.online() {
                    self.line = None
                }
                format!(
                    "{}\r\n+CREG: 0,{}\r\n+CEREG: 0,{}\r\n{}\r\n{}",
                    self.subscriber(),
                    self.status(),
                    self.status(),
                    self.network(),
                    self.strength()
                )
            }
            "signal" => {
                self.p.signal = arg.parse::<u8>().ok().filter(|n| matches!(n, 0..=31 | 99))?;
                self.strength()
            }
            "ring" => self.incoming(Number::parse(arg)?),
            "hangup" | "busy" if self.line.take().is_some() => {
                if cmd == "busy" {
                    "BUSY".into()
                } else {
                    "NO CARRIER".into()
                }
            }
            _ => return None,
        };
        if data.is_empty() {
            None
        } else {
            Some(format!("{data}\r\n"))
        }
    }
}

// A command is deliberately smaller than the AT input bound in the kernel.
pub(super) fn run(
    profile: Profile,
    mut source: impl Read,
    output: impl Write + Send + 'static,
    sensors: Option<crate::sensors::Controls>,
) -> io::Result<()> {
    use std::sync::{Arc, Mutex};
    let station = Arc::new(Mutex::new((Station::new(profile), output)));
    if profile.control {
        eprintln!(
            "Virtual devices ready. Type battery 30+, battery none, sim 3g, signal 12, ring 55501, busy or hangup."
        );
        if sensors.is_some() {
            eprintln!("Sensors enabled. Try sensor tilt 90 0, sensor light 5, sensor proximity 12, sensor button up, sensor reset.");
        }
        let host = station.clone();
        thread::spawn(move || {
            for line in io::stdin().lines().map_while(Result::ok) {
                if sensors.as_ref().is_some_and(|s| s.command(&line)) {
                    continue;
                }
                let Ok(mut guard) = host.lock() else { return };
                let (radio, out) = &mut *guard;
                let Some(event) = radio.control(&line) else {
                    eprintln!("Invalid command or unavailable in current state");
                    continue;
                };
                if out.write_all(event.as_bytes()).and_then(|_| out.flush()).is_err() {
                    return;
                }
            }
        });
    }
    let mut packet = [0u8; 256];
    let mut line = [0u8; 96];
    let mut used = 0usize;
    loop {
        let count = source.read(&mut packet)?;
        if count == 0 {
            return Ok(());
        }
        for &b in &packet[..count] {
            if b == b'\r' || b == b'\n' {
                if used != 0 {
                    let command = line
                        .get(..used)
                        .and_then(|s| std::str::from_utf8(s).ok())
                        .unwrap_or("");
                    let mut guard = station
                        .lock()
                        .map_err(|_| io::Error::other("modem thread stopped"))?;
                    let (radio, out) = &mut *guard;
                    let response = radio.reply(command);
                    out.write_all(response.as_bytes())?;
                    out.flush()?;
                    used = 0;
                }
            } else {
                if let Some(slot) = line.get_mut(used) {
                    *slot = b
                }
                used = used.saturating_add(1);
            }
        }
    }
}

pub(super) fn start(child: &mut Child, profile: Profile, sensors: Option<crate::sensors::Controls>) -> Result<(), String> {
    if !profile.enabled() {
        return Ok(());
    }
    let from_guest = child.stdout.take().ok_or("missing virtual modem reader")?;
    let to_guest = child.stdin.take().ok_or("missing virtual modem writer")?;
    thread::Builder::new()
        .name("orbita-devices".into())
        .spawn(move || {
            if let Err(err) = run(profile, from_guest, to_guest, sensors) {
                eprintln!("modem stream: {err}");
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_mobile::{Access, Action, Modem, Registration, Sim};

    fn simulator(args: &[&str]) -> Station {
        let flags = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (p, rest) = Profile::parse(&flags, true).unwrap();
        assert!(rest.is_empty());
        Station::new(p)
    }

    fn advance(ms: u64, guest: &mut Modem, vm: &mut Station) {
        let mut reply = String::new();
        guest.poll(ms, |bytes| {
            let line = std::str::from_utf8(bytes).unwrap();
            reply = vm.reply(line.trim_end_matches('\r'));
            true
        });
        for chunk in reply.as_bytes().chunks(3) {
            guest.input(ms + 1, chunk);
        }
    }

    #[test]
    fn defaults_are_specific_to_the_phone_and_bad_flags_are_not_ignored() {
        assert!(!Profile::parse(&[], false).unwrap().0.enabled());
        let p = Profile::parse(&[], true).unwrap().0;
        assert!(p.enabled());
        assert_eq!(p.battery.unwrap().level, 87);
        assert_eq!(p.slot, Slot::Home(7));
        assert!(!simulator(&["--sim=off", "--battery=none"]).p.enabled());
        for arg in [
            "--battery=101",
            "--battery=-10",
            "--signal=32",
            "--ring=123;",
            "--sim=6g",
        ] {
            assert!(Profile::parse(&[arg.into()], true).is_err());
        }
        assert!(Profile::parse(&["--battery=5".into(), "--battery=6".into()], true).is_err());
        assert!(Profile::parse(&["--sim=none".into(), "--ring=5551".into()], true).is_err());
    }

    #[test]
    fn host_controls_change_live_telemetry_and_voice_calls_never_leave_the_vm() {
        let mut vm = simulator(&["--battery=14+", "--sim=3g", "--ring=55501"]);
        let mut m = Modem::new(true);
        for i in 1..17 {
            advance(i * 20, &mut m, &mut vm)
        }
        let r = m.devices().radio.unwrap();
        assert_eq!(r.access, Access::Umts);
        assert_eq!(r.call.unwrap().phase, Phase::Incoming);
        assert!(m.devices().battery.unwrap().charging());
        assert!(m.submit(400, Action::Answer));
        advance(450, &mut m, &mut vm);
        assert_eq!(m.devices().radio.unwrap().call.unwrap().phase, Phase::Active);
        assert!(m.submit(490, Action::HangUp));
        advance(500, &mut m, &mut vm);
        assert_eq!(m.devices().radio.unwrap().call, None);
        m.input(510, vm.control("sim none").unwrap().as_bytes());
        assert_eq!(m.devices().radio.unwrap().sim, Sim::Absent);
        let dial = Action::Dial(Number::parse("+55502").unwrap());
        assert!(!m.submit(520, dial));
        m.input(530, vm.control("sim 4g").unwrap().as_bytes());
        m.input(532, vm.control("battery none").unwrap().as_bytes());
        assert!(m.devices().battery.is_none());
        assert_eq!(m.devices().radio.unwrap().access, Access::Lte);
        assert!(m.submit(540, dial));
        advance(545, &mut m, &mut vm);
        for i in 1..=3 {
            advance(545 + i * 600, &mut m, &mut vm);
        }
        let call = m.devices().radio.unwrap().call.unwrap();
        assert_eq!(call.phase, Phase::Active);
        assert!(!call.incoming);
        m.input(2500, vm.control("hangup").unwrap().as_bytes());
        assert!(m.devices().radio.unwrap().call.is_none());
        assert!(m.submit(2600, Action::Airplane(true)));
        advance(2650, &mut m, &mut vm);
        let r = m.devices().radio.unwrap();
        assert!(r.airplane);
        assert_eq!(r.registration, Registration::Offline);
        assert!(!m.submit(2670, dial));
    }

    #[test]
    fn battery_only_has_no_sim_and_a_disabled_battery_is_not_empty() {
        for (flags, want_radio, want_battery) in [
            (["--sim=off", "--battery=0"], false, Some(0)),
            (["--sim=none", "--battery=none"], true, None),
            (["--sim=search", "--battery=100+"], true, Some(100)),
        ] {
            let mut vm = simulator(&flags);
            let mut m = Modem::new(true);
            for i in 0..80 {
                advance(i * 125, &mut m, &mut vm)
            }
            assert_eq!(m.devices().battery.map(|b| b.percent), want_battery);
            assert_eq!(m.devices().radio.is_some(), want_radio);
        }
    }
}
