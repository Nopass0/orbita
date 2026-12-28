use super::*;
use alloc::vec;

const HANDLE: u16 = 0x0abc;

fn packet(flags: u16, part: &[u8]) -> Vec<u8> {
    let mut bytes = (flags | HANDLE).to_le_bytes().to_vec();
    bytes.extend_from_slice(&(part.len() as u16).to_le_bytes());
    bytes.extend_from_slice(part);
    bytes
}

#[test]
fn all_att_lengths_and_split_points_reconstruct_one_message() {
    let mut rx = AttRx::new(HANDLE).unwrap();
    for n in 1..=ATT_MTU {
        let message: Vec<_> = (1..=n as u8).collect();
        let full = acl(HANDLE, &message).unwrap();
        let pdu = &full[4..];
        for split in 1..pdu.len() {
            let first = packet(0x2000, &pdu[..split]);
            let last = packet(0x1000, &pdu[split..]);
            assert!(att(HANDLE, &first).is_err());
            assert_eq!(rx.push(&first), Ok(None));
            assert!(rx.pending());
            assert_eq!(rx.push(&last), Ok(Some(message.as_slice())));
            assert!(!rx.pending());
        }
        let complete = packet(0x2000, pdu);
        assert_eq!(att(HANDLE, &complete).unwrap(), message);
        assert!(core::ptr::eq(
            rx.push(&complete).unwrap().unwrap(),
            &complete[8..]
        ));
        assert!(!rx.pending());
    }
}

#[test]
fn each_fragment_must_match_direction_boundary_handle_and_length() {
    assert!(AttRx::new(0x0f00).is_err());
    let first = packet(0x2000, &[2, 0, 4, 0, 0x0b]);
    let last = packet(0x1000, &[0x42]);
    for continuation in [false, true] {
        for flags in 0u16..16 {
            let mut rx = AttRx::new(HANDLE).unwrap();
            if continuation {
                rx.push(&first).unwrap();
            }
            if flags == if continuation { 1 } else { 2 } {
                continue;
            }
            assert_eq!(rx.push(&packet(flags << 12, &[1])), Err(Error::Link));
            assert!(!rx.pending());
        }
        let frame = if continuation { &last } else { &first };
        for index in [0, 1, 2, 3] {
            let mut wrong = frame.clone();
            wrong[index] ^= 1;
            let mut rx = AttRx::new(HANDLE).unwrap();
            if continuation {
                rx.push(&first).unwrap();
            }
            assert!(rx.push(&wrong).is_err());
            assert!(!rx.pending());
        }
    }
}

#[test]
fn no_overrun_trailing_data_or_second_channel_across_continuations() {
    for (payload, why) in [
        (vec![0, 0], Error::Length),
        (vec![24, 0], Error::Length),
        (vec![1, 0, 5, 0], Error::Channel),
        (vec![1, 0, 4, 0, 0x13, 0x13], Error::Length),
    ] {
        let mut rx = AttRx::new(HANDLE).unwrap();
        rx.push(&packet(0x2000, &payload[..1])).unwrap();
        assert_eq!(rx.push(&packet(0x1000, &payload[1..])), Err(why));
        assert!(!rx.pending());
    }
    for tail in [&[][..], &[0, 0]] {
        let mut rx = AttRx::new(HANDLE).unwrap();
        let full = acl(HANDLE, &[1; ATT_MTU]).unwrap();
        rx.push(&packet(0x2000, &full[4..full.len() - 1])).unwrap();
        assert_eq!(rx.push(&packet(0x1000, tail)), Err(Error::Length));
        assert!(!rx.pending());
    }
}
