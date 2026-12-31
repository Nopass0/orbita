//! A typed request is necessary but insufficient for a larger script.
use super::super::encoding::{Inflating, tests::{large_brotli_case, packed}};
use super::*;
use alloc::{format, vec};
use miniz_oxide::deflate::compress_to_vec_zlib;
use orbita_web::{Address, CLASSIC_SCRIPT_BYTES, WIDE_CLASSIC_SCRIPT_BYTES};

const TYPE: &str = "Content-Type: Application/JavaScript; charset=utf-8\r\n";
const ROOM: usize = BODY + 12345;

fn script(limit: usize) -> Decoder {
    let mut d = Decoder::default();
    d.browser_script(limit);
    d
}

fn fixed(n: usize) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\n{TYPE}\r\n")
}

#[test]
fn final_headers_and_a_native_request_are_both_required() {
    let length = format!("Content-Length: {ROOM}\r\n\r\n");
    let early = format!("HTTP/1.1 103 Hints\r\n{TYPE}\r\n");
    for fields in [
        format!("{early}HTTP/1.1 200 OK\r\n"),
        String::from("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n"),
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/css\r\n{TYPE}"),
        format!("HTTP/1.1 200 OK\r\nContent-Disposition: attachment\r\n{TYPE}"),
        format!("HTTP/1.1 302 Found\r\nLocation: /done\r\n{TYPE}"),
        format!("HTTP/1.1 404 Not Found\r\n{TYPE}"),
    ] {
        let mut d = script(ROOM);
        assert_eq!(d.feed((fields + &length).as_bytes(), false), Err(LARGE));
        assert_eq!(d.body.capacity(), 0);
    }
    for mut d in [Decoder::default(), script(0), script(BODY)] {
        assert_eq!(d.feed(fixed(ROOM).as_bytes(), false), Err(LARGE));
    }
    let mut d = script(ROOM);
    assert!(
        !d.feed(format!("HTTP/1.1 200 OK\r\n{TYPE}\r\n").as_bytes(), false)
            .unwrap()
    );
    assert_eq!(d.body_end(ROOM), Err(LARGE));
    assert_eq!(
        script(ROOM).feed(fixed(ROOM + 1).as_bytes(), false),
        Err(SCRIPT_LARGE)
    );
    assert_eq!(
        script(CLASSIC_SCRIPT_BYTES).feed(fixed(CLASSIC_SCRIPT_BYTES + 1).as_bytes(), false),
        Err(SCRIPT_LARGE)
    );
    for (cap, n) in [
        (WIDE_CLASSIC_SCRIPT_BYTES, WIDE_CLASSIC_SCRIPT_BYTES + 1),
        (usize::MAX, orbita_web::LARGE_CLASSIC_SCRIPT_BYTES + 1),
        (usize::MAX, usize::MAX),
    ] {
        let mut d = script(cap);
        assert_eq!(d.feed(fixed(n).as_bytes(), false), Err(SCRIPT_LARGE));
        assert_eq!(d.body.capacity(), 0);
    }
}

#[test]
fn anonymous_scripts_need_a_final_cors_grant_before_receiving_bytes() {
    for allow in [false, true] {
        let origin = CorsOrigin::between(
            &Address::parse("https://read.example.org/").unwrap(),
            &Address::parse("https://static.example.net/site.js").unwrap(),
        )
        .unwrap();
        let mut d = Decoder::with_origin(Some(origin));
        d.browser_script(ROOM);
        let cors = "Access-Control-Allow-Origin: https://read.example.org\r\n";
        let grant = if allow { cors } else { "" };
        let response = format!(
            "HTTP/1.1 103 Hints\r\n{cors}\r\nHTTP/1.1 200 OK\r\n{TYPE}{grant}Content-Length: {ROOM}\r\n\r\nx"
        );
        if allow {
            assert_eq!(d.feed(response.as_bytes(), false), Ok(false));
            assert_eq!(d.body, b"x");
            assert!(!d.reusable);
            assert!(d.feed(b"", true).is_err());
        } else {
            assert_eq!(d.feed(response.as_bytes(), false), Err(CORS_MISSING));
            assert_eq!(d.body.capacity(), 0);
        }
    }
}

#[test]
fn fragmented_chunked_scripts_respect_the_remaining_budget_without_preallocation() {
    let headers =
        format!("HTTP/1.1 200 OK\r\n{TYPE}Transfer-Encoding: chunked\r\n\r\n{BODY:x}\r\n");
    for excess in [false, true] {
        let mut d = script(ROOM);
        for byte in headers.bytes() {
            assert!(!d.feed(&[byte], false).unwrap());
        }
        assert_eq!(d.body.capacity(), 0);
        let block = [b' '; 8192];
        for _ in 0..BODY / block.len() {
            assert!(!d.feed(&block, false).unwrap());
            assert!(d.body.capacity() <= BODY);
        }
        assert_eq!(d.body_end(usize::MAX), Err(SCRIPT_LARGE));
        assert!(
            !d.feed(format!("\r\n{:x}\r\n", ROOM - BODY).as_bytes(), false)
                .unwrap()
        );
        assert!(!d.feed(&vec![b' '; ROOM - BODY], false).unwrap());
        assert_eq!((d.body.len(), d.body.capacity()), (ROOM, ROOM));
        assert!(!d.downloading());
        if excess {
            assert_eq!(d.feed(b"\r\n1\r\nx", false), Err(SCRIPT_LARGE));
            assert_eq!(d.body.len(), ROOM);
        } else {
            assert!(d.feed(b"\r\n0\r\n\r\n", true).unwrap());
        }
    }
}

fn decode(wire: Vec<u8>, coding: Coding, limit: usize) -> Result<usize, &'static str> {
    let mut stream = Inflating::new(wire, coding, Some(limit))?;
    let mut out = Vec::new();
    for _ in 0..(orbita_web::LARGE_CLASSIC_SCRIPT_BYTES / 16384 + 4) {
        let step = stream.step(&mut out);
        assert!(out.capacity() <= limit);
        if step? {
            return Ok(out.len());
        }
    }
    panic!("decoder did not terminate");
}

#[test]
fn non_power_of_two_budget_applies_to_encoded_and_decoded_bytes() {
    // This Brotli stream expands to one byte over the baseline VM limit.
    let over = vec![155, 0, 0, 64, 0, 36, 194, 226, 177, 64, 116, 239, 127, 0];
    {
        let _budget = large_brotli_case();
        assert_eq!(
            decode(over, Coding::Brotli, CLASSIC_SCRIPT_BYTES),
            Err(SCRIPT_LARGE)
        );
    }
    let plain = vec![b' '; ROOM];
    let wire = compress_to_vec_zlib(&plain, 0);
    assert!(wire.len() > BODY);
    let mut d = script(CLASSIC_SCRIPT_BYTES);
    let headers = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: deflate\r\n{TYPE}Content-Length: {}\r\n\r\n",
        wire.len()
    );
    assert!(!d.feed(headers.as_bytes(), false).unwrap());
    assert_eq!(d.body.capacity(), 0);
    assert!(d.feed(&wire, true).unwrap());
    assert_eq!(
        decode(d.body, d.encoding.unwrap(), CLASSIC_SCRIPT_BYTES),
        Ok(ROOM)
    );
    for (coding, wire) in [
        (Coding::Gzip, packed(&plain)),
        (Coding::Deflate, compress_to_vec_zlib(&plain, 6)),
    ] {
        assert_eq!(decode(wire.clone(), coding, ROOM), Ok(ROOM));
        assert_eq!(decode(wire, coding, ROOM - 1), Err(SCRIPT_LARGE));
    }
}

#[test]
fn eight_mib_classic_requires_final_script_headers_and_grows_only_on_input() {
    let cap = WIDE_CLASSIC_SCRIPT_BYTES;
    for headers in [
        format!("HTTP/1.1 200 OK\r\n{TYPE}Content-Disposition: attachment\r\n"),
        format!("HTTP/1.1 403 Forbidden\r\n{TYPE}"),
        String::from("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n"),
    ] {
        let mut d = script(cap);
        let wire = format!("{headers}Content-Length: {cap}\r\n\r\n");
        assert_eq!(d.feed(wire.as_bytes(), false), Err(LARGE));
        assert_eq!(d.body.capacity(), 0);
    }
    let mut d = script(cap);
    assert_eq!(d.feed(fixed(cap).as_bytes(), false), Ok(false));
    assert_eq!(d.body.capacity(), 0);
    let block = [b' '; 8192];
    for i in 1..=cap / block.len() {
        assert_eq!(d.feed(&block, false), Ok(i * block.len() == cap));
        assert_eq!(d.body.capacity(), (i * block.len()).next_power_of_two());
    }
    assert_eq!(d.body.len(), cap);
}

#[test]
fn expanded_output_is_per_response_for_brotli_gzip_and_deflate() {
    let cap = WIDE_CLASSIC_SCRIPT_BYTES;
    // libbrotli, quality 7, lgwin 22. Decoded input is 8 MiB of a's,
    // then the same input with one more byte. No larger window is needed.
    let exact = vec![
        155, 255, 255, 127, 0, 36, 194, 226, 177, 64, 114, 239, 255, 0,
    ];
    let over = vec![
        203, 255, 255, 63, 0, 36, 194, 226, 177, 64, 114, 239, 255, 0, 0, 16, 97, 3,
    ];
    let plain = vec![b'a'; cap];
    for (coding, wire) in [
        (Coding::Brotli, exact),
        (Coding::Deflate, compress_to_vec_zlib(&plain, 6)),
        (Coding::Gzip, packed(&plain)),
    ] {
        let _budget = (coding == Coding::Brotli).then(large_brotli_case);
        assert_eq!(decode(wire.clone(), coding, cap), Ok(cap));
        assert_eq!(decode(wire.clone(), coding, cap - 1), Err(SCRIPT_LARGE));
        let ordinary = Inflating::new(wire, coding, None).and_then(|mut stream| {
            let mut out = Vec::new();
            while !stream.step(&mut out)? {
                assert!(out.capacity() <= CLASSIC_SCRIPT_BYTES);
            }
            Ok(out.len())
        });
        assert_eq!(ordinary, Err("После распаковки ответ превышает 4 МиБ"));
    }
    let _budget = large_brotli_case();
    assert_eq!(decode(over, Coding::Brotli, cap), Err(SCRIPT_LARGE));
}

#[test]
fn large_document_preserves_framing_and_all_three_decode_limits() {
    let cap = orbita_web::LARGE_CLASSIC_SCRIPT_BYTES;
    let mut d = script(cap);
    assert_eq!(d.feed(fixed(cap).as_bytes(), false), Ok(false));
    assert_eq!(d.body.capacity(), 0);
    let block = [b'a'; 8192];
    for i in 1..=cap / block.len() {
        assert_eq!(d.feed(&block, false), Ok(i * block.len() == cap));
        assert!(d.body.capacity() <= cap);
    }
    assert_eq!(d.body.len(), cap);
    let plain = d.body;
    for fields in ["Content-Type: text/plain\r\n", "Content-Type: text/javascript\r\nContent-Disposition: attachment\r\n"] {
        let header = format!("HTTP/1.1 200 OK\r\n{fields}Content-Length: {cap}\r\n\r\n");
        assert_eq!(script(cap).feed(header.as_bytes(), false), Err(LARGE));
    }
    for (coding, wire) in [
        (Coding::Gzip, packed(&plain)),
        (Coding::Deflate, compress_to_vec_zlib(&plain, 6)),
        (Coding::Brotli, vec![159, 255, 255, 191, 0, 36, 194, 226, 177, 64, 114, 239, 127, 1]),
        (Coding::Brotli, vec![157, 255, 255, 191, 0, 36, 194, 226, 177, 64, 114, 239, 127, 1]),
    ] {
        let _budget = (coding == Coding::Brotli).then(large_brotli_case);
        assert_eq!(decode(wire.clone(), coding, cap), Ok(cap));
        assert_eq!(decode(wire.clone(), coding, cap - 1), Err(SCRIPT_LARGE));
        assert_eq!(decode(wire, coding, WIDE_CLASSIC_SCRIPT_BYTES), Err(SCRIPT_LARGE));
    }
    let _budget = large_brotli_case();
    let over = vec![159, 0, 0, 192, 0, 36, 194, 226, 177, 64, 116, 239, 127, 1];
    assert_eq!(decode(over, Coding::Brotli, usize::MAX), Err(SCRIPT_LARGE));
}

#[test]
fn large_brotli_history_follows_the_final_classic_script_grant() {
    let _budget = large_brotli_case();
    let cap = WIDE_CLASSIC_SCRIPT_BYTES;
    let wire = [159, 0, 0, 64, 0, 36, 194, 226, 177, 64, 116, 239, 127, 0];
    for (mut d, fields, granted) in [
        (script(cap), TYPE, true),
        (Decoder::default(), TYPE, false),
        (script(cap), "Content-Type: text/css\r\n", false),
        (script(cap), "Content-Type: text/javascript\r\nContent-Disposition: attachment\r\n", false),
    ] {
        let headers = format!(
            "HTTP/1.1 103 Hints\r\n{TYPE}\r\nHTTP/1.1 200 OK\r\n{fields}Content-Encoding: br\r\nContent-Length: {}\r\n\r\n",
            wire.len()
        );
        assert_eq!(d.feed(headers.as_bytes(), false), Ok(false));
        assert_eq!(d.feed(&wire, false), Ok(true));
        let budget = d.script_limit();
        assert_eq!(budget, granted.then_some(cap));
        let mut stream = Inflating::new(d.body, d.encoding.unwrap(), budget).unwrap();
        let mut out = Vec::new();
        if granted {
            while !stream.step(&mut out).unwrap() {
                assert!(out.capacity() <= cap);
            }
            assert_eq!(out.len(), CLASSIC_SCRIPT_BYTES + 1);
            assert!(out.iter().all(|&c| c == b'a'));
        } else {
            assert!(stream.step(&mut out).is_err());
            assert!(out.is_empty());
        }
    }
}

#[test]
fn wide_brotli_history_can_grow_up_to_the_approved_script_size() {
    let _budget = large_brotli_case();
    let cap = WIDE_CLASSIC_SCRIPT_BYTES;
    // libbrotli quality 4, WBITS 23 and 24. Flush 4 MiB of 'a', then
    // 2 MiB of 'b', finish with 2 MiB of 'c'. Reallocation temporarily
    // charges both the original 4 MiB and the new 8 MiB plus overhead.
    for (head, over_head) in [(0xcd, 0x9d), (0xcf, 0x9f)] {
        let wire = vec![
            head, 255, 255, 31, 0, 36, 194, 226, 177, 64, 114, 239, 127, 12, 252, 255, 255, 0,
            64, 66, 44, 30, 11, 32, 247, 254, 195, 0, 249, 255, 255, 1, 64, 98, 44, 30, 11,
            32, 247, 254, 3,
        ];
        let mut stream = Inflating::new(wire.clone(), Coding::Brotli, Some(cap)).unwrap();
        let mut out = Vec::new();
        loop {
            let before = out.len();
            let done = stream.step(&mut out).unwrap();
            assert!(out.len() - before <= 16 * 1024);
            assert!(out.capacity() <= cap);
            if done {
                break;
            }
        }
        assert_eq!(out.len(), cap);
        let (first, last) = out.split_at(4 << 20);
        let (second, third) = last.split_at(2 << 20);
        assert!(first.iter().all(|&c| c == b'a'));
        assert!(second.iter().all(|&c| c == b'b'));
        assert!(third.iter().all(|&c| c == b'c'));
        drop(stream);
        drop(out);
        assert_eq!(decode(wire, Coding::Brotli, cap - 1), Err(SCRIPT_LARGE));

        // A single data block declares one byte more than the 8 MiB limit.
        // WBITS 24 requests a 16 MiB ring before returning any bytes.
        let over = vec![over_head, 0, 0, 128, 0, 36, 194, 226, 177, 64, 116, 239, 255, 0];
        assert_eq!(decode(over, Coding::Brotli, cap), Err(SCRIPT_LARGE));
    }
}
