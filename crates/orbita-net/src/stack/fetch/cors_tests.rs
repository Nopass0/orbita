use super::*;
use orbita_web::CorsOrigin;

const OWNER: &str = "https://read.example.org/private?token=page";
const CDN: &str = "https://static.example.net/site.css";

fn origin() -> CorsOrigin {
    CorsOrigin::between(
        &Address::parse(OWNER).unwrap(),
        &Address::parse(CDN).unwrap(),
    )
    .unwrap()
}

#[test]
fn final_cors_denials_report_a_fixed_reason_before_any_body_byte() {
    use orbita_web::network::{CORS_DUPLICATE, CORS_MISMATCH, CORS_MISSING};
    let hint = "HTTP/1.1 103 Hints\r\nAccess-Control-Allow-Origin: *\r\n\r\n";
    for (fields, reason) in [
        ("", CORS_MISSING),
        (
            "Access-Control-Allow-Origin: https://private.example\r\n",
            CORS_MISMATCH,
        ),
        ("Access-Control-Allow-Origin: null\r\n", CORS_MISMATCH),
        (
            "Access-Control-Allow-Origin: *\r\nACCESS-Control-ALLOW-Origin: *\r\n",
            CORS_DUPLICATE,
        ),
        (
            "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Origin: null\r\n",
            CORS_DUPLICATE,
        ),
    ] {
        for status in ["200 OK", "302 Found", "403 Forbidden"] {
            let response =
                format!("{hint}HTTP/1.1 {status}\r\n{fields}Content-Length: 7\r\n\r\nprivate");
            for chunk in [1, 13, response.len()] {
                let mut decoder = Decoder::with_origin(Some(origin()));
                let result = response
                    .as_bytes()
                    .chunks(chunk)
                    .try_for_each(|part| decoder.feed(part, false).map(|_| ()));
                assert_eq!(result, Err(reason), "{status} chunk {chunk}");
                assert!(decoder.body.is_empty());
                assert!(!reason.contains("private"));
            }
        }
    }
}

#[test]
fn cors_headers_require_explicit_final_permission_before_body() {
    for permission in ["*", "\thttps://read.example.org "] {
        let mut decoder = Decoder::with_origin(Some(origin()));
        let response = format!(
            "HTTP/1.1 103 Early Hints\r\nAccess-Control-Allow-Origin: null\r\n\r\nHTTP/1.1 200 OK\r\naccess-control-Allow-Origin: {permission}\r\nContent-Length: 3\r\n\r\ncss"
        );
        for byte in response.bytes() {
            decoder.feed(&[byte], false).unwrap();
        }
        assert_eq!(decoder.body, b"css");
    }
    for permission in [
        "",
        "Access-Control-Allow-Origin: null\r\n",
        "Access-Control-Allow-Origin: https://read.example.org/\r\n",
        "Access-Control-Allow-Origin: https://read.example.org,*\r\n",
        "Access-Control-Allow-Origin: *\r\nACCESS-CONTROL-ALLOW-ORIGIN: *\r\n",
        "Access-Control-Allow-Origin: *\r\nContent-Type: text/css\r\nContent-Type: text/javascript\r\n",
        "Access-Control-Allow-Origin: \u{a0}*\r\n",
    ] {
        let mut decoder = Decoder::with_origin(Some(origin()));
        let response = format!(
            "HTTP/1.1 103 Early Hints\r\nAccess-Control-Allow-Origin: *\r\n\r\nHTTP/1.1 200 OK\r\n{permission}Content-Length: 3\r\n\r\ncss"
        );
        assert!(
            decoder.feed(response.as_bytes(), true).is_err(),
            "{permission}"
        );
        assert!(decoder.body.is_empty());
    }
    let mut ordinary = Decoder::default();
    assert!(
        ordinary
            .feed(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", true)
            .unwrap()
    );
}

#[test]
fn cors_get_has_no_authority_and_redirects_stay_with_first_resource_origin() {
    let address = Address::parse(CDN).unwrap();
    let request = Wire::anonymous(&address, &origin());
    let text = core::str::from_utf8(&request).unwrap();
    assert!(text.starts_with("GET /site.css HTTP/1.1\r\nHost: static.example.net\r\n"));
    assert!(text.ends_with("\r\nOrigin: https://read.example.org\r\n\r\n"));
    for denied in [
        "private",
        "token=",
        "Cookie",
        "Authorization",
        "Referer",
        "Content-Length",
    ] {
        assert!(!text.contains(denied));
    }
    assert!(request.post.is_none());
    let scope = Scope::Anonymous(origin());
    for (path, allowed) in [
        ("/style.css", true),
        (OWNER, false),
        ("https://cdn.example.net/", false),
        ("https://static.example.net:8080/", false),
        ("https://127.0.0.1/", false),
    ] {
        assert_eq!(
            scope.allows_redirect(&address, &address.resolve(path).unwrap()),
            allowed
        );
    }
    let mut decoder = Decoder::with_origin(Some(origin()));
    assert!(
        decoder
            .feed(
                b"HTTP/1.1 302 Found\r\nLocation: /another\r\nContent-Length: 0\r\n\r\n",
                true
            )
            .is_err()
    );
}

#[test]
fn cors_forbids_special_addresses_directly_connected_networks_and_isolated_links() {
    let mut net = NetworkStack::new();
    let scope = Scope::Anonymous(origin());
    for ip in [
        [0, 1, 1, 2],
        [10, 0, 2, 2],
        [100, 64, 0, 1],
        [100, 127, 255, 255],
        [127, 4, 3, 2],
        [168, 63, 129, 16],
        [169, 254, 169, 254],
        [172, 31, 0, 1],
        [192, 0, 0, 8],
        [192, 0, 2, 10],
        [192, 88, 99, 1],
        [192, 168, 0, 1],
        [198, 18, 12, 99],
        [198, 19, 255, 254],
        [198, 51, 100, 17],
        [203, 0, 113, 1],
        [224, 1, 1, 2],
        [255, 255, 255, 255],
    ] {
        assert!(scope.destination(&net, Ipv4Address(ip)).is_err(), "{ip:?}");
    }
    let mut nic = super::super::NetworkInterface::loopback();
    nic.address = Ipv4Address([8, 8, 8, 1]);
    nic.gateway = Some(Ipv4Address([8, 8, 4, 4]));
    nic.prefix = 24;
    net.add_interface(nic);
    assert!(scope.destination(&net, Ipv4Address([8, 8, 8, 8])).is_err());
    assert!(scope.destination(&net, Ipv4Address([8, 8, 4, 4])).is_err());
    assert!(scope.destination(&net, Ipv4Address([1, 1, 1, 1])).is_ok());
    net.isolated_link = true;
    assert!(scope.destination(&net, Ipv4Address([1, 1, 1, 1])).is_err());
    assert_eq!(net.fetch_anonymous(CDN, OWNER, None), Err(scope::DENIED));
    assert!(net.fetch.jobs.is_empty());
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn cors_dns_answer_is_checked_before_a_tcp_socket_exists() {
    let mut net = NetworkStack::new();
    net.set_fetch_clock(|| Some(1_800_000_000));
    let host = Address::parse(CDN).unwrap();
    let dns = net.udp_bind(Ipv4Address::LOCALHOST, 5300).unwrap();
    let server = Some((Ipv4Address::LOCALHOST, 5300));
    for invalid in [
        "http://static.example.net/x",
        "https://localhost/x",
        "https://127.0.0.1/x",
        OWNER,
    ] {
        assert_eq!(
            net.fetch_anonymous(invalid, OWNER, server),
            Err(scope::DENIED)
        );
    }
    assert!(net.fetch.udp.is_empty());
    for ip in [[127, 0, 0, 1], [10, 0, 2, 2], [169, 254, 169, 254]] {
        let ticket = net.fetch_anonymous(CDN, OWNER, server).unwrap();
        net.tcp_pump();
        let mut query = [0; 512];
        let (_, source, port) = net.udp_recv(dns, &mut query).unwrap();
        let mut reply = query[..12 + host.host().len() + 6].to_vec();
        reply[2..4].copy_from_slice(&[0x81, 0x80]);
        reply[6..8].copy_from_slice(&[0, 1]);
        reply[10..12].fill(0);
        reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 10, 0, 4]);
        reply.extend_from_slice(&ip);
        assert!(net.udp_send_to(dns, source, port, &reply));
        net.tcp_pump();
        assert_eq!(net.fetch_poll(ticket).unwrap_err(), scope::DENIED);
        assert!(net.fetch.tcp.is_empty());
        assert!(net.fetch.jobs.is_empty());
        assert!(!net.udp[1].open);
    }
}

#[test]
fn range_cors_filters_only_exposed_metadata_and_keeps_wire_anonymous() {
    let range = orbita_web::ByteRange::parse("bytes=4-9").unwrap();
    let wire = Wire::range(&Address::parse(CDN).unwrap(), range, Some(&origin()));
    let request = core::str::from_utf8(&wire).unwrap();
    assert!(request.starts_with("GET /site.css HTTP/1.1\r\n"));
    assert!(request.contains("\r\nOrigin: https://read.example.org\r\n"));
    assert!(request.contains("\r\nRange: bytes=4-9\r\n"));
    assert!(
        !request.contains("token")
            && !request.contains("Cookie")
            && !request.contains("Authorization")
    );
    for (expose, visible) in [
        ("", false),
        ("Access-Control-Expose-Headers: Etag\r\n", false),
        (
            "Access-Control-Expose-Headers: Etag, Content-Range\r\n",
            true,
        ),
        ("Access-Control-Expose-Headers: cOntent-RangE\r\n", true),
        ("Access-Control-Expose-Headers: *\r\n", true),
        ("Access-Control-Expose-Headers: *, bad key\r\n", false),
    ] {
        let mut decoder = Decoder::with_origin(Some(origin()));
        decoder.range = Some(range);
        let data = format!(
            "HTTP/1.1 103 Early Hints\r\nAccess-Control-Expose-Headers: *\r\n\r\nHTTP/1.1 206 Partial\r\nAccess-Control-Allow-Origin: *\r\n{expose}Content-Range: bytes 4-9/10\r\nContent-Length: 6\r\n\r\nabcdef"
        );
        assert_eq!(decoder.feed(data.as_bytes(), true), Ok(true));
        assert_eq!(decoder.content_range.is_some(), visible, "{expose}");
        assert_eq!(decoder.body, b"abcdef");
    }
    let mut decoder = Decoder::with_origin(Some(origin()));
    decoder.range = Some(range);
    let no_permission = b"HTTP/1.1 206 Partial\r\nAccess-Control-Expose-Headers: *\r\nContent-Range: bytes 4-9/10\r\nContent-Length: 6\r\n\r\nabcdef";
    assert!(decoder.feed(no_permission, true).is_err());
    assert!(decoder.body.is_empty());
}

#[test]
fn ipv6_anonymous_resources_follow_interface_restrictions_including_mapped_ipv4() {
    use core::net::IpAddr;
    let mut net = NetworkStack::new();
    let scope = Scope::Anonymous(origin());
    let mut manual = super::super::NetworkInterface::loopback();
    manual.ipv6_global=Some(("2606:4700:1::4".parse().unwrap(),64));
    manual.ipv6_router=Some("2606:4700:2::1".parse().unwrap());
    manual.ipv6_dns.push("2606:4700:3::1".parse().unwrap());
    net.interfaces.push(manual);
    for address in [
        "::","::1","fe80::1","fc00::1","fec0::2","ff02::1","2001:db8::1",
        "::ffff:127.0.0.1","::ffff:192.168.1.1","2002::","3fff:1::42",
        "2606:4700:1::a","2606:4700:2::1","2606:4700:3::1",
    ] {
        assert!(scope.destination_ip(&net,address.parse::<IpAddr>().unwrap()).is_err(),"{address}");
    }
    let public="2606:4700:4::1".parse::<IpAddr>().unwrap();
    assert!(scope.destination_ip(&net,public).is_ok());
    net.isolated_link=true;
    assert!(scope.destination_ip(&net,public).is_err());
}
