//! Compact, synchronous records for the desktop launcher. Keep request and
//! load separate: an unsuccessful attempt has no PID. The test image adds
//! one record after admission. See scripts/elf_telegram.py for the wire order.
use core::fmt::{self, Display, Formatter};

pub(crate) enum Record {
    Request,
    Load { pid: u32, mapping_ms: u64, sdk_pages: u64 },
    Grant,
    #[cfg(any(feature = "test-kit", test))]
    Timing { pid: u32, request: u64, input: u64, parts: [u64; 8] },
}

impl Display for Record {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request => f.write_str("TG1 request"),
            Self::Load { pid, mapping_ms, sdk_pages } => {
                write!(f, "TG1 pid={pid} {mapping_ms} {sdk_pages}")
            }
            Self::Grant => f.write_str("TG1 TCP once"),
            #[cfg(any(feature = "test-kit", test))]
            Self::Timing { pid, request, input, parts } => {
                write!(f, "TG1 ns {pid} {request} {input}")?;
                for value in parts {
                    write!(f, " {value}")?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::Record;
    use alloc::string::ToString;

    #[test]
    fn small_launch_records_fit_individual_fifos_including_crlf() {
        let load = Record::Load { pid: 99, mapping_ms: 0, sdk_pages: 0 };
        for (record, expected) in [
            (Record::Request, "TG1 request"),
            (load, "TG1 pid=99 0 0"),
            (Record::Grant, "TG1 TCP once"),
        ] {
            assert_eq!(record.to_string(), expected);
            assert!(expected.len() + 2 <= 16);
        }
    }

    #[test]
    fn retain_full_width_numeric_fields_and_every_measured_interval() {
        let load = Record::Load { pid: u32::MAX, mapping_ms: u64::MAX, sdk_pages: 4096 };
        assert_eq!(load.to_string(), "TG1 pid=4294967295 18446744073709551615 4096");
        let timing = Record::Timing {
            pid: 8, request: 2300, input: 30001, parts: [10, 600, 100, 300, 150, 1092, 48, 0],
        };
        assert_eq!(timing.to_string(), "TG1 ns 8 2300 30001 10 600 100 300 150 1092 48 0");
    }
}
