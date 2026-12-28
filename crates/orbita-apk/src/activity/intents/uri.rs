//! Bounded URI string operations for Android code. These helpers operate only
//! on the caller's text. They do not resolve a URI or provide file access.
use super::*;
use crate::dex::UriPart;

pub(super) const LIMIT: usize = 2048;

pub(super) fn encode(text: &str) -> Result<String> {
    const HEX: &[u8] = b"0123456789ABCDEF";
    if text.len() > LIMIT {
        return Err(Error::Limit);
    }
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"_-.!~'()*".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
        if out.len() > LIMIT {
            return Err(Error::Limit);
        }
    }
    Ok(out)
}

pub(super) fn decode(text: &str, query_value: bool) -> Result<String> {
    if text.len() > LIMIT {
        return Err(Error::Limit);
    }
    let mut bytes = Vec::with_capacity(text.len());
    let mut input = text.bytes();
    let digit = |b: u8| char::from(b).to_digit(16).map(|v| v as u8).ok_or(Bad);
    while let Some(b) = input.next() {
        bytes.push(match b {
            b'%' => digit(input.next().ok_or(Bad)?)? * 16 + digit(input.next().ok_or(Bad)?)?,
            b'+' if query_value => b' ',
            _ => b,
        });
    }
    // Reject malformed UTF-8, control codes and bidi overrides before any
    // string reaches a widget. A partial escape never produces a prefix.
    let result = String::from_utf8(bytes).map_err(|_| Bad)?;
    if !result.is_empty() && !crate::xml::visible(&result, LIMIT) {
        return Err(Bad);
    }
    Ok(result)
}

fn host(authority: &str) -> &str {
    let address = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if let Some((name, port)) = address.rsplit_once(':')
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        return name;
    }
    address
}

pub(super) fn read(raw: &str, part: UriPart, encoded_key: Option<&str>) -> Result<Option<String>> {
    use UriPart::*;
    if raw.len() > LIMIT {
        return Err(Error::Limit);
    }
    let (before, fragment) = raw
        .split_once('#')
        .map_or((raw, None), |(p, v)| (p, Some(v)));
    let (scheme, body) = before
        .split_once(':')
        .filter(|(name, _)| {
            name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
        })
        .map_or((None, before), |(s, b)| (Some(s), b));
    let opaque = scheme.is_some() && !body.starts_with('/');
    let (location, query) = body
        .split_once('?')
        .map_or((body, None), |(p, q)| (p, Some(q)));
    let (authority, path) = match location.strip_prefix("//") {
        Some(link) => {
            let end = link.find(['/', '\\']).unwrap_or(link.len());
            (Some(&link[..end]), &link[end..])
        }
        None => (None, location),
    };
    let value = match part {
        Fragment => fragment,
        Specific => Some(body),
        Scheme => return Ok(scheme.map(String::from)),
        Parameter if opaque => return Err(Bad),
        _ if opaque => None,
        Authority => authority,
        Host => authority.map(host),
        EncodedPath => return Ok(Some(String::from(path))),
        Path => Some(path),
        LastSegment => path.rsplit('/').find(|s| !s.is_empty()),
        Query => query,
        Parameter => {
            let key = encoded_key.ok_or(Bad)?;
            query.and_then(|q| {
                q.split('&').find_map(|pair| {
                    let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (name == key).then_some(value)
                })
            })
        }
    };
    value.map(|v| decode(v, part == Parameter)).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use UriPart::*;

    #[test]
    fn query_decoding_preserves_path_plus_encoded_slashes_and_first_match() {
        let raw = "https://example.org:8443/a+b/%D1%8F%2Fx//?a=x+y%2B&a=second&flag#part";
        for (part, expected) in [
            (Scheme, "https"),
            (Authority, "example.org:8443"),
            (Host, "example.org"),
            (Path, "/a+b/я/x//"),
            (EncodedPath, "/a+b/%D1%8F%2Fx//"),
            (LastSegment, "я/x"),
            (Query, "a=x+y+&a=second&flag"),
            (Fragment, "part"),
            (
                Specific,
                "//example.org:8443/a+b/я/x//?a=x+y+&a=second&flag",
            ),
        ] {
            assert_eq!(read(raw, part, None).unwrap().as_deref(), Some(expected));
        }
        assert_eq!(
            read(raw, Parameter, Some("a")).unwrap().as_deref(),
            Some("x y+")
        );
        assert_eq!(
            read(raw, Parameter, Some("flag")).unwrap().as_deref(),
            Some("")
        );
        assert_eq!(read(raw, Parameter, Some("missing")), Ok(None));
        assert_eq!(
            read("//user@[::1]:8080", Host, None).unwrap().as_deref(),
            Some("[::1]")
        );
    }

    #[test]
    fn android_string_uris_are_ephemeral_and_cannot_be_used_as_grants() {
        use crate::Package;
        use Navigation::{DecodeUri, EncodeUri, ParseUri, ReadUri};
        let mut app = Package::inspect(include_bytes!("../../../tests/fetch/Fetch.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap();
        let mut b = Budget::new(&app.state).unwrap();
        let raw = Value::Platform("content://files/private%20file.apk?tag=%D0%94+1");
        let uri = app
            .state
            .navigate(&app.program, ParseUri, &[raw], &mut b)
            .unwrap()
            .unwrap();
        for (op, args, expected) in [
            (ReadUri(Authority), vec![uri], "files"),
            (ReadUri(LastSegment), vec![uri], "private file.apk"),
            (ReadUri(Parameter), vec![uri, Value::Platform("tag")], "Д 1"),
            (EncodeUri, vec![Value::Platform("Д 1")], "%D0%94%201"),
            (DecodeUri, vec![Value::Platform("a%2Fb+c")], "a/b+c"),
        ] {
            let value = app
                .state
                .navigate(&app.program, op, &args, &mut b)
                .unwrap()
                .unwrap();
            assert_eq!(
                value.string_ref(&app.program, &app.state).unwrap(),
                expected
            );
        }
        assert!(app.state.pending.is_none());
        assert!(!app.retains_archive());
        assert!(
            app.state
                .navigate(&app.program, ReadUri(Path), &[Value::ArchiveUri], &mut b)
                .is_err()
        );
        let mut fresh = Budget::new(&app.state).unwrap();
        assert!(
            app.state
                .navigate(&app.program, ReadUri(Host), &[uri], &mut fresh)
                .is_err()
        );
    }

    #[test]
    fn empty_absent_and_opaque_parts_are_distinct() {
        assert_eq!(read("mailto:foo@example.org", Path, None), Ok(None));
        assert!(read("mailto:foo@example.org", Parameter, Some("p")).is_err());
        assert_eq!(read("content://docs", Path, None), Ok(Some(String::new())));
        assert_eq!(read("content://docs///", LastSegment, None), Ok(None));
        assert_eq!(read("relative/path", Scheme, None), Ok(None));
        assert_eq!(
            read("relative/path?#", Query, None),
            Ok(Some(String::new()))
        );
        assert_eq!(
            read("relative/path?#", Fragment, None),
            Ok(Some(String::new()))
        );
        assert_eq!(read("relative/path", Query, None), Ok(None));
    }

    #[test]
    fn bounded_utf8_and_percent_codec_reject_partial_or_unsafe_components() {
        let literal = "Пример A+B/📦_-.!~'()*";
        let escaped = encode(literal).unwrap();
        assert!(escaped.ends_with("%20A%2BB%2F%F0%9F%93%A6_-.!~'()*"));
        assert_eq!(decode(&escaped, false).unwrap(), literal);
        for input in ["%", "%0", "%GF", "%FF", "%00", "%E2%80%AE"] {
            assert_eq!(decode(input, false), Err(Bad));
        }
        assert_eq!(encode(&"/".repeat(683)), Err(Error::Limit));
        assert_eq!(decode(&"x".repeat(LIMIT + 1), false), Err(Error::Limit));
    }
}
