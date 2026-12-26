//! Bounded metadata about USB functions the driver could not bind.
//! A hub owns only its own downstream records. Dropping it discards them
//! with the branch. No USB strings, payloads or device serials are copied.
use super::{Interface, descriptor, route::Route};
use alloc::{string::String, vec::Vec};
use core::fmt::Write;

const MAX_INTERFACES: usize = 16;
const LIMIT: usize = 64 * 1024;
const END: &str = "USB inventory truncated\n";

/// Append one complete inventory record, reserving room for a final
/// truncation notice. Stop calling this function once it returns false.
pub fn append(out: &mut String, record: impl FnOnce(&mut String)) -> bool {
    let start = out.len();
    record(out);
    if out.len() <= LIMIT - END.len() {
        return true;
    }
    out.truncate(start);
    if start <= LIMIT - END.len() {
        out.push_str(END);
    }
    false
}

/// Reasons for skipping an interface after the configuration was selected.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Rejection {
    /// Invalid interrupt bInterval at this speed.
    Interval,
    /// Interrupt IN or required HID descriptor not usable.
    HidEndpoint,
    /// The optional GET_DESCRIPTOR(Report) request stalled.
    ReportStall,
    /// The report does not match a supported input layout.
    Layout,
    /// SET_PROTOCOL(Boot) stalled.
    BootStall,
    /// Interface class, subclass or protocol has no driver.
    Class,
    /// No BOT binding in this boot profile.
    StorageProfile,
    /// BOT requires a direct connection.
    StorageHub,
    /// Additional storage function or invalid speed.
    StorageMode,
    /// The xHCI route cannot represent another level.
    HubDepth,
    /// No suitable endpoints for this function.
    Endpoint,
}

impl Rejection {
    fn code(self) -> &'static str {
        match self {
            Self::Interval => "interval",
            Self::HidEndpoint => "hid-endpoint",
            Self::ReportStall => "report-stall",
            Self::Layout => "hid-layout",
            Self::BootStall => "boot-stall",
            Self::Class => "class",
            Self::StorageProfile => "storage-profile",
            Self::StorageHub => "storage-hub",
            Self::StorageMode => "storage-mode",
            Self::HubDepth => "hub-depth",
            Self::Endpoint => "endpoint",
        }
    }
}

struct Function {
    number: u8,
    class: [u8; 3],
    issue: Option<Rejection>,
}

/// One enumeration attempt, independent of the xHCI slot allocated to it.
#[derive(Default)]
pub struct Probe {
    id: Option<(u16, u16)>,
    speed: u8,
    functions: Vec<Function>,
    truncated: bool,
    failure: Option<&'static str>,
}

impl Probe {
    /// Record the IDs only after the full device descriptor is validated.
    pub fn identify(&mut self, vendor: u16, product: u16, speed: u8) {
        self.id = Some((vendor, product));
        self.speed = speed;
    }

    /// Compare the current validated configuration with the list of functions
    /// admitted by the normal driver and boot profile. No new I/O is issued.
    pub fn configuration(
        &mut self,
        raw: &[u8],
        candidates: &[Interface],
        live: bool,
        route: Route,
    ) {
        self.functions.clear();
        self.truncated = false;
        let mut pos = 9;
        while let Some(desc) = descriptor(raw, &mut pos) {
            let [_, 4, number, 0, _, class, sub, protocol, _, ..] = *desc else {
                continue;
            };
            if self.functions.len() == MAX_INTERFACES {
                self.truncated = true;
                break;
            }
            let class = [class, sub, protocol];
            let issue = if candidates.iter().any(|f| f.number == number) {
                None
            } else {
                Some(match class {
                    [3, 0, _] | [3, 1, 0..=2] => Rejection::HidEndpoint,
                    [8, 6, 0x50] if !live => Rejection::StorageProfile,
                    [8, 6, 0x50] if !route.direct() => Rejection::StorageHub,
                    [9, 0, 0 | 1] if !route.can_host_hub() => Rejection::HubDepth,
                    [9, 0, 0 | 1] | [8, 6, 0x50] => Rejection::Endpoint,
                    _ => Rejection::Class,
                })
            };
            self.functions.push(Function {
                number,
                class,
                issue,
            });
        }
    }

    /// A separate transport bound this interface after descriptor checks.
    pub fn bound(&mut self, number: u8) {
        if let Some(function) = self.functions.iter_mut().find(|f| f.number == number) {
            function.issue = None;
        }
    }

    /// Retain the last failed step, for example an unsuccessful boot fallback.
    pub fn reject(&mut self, number: u8, reason: Rejection) {
        if let Some(function) = self.functions.iter_mut().find(|f| f.number == number) {
            function.issue = Some(reason);
        }
    }

    fn finish(&mut self, error: Option<&'static str>) {
        self.functions.retain(|f| f.issue.is_some());
        self.failure = match error {
            None => None,
            Some("no supported interface" | "no usable endpoints")
                if !self.functions.is_empty() =>
            {
                None
            }
            Some("port reset timeout" | "hub port reset failed" | "unknown port speed") => {
                Some("reset")
            }
            Some("control error" | "control endpoint offline" | "xHCI completion timeout") => {
                Some("control")
            }
            Some("invalid hub descriptor" | "unsupported hub" | "invalid USB route") => Some("hub"),
            Some(
                "device descriptor prefix"
                | "bad device descriptor"
                | "unsupported EP0 packet size",
            ) => Some("descriptor"),
            Some(
                "malformed configuration"
                | "invalid configuration header"
                | "configuration changed",
            ) => Some("configuration"),
            Some(_) => Some("setup"),
        };
    }
}

/// Current exclusions for the ports of one controller or one hub.
/// At most one bounded record is kept for each physical port.
#[derive(Default)]
pub struct PortNotes(Vec<(u8, Probe)>);

impl PortNotes {
    /// Forget an unplugged device. Other ports keep their own records.
    pub fn clear(&mut self, port: u8) {
        self.0.retain(|(number, _)| *number != port);
    }

    /// Replace all old information on this port, even after a failed replug.
    pub fn replace(&mut self, port: u8, mut probe: Probe, error: Option<&'static str>) {
        self.clear(port);
        probe.finish(error);
        if probe.failure.is_some() || !probe.functions.is_empty() || probe.truncated {
            self.0.push((port, probe));
        }
    }

    /// Format transport-generated metadata only, using a full dotted path.
    /// False means the shared inventory byte budget has been exhausted.
    pub fn describe(&self, out: &mut String, hub: Option<(u8, Route)>) -> bool {
        for (port, probe) in &self.0 {
            let row = |out: &mut String, f: Option<&Function>, reason: &str| {
                append(out, |out| {
                    out.push_str("  unbound port=");
                    if let Some((root, path)) = hub {
                        let _ = write!(out, "{root}{path}.");
                    }
                    let _ = write!(out, "{port} speed={} ", probe.speed);
                    if let Some((vid, pid)) = probe.id {
                        let _ = write!(out, "{vid:04x}:{pid:04x}");
                    } else {
                        out.push('?');
                    }
                    if let Some(f) = f {
                        let [a, b, c] = f.class;
                        let _ = write!(out, " if={} class={a:02x}:{b:02x}:{c:02x}", f.number);
                    }
                    let _ = writeln!(out, " reason={reason}");
                })
            };
            if let Some(reason) = probe.failure
                && !row(out, None, reason)
            {
                return false;
            }
            for f in &probe.functions {
                if let Some(issue) = f.issue
                    && !row(out, Some(f), issue.code())
                {
                    return false;
                }
            }
            if probe.truncated && !row(out, None, "limit") {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
