//! A rights-bearing packet ends an AF_UNIX stream read. It never forces
//! an extra read before the descriptor can be delivered to the process.
use super::*;

fn packets(m: &Machine<'_>, kind: u64) -> (Local, Local) {
    let (a, b) = Local::pair(kind).unwrap();
    for (bytes, rights) in [
        (&b"ab"[..], false),
        (b"KEY", true),
        (b"123", true),
        (b"cd", false),
    ] {
        let files = if rights {
            vec![m.capture(1).unwrap()]
        } else {
            Vec::new()
        };
        assert_eq!(a.enqueue(bytes, files, 1), Ok(bytes.len() as u64));
    }
    (a, b)
}

#[test]
fn stream_peek_and_partial_read_reach_exactly_the_first_rights_packet() {
    let mut fs = Store::new();
    let m = Machine::new(&mut fs, false);
    for size in [0, 1, 2, 3, 4, 5, 6, 64] {
        let (_writer, reader) = packets(&m, STREAM);
        let n = size.min(5);
        for peek in [true, false] {
            let mut out = [0; 64];
            let got = reader.receive(&mut out[..size], peek).unwrap();
            assert_eq!(got.size, n);
            assert_eq!(&out[..n], &b"abKEY"[..n]);
            assert_eq!(got.rights.len(), usize::from(peek || n > 2));
            assert_eq!(reader.unread(), 10 - if peek { 0 } else { n });
        }
        let mut out = [0; 64];
        if n <= 2 {
            let got = reader.receive(&mut out, false).unwrap();
            assert_eq!(&out[..got.size], &b"abKEY"[n..]);
            assert_eq!(got.rights.len(), 1);
        }
        let got = reader.receive(&mut out, false).unwrap();
        let start = if n <= 2 { 5 } else { n };
        assert_eq!(&out[..got.size], &b"abKEY123"[start..]);
        assert_eq!(got.rights.len(), 1);
        assert_eq!(reader.inbox.borrow().in_flight, 0);
        assert_eq!(reader.recv(&mut out, false), Ok(2));
        assert_eq!(&out[..2], b"cd");
    }
}

#[test]
fn stream_read_without_control_consumes_the_descriptor_but_not_the_next_packet() {
    let mut fs = Store::new();
    let m = Machine::new(&mut fs, false);
    let (_writer, reader) = packets(&m, STREAM);
    let mut out = [0; 64];
    assert_eq!(reader.recv(&mut out, false), Ok(5));
    assert_eq!(&out[..5], b"abKEY");
    assert_eq!(reader.inbox.borrow().in_flight, 1);
    assert_eq!(reader.unread(), 5);
}

#[test]
fn internal_protocol_decoders_and_packet_sockets_keep_their_message_boundaries() {
    let mut fs = Store::new();
    let m = Machine::new(&mut fs, false);
    for kind in [STREAM, SEQPACKET, DGRAM] {
        let (_writer, reader) = packets(&m, kind);
        let mut out = [0; 64];
        for (bytes, count) in [(&b"ab"[..], 0), (b"KEY", 1), (b"123", 1), (b"cd", 0)] {
            let (n, files) = if kind == STREAM {
                reader.receive_service(&mut out).unwrap()
            } else {
                let got = reader.receive(&mut out, false).unwrap();
                (got.size, got.rights)
            };
            assert_eq!(&out[..n], bytes);
            assert_eq!(files.len(), count);
        }
    }
}

#[test]
fn control_only_recvmsg_and_zero_length_plain_reads_have_distinct_effects() {
    let mut fs = Store::new();
    let m = Machine::new(&mut fs, false);
    let (a, b) = Local::pair(STREAM).unwrap();
    assert_eq!(a.enqueue(b"k", vec![m.capture(1).unwrap()], 1), Ok(1));
    assert_eq!(b.recv(&mut [], false), Ok(0));
    for peek in [true, false] {
        let packet = b.receive(&mut [], peek).unwrap();
        assert_eq!((packet.size, packet.rights.len()), (0, 1));
        assert_eq!(b.unread(), 1);
    }
    let mut out = [0];
    assert!(b.receive(&mut out, false).unwrap().rights.is_empty());
    assert_eq!(out, *b"k");
}

#[test]
fn sender_change_prevents_looking_ahead_for_rights() {
    let mut fs = Store::new();
    let m = Machine::new(&mut fs, false);
    let (a, b) = Local::pair(STREAM).unwrap();
    b.set_passcred(true);
    assert_eq!(a.enqueue(b"ab", vec![], 1), Ok(2));
    assert_eq!(a.enqueue(b"k", vec![m.capture(1).unwrap()], 2), Ok(1));
    let mut out = [0; 4];
    assert!(b.receive(&mut out[..1], true).unwrap().rights.is_empty());
    let prefix = b.receive(&mut out, false).unwrap();
    assert_eq!((prefix.size, prefix.rights.len()), (2, 0));
    let data = b.receive(&mut out, false).unwrap();
    assert_eq!((data.size, data.rights.len()), (1, 1));
}
