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
