mod headers;

use super::super::*;
use super::Permit;
use orbita_web::CorsOrigin;

const OWNER: &str = "https://read.example.org/private?key=secret";
const TARGET: &str = "https://media.example.net/data";
const ALLOW: &str = "Access-Control-Allow-Origin: https://read.example.org\r\n";
const METHOD: &str = "Access-Control-Allow-Methods: OPTIONS, POST, GET\r\n";
const HEADERS: &str = "Access-Control-Allow-Headers: accept, Content-Type\r\n";

fn origin() -> CorsOrigin {
    CorsOrigin::between(
        &Address::parse(OWNER).unwrap(),
        &Address::parse(TARGET).unwrap(),
    )
    .unwrap()
}

fn body(mime: &str) -> Post {
    Post::new(mime, "body-marker".into()).unwrap()
}

fn options(mime: &str) -> Decoder {
    let mut d = Decoder::with_origin(Some(origin()));
    d.preflight = Some(Permit::new(&body(mime).into()));
    d
}

#[test]
fn preflight_considers_only_a_declared_content_type_for_octets() {
    for (mime, sent, expected) in [
        (None, "", true),
        (Some("application/octet-stream"), "", false),
        (Some("application/octet-stream"), HEADERS, true),
        (Some("application/x-protobuf"), "", false),
        (Some("application/protobuf"), HEADERS, true),
    ] {
        let mut check = Decoder::with_origin(Some(origin()));
        let post = Post::from_bytes(mime, b"\x80\xff\0".to_vec()).unwrap();
        check.preflight = Some(Permit::new(&post.into()));
        let response = format!("HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}{sent}\r\n");
        let result = check.feed(response.as_bytes(), false);
        assert_eq!(result.is_ok() && check.approved_fetch(), expected);
        if !expected {
            assert!(!check.approved_fetch());
        }
    }
}

#[test]
fn preflight_grant_requires_a_complete_final_response_for_method_and_content_type() {
    let mut check = options("application/json");
    let response = format!(
        "HTTP/1.1 103 Hints\r\nAccess-Control-Allow-Origin: null\r\n\r\n\
         HTTP/1.1 200 OK\r\n{ALLOW}{METHOD}{HEADERS}Content-Length: 3\r\n\r\nok"
    );
    for byte in response.bytes() {
        assert!(!check.feed(&[byte], false).unwrap());
        assert!(!check.approved_fetch());
    }
    assert!(check.feed(b"!", false).unwrap());
    assert!(check.approved_fetch());
    for mime in ["text/plain", "application/x-www-form-urlencoded"] {
        let mut check = options(mime);
        let response = format!("HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}\r\n");
        assert!(check.feed(response.as_bytes(), false).unwrap());
        assert!(check.approved_fetch());
    }
    let mut regular = Decoder::with_origin(Some(origin()));
    let response = format!("HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}{HEADERS}\r\n");
    assert!(regular.feed(response.as_bytes(), false).unwrap());
    assert!(!regular.approved_fetch());
}

#[test]
fn hints_redirects_ambiguous_and_malformed_permissions_never_grant_a_post() {
    for (status, permission) in [
        (403, format!("{ALLOW}{METHOD}{HEADERS}")),
        (307, format!("{ALLOW}{METHOD}{HEADERS}Location: /other\r\n")),
        (204, format!("{METHOD}{HEADERS}")),
        (204, format!("{ALLOW}{METHOD}{HEADERS}Content-Length: 1\r\n")),
        (
            204,
            format!("{ALLOW}{METHOD}{HEADERS}Transfer-Encoding: chunked\r\n"),
        ),
        (204, format!("{ALLOW}{ALLOW}{METHOD}{HEADERS}")),
        (204, format!("{ALLOW}{METHOD}{METHOD}{HEADERS}")),
        (204, format!("{ALLOW}{METHOD}{HEADERS}{HEADERS}")),
        (204, format!("{ALLOW}{METHOD}")),
        (204, format!("{ALLOW}{HEADERS}")),
        (
            204,
            format!("{ALLOW}{METHOD}Access-Control-Allow-Headers: x-content-type\r\n"),
        ),
        (
            204,
            format!("{ALLOW}{METHOD}Access-Control-Allow-Headers: content-type,\r\n"),
        ),
        (
            204,
            format!("{ALLOW}{HEADERS}Access-Control-Allow-Methods: post\r\n"),
        ),
        (
            204,
            format!("{ALLOW}{HEADERS}Access-Control-Allow-Methods: POSTX\r\n"),
        ),
        (
            204,
            format!("{ALLOW}{HEADERS}Access-Control-Allow-Methods: *\r\n"),
        ),
        (
            204,
            format!("{ALLOW}{HEADERS}Access-Control-Allow-Methods: GET POST\r\n"),
        ),
    ] {
        let response = format!(
            "HTTP/1.1 103 Hints\r\n{ALLOW}{METHOD}{HEADERS}\r\n\
             HTTP/1.1 {status} Test\r\n{permission}\r\n"
        );
        let mut d = options("application/json");
        assert!(d.feed(response.as_bytes(), true).is_err(), "{response}");
        assert!(!d.approved_fetch());
        assert!(d.body.is_empty());
    }
}

fn client() -> BrowserClient {
    let mut c = BrowserClient::default().with_region("US");
    c.document = 5;
    c.english = true;
    c.allow_hints = true;
    c
}

fn port() -> Option<(Ipv4Address, u16)> {
    Some((Ipv4Address::LOCALHOST, 5300))
}

fn attempt(mime: &str) -> BrowserRequest<'static> {
    BrowserRequest::AnonymousPost(OWNER, body(mime))
}

#[test]
fn foreign_submit_needs_a_live_external_https_document_and_disallows_redirects() {
    let mut net = NetworkStack::new();
    net.set_fetch_clock(|| Some(1_800_000_000));
    let mut stale = client();
    stale.document = 0;
    assert_eq!(
        net.fetch_browser(TARGET, stale, attempt("text/plain"), port()),
        Err(scope::DENIED)
    );
    for url in [
        OWNER,
        "http://files.example.org/",
        "https://media.example.net:8443/",
        "https://127.0.0.1/",
        "https://files.internal/",
        "https://metadata.google.internal/",
    ] {
        assert_eq!(
            net.fetch_browser(url, client(), attempt("text/plain"), port()),
            Err(scope::DENIED)
        );
    }
    let address = Address::parse(TARGET).unwrap();
    for s in [
        Scope::Preflight(origin(), body("text/plain").into()),
        Scope::Script {
            origin: Some(origin()),
            headers: Default::default(),
            range: None,
            granted: true,
        },
    ] {
        assert!(s.group().is_none());
        for url in [
            "/same",
            OWNER,
            "http://127.0.0.1/",
            "https://169.254.169.254/",
        ] {
            assert!(!s.allows_redirect(&address, &address.resolve(url).unwrap()));
        }
        for ip in [[127, 0, 0, 1], [10, 0, 2, 2], [169, 254, 169, 254]] {
            assert!(s.destination(&net, Ipv4Address(ip)).is_err());
        }
    }
    net.isolated_link = true;
    assert_eq!(
        net.fetch_browser(TARGET, client(), attempt("text/plain"), port()),
        Err(scope::DENIED)
    );
    assert!(net.fetch.jobs.is_empty() && net.fetch.udp.is_empty());
}

#[test]
fn preflight_ticket_is_single_use_and_rechecks_origin_and_permission_after_options() {
    for mime in ["text/plain", "application/json"] {
        let mut net = NetworkStack::new();
        net.set_fetch_clock(|| Some(1_800_000_000));
        let ticket = net
            .fetch_browser(TARGET, client(), attempt(mime), port())
            .unwrap();
        let mut job = net.fetch.jobs.pop().unwrap();
        // This fixture supplies trusted response bytes to the decoder.
        // Native DNS checks and TLS are exercised separately.
        let Endpoint::Dns(lookup) = &mut job.endpoint else {
            panic!()
        };
        lookup.close(&mut net);
        let text = core::str::from_utf8(&job.request).unwrap();
        assert!(text.starts_with("OPTIONS /data HTTP/1.1\r\nHost: media.example.net\r\n"));
        assert!(text.contains("\r\nAccess-Control-Request-Method: POST\r\n"));
        assert_eq!(
            text.contains("\r\nAccess-Control-Request-Headers: content-type\r\n"),
            mime == "application/json"
        );
        assert_eq!(
            text.matches("\r\nOrigin: https://read.example.org\r\n")
                .count(),
            1
        );
        for hidden in [
            "secret",
            "body-marker",
            "Authorization",
            "Cookie",
            "Content-Length",
            "en-US",
        ] {
            assert!(!text.contains(hidden), "{hidden}");
        }
        assert!(job.request.post.is_none());
        let grant = format!("HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}{HEADERS}\r\n");
        assert!(job.decoder.feed(grant.as_bytes(), false).unwrap());
        assert!(matches!(
            net.submit_preflighted(job),
            Ok(FetchProgress::Receiving {
                received: 0,
                total: None
            })
        ));
        let final_request = &mut net.fetch.jobs[0];
        assert_eq!(final_request.ticket, ticket);
        assert_eq!(final_request.url.as_str(), TARGET);
        assert!(matches!(final_request.endpoint, Endpoint::Dns(_)));
        let request = core::str::from_utf8(&final_request.request).unwrap();
        assert!(request.starts_with("POST /data HTTP/1.1\r\nHost: media.example.net\r\n"));
        assert_eq!(request.matches("\r\nOrigin:").count(), 1);
        assert!(request.contains("\r\nOrigin: https://read.example.org\r\n"));
        assert!(request.ends_with("\r\n\r\nbody-marker"));
        for hidden in [
            "secret",
            "Cookie",
            "Authorization",
            "Referer",
            "Access-Control",
            "en-US",
        ] {
            assert!(!request.contains(hidden), "{hidden}");
        }
        assert!(
            final_request
                .decoder
                .feed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", true)
                .is_err()
        );
        assert!(final_request.decoder.body.is_empty());
        net.fetch_cancel(ticket);
        assert!(net.fetch.jobs.is_empty());
    }
}

#[test]
fn cancellation_or_incomplete_permission_discards_the_unsent_body() {
    let mut net = NetworkStack::new();
    net.set_fetch_clock(|| Some(1_800_000_000));
    let ticket = net
        .fetch_browser(TARGET, client(), attempt("application/json"), port())
        .unwrap();
    net.fetch_cancel(ticket);
    assert!(net.fetch.jobs.is_empty());
    assert!(net.fetch_poll(ticket).is_err());
    let ticket = net
        .fetch_browser(TARGET, client(), attempt("application/json"), port())
        .unwrap();
    let mut job = net.fetch.jobs.pop().unwrap();
    let Endpoint::Dns(lookup) = &mut job.endpoint else {
        panic!()
    };
    lookup.close(&mut net);
    let response = format!("HTTP/1.1 200 OK\r\n{ALLOW}{METHOD}{HEADERS}Content-Length: 2\r\n\r\nx");
    assert!(!job.decoder.feed(response.as_bytes(), false).unwrap());
    assert_eq!(net.submit_preflighted(job).unwrap_err(), scope::DENIED);
    assert!(net.fetch.jobs.is_empty() && net.fetch_poll(ticket).is_err());
}
