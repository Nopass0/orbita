use super::*;
use alloc::{format, vec};

fn frame(kind: u8, mode: Option<Mode>, epoch: u32, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    wire::encode(&mut bytes, kind, mode, epoch, id, &[], payload);
    bytes
}
fn presence(slot: u8, online: bool, cable: bool, epoch: u32, usb_epoch: u32) -> Vec<u8> {
    let mut data = vec![slot, u8::from(cable), u8::from(online)];
    data.extend_from_slice(&usb_epoch.to_le_bytes());
    frame(wire::STATUS, None, epoch, 0, &data)
}

struct Pair {
    a: Link,
    b: Link,
    ms: u64,
}
impl Pair {
    fn new(mode: Mode) -> Self {
        let mut pair = Self {
            a: Link::default(),
            b: Link::default(),
            ms: 1,
        };
        pair.a.transport_changed(true);
        pair.b.transport_changed(true);
        pair.a.configure(Some(mode), "Система").unwrap();
        pair.b.configure(Some(mode), "Phone").unwrap();
        assert_eq!(pair.a.station(), None);
        pair.cable(true, 2);
        assert_eq!(pair.a.station(), Some('A'));
        assert_eq!(pair.b.station(), Some('B'));
        pair.ticks(3);
        assert_eq!(pair.a.status().peer.as_deref(), Some("Phone"));
        assert_eq!(pair.b.status().peer.as_deref(), Some("Система"));
        pair
    }
    fn cable(&mut self, on: bool, generation: u32) {
        self.a.input(&presence(0, true, on, 1, generation));
        self.b.input(&presence(1, true, on, 1, generation));
    }
    fn ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.ms += 15;
            let mut bytes = Vec::new();
            self.a.poll(self.ms, |packet| {
                bytes.extend_from_slice(packet);
                true
            });
            for part in bytes.chunks(613) {
                self.b.input(part);
            }
            bytes.clear();
            self.b.poll(self.ms, |packet| {
                bytes.extend_from_slice(packet);
                true
            });
            for part in bytes.chunks(7) {
                self.a.input(part);
            }
        }
    }
    fn offer(&mut self, bytes: Vec<u8>) {
        self.a.offer("отчёт.csv", bytes).unwrap();
        self.ticks(2);
        assert!(matches!(self.a.status().state, State::Offered { .. }));
        assert!(matches!(self.b.status().state, State::Incoming { .. }));
        assert_eq!(self.b.transfer.as_ref().unwrap().bytes.capacity(), 0);
    }
}

#[test]
fn identifiers_are_basenames_and_oversize_allocations_never_reach_the_receiver() {
    let mut pair = Pair::new(Mode::Usb);
    for name in [
        "",
        " .hidden",
        ".config",
        "foo.",
        "../a",
        "a/b",
        "a\\b",
        "a:b",
        "a ",
        "a\0b",
        "a\u{202e}txt",
        "x\u{2067}png",
    ] {
        assert!(!valid_filename(name));
        assert!(pair.a.offer(name, Vec::new()).is_err());
    }
    assert!(valid_filename(&"я".repeat(90)));
    assert!(!valid_filename(&"я".repeat(91)));
    assert!(pair.a.offer("large", vec![0; MAX_BYTES + 1]).is_err());
    assert!(pair.a.configure(Some(Mode::Usb), "x\u{202d}").is_err());
    assert!(pair.a.configure(Some(Mode::Usb), &"x".repeat(49)).is_err());
    let mut invalid = Vec::new();
    invalid.extend_from_slice(&pair.a.identity.to_le_bytes());
    invalid.extend_from_slice(&pair.b.identity.to_le_bytes());
    invalid.extend_from_slice(&u32::MAX.to_le_bytes());
    invalid.extend_from_slice(b"large");
    pair.b
        .input(&frame(wire::OFFER, Some(Mode::Usb), 2, 2, &invalid));
    assert!(pair.b.transfer.is_none());
    assert_eq!(pair.b.status().state, State::Idle);
}

#[test]
fn send_requires_approval_and_successful_storage_for_empty_small_and_full_files() {
    let mut pair = Pair::new(Mode::Usb);
    for size in [
        0,
        1,
        wire::CHUNK - 1,
        wire::CHUNK,
        wire::CHUNK + 1,
        MAX_BYTES,
    ] {
        let data = (0..size).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        pair.offer(data.clone());
        pair.ticks(4);
        assert!(pair.b.take_received().is_none());
        assert_eq!(pair.a.transfer.as_ref().unwrap().cursor, 0);
        pair.b.accept().unwrap();
        let initial = pair.a.revision();
        pair.ticks(160);
        assert!(pair.a.revision() > initial);
        assert_eq!(pair.a.status().state, State::Sending { done: size, size });
        assert!(matches!(pair.b.status().state, State::Received { .. }));
        let (name, copy) = pair.b.take_received().unwrap();
        assert_eq!(name, "отчёт.csv");
        assert_eq!(copy, data);
        assert!(pair.b.take_received().is_none());
        pair.b.complete_receive(true);
        pair.ticks(2);
        assert_eq!(pair.a.status().state, State::Sent);
        assert_eq!(pair.b.status().state, State::Idle);
        pair.a.acknowledge();
    }
}

#[test]
fn refusal_cancel_and_storage_failure_are_distinct_and_recoverable() {
    let mut pair = Pair::new(Mode::Bluetooth);
    pair.offer(vec![1; 12]);
    pair.b.reject();
    pair.ticks(1);
    assert_eq!(pair.a.status().state, State::Declined);
    assert!(pair.b.transfer.is_none());
    pair.a.acknowledge();
    pair.offer(vec![2; 100_000]);
    pair.b.accept().unwrap();
    pair.ticks(2);
    assert!(matches!(pair.b.status().state, State::Receiving { .. }));
    pair.a.cancel();
    pair.ticks(2);
    assert_eq!(pair.b.status().state, State::Cancelled);
    assert!(pair.b.transfer.is_none());
    pair.a.acknowledge();
    pair.b.acknowledge();
    pair.offer(vec![3; 1200]);
    pair.b.accept().unwrap();
    pair.ticks(3);
    assert!(pair.b.take_received().is_some());
    pair.b.complete_receive(false);
    pair.ticks(1);
    assert_eq!(pair.a.status().state, State::Failed);
    assert_eq!(pair.b.status().state, State::Failed);
}

#[test]
fn cable_changes_disconnect_only_usb_and_disable_revokes_an_active_approval() {
    let mut pair = Pair::new(Mode::Usb);
    pair.offer(vec![7; 42000]);
    pair.cable(false, 3);
    assert!(pair.a.status().peer.is_none());
    assert_eq!(pair.a.status().state, State::Disconnected);
    assert!(pair.b.accept().is_err());
    pair.a.configure(Some(Mode::Bluetooth), "Desktop").unwrap();
    pair.b.configure(Some(Mode::Bluetooth), "Phone").unwrap();
    pair.ticks(3);
    pair.offer(vec![8; 60000]);
    pair.cable(true, 4);
    pair.cable(false, 5);
    pair.b.accept().unwrap();
    pair.ticks(2);
    assert!(matches!(pair.b.status().state, State::Receiving { .. }));
    pair.b.disable();
    assert!(pair.b.transfer.is_none());
    assert!(pair.b.status().peer.is_none());
    pair.ticks(3);
    assert!(pair.a.status().peer.is_none());
    assert_eq!(pair.a.status().state, State::Disconnected);
}

#[test]
fn simultaneous_offers_are_declined_without_accidental_consent() {
    let mut pair = Pair::new(Mode::Bluetooth);
    pair.a.offer("a", vec![1]).unwrap();
    pair.b.offer("b", vec![2]).unwrap();
    pair.ticks(4);
    assert_eq!(pair.a.status().state, State::Declined);
    assert_eq!(pair.b.status().state, State::Declined);
    assert!(pair.a.transfer.is_none() && pair.b.transfer.is_none());
}

#[test]
fn fragmented_header_disconnect_timeout_and_new_generation_do_not_replay_old_data() {
    let mut pair = Pair::new(Mode::Usb);
    pair.offer(vec![0; 1024]);
    let id = pair.b.transfer.as_ref().unwrap().id;
    pair.b.accept().unwrap();
    let stale = frame(wire::DATA, Some(Mode::Usb), 2, id, &[0, 0, 0, 0, 255]);
    pair.b.input(&stale[..10]);
    pair.b.transport_changed(false);
    assert!(pair.b.transfer.is_none());
    assert_eq!(pair.b.status().state, State::Disconnected);
    pair.b.input(&stale[10..]);
    pair.b.transport_changed(true);
    pair.a.input(&presence(0, true, true, 3, 4));
    pair.b.input(&presence(1, true, true, 3, 4));
    pair.ticks(3);
    pair.a.acknowledge();
    pair.b.acknowledge();
    pair.offer(vec![0; 5]);
    pair.b.input(&stale);
    assert!(matches!(pair.b.status().state, State::Incoming { .. }));
    pair.b.poll(pair.ms + PEER_TIMEOUT_MS + 1, |_| true);
    assert_eq!(pair.b.status().state, State::Disconnected);
    assert!(pair.b.transfer.is_none());
}

#[test]
fn unsolicited_bytes_and_bad_offsets_fail_closed_and_never_create_a_copy() {
    for approved in [false, true] {
        let mut pair = Pair::new(Mode::Usb);
        pair.offer(vec![1; 8]);
        if approved {
            pair.b.accept().unwrap();
        }
        let id = pair.b.transfer.as_ref().unwrap().id;
        pair.b.input(&frame(
            wire::DATA,
            Some(Mode::Usb),
            2,
            id,
            &[u8::from(approved), 0, 0, 0, 7],
        ));
        assert!(pair.b.take_received().is_none());
        assert_eq!(pair.b.status().state, State::Failed);
        assert!(pair.b.transfer.is_none());
    }
}

#[test]
fn packet_and_backpressure_bounds_hold_while_a_consumer_is_stalled() {
    let mut pair = Pair::new(Mode::Usb);
    pair.offer(vec![99; MAX_BYTES]);
    pair.b.accept().unwrap();
    pair.ticks(1);
    let mut n = 0;
    pair.a.poll(pair.ms + 1, |_| false);
    assert_eq!(pair.a.transfer.as_ref().unwrap().cursor, 0);
    for _ in 0..30 {
        pair.a.poll(pair.ms + 2, |data| {
            n += 1;
            assert_eq!(data.len(), MAX_FRAME);
            true
        });
    }
    assert_eq!(n, 8);
    let mut malformed = frame(wire::HELLO, Some(Mode::Usb), 2, 1, b"fake");
    malformed[7] = 255;
    pair.a.input(&malformed);
    assert!(!pair.a.status().online);
    assert!(pair.a.transfer.is_none());
    for i in 0..20 {
        let mut fake = frame(
            wire::HELLO,
            Some(Mode::Usb),
            2,
            1,
            format!("fake{i}").as_bytes(),
        );
        fake[0] = 0;
        pair.a.input(&fake);
    }
    assert_eq!(pair.a.receive.len(), 0);
}
