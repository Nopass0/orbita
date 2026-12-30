//! Use the native browser jobs, TLS adapter and HTTP decoders against
//! two in-process TLS peers. Only DNS and the physical TCP link are replaced.
use super::super::super::{Endpoint, Ipv4Address, Job, NetworkStack, scope};
use super::{Policy, ServerConnection, clock, exchange_decoded};
use alloc::format;
use orbita_web::{BrowserClient, BrowserRequest, FetchHeaders, Post};

const HOST: &str = "media.example.net";

fn server(net: &mut NetworkStack) -> ServerConnection {
    let (policy, peer) = Policy::for_socket_test(HOST);
    net.fetch.https = policy;
    peer
}

fn pending(net: &mut NetworkStack) -> Job {
    let mut job = net.fetch.jobs.pop().unwrap();
    let Endpoint::Dns(lookup) = &mut job.endpoint else {
        panic!()
    };
    lookup.close(net);
    job
}

fn send(job: &mut Job, peer: ServerConnection, response: &[u8]) -> Result<(), &'static str> {
    exchange_decoded(
        *job.tls.take().unwrap(),
        peer,
        response,
        &job.request,
        HOST,
        &mut job.decoder,
    )
}

#[test]
fn separate_authenticated_requests_wait_for_all_names_and_fit_the_tls_flight() {
    let mut net = NetworkStack::new();
    net.set_fetch_clock(clock);
    let target = format!("https://{HOST}/{}", "p".repeat(2000));
    for allowed in [false, true] {
        let mut headers = FetchHeaders::default();
        let mut left = 768;
        for key in [
            "client-id",
            "client-version",
            "x-client-id",
            "x-client-version",
            "x-api-version",
            "x-request-id",
        ] {
            let size = (left - key.len() - 4).min(128);
            assert!(headers.insert(key, &"Z".repeat(size)));
            left -= size + key.len() + 4;
        }
        assert_eq!(left, 0);
        let body = Post::new("application/json", "7".repeat(orbita_web::POST_LIMIT)).unwrap();
        let request = BrowserRequest::Fetch {
            document: "https://read.example.org/page",
            anonymous: true,
            headers,
            body: Some(body),
            range: None,
        };
        let peer = server(&mut net);
        let mut client = BrowserClient::default();
        client.document = 1;
        let ticket = net
            .fetch_browser(
                &target,
                client,
                request,
                Some((Ipv4Address::LOCALHOST, 5300)),
            )
            .unwrap();
        let mut options = pending(&mut net);
        let wire = core::str::from_utf8(&options.request).unwrap();
        assert!(wire.starts_with("OPTIONS "));
        assert!(!wire.contains("ZZZ") && !wire.contains("777"));
        let grant = if allowed { ", X-Request-ID" } else { "" };
        let reply = format!(
            "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\n\
             Access-Control-Allow-Methods: POST\r\nAccess-Control-Allow-Headers: \
             Client-Id, Client-Version, Content-Type, X-Api-Version, X-Client-Id, X-Client-Version{grant}\r\n\r\n"
        );
        let result = send(&mut options, peer, reply.as_bytes());
        if !allowed {
            assert_eq!(result, Err(scope::DENIED));
            assert!(net.submit_preflighted(options).is_err());
            assert!(net.fetch.jobs.is_empty());
            continue;
        }
        result.unwrap();
        let peer = server(&mut net);
        net.submit_preflighted(options).unwrap();
        let mut post = pending(&mut net);
        assert_eq!(ticket, post.ticket);
        let wire = core::str::from_utf8(&post.request).unwrap();
        assert!(wire.starts_with("POST ") && wire.contains("\r\nx-request-id: ZZZ"));
        assert!(wire.ends_with(&"7".repeat(orbita_web::POST_LIMIT)));
        send(
            &mut post,
            peer,
            b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 2\r\n\r\nok",
        )
        .unwrap();
        assert_eq!(post.decoder.body, b"ok");
    }
}
