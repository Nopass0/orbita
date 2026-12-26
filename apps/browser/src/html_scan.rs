//! Cheap byte-level rejection for tags that need fuller policy or script
//! inspection. A hit only starts the existing HTML tokenizer, never an action.
use memchr::{memchr2_iter, memchr3_iter};

/// Preserve the existing ASCII case-insensitive "http-equiv" prerequisite.
/// Partial and malformed tags still go through HTML tokenization on a hit.
pub(crate) fn might_have_policy(input: &str) -> bool {
    let bytes = input.as_bytes();
    memchr2_iter(b'h', b'H', bytes).any(|i| {
        bytes[i..]
            .get(..10)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"http-equiv"))
    })
}

/// Script, input, select, textarea, template or a possible event attribute.
/// Keep this conservative. Syntax, inert contexts and policy are checked
/// separately by the normal parser.
pub(crate) fn might_have_scripts(input: &str) -> bool {
    let bytes = input.as_bytes();
    memchr3_iter(b'<', b'o', b'O', bytes).any(|i| {
        if bytes[i] == b'<' {
            let Some(key) = bytes[i + 1..].get(..2) else {
                return false;
            };
            matches!(
                (key[0].to_ascii_lowercase(), key[1].to_ascii_lowercase()),
                (b's', b'c' | b'e') | (b'i', b'n') | (b't', b'e')
            )
        } else {
            i > 0
                && bytes[i - 1].is_ascii_whitespace()
                && matches!(bytes.get(i + 1), Some(b'n' | b'N'))
        }
    })
}

/// In-memory input for html5gum. Four delimiters cover comments, quoted
/// attributes and ordinary text. Find the first of them with bounded
/// searches and keep exactly the same chunk and position boundaries.
pub(crate) struct Input<'a>(&'a [u8]);

pub(crate) fn reader(text: &str) -> Input<'_> {
    Input(text.as_bytes())
}

fn until(bytes: &[u8], delimiters: &[u8]) -> usize {
    use memchr::{memchr, memchr2, memchr3};
    match delimiters {
        [a] => memchr(*a, bytes),
        [a, b] => memchr2(*a, *b, bytes),
        [a, b, c] => memchr3(*a, *b, *c, bytes),
        [a, b, c, d] => {
            // A full scan for the first three bytes before checking the
            // fourth could rescan the input quadratically on CR-heavy pages.
            let mut consumed = 0;
            for part in bytes.chunks(256) {
                let end = memchr3(*a, *b, *c, part).unwrap_or(part.len());
                if let Some(first) = memchr(*d, &part[..end]) {
                    return consumed + first;
                }
                if end != part.len() {
                    return consumed + end;
                }
                consumed += part.len();
            }
            None
        }
        _ => bytes.iter().position(|b| delimiters.contains(b)),
    }
    .unwrap_or(bytes.len())
}

impl html5gum::Reader for Input<'_> {
    type Error = std::convert::Infallible;

    fn read_byte(&mut self) -> Result<Option<u8>, Self::Error> {
        Ok(self.0.split_first().map(|(&value, rest)| {
            self.0 = rest;
            value
        }))
    }

    fn try_read_string(
        &mut self,
        expected: &[u8],
        case_sensitive: bool,
    ) -> Result<bool, Self::Error> {
        let Some(prefix) = self.0.get(..expected.len()) else {
            return Ok(false);
        };
        let matches = if case_sensitive {
            prefix == expected
        } else {
            prefix.eq_ignore_ascii_case(expected)
        };
        if matches {
            self.0 = &self.0[expected.len()..];
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn read_until<'a>(
        &'a mut self,
        delimiters: &[u8],
        _: &'a mut [u8; 4],
    ) -> Result<Option<&'a [u8]>, Self::Error> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let length = until(self.0, delimiters).max(1);
        let (chunk, rest) = self.0.split_at(length);
        self.0 = rest;
        Ok(Some(chunk))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use html5gum::{Reader, Tokenizer};

    fn original_script_hint(input: &str) -> bool {
        input.as_bytes().windows(3).any(|w| {
            w.eq_ignore_ascii_case(b"<sc")
                || w.eq_ignore_ascii_case(b"<in")
                || w.eq_ignore_ascii_case(b"<se")
                || w.eq_ignore_ascii_case(b"<te")
                || (w[0].is_ascii_whitespace() && w[1..].eq_ignore_ascii_case(b"on"))
        })
    }

    #[test]
    fn script_hints_match_the_full_window_search_at_boundaries() {
        let alphabet = b"<SCisTtEesIfNcOnon0 \n\r\t\x0c\x0b";
        for &a in alphabet {
            for &b in alphabet {
                for &c in alphabet {
                    let triplet = [a, b, c];
                    let word = std::str::from_utf8(&triplet).unwrap();
                    assert_eq!(
                        might_have_scripts(word),
                        original_script_hint(word),
                        "{word:?}"
                    );
                }
            }
        }
        for n in [0, 1, 15, 16, 31, 63, 255, 256, 1023, 8191] {
            let prefix = "я".repeat(n);
            for suffix in [
                "",
                "<",
                "<S",
                "<ScRiPt>",
                " oninput",
                "&#9;on",
                "<input",
                "<template",
                "o",
                "ÖN",
            ] {
                let value = format!("{prefix}{suffix}");
                assert_eq!(might_have_scripts(&value), original_script_hint(&value));
            }
        }
    }

    #[test]
    fn policy_hints_match_the_full_window_search_including_all_ascii_cases() {
        for mask in 0..1024 {
            let mut word = *b"http-equiv";
            for (bit, ch) in word.iter_mut().enumerate() {
                if mask & (1 << bit) != 0 {
                    ch.make_ascii_uppercase();
                }
            }
            let attr = std::str::from_utf8(&word).unwrap();
            let candidate = format!("Привет<meta {attr}=Content-Security-Policy>");
            assert!(might_have_policy(&candidate));
            assert!(!might_have_policy(&attr[..attr.len() - 1]));
        }
        for text in [
            "h",
            "hm",
            "HHTTP-eq",
            "httP-EQUiv",
            "H-HhHh",
            "🍁Http-equivEND",
            "Http—equiv",
        ] {
            assert_eq!(
                might_have_policy(text),
                text.as_bytes()
                    .windows(10)
                    .any(|s| s.eq_ignore_ascii_case(b"http-equiv"))
            );
        }
    }

    #[test]
    fn every_scan_returns_the_first_delimiter_including_cr_at_block_edges() {
        for n in [0, 1, 15, 16, 255, 256, 257, 511, 512, 513, 4097] {
            for delimiters in [&b""[..], b"!", b"<&", b"\0<&", b"<-\0\r", b"\t\n\r\0>"] {
                let mut data = vec![b'x'; n];
                assert_eq!(until(&data, delimiters), n);
                for &delimiter in delimiters {
                    data.push(delimiter);
                    data.push(delimiters[0]);
                    assert_eq!(until(&data, delimiters), n);
                    data.truncate(n);
                }
            }
        }
    }

    #[test]
    fn token_stream_matches_the_default_reader_on_mixed_and_malformed_markup() {
        let long = format!(
            "<!--{}--><meta name='Я' content=\"{}\">",
            "z".repeat(128 * 1024),
            "x\r\n".repeat(2048)
        );
        for value in [
            long.as_str(),
            "",
            "<!DoCtYpE html>\r\n<a href=x>Ж&amp;文</a>",
            "<!-- <!-- inner --!>\0<script>x<y</script>",
            "<noscript><a href='<'></a></noscript>",
            "<style>a>b{color:red}</style><link rel='stylesheet' href='пример.css'>",
            "<meta http-equiv=Content-Security-Policy content=\"script-src 'none'\">",
            "<textarea>\n&amp;</textarea><img src=x onerror=x>",
            "<!-- unterminated",
        ] {
            let original = Tokenizer::new(value)
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let actual = Tokenizer::new(reader(value))
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(actual, original);
        }
        let mut source = reader("DoCtyPe!");
        assert!(!source.try_read_string(b"doctype", true).unwrap());
        assert!(source.try_read_string(b"doctype", false).unwrap());
        assert_eq!(source.read_byte().unwrap(), Some(b'!'));
        assert_eq!(source.read_byte().unwrap(), None);
    }
}
