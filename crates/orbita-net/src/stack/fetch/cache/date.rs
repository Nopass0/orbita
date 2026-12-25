//! The cache accepts IMF-fixdate in UTC. A legacy or malformed Date leaves
//! the response usable by the requester but ineligible for later reuse.

fn digits(raw: &[u8]) -> Option<u64> {
    raw.iter().try_fold(0u64, |n, &b| {
        b.is_ascii_digit().then(|| n * 10 + u64::from(b - b'0'))
    })
}

const DAYS: [&[u8; 3]; 7] = [b"Sun", b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat"];
const MONTHS: [&[u8; 3]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];
fn leaps(y: u64) -> u64 {
    y / 4 - y / 100 + y / 400
}

pub(super) fn parse(raw: &str) -> Option<u64> {
    let s = raw.as_bytes();
    if s.len() != 29
        || &s[3..5] != b", "
        || s[7] != b' '
        || s[11] != b' '
        || s[16] != b' '
        || s[19] != b':'
        || s[22] != b':'
        || &s[25..] != b" GMT"
    {
        return None;
    }
    let day = digits(&s[5..7])?;
    let month = MONTHS.iter().position(|m| &s[8..11] == *m)?;
    let year = digits(&s[12..16])?;
    let hour = digits(&s[17..19])?;
    let minute = digits(&s[20..22])?;
    let second = digits(&s[23..25])?;
    if year < 1970 || hour > 23 || minute > 59 || second > 59 || day == 0 {
        return None;
    }
    let february = 28 + leaps(year) - leaps(year - 1);
    let lengths = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if day > lengths[month] {
        return None;
    }
    let days = (year - 1970) * 365 + leaps(year - 1) - leaps(1969)
        + lengths[..month].iter().sum::<u64>()
        + day
        - 1;
    if &s[..3] != DAYS[((days + 4) % 7) as usize] {
        return None;
    }
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates_validate_month_boundaries_and_weekday_before_age_math() {
        assert_eq!(parse("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse("Tue, 29 Feb 2000 00:00:00 GMT"), Some(951782400));
        assert_eq!(parse("Thu, 24 Dec 2026 00:00:00 GMT"), Some(1798070400));
        for s in [
            "Sun, 06 Nov 1994 08:49:37 UTC",
            "Thu, 01 Jan 1970 00:00:60 GMT",
            "Mon, 29 Feb 2100 00:00:00 GMT",
            "Mon, 01 Jan 1970 00:00:00 GMT",
            "Fri, 31 Apr 2026 08:00:00 GMT",
            "Sun, 6 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 GMT\r\n",
            "👁, 01 Jan 1970 00:00:0 GMT",
        ] {
            assert_eq!(parse(s), None, "{s}");
        }
    }
}
