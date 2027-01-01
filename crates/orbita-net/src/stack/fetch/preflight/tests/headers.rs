use super::*;

fn fields(extra: bool) -> orbita_web::FetchHeaders {
    let mut h = orbita_web::FetchHeaders::default();
    assert!(h.insert("accept", "application/json"));
    assert!(h.insert("accept-language", "fr-CA, fr;q=0.9"));
    if extra {
        assert!(h.insert("x-request-id", "request-marker"));
        assert!(h.insert("client-id", "test-client"));
        assert!(h.insert("x-api-version", "2"));
    }
    h
}

fn attempt_fields(post: bool, extra: bool, anonymous: bool) -> BrowserRequest<'static> {
    BrowserRequest::Fetch {
        document: OWNER,
        anonymous,
        headers: fields(extra),
        body: post.then(|| body("application/json")),
        range: (!post).then(|| orbita_web::ByteRange::parse("bytes=2-5").unwrap()),
    }
}

fn start() -> NetworkStack {
    let mut net = NetworkStack::new();
    net.set_fetch_clock(|| Some(1_800_000_000));
    net
}

fn pending(net: &mut NetworkStack) -> Job {
    let mut job = net.fetch.jobs.pop().unwrap();
    let Endpoint::Dns(lookup) = &mut job.endpoint else {
        panic!()
    };
    lookup.close(net);
    job
}

#[test]
fn only_names_cross_options_and_the_granted_values_are_sent_once() {
    for post in [false, true] {
        let mut net = start();
        let ticket = net
            .fetch_browser(TARGET, client(), attempt_fields(post, true, true), port())
            .unwrap();
        let mut job = pending(&mut net);
        let wire = core::str::from_utf8(&job.request).unwrap();
        let method = if post { "POST" } else { "GET" };
        let names = if post {
            "client-id,content-type,x-api-version,x-request-id"
        } else {
            "client-id,x-api-version,x-request-id"
        };
        assert!(wire.starts_with("OPTIONS /data HTTP/1.1\r\n"));
        assert!(wire.ends_with(&*format!(
            "Access-Control-Request-Method: {method}\r\nAccess-Control-Request-Headers: {names}\r\n\r\n")));
        for secret in [
            "body-marker",
            "request-marker",
            "test-client",
            "fr-CA",
            "en-US",
            "Range: bytes=",
            "application/json",
            "secret",
        ] {
            assert!(!wire.contains(secret));
            assert!(!format!("{:?}", job.scope).contains(secret));
        }
        assert!(job.request.post.is_none());
        let allow = "Access-Control-Allow-Headers:  X-Request-Id, Content-TYPE,Extra, client-id,X-API-Version\r\n";
        let response = format!("HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}{allow}\r\n");
        assert!(job.decoder.feed(response.as_bytes(), false).unwrap());
        net.submit_preflighted(job).unwrap();
        let mut job = pending(&mut net);
        assert_eq!(job.ticket, ticket);
        let wire = core::str::from_utf8(&job.request).unwrap();
        assert!(wire.starts_with(&*format!("{method} /data HTTP/1.1\r\n")));
        for line in [
            "x-request-id: request-marker",
            "x-api-version: 2",
            "client-id: test-client",
            "Accept: application/json",
            "Accept-Language: fr",
            "Origin: https://read.example.org",
        ] {
            assert!(wire.contains(&*format!("\r\n{line}\r\n")));
            let name = line.split_once(':').unwrap().0.to_ascii_lowercase();
            assert_eq!(
                wire.to_ascii_lowercase()
                    .matches(&*format!("\r\n{name}:"))
                    .count(),
                1
            );
        }
        for secret in [
            "fr-CA",
            "en-US",
            "Cookie",
            "Authorization",
            "Referer",
            "secret",
            "Access-Control-",
        ] {
            assert!(!wire.contains(secret));
        }
        if post {
            assert!(wire.ends_with("\r\n\r\nbody-marker"));
        } else {
            assert!(wire.contains("\r\nRange: bytes=2-5\r\n"));
            assert!(wire.ends_with("\r\n\r\n"));
        }
        let ok = format!("HTTP/1.1 200 OK\r\n{ALLOW}Content-Length: 2\r\n\r\nok");
        assert!(job.decoder.feed(ok.as_bytes(), false).unwrap());
        assert_eq!(job.decoder.body, b"ok");
    }
}

fn with_token(document: &'static str, anonymous: bool, post: bool) -> BrowserRequest<'static> {
    let mut headers = fields(false);
    assert!(headers.insert("authorization", "Bearer page-value"));
    BrowserRequest::Fetch {
        document,
        anonymous,
        headers,
        body: post.then(|| body("application/json")),
        range: None,
    }
}

#[test]
fn page_ids_need_https_and_an_individual_grant_without_ambient_state() {
    for key in ["device-id", "x-device-id", "client-session-id"] {
        let mut net = start();
        let request = |document: &'static str, anonymous| {
            let mut headers = fields(false);
            assert!(headers.insert(key, "page-id_01.2"));
            BrowserRequest::Fetch {
                document,
                anonymous,
                headers,
                body: None,
                range: None,
            }
        };
        let clear = "http://read.example.org/data";
        for (target, document) in [(clear, clear), (TARGET, clear), (clear, TARGET)] {
            assert!(
                net.fetch_browser(target, client(), request(document, target != document), port())
                    .is_err()
            );
        }
        assert!(net.fetch.jobs.is_empty() && net.fetch.udp.is_empty());
        for grant in ["*", key] {
            net.fetch_browser(TARGET, client(), request(OWNER, true), port()).unwrap();
            let mut job = pending(&mut net);
            let options = core::str::from_utf8(&job.request).unwrap();
            assert!(options.starts_with("OPTIONS ") && options.contains(key));
            assert!(!options.contains("page-id") && !format!("{:?}", job.scope).contains("page-id"));
            let response = format!(
                "HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}Access-Control-Allow-Headers: {grant}\r\n\r\n"
            );
            if grant == "*" {
                assert!(job.decoder.feed(response.as_bytes(), true).is_err());
                assert_eq!(net.submit_preflighted(job).unwrap_err(), scope::DENIED);
                assert!(net.fetch.jobs.is_empty());
                continue;
            }
            assert!(job.decoder.feed(response.as_bytes(), false).unwrap());
            net.submit_preflighted(job).unwrap();
            let sent = pending(&mut net);
            let wire = core::str::from_utf8(&sent.request).unwrap();
            assert_eq!(wire.matches(&format!("\r\n{key}: page-id_01.2\r\n")).count(), 1);
            assert!(!wire.contains("Cookie") && !wire.contains("Referer"));
            let dest = Address::parse(TARGET).unwrap();
            assert!(!sent.scope.allows_redirect(&dest, &dest));
        }
        net.fetch_browser(TARGET, client(), attempt_fields(false, false, true), port()).unwrap();
        let next = pending(&mut net);
        assert!(!core::str::from_utf8(&next.request).unwrap().contains("page-id"));
    }
}

#[test]
fn a_script_token_requires_explicit_named_cors_approval_for_each_fetch() {
    let mut net = start();
    for post in [false, true] {
        for grant in [
            "*",
            "*,content-type",
            "Authorization-Extra,content-type",
            "X-Authorization,*",
        ] {
            net.fetch_browser(TARGET, client(), with_token(OWNER, true, post), port())
                .unwrap();
            let mut job = pending(&mut net);
            let options = core::str::from_utf8(&job.request).unwrap();
            assert!(options.starts_with("OPTIONS /data HTTP/1.1\r\n"));
            assert!(options.contains("Access-Control-Request-Headers: authorization"));
            assert!(!options.contains("page-value") && !options.contains("body-marker"));
            assert!(!format!("{:?}", job.scope).contains("page-value"));
            let response = format!(
                "HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}Access-Control-Allow-Headers: {grant}\r\n\r\n"
            );
            assert!(job.decoder.feed(response.as_bytes(), true).is_err());
            assert_eq!(net.submit_preflighted(job).unwrap_err(), scope::DENIED);
            assert!(net.fetch.jobs.is_empty());
        }
        let ticket = net
            .fetch_browser(TARGET, client(), with_token(OWNER, true, post), port())
            .unwrap();
        let mut job = pending(&mut net);
        let grant = format!(
            "HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}Access-Control-Allow-Headers: *,AuThOrIzAtIoN\r\n\r\n"
        );
        assert!(job.decoder.feed(grant.as_bytes(), false).unwrap());
        net.submit_preflighted(job).unwrap();
        let mut sent = pending(&mut net);
        assert_eq!(ticket, sent.ticket);
        let wire = core::str::from_utf8(&sent.request).unwrap();
        assert!(wire.starts_with(if post { "POST " } else { "GET " }));
        assert_eq!(
            wire.matches("\r\nauthorization: Bearer page-value\r\n")
                .count(),
            1
        );
        assert!(!wire.contains("Cookie") && !wire.contains("Referer"));
        assert!(!format!("{:?}", sent.scope).contains("page-value"));
        let dest = Address::parse(TARGET).unwrap();
        assert!(!sent.scope.allows_redirect(&dest, &dest));
        assert!(
            sent.decoder
                .feed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", true)
                .is_err()
        );
        assert!(sent.decoder.body.is_empty());
    }
}

#[test]
fn a_same_origin_token_is_for_one_secure_request_without_ambient_state() {
    let mut net = start();
    let clear = "http://read.example.org/data";
    assert!(
        net.fetch_browser(clear, client(), with_token(clear, false, false), port())
            .is_err()
    );
    assert!(
        net.fetch_browser(TARGET, client(), with_token(clear, true, false), port())
            .is_err()
    );
    assert!(
        net.fetch_browser(TARGET, client(), with_token(OWNER, false, false), port())
            .is_err()
    );
    assert!(net.fetch.jobs.is_empty() && net.fetch.udp.is_empty());
    net.fetch_browser(TARGET, client(), with_token(TARGET, false, false), port())
        .unwrap();
    let first = pending(&mut net);
    let text = core::str::from_utf8(&first.request).unwrap();
    assert!(text.starts_with("GET ") && text.contains("\r\nauthorization: Bearer page-value\r\n"));
    let dest = Address::parse(TARGET).unwrap();
    assert!(!first.scope.allows_redirect(&dest, &dest));
    net.fetch_browser(TARGET, client(), BrowserRequest::Resource(TARGET), port())
        .unwrap();
    let second = pending(&mut net);
    let text = core::str::from_utf8(&second.request).unwrap();
    assert!(!text.contains("page-value") && !text.to_ascii_lowercase().contains("authorization"));
}

#[test]
fn a_partial_grant_never_dispatches_a_secret_or_reuses_another_ticket() {
    let mut net = start();
    for (method, granted) in [
        ("POST", "client-id,content-type,x-api-version"),
        ("POST", "client-id,x-api-version,x-request-id"),
        (
            "POST",
            "client-id,content-type,x-api-version,x-request-id-extra",
        ),
        ("POST", "client-id,content-type,x-api-version,x-request-id,"),
        (
            "POST",
            "client-id,content-type,x-api-version,x-request-id\r\nAccess-Control-Allow-Headers: *",
        ),
        ("GET", "*"),
        ("post", "*"),
    ] {
        net.fetch_browser(TARGET, client(), attempt_fields(true, true, true), port())
            .unwrap();
        let mut job = pending(&mut net);
        let response = format!(
            "HTTP/1.1 103 Hints\r\n{ALLOW}{METHOD}Access-Control-Allow-Headers: *\r\n\r\n\
            HTTP/1.1 204 No Content\r\n{ALLOW}Access-Control-Allow-Methods: {method}\r\nAccess-Control-Allow-Headers: {granted}\r\n\r\n"
        );
        assert!(job.decoder.feed(response.as_bytes(), true).is_err());
        assert_eq!(net.submit_preflighted(job).unwrap_err(), scope::DENIED);
        assert!(net.fetch.jobs.is_empty());
    }
    net.fetch_browser(TARGET, client(), attempt_fields(false, true, true), port())
        .unwrap();
    let mut job = pending(&mut net);
    let response = format!(
        "HTTP/1.1 204 No Content\r\n{ALLOW}{METHOD}Access-Control-Allow-Headers: *\r\n\r\n"
    );
    assert!(job.decoder.feed(response.as_bytes(), false).unwrap());
    net.submit_preflighted(job).unwrap();
    let mut get = pending(&mut net);
    assert!(
        get.decoder
            .feed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", true)
            .is_err()
    );
    assert!(get.decoder.body.is_empty());
    let ticket = net
        .fetch_browser(TARGET, client(), attempt_fields(false, true, true), port())
        .unwrap();
    assert!(net.fetch.jobs[0].request.starts_with(b"OPTIONS "));
    net.fetch_cancel(ticket);
    assert!(net.fetch.jobs.is_empty());
}

#[test]
fn safelisted_preferences_use_normal_get_and_no_ambient_state() {
    let mut net = start();
    net.fetch_browser(TARGET, client(), attempt_fields(false, false, true), port())
        .unwrap();
    let job = pending(&mut net);
    let wire = core::str::from_utf8(&job.request).unwrap();
    assert!(wire.starts_with("GET /data HTTP/1.1\r\n"));
    assert!(wire.contains("\r\nAccept-Language: fr\r\n"));
    assert!(wire.contains("\r\nAccept: application/json\r\n"));
    assert!(!wire.contains("fr-CA"));
    assert!(job.scope.group().is_none());

    net.fetch_browser(OWNER, client(), attempt_fields(true, true, false), port())
        .unwrap();
    let job = pending(&mut net);
    let wire = core::str::from_utf8(&job.request).unwrap();
    assert!(wire.starts_with("POST "));
    assert!(wire.contains("\r\nAccept-Language: fr-CA, fr;q=0.9\r\n"));
    assert!(!wire.contains("en-US"));
    assert!(
        !job.scope
            .allows_redirect(&job.url, &job.url.resolve("/next").unwrap())
    );
}

#[test]
fn method_range_identity_and_destination_checked_before_dns() {
    let mut net = start();
    for (target, request) in [
        (TARGET, attempt_fields(true, true, false)),
        (OWNER, attempt_fields(false, true, true)),
        (
            "http://other.example.net/",
            attempt_fields(true, true, true),
        ),
        ("https://127.0.0.1/", attempt_fields(false, true, true)),
        (
            TARGET,
            BrowserRequest::Fetch {
                document: OWNER,
                anonymous: true,
                headers: fields(true),
                body: Some(body("application/json")),
                range: Some(orbita_web::ByteRange::parse("bytes=1-").unwrap()),
            },
        ),
        (
            TARGET,
            BrowserRequest::Fetch {
                document: OWNER,
                anonymous: true,
                headers: Default::default(),
                body: None,
                range: None,
            },
        ),
    ] {
        assert!(
            net.fetch_browser(target, client(), request, port())
                .is_err()
        );
    }
    assert!(
        net.fetch_browser(
            TARGET,
            BrowserClient::default(),
            attempt_fields(true, true, true),
            port()
        )
        .is_err()
    );
    net.isolated_link = true;
    assert!(
        net.fetch_browser(TARGET, client(), attempt_fields(true, true, true), port())
            .is_err()
    );
    assert!(net.fetch.jobs.is_empty() && net.fetch.udp.is_empty());
}
