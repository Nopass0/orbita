use super::*;
use alloc::vec;
use base64ct::{Base64, Base64Unpadded, Base64Url, Base64UrlUnpadded, Encoding};

const ID: &str = "00112233-4455-4677-aabb-ccddeeff0123";
const H: &str = "hy2://user%3Aabc%23xyz+%40@example.com/?sni=auth.example.com#One";

fn vless(params: &str) -> String {
    format!("vless://{ID}@192.0.2.1:9443?{params}")
}

#[test]
fn verified_tcp_tls_and_h3_with_separate_names_and_public_labels() {
    let v=Proxy::parse(&vless("type=tcp&alpn=h2%2Chttp%2F1.1&security=tls&encryption=none&sni=Пример.рф#%D0%94%D0%BE%D0%BC")).unwrap();
    assert_eq!(
        v.description(),
        &Description {
            label: "Дом".into(),
            protocol: Protocol::VlessTls,
            server: "192.0.2.1".into(),
            port: 9443,
            certificate: "xn--e1afmkfd.xn--p1ai".into(),
        }
    );
    assert_eq!(v.protocols(), [b"h2".to_vec(), b"http/1.1".to_vec()]);
    let Credentials::Vless(actual) = &v.key else {
        panic!()
    };
    assert_eq!(
        **actual,
        [
            0, 17, 34, 51, 68, 85, 70, 119, 170, 187, 204, 221, 238, 255, 1, 35
        ]
    );
    assert!(!format!("{v:?}").contains(ID));
    let h = Proxy::parse(H).unwrap();
    assert_eq!(h.description().protocol, Protocol::Hysteria2);
    assert_eq!(h.description().port, 443);
    assert_eq!(h.protocols(), [b"h3".to_vec()]);
    assert_eq!(h.description().certificate, "auth.example.com");
    let Credentials::Hysteria(identity) = &h.key else {
        panic!()
    };
    assert_eq!(&identity[..], b"user:abc#xyz+@");
    assert!(!format!("{h:?}").contains("xyz"));
    let h = Proxy::parse("hysteria2://app@[2001:db8::8]:444?sni=vpn.example&insecure=0").unwrap();
    assert_eq!(h.description().server, "2001:db8::8");
}

#[test]
fn no_silent_transport_or_certificate_downgrade() {
    for arg in [
        "",
        "type=tcp",
        "security=none",
        "security=tls&insecure=1",
        "security=tls&allowInsecure=true",
        "security=tls&skip-cert-verify=on",
    ] {
        assert_eq!(
            Proxy::parse(&vless(arg)).unwrap_err(),
            Invalid::Verification
        );
    }
    for arg in [
        "type=ws",
        "flow=unhandled",
        "encryption=unknown",
        "alpn=h3",
        "q=1",
        "headerType=http",
    ] {
        assert_eq!(
            Proxy::parse(&vless(&format!("security=tls&{arg}"))).unwrap_err(),
            Invalid::Unsupported
        );
    }
    for arg in [
        "sni=a&serverName=b",
        "TYPE=tcp&type=tcp",
        "security=tls",
        "alpn=h2,h2",
    ] {
        assert_eq!(
            Proxy::parse(&vless(&format!("security=tls&{arg}"))).unwrap_err(),
            Invalid::Duplicate
        );
    }
    for link in [
        "hy2://secret@example.org?insecure=1",
        "hy2://secret@example.org?security=none",
        "hy2://secret@example.org?alpn=http/1.1",
        "hy2://secret@example.org?allowInsecure=true",
    ] {
        assert!(Proxy::parse(link).is_err());
    }
}

#[test]
fn reject_malformed_or_ambiguous_links() {
    for bad in [
        "vless://abc@x:443?security=tls",
        "vless://00000000000000000000000000000000@server:443?security=tls",
        "hy2://@x",
        "hy2://p@x:0",
        "hy2://p@x:+5",
        "hy2://p@x:65536",
        "hy2://p@x/y",
        "hy2://p%0D@x",
        "hy2://p@x@else",
        "hy2://p@x#%E2%80%AE",
        "hy2://abcd@x#bad%",
        "hy2://p@x?sni=foo%2Fbar",
        "hy2://a@0.0.0.0",
        "hy2://a@[::]",
        "hy2://a@127.1",
        "hy2://a@0x7f000001",
        "hy2://p@[example.com]",
        "hy2://test@x\nhy2://oops@y",
        "http://domain/path",
    ] {
        assert!(Proxy::parse(bad).is_err());
    }
    assert_eq!(
        Proxy::parse(&"a".repeat(MAX_LINK + 1)).unwrap_err(),
        Invalid::Size
    );
}

#[test]
fn subscription_source_has_no_public_token_and_requires_https() {
    let source = Source::parse("HTTPS://Example.ORG:8443/my-secret?token=password").unwrap();
    assert_eq!(source.host(), "example.org");
    assert_eq!(
        source.location.as_str(),
        "https://example.org:8443/my-secret?token=password"
    );
    let diagnostic = format!("{source:?}");
    assert!(!diagnostic.contains("password") && !diagnostic.contains("my-secret"));
    for item in [
        "http://example.org/",
        "https://name:token@example.org",
        "https://example.org#x",
        "https://example.org/\nsecret",
        "https://example.org\\@some.org/",
        "https://example.org/path x",
        "file:///tmp/file",
        "https://example.org:0/",
    ] {
        assert!(Source::parse(item).is_err());
    }
}

#[test]
fn bounded_plain_and_folded_encoded_batches_are_data_only() {
    let v = vless("type=raw&security=tls");
    let input = format!(
        "\u{feff}# nothing\r\n{v}#Home\r\n{H}\nhttps://example.org/next\n{v}#Duplicate\nhy2://a@example.org?insecure=1\n{H}\n"
    );
    fn check(data: &[u8]) {
        let b = Batch::parse(data).unwrap();
        assert_eq!((b.profiles.len(), b.duplicates, b.rejected), (2, 2, 2));
        assert_eq!(b.profiles[0].description().label, "Home");
        assert_eq!(b.profiles[1].description().label, "One");
        assert!(!format!("{b:?}").contains(ID));
    }
    check(input.as_bytes());
    fn coded<E: Encoding>(data: &[u8]) -> String {
        let mut out = vec![0; E::encoded_len(data)];
        let code = E::encode(data, &mut out).unwrap();
        format!("{}\r\n{}\n", &code[..29], &code[29..])
    }
    for encoded in [
        coded::<Base64>(input.as_bytes()),
        coded::<Base64Url>(input.as_bytes()),
        coded::<Base64Unpadded>(input.as_bytes()),
        coded::<Base64UrlUnpadded>(input.as_bytes()),
    ] {
        check(encoded.as_bytes());
    }
    assert_eq!(
        Batch::parse(&vec![0; MAX_SUBSCRIPTION + 1]).unwrap_err(),
        Invalid::Size
    );
    let line = format!("{H}\n");
    assert_eq!(
        Batch::parse(line.repeat(MAX_PROFILES + 1).as_bytes()).unwrap_err(),
        Invalid::Size
    );
    for item in [
        "",
        "invalid!",
        "AA==",
        "https://example.com/only",
        "hy2://a@x?insecure=1",
    ] {
        assert!(Batch::parse(item.as_bytes()).is_err());
    }
}
