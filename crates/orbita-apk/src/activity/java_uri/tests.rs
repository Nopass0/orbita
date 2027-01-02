use super::*;
use crate::Package;
use Component::*;
use JavaUriOp::*;
use Value::{Int, Platform as Literal};

fn fixture() -> Activity {
    Package::inspect(include_bytes!("../../../tests/extract/Extract.apk").to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

#[test]
fn components_preserve_server_spelling_escapes_and_utf8_without_form_decoding() {
    let mut activity = fixture();
    let s = &mut activity.state;
    let p = &activity.program;
    let mut b = Budget::new(s).unwrap();
    let uri = b.java_uris.allocate().unwrap();
    let input = "HTTPS://u:%40@M.YouTube.com:443/a%2Fb?foo=%F0%9F%98%80+%26#%23";
    assert_eq!(
        s.java_uri_call(p, Init, &[uri, Literal(input)], &mut b),
        Ok(None)
    );
    for (part, decoded, expected) in [
        (Scheme, false, "HTTPS"),
        (Authority, false, "u:%40@M.YouTube.com:443"),
        (UserInfo, true, "u:@"),
        (Host, false, "M.YouTube.com"),
        (Path, false, "/a%2Fb"),
        (Path, true, "/a/b"),
        (Query, false, "foo=%F0%9F%98%80+%26"),
        (Query, true, "foo=😀+&"),
        (Fragment, true, "#"),
        (Full, false, input),
    ] {
        let value = s
            .java_uri_call(p, Text(part, decoded), &[uri], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(value.string_ref(p, s).unwrap(), expected);
    }
    for (op, output) in [
        (IsAbsolute, Int(1)),
        (IsOpaque, Int(0)),
        (Port, Int(443)),
        (ParseServer, uri),
    ] {
        assert_eq!(s.java_uri_call(p, op, &[uri], &mut b), Ok(Some(output)));
    }
}

#[test]
fn opaque_relative_and_registry_authorities_distinguish_null_from_empty() {
    let mail = Uri::parse("mailto:abc@example.com?x=#").unwrap();
    assert!(mail.opaque() && mail.absolute());
    assert_eq!(mail.raw(SchemeSpecific), Some("abc@example.com?x="));
    assert_eq!(mail.raw(Fragment), Some(""));
    for part in [Host, Path, Query, Authority] {
        assert_eq!(mail.raw(part), None);
    }
    let relative = Uri::parse("?#").unwrap();
    assert!(!relative.opaque() && !relative.absolute());
    for part in [Path, Query, Fragment] {
        assert_eq!(relative.raw(part), Some(""));
    }
    for source in [
        "//music.youtube.com%40x",
        "//a@b@c",
        "//foo_bar",
        "//имя.рф",
        "//a:2147483648",
        "//-host",
        "//foo.1",
        "//999.1.1.1",
    ] {
        let registry = Uri::parse(source).unwrap();
        assert_eq!(registry.raw(Authority), Some(&source[2..]));
        assert!(!registry.server());
        assert_eq!(registry.port(), -1);
        for part in [Host, UserInfo] {
            assert_eq!(registry.raw(part), None);
        }
    }
    let redirected = Uri::parse("https://youtube.com@other.example/").unwrap();
    assert_eq!(redirected.raw(Host), Some("other.example"));
    let path = Uri::parse("file:///path?#").unwrap();
    assert!(path.server() && path.raw(Host).is_none());
    assert_eq!(path.raw(Path), Some("/path"));
}

#[test]
fn percent_decoding_and_ipv6_scopes_match_public_java_semantics() {
    let raw = "https://[fe80::1%25eth0]:65536/a%2fb?[%41]%42";
    let value = Uri::parse(raw).unwrap();
    assert_eq!(value.raw(Host), Some("[fe80::1%25eth0]"));
    assert_eq!(value.port(), 65536);
    assert_eq!(parser::decode(value.raw(Query).unwrap(), Query), "[A]B");
    assert_eq!(
        parser::decode(value.raw(SchemeSpecific).unwrap(), SchemeSpecific),
        "//[fe80::1%25eth0]:65536/a/b?[%41]B"
    );
    assert_eq!(parser::decode("%ed%a0%80%41%ff", Fragment), "�A�");
    assert_eq!(parser::decode("%e2%82", Query), "�");
    assert_eq!(parser::decode("%252F+%00%2F", Query), "%2F+\0/");
    for source in [
        "//[::ffff:192.000.002.001]",
        "//[::]",
        "//[1:2:3:4:5:6:7:8]",
        "//[fe80::2%eth0]",
        "//001.02.003.4",
        "//example.org.",
    ] {
        let value = Uri::parse(source).unwrap();
        assert_eq!(value.raw(Host), Some(&source[2..]));
    }
}

#[test]
fn invalid_input_is_the_only_checked_constructor_exception() {
    let mut activity = fixture();
    let s = &mut activity.state;
    let p = &activity.program;
    let mut b = Budget::new(s).unwrap();
    for bad in [
        "x:",
        "x:#1",
        "1x:a",
        ":abc",
        "//",
        "https://",
        "x:p#x#f",
        "x\u{a0}y",
        "/a[b]",
        "a\\b",
        "a?b=%",
        "x#%0",
        "x#%fg",
        "//[::1%]",
        "//[::1%a-b]",
        "//[12:34]",
        "//[::1]:999999999999",
        "//[::ffff:999.1.2.3]",
        "//a\nw",
    ] {
        let handle = b.java_uris.allocate().unwrap();
        assert_eq!(
            s.java_uri_call(p, Init, &[handle, Literal(bad)], &mut b),
            Err(Failure::Syntax),
            "{bad}"
        );
        assert_eq!(
            s.java_uri_call(p, Port, &[handle], &mut b),
            Err(Failure::Runtime(Bad))
        );
        assert_eq!(
            s.java_uri_call(p, Init, &[handle, Literal("abc")], &mut b),
            Err(Failure::Runtime(Bad))
        );
    }
    assert_eq!(
        s.java_uri_call(p, Create, &[Literal("%")], &mut b),
        Err(Failure::Runtime(Bad))
    );
    let registered = s
        .java_uri_call(p, Create, &[Literal("//bad_host")], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.java_uri_call(p, ParseServer, &[registered], &mut b),
        Err(Failure::Syntax)
    );
    assert_eq!(
        s.java_uri_call(p, Text(Host, false), &[registered], &mut b),
        Ok(Some(Int(0)))
    );
    assert_eq!(
        s.java_uri_call(p, Text(Path, false), &[registered], &mut b),
        Ok(Some(Value::Empty))
    );
}

#[test]
fn handles_are_typed_bounded_and_event_local() {
    let mut activity = fixture();
    let p = &activity.program;
    let s = &mut activity.state;
    let mut b = Budget::new(s).unwrap();
    let uri = b.java_uris.allocate().unwrap();
    for wrong in [Int(0), Value::Uri(0), Value::JavaUri(200), uri] {
        assert_eq!(
            s.java_uri_call(p, Port, &[wrong], &mut b),
            Err(Failure::Runtime(Bad))
        );
    }
    assert_eq!(
        s.java_uri_call(p, Init, &[Value::Uri(0), Literal("a")], &mut b),
        Err(Failure::Runtime(Bad))
    );
    s.java_uri_call(p, Init, &[uri, Literal("docs")], &mut b)
        .unwrap();
    assert_eq!(
        s.java_uri_call(p, Init, &[uri, Literal("x")], &mut b),
        Err(Failure::Runtime(Bad))
    );
    let mut next = Budget::new(s).unwrap();
    assert_eq!(
        s.java_uri_call(p, Port, &[uri], &mut next),
        Err(Failure::Runtime(Bad))
    );
    for _ in 1..HANDLES {
        b.java_uris.allocate().unwrap();
    }
    assert_eq!(b.java_uris.allocate(), Err(Error::Budget));
    b.text_bytes = 3;
    assert_eq!(
        s.java_uri_call(p, Text(Full, false), &[uri], &mut b),
        Err(Failure::Runtime(Error::Budget))
    );
    let long = "x".repeat(parser::MAX_BYTES + 1);
    let too_long = s.keep_text(&long, &mut next.live).unwrap();
    assert_eq!(
        s.java_uri_call(p, Create, &[too_long], &mut next),
        Err(Failure::Runtime(Error::Budget))
    );
    assert!(Uri::parse(&long[..parser::MAX_BYTES]).is_ok());
    assert!(Uri::parse(&long).is_err());
}

#[test]
fn resolution_preserves_empty_query_delimiters_and_identity() {
    let mut activity = fixture();
    let s = &mut activity.state;
    let p = &activity.program;
    let mut b = Budget::new(s).unwrap();
    let base = s
        .java_uri_call(p, Create, &[Literal("https://X.example/a/b/c?q#f")], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.java_uri_call(p, Normalize, &[base], &mut b),
        Ok(Some(base))
    );
    assert_eq!(
        s.java_uri_call(p, ResolveText, &[base, Literal("#f")], &mut b),
        Ok(Some(base))
    );
    for (reference, expected) in [
        ("../x?q=%23", "https://X.example/a/x?q=%23"),
        ("%2E/%2E%2E", "https://X.example/a/b/%2E/%2E%2E"),
        ("?", "https://X.example/a/b/?"),
        ("#g", "https://X.example/a/b/c?q#g"),
        ("//other.example/z", "https://other.example/z"),
        ("/a/../b", "https://X.example/a/../b"),
        ("mailto:me@example.com", "mailto:me@example.com"),
    ] {
        let value = s
            .java_uri_call(p, ResolveText, &[base, Literal(reference)], &mut b)
            .unwrap()
            .unwrap();
        let output = s
            .java_uri_call(p, Text(Full, false), &[value], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(output.string_ref(p, s).unwrap(), expected);
    }
    assert_eq!(
        s.java_uri_call(p, ResolveText, &[base, Literal("%XX")], &mut b),
        Err(Failure::Runtime(Bad))
    );
    let link = s
        .java_uri_call(p, Create, &[Literal("https://X.example/a/b/c/x:y")], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.java_uri_call(p, Resolve, &[base, link], &mut b),
        Ok(Some(link))
    );
    let relative = s
        .java_uri_call(p, Relativize, &[base, link], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.java_uri_call(p, Text(Scheme, false), &[relative], &mut b),
        Ok(Some(Int(0)))
    );
    let path = s
        .java_uri_call(p, Text(Path, false), &[relative], &mut b)
        .unwrap()
        .unwrap();
    assert_eq!(path.string_ref(p, s).unwrap(), "x:y");
}

#[test]
fn normalized_paths_keep_raw_ports_and_bounded_output() {
    use paths::Selection;
    for (input, expected) in [
        ("x/../a:b", "./a:b"),
        ("/a/b/../..", "/"),
        ("/a/../../..", "/../.."),
        ("file:///a/../z", "file:/z"),
        ("../../a/..", "../../"),
        ("https://x:00080/a//b/./%2E", "https://x:80/a/b/%2E"),
    ] {
        let uri = Uri::parse(input).unwrap();
        let Selection::New(value) = uri.normalize().unwrap() else {
            panic!("{input}")
        };
        assert_eq!(value.raw(Full), Some(expected));
        assert_eq!(value.raw(Authority), uri.raw(Authority));
        assert!(matches!(value.normalize(), Some(Selection::Base)));
    }
    let base = Uri::parse(&("x".repeat(6000) + "/z")).unwrap();
    let long = Uri::parse(&"y".repeat(3000)).unwrap();
    assert!(base.resolve(&long).is_none());
}

#[test]
fn uri_equality_order_and_java_hash_preserve_utf16_and_escape_case() {
    let mut activity = fixture();
    let s = &mut activity.state;
    let p = &activity.program;
    let mut b = Budget::new(s).unwrap();
    let mut values = Vec::new();
    for (text, hash) in [
        ("https://EXAMPLE.org:0443/%2f?x=%2a#ф", -1733941295),
        ("HTTPS://example.ORG:443/%2F?x=%2A#ф", -1733941295),
        ("https://example.org:443/%2f?x=%29#ф", 1528364249),
        ("mailto:😀%25", 1356077939),
        ("https://u%20@a:0/", -224459817),
        ("https://host:2147483647", 1113786400),
        ("//bad_host/", 2139096307),
        ("//[::1]", 85823690),
    ] {
        let uri = s
            .java_uri_call(p, Create, &[Literal(text)], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(
            s.java_uri_call(p, Hash, &[uri], &mut b),
            Ok(Some(Int(hash)))
        );
        values.push(uri);
    }
    let (a, b_uri, c) = (values[0], values[1], values[2]);
    assert_ne!(a, b_uri);
    for (op, other, expected) in [
        (Equals, b_uri, 1),
        (Equals, c, 0),
        (Equals, Int(0), 0),
        (Equals, Literal("no"), 0),
        (Compare, b_uri, 0),
        (Compare, c, 40),
    ] {
        assert_eq!(
            s.java_uri_call(p, op, &[a, other], &mut b),
            Ok(Some(Int(expected)))
        );
    }
    for (op, other) in [
        (Compare, Int(0)),
        (Compare, Literal("x")),
        (Equals, Int(1)),
        (Equals, Value::JavaUri(64)),
    ] {
        assert_eq!(
            s.java_uri_call(p, op, &[a, other], &mut b),
            Err(Failure::Runtime(Bad))
        );
    }
    assert_eq!(
        Uri::parse("😀")
            .unwrap()
            .compare(&Uri::parse("😁").unwrap()),
        -1
    );
}
