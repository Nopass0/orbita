//! Poll-driven subset of 3GPP TS 27.007 plus voice call control. There is
//! exactly one outstanding transaction. No blocking waits, no replay of user
//! actions after timeout, and no paths for unvalidated AT command injection.
use super::*;
use crate::line::Lines;
use alloc::format;

const TIMEOUT: u64 = 2200;
const STALE: u64 = 18_000;
const INTERVAL: u64 = 4_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Request {
    Power,
    Sim,
    Mode,
    Reg,
    Eps,
    Network,
    Signal,
    Identify,
    Calls,
    User(Action),
}

const SCAN: [Request; 9] = [
    Request::Power,
    Request::Sim,
    Request::Mode,
    Request::Reg,
    Request::Eps,
    Request::Network,
    Request::Signal,
    Request::Identify,
    Request::Calls,
];

impl Request {
    fn send(self, tx: impl FnOnce(&[u8]) -> bool) -> bool {
        let command: &[u8] = match self {
            Self::Power => b"AT+CBC\r",
            Self::Sim => b"AT+CPIN?\r",
            Self::Mode => b"AT+CFUN?\r",
            Self::Reg => b"AT+CREG?\r",
            Self::Eps => b"AT+CEREG?\r",
            Self::Network => b"AT+COPS?\r",
            Self::Signal => b"AT+CSQ\r",
            Self::Identify => b"AT+CLIP=1\r",
            Self::Calls => b"AT+CLCC\r",
            Self::User(Action::Dial(number)) => {
                return tx(format!("ATD{};\r", number.as_str()).as_bytes());
            }
            Self::User(Action::Tone(key)) => {
                let mut frame = *b"AT+VTS=0\r";
                frame[7] = key.symbol() as u8;
                return tx(&frame);
            }
            Self::User(Action::Answer) => b"ATA\r",
            Self::User(Action::HangUp) => b"AT+CHUP\r",
            Self::User(Action::Airplane(true)) => b"AT+CFUN=4\r",
            Self::User(Action::Airplane(false)) => b"AT+CFUN=1\r",
        };
        tx(command)
    }
}

/// The bounded controller keeps a snapshot per port. Drop it on disconnect to
/// retire all pending actions, observations, and partial protocol messages.
pub struct Modem {
    lines: Lines,
    state: State,
    cursor: usize,
    next_scan: u64,
    queued: Option<Queued>,
    last_query: u64,
    quiet_until: u64,
}

#[derive(Clone, Copy)]
struct Queued {
    action: Action,
    deadline: u64,
    sequence: u64,
    // +CLIP may amend a ringing caller without advancing the line
    // sequence. A pending decline/answer cannot target its replacement.
    ringing: Option<Call>,
}

struct Pending {
    request: Request,
    deadline: u64,
    call_observed: bool,
}

#[derive(Default)]
struct State {
    data: Devices,
    simulated: bool,
    pending: Option<Pending>,
    last_power: Option<u64>,
    last_sim: Option<u64>,
    last_call: Option<u64>,
    clip_enabled: bool,
    last_registration: Option<u64>,
    circuit: Registration,
    packet: Registration,
    urgent_scan: bool,
    sequence: u64,
}

impl Modem {
    /// Start a new session. Virtual and physical observations stay distinguishable.
    pub fn new(simulated: bool) -> Self {
        Self {
            state: State {
                simulated,
                ..Default::default()
            },
            lines: Lines::default(),
            cursor: 0,
            next_scan: 0,
            queued: None,
            last_query: 0,
            quiet_until: 0,
        }
    }

    /// Current validated readings. No allocation or I/O is performed.
    pub fn devices(&self) -> Devices {
        let mut data = self.state.data;
        if let Some(radio) = data.radio.as_mut() {
            radio.busy = self.queued.is_some()
                || self
                    .state
                    .pending
                    .as_ref()
                    .is_some_and(|p| matches!(p.request, Request::User(_)));
        }
        data
    }

    /// Queue one valid action, or reject it synchronously. It is validated
    /// again against unsolicited state changes before transmission.
    pub fn submit(&mut self, ms: u64, action: Action) -> bool {
        let Some(radio) = self.devices().radio.filter(|r| action.allowed(*r)) else {
            return false;
        };
        self.queued = Some(Queued {
            action,
            deadline: ms.saturating_add(TIMEOUT),
            sequence: self.state.sequence,
            ringing: radio
                .call
                .filter(|c| c.incoming && c.phase == Phase::Incoming),
        });
        true
    }

    /// Receive arbitrary byte fragments, including multiple status changes
    /// in a single descriptor. The timestamp is monotonic milliseconds.
    pub fn input(&mut self, ms: u64, bytes: &[u8]) {
        for &b in bytes {
            if let Some(line) = self.lines.feed(b) {
                self.state.line(ms, line);
            }
        }
    }

    /// Expire missing readings and offer at most one request to the wire.
    /// Returning false from the callback applies backpressure without losing it.
    pub fn poll(&mut self, ms: u64, send: impl FnOnce(&[u8]) -> bool) {
        self.state.expire(ms);
        if self
            .state
            .pending
            .as_ref()
            .is_some_and(|p| ms >= p.deadline)
        {
            self.state.finish(ms, Err(End::Timeout));
            self.lines = Lines::default();
            // Drain a possible late terminator before starting another command.
            self.quiet_until = ms.saturating_add(400);
        }
        if self.queued.is_some_and(|queued| ms >= queued.deadline) {
            self.queued = None;
            if let Some(r) = &mut self.state.data.radio {
                r.ended = Some(End::Timeout)
            }
        }
        if self.state.pending.is_some() || ms < self.quiet_until {
            return;
        }
        if core::mem::take(&mut self.state.urgent_scan) {
            self.cursor = 0;
            self.next_scan = ms;
        }
        let radio = self.state.data.radio;
        let user = self.queued.filter(|queued| {
            queued.sequence == self.state.sequence
                && radio.is_some_and(|r| {
                    queued.action.allowed(r)
                        && queued.ringing.is_none_or(|caller| r.call == Some(caller))
                })
        });
        if user.is_none() {
            self.queued = None
        }
        let request = if let Some(queued) = user {
            Request::User(queued.action)
        } else if radio.is_some_and(|r| r.call.is_some())
            && ms.saturating_sub(self.last_query) >= 500
        {
            Request::Calls
        } else {
            if ms < self.next_scan {
                return;
            }
            while self.cursor < SCAN.len()
                && match SCAN[self.cursor] {
                    Request::Identify => self.state.clip_enabled || radio.is_none(),
                    Request::Mode | Request::Calls => radio.is_none(),
                    Request::Reg | Request::Eps | Request::Network | Request::Signal => {
                        radio.is_none_or(|r| r.sim != Sim::Ready || r.airplane)
                    }
                    _ => false,
                }
            {
                self.cursor += 1;
            }
            if self.cursor >= SCAN.len() {
                self.cursor = 0;
                self.next_scan = ms.saturating_add(INTERVAL);
                return;
            }
            SCAN[self.cursor]
        };
        if !request.send(send) {
            return;
        }
        if matches!(request, Request::User(_)) {
            self.queued = None;
        } else if SCAN.get(self.cursor) == Some(&request) && ms >= self.next_scan {
            self.cursor += 1;
        }
        if request == Request::Calls {
            self.last_query = ms;
        }
        self.state.pending = Some(Pending {
            request,
            deadline: ms.saturating_add(TIMEOUT),
            call_observed: false,
        });
    }
}

fn integer(value: &str) -> Option<u8> {
    value.trim().parse().ok()
}
fn quoted(value: &str) -> Option<&str> {
    let text = value.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!text.contains('"')).then_some(text)
}

fn registration(payload: &str) -> Option<(Registration, Option<Access>)> {
    let mut fields = payload.split(',');
    let first = integer(fields.next()?)?;
    let second = fields.next();
    // Query: <n>,<stat>[,<lac>,<ci>,<AcT>]. Unsolicited results omit n.
    let (stat, tech) = if let Some(value) = second.and_then(integer) {
        (value, fields.nth(2))
    } else {
        (first, fields.nth(1))
    };
    let state = match stat {
        0 | 4 => Registration::Offline,
        1 => Registration::Home,
        2 => Registration::Searching,
        3 => Registration::Denied,
        5 => Registration::Roaming,
        _ => return None,
    };
    Some((state, tech.and_then(integer).map(Access::from_code)))
}

impl State {
    fn expire(&mut self, ms: u64) {
        let expired = |last: Option<u64>| last.is_some_and(|t| ms.saturating_sub(t) > STALE);
        if expired(self.last_power) {
            self.data.battery = None
        }
        if expired(self.last_sim) {
            self.data.radio = None;
            self.clip_enabled = false;
            self.circuit = Registration::Offline;
            self.packet = Registration::Offline;
        }
        if expired(self.last_registration) {
            self.offline();
        }
        if expired(self.last_call) && self.data.radio.is_some_and(|r| r.call.is_some()) {
            self.ended(End::Timeout);
        }
    }

    fn offline(&mut self) {
        self.circuit = Registration::Offline;
        self.packet = Registration::Offline;
        self.last_registration = None;
        if let Some(r) = &mut self.data.radio {
            r.registration = Registration::Offline;
            r.access = Access::Unknown;
            r.operator = Operator::default();
            r.dbm = None;
        }
    }

    fn sim(&mut self, ms: u64, sim: Sim) {
        self.last_sim = Some(ms);
        let r = self.data.radio.get_or_insert(Radio {
            simulated: self.simulated,
            ..Default::default()
        });
        if sim != r.sim {
            r.sim = sim;
            self.offline();
            if sim != Sim::Ready {
                self.ended(End::Remote);
            }
        }
    }

    fn airplane(&mut self, enabled: bool) {
        let Some(r) = &mut self.data.radio else {
            return;
        };
        r.airplane = enabled;
        if enabled {
            self.offline();
            self.ended(End::Remote);
        }
    }

    fn ended(&mut self, reason: End) {
        if let Some(r) = &mut self.data.radio
            && r.call.take().is_some()
        {
            r.ended = Some(reason);
        }
        self.last_call = None;
    }

    fn call(&mut self, ms: u64, phase: Phase, incoming: bool, number: Option<Number>) {
        let Some(r) = self
            .data
            .radio
            .as_mut()
            .filter(|r| !r.airplane && r.sim == Sim::Ready)
        else {
            return;
        };
        if let Some(previous) = r.call {
            // Do not overwrite the active voice call with a second line.
            if previous.incoming != incoming
                || (phase == Phase::Incoming && previous.connected.is_some())
            {
                return;
            }
        }
        if r.call.is_none() {
            self.sequence = self.sequence.wrapping_add(1);
        }
        let c = r.call.get_or_insert(Call {
            sequence: self.sequence,
            phase,
            incoming,
            number,
            began: ms,
            connected: None,
        });
        c.phase = phase;
        if number.is_some() {
            c.number = number;
        }
        if phase == Phase::Active && c.connected.is_none() {
            c.connected = Some(ms);
        }
        r.ended = None;
        self.last_call = Some(ms);
        if let Some(pending) = &mut self.pending {
            pending.call_observed = true;
        }
    }

    fn finish(&mut self, ms: u64, result: Result<(), End>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if let Err(end) = result {
            if matches!(pending.request, Request::User(_))
                && let Some(r) = &mut self.data.radio
            {
                r.ended = Some(end);
            }
            return;
        }
        match pending.request {
            Request::User(Action::Dial(number)) if !pending.call_observed => {
                self.call(ms, Phase::Dialing, false, Some(number));
            }
            Request::User(Action::Answer) if self.data.radio.is_some_and(|r| r.call.is_some()) => {
                self.call(ms, Phase::Active, true, None);
            }
            Request::User(Action::HangUp) => self.ended(End::Local),
            Request::User(Action::Airplane(active)) => {
                self.airplane(active);
                self.urgent_scan = true;
            }
            Request::Identify => self.clip_enabled = true,
            Request::Calls if !pending.call_observed => self.ended(End::Remote),
            _ => {}
        }
    }

    fn line(&mut self, ms: u64, line: &str) {
        match line {
            "OK" | "CONNECT" => return self.finish(ms, Ok(())),
            "ERROR" => return self.finish(ms, Err(End::Failed)),
            "RING" | "+CRING: VOICE" => return self.call(ms, Phase::Incoming, true, None),
            "NO CARRIER" | "NO ANSWER" | "BUSY" | "NO DIALTONE" => {
                let end = match line {
                    "NO CARRIER" => End::Remote,
                    "NO ANSWER" => End::Unanswered,
                    "BUSY" => End::Busy,
                    _ => End::Failed,
                };
                self.ended(end);
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| matches!(p.request, Request::User(_)))
                {
                    self.finish(ms, Err(end));
                }
                return;
            }
            _ => {}
        }
        let Some((key, value)) = line.split_once(':') else {
            return;
        };
        let value = value.trim();
        match key {
            "+CBC" => {
                self.last_power = Some(ms);
                self.data.battery = Battery::from_cbc(value, self.simulated);
            }
            "+CPIN" => match value {
                "READY" => self.sim(ms, Sim::Ready),
                "SIM PIN" | "SIM PUK" | "SIM PIN2" | "SIM PUK2" | "PH-SIM PIN" => {
                    self.sim(ms, Sim::Locked)
                }
                "NOT INSERTED" | "NOT READY" | "SIM NOT INSERTED" => self.sim(ms, Sim::Absent),
                _ => self.sim(ms, Sim::Unknown),
            },
            "+CME ERROR" => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.request == Request::Sim)
                {
                    match value {
                        "10" | "SIM not inserted" => self.sim(ms, Sim::Absent),
                        "11" | "12" | "SIM PIN required" | "SIM PUK required" => {
                            self.sim(ms, Sim::Locked)
                        }
                        _ => {}
                    }
                }
                self.finish(ms, Err(End::Failed));
            }
            "+CFUN" => match value {
                "4" | "0" => self.airplane(true),
                "1" => self.airplane(false),
                _ => {}
            },
            "+CEREG" | "+CREG" => {
                if let Some((state, tech)) = registration(value)
                    && let Some(r) = self
                        .data
                        .radio
                        .as_mut()
                        .filter(|r| !r.airplane && r.sim == Sim::Ready)
                {
                    self.last_registration = Some(ms);
                    if key == "+CEREG" {
                        self.packet = state;
                    } else {
                        self.circuit = state;
                    }
                    r.registration =
                        if self.packet.registered() || self.circuit == Registration::Offline {
                            self.packet
                        } else {
                            self.circuit
                        };
                    if !r.registration.registered() {
                        r.dbm = None;
                        r.access = Access::Unknown;
                        r.operator = Operator::default();
                    } else if state.registered()
                        && let Some(access) = tech
                    {
                        r.access = access;
                    }
                }
            }
            "+COPS" => {
                let Some(r) = self.data.radio.as_mut().filter(|r| r.online()) else {
                    return;
                };
                let Some((prefix, tech)) = value.rsplit_once(',') else {
                    return;
                };
                let Some((_, name)) = prefix
                    .split_once(',')
                    .and_then(|(_, tail)| tail.split_once(','))
                else {
                    return;
                };
                if let Some(op) = quoted(name).and_then(Operator::parse) {
                    r.operator = op;
                    r.access = integer(tech).map(Access::from_code).unwrap_or_default();
                }
            }
            "+CSQ" => {
                if let Some(r) = self.data.radio.as_mut().filter(|r| r.online()) {
                    r.dbm = value
                        .split(',')
                        .next()
                        .and_then(integer)
                        .filter(|&n| n <= 31)
                        .map(|n| -113 + 2 * i16::from(n));
                }
            }
            "+CLIP" => {
                let Some(r) = self.data.radio else { return };
                if !r.call.is_some_and(|c| c.phase == Phase::Incoming) {
                    return;
                }
                let number = value
                    .split(',')
                    .next()
                    .and_then(quoted)
                    .and_then(Number::parse);
                self.call(ms, Phase::Incoming, true, number);
            }
            "+CLCC" => {
                let mut fields = value.split(',');
                let Some(index) = fields.next().and_then(integer) else {
                    return;
                };
                let Some(dir @ 0..=1) = fields.next().and_then(integer) else {
                    return;
                };
                let phase = match fields.next().and_then(integer) {
                    Some(0) => Phase::Active,
                    Some(1) => Phase::Held,
                    Some(2) => Phase::Dialing,
                    Some(3) => Phase::Alerting,
                    Some(4) => Phase::Incoming,
                    _ => return,
                };
                if index == 0
                    || fields.next().and_then(integer) != Some(0)
                    || fields.next().and_then(integer) != Some(0)
                {
                    return;
                }
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.request == Request::Calls && p.call_observed)
                {
                    return;
                }
                let number = fields.next().and_then(quoted).and_then(Number::parse);
                self.call(ms, phase, dir == 1, number);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{string::String, vec::Vec};

    fn link() -> Modem {
        let mut m = Modem::new(true);
        m.input(
            0,
            b"+CBC: 1,20,4050\r\n+CPIN: READY\r\n+CREG: 0,1\r\n+COPS: 0,0,\"Test\",7\r\n+CSQ: 18,99\r\n",
        );
        m
    }

    fn step(m: &mut Modem, time: u64, accept: bool) -> String {
        let mut packet = Vec::new();
        m.poll(time, |data| {
            packet.extend_from_slice(data);
            accept
        });
        String::from_utf8(packet).unwrap()
    }

    #[test]
    fn network_loss_lost_battery_and_sim_removal_clear_old_measurements() {
        let mut m = link();
        let radio = m.devices().radio.unwrap();
        assert_eq!(radio.operator.as_str(), "Test");
        assert_eq!(radio.access, Access::Lte);
        assert_eq!(radio.dbm, Some(-77));
        assert_eq!(m.devices().battery.unwrap().percent, 20);
        m.input(51, b"+CSQ: 99,99\r\n+CBC: 2,0,0\r\n");
        assert_eq!(m.devices().radio.unwrap().dbm, None);
        assert!(m.devices().battery.is_none());
        m.input(52, b"+CREG: 0,2\r");
        let r = m.devices().radio.unwrap();
        assert_eq!(r.registration, Registration::Searching);
        assert_eq!(r.access, Access::Unknown);
        assert_eq!(r.operator.as_str(), "");
        m.input(54, b"+CEREG: 2,5,\"0001\",\"101\",11\r");
        let r = m.devices().radio.unwrap();
        assert_eq!(r.registration, Registration::Roaming);
        assert_eq!(r.access, Access::Nr);
        m.input(56, b"+CPIN: NOT INSERTED\r+CSQ: 31,99\r+CEREG: 0,1\r");
        let r = m.devices().radio.unwrap();
        assert_eq!(r.sim, Sim::Absent);
        assert_eq!(r.dbm, None);
        assert!(!r.online());
    }

    #[test]
    fn backpressure_does_not_publish_a_call_and_timed_out_dial_is_not_replayed() {
        let mut m = link();
        let action = Action::Dial(Number::parse("+1 555 01").unwrap());
        assert!(m.submit(0, action));
        assert!(!m.submit(10, action));
        assert_eq!(step(&mut m, 20, false), "ATD+155501;\r");
        assert!(m.devices().radio.unwrap().call.is_none());
        assert_eq!(step(&mut m, 32, true), "ATD+155501;\r");
        assert_eq!(step(&mut m, 35, true), "");
        assert_eq!(step(&mut m, 2400, true), "");
        m.input(2430, b"OK\r\n");
        assert_eq!(step(&mut m, 2810, true), "AT+CBC\r");
        let r = m.devices().radio.unwrap();
        assert_eq!(r.ended, Some(End::Timeout));
        assert!(!r.busy && r.call.is_none());
        step(&mut m, 21_000, true);
        assert_eq!(m.devices(), Devices::default());
    }

    #[test]
    fn a_split_incoming_notification_can_be_answered_once_and_hung_up() {
        let mut m = link();
        let clipped = b"\r\nRING\r\n+CLIP: \"+5550100\",145\r\n";
        for &b in clipped {
            m.input(2, &[b])
        }
        let r = m.devices().radio.unwrap();
        let call = r.call.unwrap();
        assert_eq!(call.phase, Phase::Incoming);
        assert_eq!(call.number.unwrap().as_str(), "+5550100");
        assert!(call.incoming);
        assert!(!Action::Airplane(true).allowed(r));
        assert!(m.submit(15, Action::Answer));
        assert_eq!(step(&mut m, 16, true), "ATA\r");
        m.input(21, b"OK\r\n");
        assert!(!m.submit(22, Action::Answer));
        let call = m.devices().radio.unwrap().call.unwrap();
        assert_eq!(call.connected, Some(21));
        m.input(24, b"RING\r\n");
        assert_eq!(m.devices().radio.unwrap().call.unwrap(), call);
        assert!(m.submit(31, Action::HangUp));
        assert_eq!(step(&mut m, 33, true), "AT+CHUP\r");
        m.input(36, b"OK\r");
        assert_eq!(m.devices().radio.unwrap().call, None);
        assert_eq!(m.devices().radio.unwrap().ended, Some(End::Local));
    }

    #[test]
    fn a_queued_answer_or_decline_is_tied_to_the_same_ringing_identity() {
        for action in [Action::HangUp, Action::Answer] {
            for update in [
                &b"+CLIP: \"+5550200\",145\r\n"[..],
                &b"+CLCC: 1,1,0,0,0,\"+5550100\",145\r\n"[..],
            ] {
                let mut m = link();
                m.input(1, b"RING\r\n+CLIP: \"+5550100\",145\r\n");
                let before = m.devices().radio.unwrap().call.unwrap();
                assert!(m.submit(2, action));
                m.input(3, update);
                let after = m.devices().radio.unwrap().call.unwrap();
                assert_eq!(before.sequence, after.sequence);
                assert_ne!(before, after);
                let sent = step(&mut m, 4, true);
                assert_ne!(sent, "AT+CHUP\r");
                assert_ne!(sent, "ATA\r");
                assert!(!m.devices().radio.unwrap().busy);
            }
        }
    }

    #[test]
    fn tones_require_an_active_line_and_use_one_validated_character() {
        for c in [';', '\r', 'd', '+', 'A', '１'] {
            assert!(Tone::new(c).is_none());
        }
        let mut m = link();
        let tone = Action::Tone(Tone::new('#').unwrap());
        assert!(!m.submit(1, tone));
        m.input(2, b"RING\r\n");
        assert!(!m.submit(3, tone));
        assert!(m.submit(4, Action::Answer));
        assert_eq!(step(&mut m, 5, true), "ATA\r");
        m.input(6, b"OK\r\n");
        assert!(m.submit(7, tone));
        assert_eq!(step(&mut m, 8, true), "AT+VTS=#\r");
        m.input(9, b"OK\r\n");
        assert_eq!(m.devices().radio.unwrap().call.unwrap().connected, Some(6));
    }

    #[test]
    fn an_answer_for_a_departed_caller_cannot_answer_the_next_one() {
        let mut m = link();
        m.input(1, b"RING\r");
        assert!(m.submit(1, Action::Answer));
        m.input(1, b"NO CARRIER\rRING\r");
        assert_ne!(step(&mut m, 2, true), "ATA\r");
        assert!(!m.devices().radio.unwrap().busy);
        assert_eq!(
            m.devices().radio.unwrap().call.unwrap().phase,
            Phase::Incoming
        );
    }

    #[test]
    fn radio_mode_waits_for_confirmation_and_ignores_stale_network_results() {
        let mut m = link();
        assert!(m.submit(10, Action::Airplane(true)));
        assert_eq!(step(&mut m, 20, true), "AT+CFUN=4\r");
        assert!(m.devices().radio.unwrap().online());
        m.input(25, b"ERROR\r");
        assert!(m.devices().radio.unwrap().online());
        assert!(m.submit(30, Action::Airplane(true)));
        assert_eq!(step(&mut m, 40, true), "AT+CFUN=4\r");
        m.input(45, b"OK\r\n+CREG: 0,5\r\nRING\r\n");
        let r = m.devices().radio.unwrap();
        assert!(!r.online() && r.airplane && r.call.is_none());
        assert!(m.submit(51, Action::Airplane(false)));
        assert_eq!(step(&mut m, 52, true), "AT+CFUN=1\r");
        m.input(55, b"OK\r\n");
        assert!(!m.devices().radio.unwrap().online());
        m.input(56, b"+CREG: 1,\"00aa\",\"0003\",2\r\n");
        assert_eq!(m.devices().radio.unwrap().access, Access::Umts);
    }
}
