//! An HLS program date labels the next media URI. It is metadata about
//! the capture, never a playback clock or a deadline for network requests.
use alloc::vec::Vec;
use orbita_abi::unix_seconds_from_utc;

// Keep the full precision of a date in the playlist. UTC seconds and
// fractional nanoseconds fit independently for any four-digit year.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Stamp(i64, u32);

fn decimal(bytes: &[u8]) -> Option<u32> {
    // Only called on two or four digits, or up to nine fractional digits.
    if bytes.is_empty() || bytes.len() > 9 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(bytes.iter().fold(0, |v, &b| v * 10 + u32::from(b - b'0')))
}

fn parse(value: &str) -> Option<Stamp> {
    let (date, tail) = value.as_bytes().split_at_checked(19)?;
    if date[4] != b'-'
        || date[7] != b'-'
        || date[10] != b'T'
        || date[13] != b':'
        || date[16] != b':'
    {
        return None;
    }
    let pair = |at| decimal(&date[at..at + 2]).map(|n| n as u8);
    let local = unix_seconds_from_utc(
        decimal(&date[..4])? as i32,
        pair(5)?,
        pair(8)?,
        pair(11)?,
        pair(14)?,
        pair(17)?,
    )?;
    let (nanos, zone) = if let Some(rest) = tail.strip_prefix(b".") {
        let len = rest.iter().position(|c| !c.is_ascii_digit())?;
        let (digits, zone) = rest.split_at(len);
        (decimal(digits)? * 10u32.pow(9 - len as u32), zone)
    } else {
        (0, tail)
    };
    // FFmpeg writes +hhmm. Accept +hh:mm as well, including offsets
    // that move the UTC instant into the previous or next calendar day.
    let offset = match zone {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), a, b, c, d] | [sign @ (b'+' | b'-'), a, b, b':', c, d] => {
            let hours = decimal(&[*a, *b])?;
            let minutes = decimal(&[*c, *d])?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            let seconds = i64::from((hours * 60 + minutes) * 60);
            if *sign == b'-' { -seconds } else { seconds }
        }
        _ => return None,
    };
    Some(Stamp(local as i64 - offset, nanos))
}

#[derive(Default)]
pub(super) struct ProgramTimes(Vec<Option<Stamp>>);

impl ProgramTimes {
    // The initialization section never consumes a segment index. Allocate
    // only for playlists carrying tags and allow at most one per segment.
    pub(super) fn attach(&mut self, index: usize, value: &str) -> Option<()> {
        if index < self.0.len() || index >= super::SEGMENTS {
            return None;
        }
        let stamp = parse(value)?;
        self.0.resize(index, None);
        self.0.push(Some(stamp));
        Some(())
    }

    pub(super) fn valid(&self, count: usize) -> bool {
        self.0.len() <= count && self.0.iter().flatten().is_sorted_by(|a, b| a < b)
    }

    pub(super) fn agrees(&self, other: &Self) -> bool {
        self.0
            .iter()
            .zip(&other.0)
            .all(|(a, b)| a.is_none() || b.is_none() || a == b)
    }

    // A reload may omit a previously supplied date. Keep that evidence
    // for as long as its segment remains in the checked sliding window.
    pub(super) fn retain(&mut self, old: &Self, skip: usize, count: usize) -> Option<()> {
        let Some(stamps) = old.0.get(skip..) else {
            return Some(());
        };
        if stamps.len() > count {
            return None;
        }
        if stamps.len() > self.0.len() {
            self.0.resize(stamps.len(), None);
        }
        for (next, old) in self.0.iter_mut().zip(stamps) {
            if next.is_some() && old.is_some() && next != old {
                return None;
            }
            *next = next.or(*old);
        }
        self.valid(count).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_instants_are_independent_of_local_date_and_precision() {
        let utc = parse("2024-02-29T22:30:00.123Z").unwrap();
        assert_eq!(utc.1, 123_000_000);
        assert_eq!(parse("2024-03-01T00:30:00.123000+0200"), Some(utc));
        assert_eq!(parse("2024-02-29T17:00:00.123000000-05:30"), Some(utc));
        assert_eq!(parse("1970-01-01T00:00:00.000000001Z"), Some(Stamp(0, 1)));
        assert_eq!(parse("1970-01-01T00:00:00+00:30"), Some(Stamp(-1800, 0)));
        assert_eq!(parse("1970-01-01T00:00:00.9Z"), Some(Stamp(0, 900_000_000)));
        assert!(parse("9999-12-31T23:59:59.999999999-1200").is_some());
    }

    #[test]
    fn bad_calendar_digits_offsets_and_extra_fields_are_not_program_dates() {
        for date in [
            "",
            "2",
            "2024-02-29",
            "2023-02-29T00:00:00Z",
            "2024-06-31T18:30:00Z",
            "2024-03-00T01:02:03Z",
            "2024-13-01T01:02:03Z",
            "2024-01-01T24:00:00Z",
            "2024-01-01T23:60:00Z",
            "2024-01-01T00:00:60Z",
            "2024-01-01T00:00:00.Z",
            "2024-01-01T00:00:00.1234567891Z",
            "2024-01-01T00:00:00.001",
            "2024-01-01T00:00:00",
            "2024-01-01 00:00:00Z",
            "2024-01-01T00:00:00+2400",
            "2024-01-01T00:00:00-14:60",
            "2024-01-01T00:00:00+01:0",
            "2024-01-01T00:00:00+1Z",
            "2024-01-01T00:00:00Z+00:00",
            "2024-01-01T00:00:00Z,URI=\"bad\"",
            "2024-01-01T00:00:00.001+00:00 ",
            "2024-01-01T00:00:0４Z",
        ] {
            assert!(parse(date).is_none(), "{date}");
        }
    }
}
