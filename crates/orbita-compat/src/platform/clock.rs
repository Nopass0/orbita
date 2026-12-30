//! Native Windows clocks. Timer intervals never depend on the RTC.
//! File time uses the separate UTC source already maintained by the OS.
use super::{Error, Memory, Reply, Result};

const HZ: u64 = 10_000_000;
const NS_PER_COUNT: u64 = 1_000_000_000 / HZ;
const NS_PER_MS: u64 = 1_000_000;
// 1601-01-01 to 1970-01-01 UTC in units of 100 ns.
pub(super) const FILETIME_EPOCH: u64 = 11_644_473_600 * HZ;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Call {
    Counter,
    Frequency,
    Ticks,
    Ticks64,
    FileTime,
}

impl Call {
    pub(super) fn arguments(self) -> u64 {
        match self {
            Self::Ticks | Self::Ticks64 => 0,
            Self::Counter | Self::Frequency | Self::FileTime => 1,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Counter => "QueryPerformanceCounter",
            Self::Frequency => "QueryPerformanceFrequency",
            Self::Ticks => "GetTickCount",
            Self::Ticks64 => "GetTickCount64",
            Self::FileTime => "GetSystemTimeAsFileTime",
        }
    }

    pub(super) fn invoke(self, mem: &mut Memory, out: u64) -> Result<Reply> {
        let host = mem.clock_source()?;
        let value = match self {
            // The same clock origin is used across tasks. Only the DWORD
            // variant wraps at 2^32 milliseconds, after the conversion.
            Self::Ticks => return Ok(Reply::Value(u64::from((host.nanos() / NS_PER_MS) as u32))),
            Self::Ticks64 => return Ok(Reply::Value(host.nanos() / NS_PER_MS)),
            // Even u64::MAX ns fits a signed LARGE_INTEGER at 10 MHz.
            Self::Counter => host.nanos() / NS_PER_COUNT,
            Self::Frequency => HZ,
            Self::FileTime => FILETIME_EPOCH + host.unix_nanos().ok_or(Error::Service)? / 100,
        };
        // Both LARGE_INTEGER and FILETIME occupy eight bytes, even on
        // IA-32. Validate the entire destination before storing either half.
        mem.store(out, 8, value)?;
        // The performance queries return BOOL. The FILETIME API is void.
        Ok(Reply::Value(u64::from(self != Self::FileTime)))
    }
}
