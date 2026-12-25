//! Freshness and response-selection rules for a private cache. Unknown
//! directives, credentials, malformed dates and variable request fields
//! turn off storage. They do not change the active HTTP transfer.
use super::date;

const MAX_RESIDENCE_MS: u64 = 300_000;
// Whole-second RTC and HTTP clocks can round on opposite edges.
// A larger disagreement is treated as an untrustworthy clock.
const MAX_FUTURE_SKEW: u64 = 2;

#[derive(Default, Debug)]
pub(in crate::stack::fetch) struct Policy {
    denied: bool,
    typed: bool,
    date: Option<u64>,
    age: Option<u64>,
    max_age: Option<u64>,
}

fn number(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok().filter(|&n| n <= 2_147_483_648)
}

fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

impl Policy {
    pub(in crate::stack::fetch) fn deny(&mut self) {
        self.denied = true;
    }

    pub(in crate::stack::fetch) fn observe(&mut self, key: &str, raw: &str) {
        if self.denied {
            return;
        }
        let value = trim(raw);
        if key.eq_ignore_ascii_case("cache-control") {
            // The accepted directives have no commas inside their values.
            // Decline the whole field on either a quoted or unknown token.
            for field in value.split(',').map(trim) {
                if ["public", "must-revalidate", "immutable"]
                    .iter()
                    .any(|n| field.eq_ignore_ascii_case(n))
                {
                    continue;
                }
                if let Some((name, age)) = field.split_once('=')
                    && name.eq_ignore_ascii_case("max-age")
                    && self.max_age.is_none()
                    && let Some(seconds) = number(age)
                {
                    self.max_age = Some(seconds);
                } else {
                    self.deny();
                    break;
                }
            }
        } else if key.eq_ignore_ascii_case("date") {
            if self.date.is_some() {
                self.deny();
                return;
            }
            self.date = date::parse(value);
            self.denied = self.date.is_none();
        } else if key.eq_ignore_ascii_case("age") {
            if self.age.is_some() {
                self.deny();
                return;
            }
            self.age = number(value);
            self.denied = self.age.is_none();
        } else if key.eq_ignore_ascii_case("vary") {
            // All three fields are part of the private lookup key. For other
            // Vary, including '*', do not retain even a private copy.
            self.denied = !value.split(',').map(trim).all(|name| {
                ["accept", "accept-encoding", "user-agent"]
                    .iter()
                    .any(|f| name.eq_ignore_ascii_case(f))
            });
        } else if key.eq_ignore_ascii_case("content-type") {
            self.denied = self.typed || value.len() > 256;
            self.typed = true;
        } else if key.eq_ignore_ascii_case("connection") {
            self.denied =
                !(value.eq_ignore_ascii_case("keep-alive") || value.eq_ignore_ascii_case("close"));
        } else if [
            "set-cookie",
            "set-cookie2",
            "cookie",
            "authorization",
            "www-authenticate",
            "authentication-info",
            "proxy-authenticate",
            "proxy-authorization",
            "proxy-authentication-info",
            "access-control-allow-credentials",
            "pragma",
            "clear-site-data",
            "upgrade",
            "proxy-connection",
            "location",
            "content-location",
            "content-range",
            "content-disposition",
            "trailer",
            "warning",
        ]
        .iter()
        .any(|name| key.eq_ignore_ascii_case(name))
        {
            self.deny();
        }
    }

    pub(super) fn candidate(&self) -> bool {
        !self.denied && self.typed && self.date.is_some() && self.max_age.is_some_and(|v| v > 0)
    }

    /// RFC 9111 §4.2.3. Using the end of body decoding as receipt time
    /// overestimates network delay conservatively. Reserve one extra
    /// second because the RTC callback has whole-second resolution.
    pub(super) fn fresh_ms(&self, start_ms: u64, now_ms: u64, utc: u64) -> Option<u64> {
        if !self.candidate() {
            return None;
        }
        let delay = now_ms.checked_sub(start_ms)?;
        let sent = self.date?;
        if sent.saturating_sub(utc) > MAX_FUTURE_SKEW {
            return None;
        }
        // apparent_age = max(0, response_time - date_value). A slightly
        // fast origin can never subtract from Age or the response delay.
        let apparent = utc.saturating_sub(sent).checked_mul(1000)?;
        let corrected = self
            .age
            .unwrap_or(0)
            .checked_mul(1000)?
            .checked_add(delay)?;
        let initial = apparent.max(corrected).checked_add(1000)?;
        let left = self.max_age?.checked_mul(1000)?.checked_sub(initial)?;
        (left > 0).then_some(left.min(MAX_RESIDENCE_MS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DATE: &str = "Sun, 06 Nov 1994 08:49:37 GMT";
    const UTC: u64 = 784111777;

    fn rule(control: &str) -> Policy {
        let mut p = Policy::default();
        p.observe("Date", DATE);
        p.observe("Content-Type", "text/css");
        p.observe("Cache-Control", control);
        p
    }

    #[test]
    fn age_takes_the_larger_of_clock_distance_and_response_delay() {
        let mut p = rule("PuBlIc, MAX-age=60, immutable, must-revalidate");
        p.observe("Vary", "Accept-Encoding, Accept");
        p.observe("VARY", "User-Agent");
        p.observe("Age", "4");
        assert_eq!(p.fresh_ms(50, 1300, UTC), Some(53750));
        assert_eq!(p.fresh_ms(50, 1300, UTC + 15), Some(44000));
        assert!(p.fresh_ms(50, 1300, UTC + 60).is_none());
        assert_eq!(p.fresh_ms(50, 1300, UTC - 1), Some(53750));
        assert_eq!(p.fresh_ms(50, 1300, UTC - 2), Some(53750));
        assert!(p.fresh_ms(50, 1300, UTC - 3).is_none());
        assert!(p.fresh_ms(50, 30, UTC).is_none());
        assert!(p.fresh_ms(50, u64::MAX, UTC).is_none());
        assert_eq!(
            rule("max-age=99999999").fresh_ms(0, 0, UTC),
            Some(MAX_RESIDENCE_MS)
        );
    }

    #[test]
    fn private_revalidation_and_ambiguous_variants_never_enter_the_cache() {
        for value in [
            "private, max-age=60",
            "no-store, max-age=60",
            "no-cache, max-age=60",
            "max-age=60, private=\"Set-Cookie\"",
            "max-age=60, NO-cache=\"ETag, Cookie\"",
            "max-age=3,max-age=4",
            "max-age=+20",
            "max-age = 50",
            "max-age=\"30\"",
            "max-age=92233720368547758080",
            "s-maxage=30",
            "public",
            "max-age=0",
            "max-age=60, extension",
            "max-age=9,",
        ] {
            assert!(!rule(value).candidate(), "{value}");
        }
        for (key, value) in [
            ("Set-Cookie", "a=b"),
            ("Vary", "*"),
            ("Vary", "Range"),
            ("Vary", "Cookie"),
            ("Vary", "Accept, Origin"),
            ("Date", DATE),
            ("Content-Type", "text/css"),
            ("Pragma", "no-cache"),
            ("Cache-Control", "no-cache"),
            ("Cache-Control", "max-age=600"),
            ("Cache-Control", "private"),
            ("Cache-Control", "NO-STORE"),
            ("Age", "-1"),
            ("WWW-Authenticate", "Basic"),
            ("Clear-Site-Data", "\"cache\""),
            ("Trailer", "X-Private"),
        ] {
            let mut p = rule("max-age=60");
            p.observe(key, value);
            assert!(!p.candidate(), "{key} {value}");
        }
        let mut p = rule("max-age=60");
        p.observe("Age", "10");
        p.observe("Age", "20");
        assert!(!p.candidate());
    }
}
