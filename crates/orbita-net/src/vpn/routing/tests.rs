use super::*;

#[test]
fn suffixes_require_dns_labels_and_respect_more_specific_choices() {
    let rules =
        Rules::parse("direct .RU\ndirect .su\nvpn .work.ru\ndirect mirror.work.ru.\nvpn mail.su")
            .unwrap();
    for name in ["news.ru", "RU", "n.su.", "mirror.work.ru", "MAIL0.su"] {
        assert_eq!(rules.for_host(name), Some(Path::Direct), "{name}");
    }
    for name in ["work.ru", "MAIL.SU.", "api.work.RU", "deep.mirror.work.ru"] {
        assert_eq!(rules.for_host(name), Some(Path::Tunnel), "{name}");
    }
    for name in [
        "su.net",
        "ru.evil.test",
        "notru",
        "foo..ru",
        "a.ru..",
        "secret@site.ru",
        "https://a.ru",
        "ü.ru",
        "client.ru:443",
        "127.0.0.1",
    ] {
        assert_eq!(rules.for_host(name), None, "{name}");
    }
}

#[test]
fn idna_and_canonical_roundtrip() {
    let original = Rules::parse(
        "# profile\n  direct *.рф # IDN\nvpn почта.рф\ndirect 192.168.0.0/16\nvpn 192.168.1.12",
    )
    .unwrap();
    let page = Address::parse("https://пример.рф/page").unwrap();
    let mail = Address::parse("https://почта.рф/").unwrap();
    assert_eq!(original.for_host(page.host()), Some(Path::Direct));
    assert_eq!(original.for_host(mail.host()), Some(Path::Tunnel));
    assert_eq!(original.len(), 4);
    assert_eq!(
        Rules::parse(&original.lines().join("\n")).unwrap(),
        original
    );
    assert_eq!(
        Rules::parse("direct .рф\nvpn .xn--p1ai"),
        Err(Error::Duplicate)
    );
}

#[test]
fn most_specific_network_overrides_and_ambiguous_rules_fail() {
    let rules = Rules::parse("vpn 198.51.100.4\ndirect 198.51.100.0/24").unwrap();
    assert_eq!(
        rules.for_ip(Ipv4Address([198, 51, 100, 3])),
        Some(Path::Direct)
    );
    assert_eq!(
        rules.for_ip(Ipv4Address([198, 51, 100, 4])),
        Some(Path::Tunnel)
    );
    assert_eq!(rules.for_ip(Ipv4Address([198, 51, 101, 4])), None);
    for bad in [
        "direct",
        "direct 127.0.0.1",
        "direct 192.0.2.3/24",
        "direct 0.0.0.0/0",
        "direct 1.2.3.4/33",
        "direct 300.2.3.4",
        "direct example.com:443",
        "vpn https://a.org",
        "direct .",
        "direct ..su",
        "direct *.su -v",
        "direct a.su\nvpn A.SU.",
        "direct .su\nvpn *.SU",
        "direct *",
        "direct *.0.0.1",
        "direct user@server.test",
        "direct a.ru\0",
        "direct 192.0.2.1\nvpn 192.0.2.1/32",
        "direct .раy\u{202e}pal",
    ] {
        assert!(Rules::parse(bad).is_err(), "{bad}");
    }
    let many = (0..97)
        .map(|n| format!("direct host{n}.test\n"))
        .collect::<String>();
    assert_eq!(Rules::parse(&many), Err(Error::TooLarge));
    assert_eq!(
        Rules::parse(&" ".repeat(MAX_RULE_BYTES + 1)),
        Err(Error::TooLarge)
    );
    assert!(Rules::parse("\n # empty  \n").unwrap().is_empty());
}
