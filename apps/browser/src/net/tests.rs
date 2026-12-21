use super::*;
use std::{net::TcpListener, thread};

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
