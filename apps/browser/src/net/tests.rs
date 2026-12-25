use super::*;
use std::{net::TcpListener, thread};

#[test]
fn localhost_names_reach_only_loopback_and_retain_the_document_authority() {
    for host in ["localhost", "localHost.", "page.tools.LOCALHOST."] {
        assert!(localhost(host));
        assert_eq!(address(host).unwrap().scheme(), "http");
    }
    for host in ["notlocalhost", "localhost.tools", "localhost.evil.test"] {
        assert!(!localhost(host));
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = "page.tools.localhost";
    assert!(matches!(
        connect(host, port, Instant::now(), true, false),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied
    ));
    let stream = connect(host, port, Instant::now(), false, false).unwrap();
    assert_eq!(
        stream.socket.peer_addr().unwrap(),
        listener.local_addr().unwrap()
    );
    let url = address(&format!("{host}:{port}/")).unwrap();
    assert_eq!(url.host_str(), Some(host));
}

#[test]
fn url_resolution_and_http_framing_are_strict() {
    let base = address("example.org/articles/page?x=1#id").unwrap();
    assert_eq!(base.as_str(), "https://example.org/articles/page?x=1#id");
    assert_eq!(
        link(&base, "../a b").unwrap().as_str(),
        "https://example.org/a%20b"
    );
    assert_eq!(address("localhost:8080").unwrap().scheme(), "http");
    assert_eq!(
        address("мой запрос")
            .unwrap()
            .query_pairs()
            .next()
            .unwrap()
            .1,
        "мой запрос"
    );
    for value in [
        "file:///etc",
        "javascript:alert(1)",
        "orbita:history",
        "https://a:b@foo.com",
    ] {
        assert!(link(&base, value).is_none());
        assert!(address(value).is_none());
    }
    for sample in [
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\nab",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\nab",
        "HTTP/1.1 200 OK\r\nContent-Length: 9999999999\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nabc",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabXY0\r\n\r\n",
    ] {
        let mut source = sample.as_bytes();
        assert!(
            headers(&mut source)
                .and_then(|h| read_body(&mut source, &h))
                .is_err()
        );
    }
}

#[test]
fn tls_requires_trusted_chain_and_matching_server_name() {
    use rustls::{ServerConfig, ServerConnection, pki_types::PrivatePkcs8KeyDer};
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let key = PrivatePkcs8KeyDer::from(signing_key.serialize_der());
    let mut roots = RootCertStore::empty();
    roots.add(cert.der().clone()).unwrap();
    let server = ServerConfig::builder_with_provider(rustls_rustcrypto::provider().into())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key.into())
        .unwrap();
    let server = Arc::new(server);
    let thread = thread::spawn(move || {
        for _ in 0..3 {
            let (conn, _) = socket.accept().unwrap();
            let tls = ServerConnection::new(server.clone()).unwrap();
            let mut stream = StreamOwned::new(tls, conn);
            let mut line = String::new();
            if BufReader::new(&mut stream).read_line(&mut line).is_ok()
                && line.starts_with("GET / ")
            {
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nsecure")
                    .unwrap();
                stream.flush().unwrap();
            }
        }
    });
    let url = address(&format!("https://localhost:{port}/")).unwrap();
    assert!(fetch(url.clone()).is_err());
    let bad_name = address(&format!("https://127.0.0.1:{port}")).unwrap();
    assert!(fetch_with(bad_name, None, || tls(roots.clone())).is_err());
    assert_eq!(
        fetch_with(url, None, || tls(roots.clone())).unwrap().body,
        b"secure"
    );
    thread.join().unwrap();
}

fn get(stream: &mut BufReader<TcpStream>, path: &str) {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        assert!(stream.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        lines.push(line);
    }
    assert_eq!(lines[0], format!("GET {path} HTTP/1.1\r\n"));
    assert!(
        lines
            .iter()
            .any(|s| s == "Accept-Encoding: gzip, deflate, br\r\n")
    );
}

#[test]
fn keep_alive_supports_length_chunks_and_clean_close() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let page = Url::parse(&format!("http://{}/", socket.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        let mut conn = BufReader::new(socket.accept().unwrap().0);
        conn.get_ref()
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        get(&mut conn, "/");
        conn.get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .unwrap();
        get(&mut conn, "/sheet");
        conn.get_mut().write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\ncss\r\n0\r\nX-Trailer: 1\r\n\r\n").unwrap();
        get(&mut conn, "/app");
        conn.get_mut()
            .write_all(
                b"HTTP/1.1 200 OK\r\nConnection: keep-alive, Close\r\nContent-Length: 2\r\n\r\njs",
            )
            .unwrap();
        let mut end = [0];
        assert_eq!(conn.read(&mut end).unwrap(), 0);
    });
    let mut client = Client::default();
    let main = client.fetch(page.clone()).unwrap();
    assert!(!main.meta.reused);
    let sheet = client
        .resource(&page, page.join("/sheet").unwrap())
        .unwrap();
    assert_eq!(sheet.body, b"css");
    assert!(sheet.meta.reused);
    let script = client.resource(&page, page.join("/app").unwrap()).unwrap();
    assert_eq!(script.body, b"js");
    assert!(script.meta.reused);
    server.join().unwrap();
}

#[test]
fn static_files_observe_their_budget_and_reuse_a_fully_framed_socket_after_decode_limit() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let page = Url::parse(&format!("http://{}/", socket.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        let mut conn = BufReader::new(socket.accept().unwrap().0);
        conn.get_ref()
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        get(&mut conn, "/compressed");
        let encoded = b"\x8b\x05\x80hello Orbita\x03";
        write!(
            conn.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Encoding: br\r\n\r\n",
            encoded.len()
        )
        .unwrap();
        conn.get_mut().write_all(encoded).unwrap();
        get(&mut conn, "/sheet");
        let data = vec![b' '; MAX_BODY + 85];
        write!(
            conn.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        )
        .unwrap();
        conn.get_mut().write_all(&data).unwrap();
    });
    let mut client = Client::default();
    let denied = client
        .static_file(&page, page.join("compressed").unwrap(), 8)
        .unwrap_err();
    assert_eq!(denied.kind(), io::ErrorKind::InvalidData);
    let accepted = client
        .static_file(&page, page.join("sheet").unwrap(), 2 * MAX_BODY)
        .unwrap();
    assert!(accepted.meta.reused);
    assert_eq!(accepted.body.len(), MAX_BODY + 85);
    server.join().unwrap();

    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        MAX_BODY + 85
    );
    let head = headers(&mut header.as_bytes()).unwrap();
    assert_eq!(
        read_body(&mut "".as_bytes(), &head).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn mp4_handoff_budget_is_only_for_direct_video_navigation() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/movie", socket.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        for (mime, accept) in [
            ("video/mp4", false),
            ("text/html", false),
            ("video/mp4; codecs=avc1", true),
        ] {
            let mut conn = BufReader::new(socket.accept().unwrap().0);
            get(&mut conn, "/movie");
            let n = MAX_BODY + 512;
            write!(conn.get_mut(),"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: {mime}\r\nContent-Length: {n}\r\n\r\n").unwrap();
            if accept {
                conn.get_mut().write_all(&vec![0; n]).unwrap();
            }
        }
    });
    let mut client = Client::default();
    assert_eq!(
        client.resource(&url, url.clone()).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        client.fetch(url.clone()).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(client.fetch(url).unwrap().body.len(), MAX_BODY + 512);
    server.join().unwrap();
}

#[test]
fn early_hangup_on_a_fresh_get_is_retried_but_never_in_a_loop() {
    for recover in [true, false] {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/news", socket.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            for attempt in 0..2 {
                let mut conn = BufReader::new(socket.accept().unwrap().0);
                get(&mut conn, "/news");
                if recover && attempt == 1 {
                    conn.get_mut()
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                        .unwrap();
                }
            }
        });
        let result = Client::default().fetch(url);
        if recover {
            let response = result.unwrap();
            assert!(response.meta.retried);
            assert!(!response.meta.reused);
            assert_eq!(response.body, b"ok");
        } else {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        }
        server.join().unwrap();
    }
}

#[test]
fn closed_cached_socket_retries_once_but_partial_reply_is_never_replayed() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let page = Url::parse(&format!("http://{}/", socket.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        for n in 0..2 {
            let mut conn = BufReader::new(socket.accept().unwrap().0);
            get(&mut conn, "/");
            conn.get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();
            if n == 1 {
                get(&mut conn, "/truncated");
                conn.get_mut()
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nno")
                    .unwrap();
            }
        }
    });
    let mut client = Client::default();
    for _ in 0..2 {
        let main = client.fetch(page.clone()).unwrap();
        assert!(!main.meta.reused);
        assert_eq!(main.body, b"ok");
    }
    assert_eq!(
        client
            .fetch(page.join("/truncated").unwrap())
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
    server.join().unwrap();
}

#[test]
fn brotli_decodes_standard_http_and_excludes_large_window_extension() {
    let data = b"\x8b\x05\x80hello Orbita\x03";
    let decode = |mut bytes: &[u8]| {
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Length: {}\r\n\r\n",
            bytes.len()
        );
        read_body(&mut bytes, &headers(&mut header.as_bytes()).unwrap())
    };
    assert_eq!(decode(data).unwrap(), b"hello Orbita");
    assert!(decode(&data[..8]).is_err());
    assert!(decode(b"\x11\x1e\x03").is_err());
    assert!(decode(&[]).is_err());
}
