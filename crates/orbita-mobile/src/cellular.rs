//! Validated values crossing the boundary between the modem and the UI.

use core::fmt;

/// A voice number, limited to decimal digits and a single optional leading
/// international prefix. Never accepts AT separators, service codes or pauses.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Number([u8; 21]);

impl Number {
    /// Normalize common visual separators without allowing additional commands.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 64 {
            return None;
        }
        let mut output = [0; 21];
        let mut len = 0;
        for b in text.bytes() {
            match b {
                b'+' if len == 0 => {}
                b'0'..=b'9' => {}
                b' ' | b'-' | b'(' | b')' => continue,
                _ => return None,
            }
            *output.get_mut(len)? = b;
            len += 1;
        }
        let digits = len - usize::from(output[0] == b'+');
        (1..=20).contains(&digits).then_some(Self(output))
    }
    /// Borrow only the normalized number.
    pub fn as_str(&self) -> &str {
        let n = self.0.iter().position(|&b| b == 0).unwrap_or(self.0.len());
        core::str::from_utf8(&self.0[..n]).unwrap_or_default()
    }
}

impl fmt::Debug for Number {
    // Logs must not leak the digits on a shared serial console.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Number(..)")
    }
}

/// Mobile access technology from 3GPP TS 27.007 +COPS.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// No known or currently available radio bearer.
    #[default]
    Unknown,
    /// GSM, GPRS or EDGE.
    Gsm,
    /// UTRAN including HSPA.
    Umts,
    /// E-UTRAN, LTE.
    Lte,
    /// New Radio, standalone or dual connectivity.
    Nr,
}
impl Access {
    /// Map an operator selection or registration access-technology code.
    pub fn from_code(value: u8) -> Self {
        match value {
            0 | 1 | 3 | 8 => Self::Gsm,
            2 | 4 | 5 | 6 => Self::Umts,
            7 | 9 | 10 => Self::Lte,
            11..=13 => Self::Nr,
            _ => Self::Unknown,
        }
    }
    /// Short status text, empty when the technology is unknown.
    pub fn label(self) -> &'static str {
        match self {
            Self::Gsm => "2G",
            Self::Umts => "3G",
            Self::Lte => "4G",
            Self::Nr => "5G",
            Self::Unknown => "",
        }
    }
}

/// SIM state. PIN entry is left to a trusted provisioning tool.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sim {
    /// Not enough information yet.
    #[default]
    Unknown,
    /// The slot is empty.
    Absent,
    /// Authentication or unblocking is required.
    Locked,
    /// Ready for registration.
    Ready,
}

/// Current registration state. A ready SIM alone does not guarantee service.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    /// Not registered, or disabled.
    #[default]
    Offline,
    /// The modem is looking for a network.
    Searching,
    /// Registration was denied.
    Denied,
    /// Attached to the home network.
    Home,
    /// Attached to a visited network.
    Roaming,
}

impl Registration {
    /// True only when attached to a network.
    pub fn registered(self) -> bool {
        matches!(self, Self::Home | Self::Roaming)
    }
}

/// A display name, not a command argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Operator([u8; 32]);

impl Operator {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        if s.len() > 32 || s.chars().any(char::is_control) {
            return None;
        }
        let mut bytes = [0; 32];
        bytes[..s.len()].copy_from_slice(s.as_bytes());
        Some(Self(bytes))
    }
    /// UTF-8 carrier label, or an empty string until reported by the modem.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.0)
            .unwrap_or_default()
            .trim_end_matches('\0')
    }
}

/// A single primary voice call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    /// Unavailable for a withheld caller identity.
    pub number: Option<Number>,
    /// Direction persists after the recipient answers.
    pub incoming: bool,
    /// Current network-confirmed stage.
    pub phase: Phase,
    /// Local monotonic milliseconds at the start of the attempt.
    pub began: u64,
    /// Session-local sequence number, also distinguishes calls in one batch.
    pub sequence: u64,
    /// Local monotonic milliseconds when connected, never when merely ringing.
    pub connected: Option<u64>,
}

/// Stages observable via RING, +CLIP and +CLCC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The modem is dialing the number.
    Dialing,
    /// Remote endpoint is ringing.
    Alerting,
    /// Waiting for a local answer.
    Incoming,
    /// Network reports an established call.
    Active,
    /// Held by modem.
    Held,
}

/// Last asynchronous failure or terminal call disposition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// User ended or declined the call.
    Local,
    /// Normal network disconnect.
    Remote,
    /// Peer busy.
    Busy,
    /// Unanswered.
    Unanswered,
    /// Rejected command.
    Failed,
    /// No response before the deadline.
    Timeout,
}

/// Observed modem status. No synthetic service level is inferred from an IP NIC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Radio {
    /// True only for the software test modem.
    pub simulated: bool,
    /// Subscriber module presence and readiness.
    pub sim: Sim,
    /// Radio-off state actually confirmed by the modem.
    pub airplane: bool,
    /// Registration on a mobile network.
    pub registration: Registration,
    /// Current access technology.
    pub access: Access,
    /// Network name if known.
    pub operator: Operator,
    /// Calibrated signal from +CSQ, in dBm. None means unknown.
    pub dbm: Option<i16>,
    /// Primary call, if any.
    pub call: Option<Call>,
    /// Last reason for ending a call or failing an operation.
    pub ended: Option<End>,
    /// A user command is awaiting an acknowledgement.
    pub busy: bool,
}

impl Radio {
    /// A ready SIM registered with a carrier.
    pub fn online(self) -> bool {
        self.sim == Sim::Ready && !self.airplane && self.registration.registered()
    }
    /// Number of illuminated signal bars, zero to four, or an unknown reading.
    pub fn bars(self) -> Option<u8> {
        if !self.online() {
            return None;
        }
        self.dbm.map(|v| match v {
            ..=-111 => 0,
            -110..=-101 => 1,
            -100..=-91 => 2,
            -90..=-81 => 3,
            _ => 4,
        })
    }
}

/// A single character accepted by the in-call DTMF command. Never contains
/// a separator, quoting character or a command suffix.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Tone(u8);

impl Tone {
    /// Accept exactly one of the twelve buttons on a telephone keypad.
    pub fn new(key: char) -> Option<Self> {
        matches!(key, '0'..='9' | '*' | '#').then_some(Self(key as u8))
    }

    /// Return the validated symbol for use in AT+VTS.
    pub fn symbol(self) -> char {
        self.0 as char
    }
}

impl core::fmt::Debug for Tone {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Tone(..)")
    }
}

/// The only commands that can be issued from system UI or scripting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Request a voice call with a bounded, validated number.
    Dial(Number),
    /// Answer a ringing call.
    Answer,
    /// Signal a single keypad symbol on a connected line.
    Tone(Tone),
    /// Reject or end a call.
    HangUp,
    /// Change RF mode. Does not disconnect a wired interface.
    Airplane(bool),
}

impl Action {
    /// Reject stale control actions before queueing and again before sending.
    pub fn allowed(self, radio: Radio) -> bool {
        if radio.busy {
            return false;
        }
        match self {
            Self::Dial(_) => radio.online() && radio.call.is_none(),
            Self::Tone(_) => radio.call.is_some_and(|c| c.phase == Phase::Active),
            Self::HangUp => radio.call.is_some(),
            Self::Answer => {
                radio.call.is_some_and(|c| c.phase == Phase::Incoming) && !radio.airplane
            }
            Self::Airplane(value) => radio.call.is_none() && value != radio.airplane,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_number_cannot_introduce_an_extra_command_or_a_network_service_code() {
        for bad in [
            "",
            " ",
            "+",
            "123;ATH",
            "123\r\n",
            " +2+3",
            "++456",
            "*123#",
            "０００",
            "123456789012345678901",
            "(+)",
        ] {
            assert!(Number::parse(bad).is_none(), "{bad}");
        }
        let n = Number::parse("+1 (555) 020-12").unwrap();
        assert_eq!(n.as_str(), "+155502012");
        assert!(!alloc::format!("{n:?}").contains("555"));
    }
    #[test]
    fn access_technology_and_strength_are_never_guessed_from_ip() {
        for (code, g) in [
            (0, "2G"),
            (6, "3G"),
            (7, "4G"),
            (11, "5G"),
            (13, "5G"),
            (23, ""),
        ] {
            assert_eq!(Access::from_code(code).label(), g);
        }
        let mut radio = Radio {
            sim: Sim::Ready,
            dbm: Some(-70),
            ..Default::default()
        };
        assert_eq!(radio.bars(), None);
        radio.registration = Registration::Roaming;
        for (dbm, bars) in [(-113, 0), (-103, 1), (-99, 2), (-89, 3), (-61, 4)] {
            radio.dbm = Some(dbm);
            assert_eq!(radio.bars(), Some(bars));
        }
        radio.airplane = true;
        assert_eq!(radio.bars(), None);
    }
}
