//! The new hint must never consume the socket, queue or a callback.
use super::*;
use crate::context::Registers;
use crate::time::{Duration, Instant};
use pointer::Input;

#[test]
fn first_frame_returns_before_next_entry_and_only_once() {
    let mut fs = Store::new();
    let (mut m, stream, _) = setup(&mut fs);
    assert!(!m.frame_ready());
    submit(&mut m, &stream, 7, 11, 0, &[]);
    assert!(!m.frame_ready());
    m.slice_deadline = Some(Instant::now() + Duration::from_secs(30));
    assert!(m.frame_ready());
    let mut regs = Registers::default();
    assert_eq!(m.resume(&mut regs).unwrap(), None);
    assert!(m.frame_ready());
    let first = take(&mut m);
    assert!(!m.frame_ready());
    accept(&mut m, first);
    submit(&mut m, &stream, 7, 13, 0, &[]);
    assert!(!m.frame_ready());
    assert_eq!(take(&mut m).rows().len(), LEN);
}

fn mapped(fs: &mut Store) -> (Machine<'_>, Local, Rc<(u32, u32)>, [u64; 2]) {
    let (mut m, stream, addresses) = setup(fs);
    send(
        &stream,
        &[Word(4), Text("wl_seat"), Word(4), Word(30)],
        2,
        0,
    );
    send(&stream, &[Word(31)], 30, 0);
    output(&mut m, &stream);
    submit(&mut m, &stream, 7, 11, 0, &[]);
    let d = m.display.as_mut().unwrap();
    let mut shown = None;
    let first = d.frame.take_window(&mut shown).unwrap();
    d.frame.recycle_window(first);
    m.slice_deadline = Some(Instant::now() + Duration::from_secs(30));
    (m, stream, shown.unwrap(), addresses)
}

#[test]
fn a_peek_or_late_read_cannot_match_an_old_animation_commit() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = mapped(&mut fs);
    let d = m.display.as_mut().unwrap();
    assert!(d.pointer(&owner, 1, 1, Input::Press).unwrap());
    assert!(d.pointer(&owner, 2, 2, Input::Move).unwrap());
    assert!(d.pointer(&owner, 2, 2, Input::Release).unwrap());
    d.clients[0].flush().unwrap();
    let mut bytes = [0; 512];
    let n = stream.recv(&mut bytes, true).unwrap();
    assert!(n > 1);
    assert_eq!(stream.recv(&mut bytes[..n - 1], false), Ok(n - 1));
    // The stream still contains the last byte of the pointer event.
    // It must precede the unrelated buffer.release in the next read.
    send(&stream, &[Word(13), Word(0), Word(0)], 7, 1);
    send(&stream, &[], 7, 6);
    m.service_display();
    assert!(!m.frame_ready());
    let mut expected = vec![bytes[n - 1]];
    event(&mut expected, 13, 0, &[]).unwrap();
    assert_eq!(output(&mut m, &stream), expected);
    m.service_display();
    assert!(!m.frame_ready());
    let earlier = take(&mut m);
    accept(&mut m, earlier);

    submit(&mut m, &stream, 7, 11, 0, &[]);
    assert!(m.frame_ready());
    let mut regs = Registers::default();
    assert_eq!(m.resume(&mut regs).unwrap(), None);
    let frame = take(&mut m);
    assert!(!m.frame_ready());
    accept(&mut m, frame);
    submit(&mut m, &stream, 7, 13, 0, &[]);
    assert!(!m.frame_ready());
}

#[test]
fn combined_click_preserves_single_pump_replacement_releases_and_frozen_rows() {
    let mut fs = Store::new();
    let (mut m, stream, owner, [a, b]) = mapped(&mut fs);
    m.display.as_mut().unwrap().frame.metrics = None;
    for i in 1..=2 {
        assert!(m.display.as_mut().unwrap().click(&owner, 1, 1).unwrap());
        assert!(!output(&mut m, &stream).is_empty());
        assert!(!m.frame_ready());
        m.vm.write(a, &[6; LEN]).unwrap();
        m.vm.write(b, &[i; LEN]).unwrap();
        let mut expected = Vec::new();
        for buffer in [11, 13] {
            send(&stream, &[buffer, 0, 0].map(Word), 7, 1);
            send(&stream, &[], 7, 6);
            event(&mut expected, buffer, 0, &[]).unwrap();
        }
        assert_eq!(output(&mut m, &stream), expected);
        assert!(m.frame_ready());
        m.vm.write(b, &[99; LEN]).unwrap();
        let frame = take(&mut m);
        assert_eq!(frame.rows(), [i; LEN]);
        accept(&mut m, frame);
        assert!(!m.frame_ready());
        assert!(output(&mut m, &stream).is_empty());
    }
}

#[test]
fn invalid_or_repeated_edges_never_release_an_extra_turn() {
    use Input::*;
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = mapped(&mut fs);
    for controls in [
        &[Release][..],
        &[Press, Press, Release],
        &[Press, Release, Release],
        &[Move],
    ] {
        let d = m.display.as_mut().unwrap();
        for &edge in controls {
            assert!(d.pointer(&owner, 1, 1, edge).unwrap());
        }
        assert!(!output(&mut m, &stream).is_empty());
        submit(&mut m, &stream, 7, 11, 0, &[]);
        assert!(!m.frame_ready());
        let frame = take(&mut m);
        accept(&mut m, frame);
    }
    let d = m.display.as_mut().unwrap();
    assert!(d.pointer(&owner, 1, 1, Press).unwrap());
    assert!(!d.pointer(&Rc::new(*owner), 1, 1, Release).unwrap());
    assert!(d.pointer(&owner, 1, 1, Release).unwrap());
    assert!(!output(&mut m, &stream).is_empty());
    submit(&mut m, &stream, 7, 11, 0, &[]);
    assert!(!m.frame_ready());
}

#[test]
fn replacing_the_extent_never_redirects_an_old_click() {
    let mut fs = Store::new();
    let (mut m, stream, owner, _) = mapped(&mut fs);
    assert!(m.display.as_mut().unwrap().click(&owner, 1, 1).unwrap());
    assert!(!output(&mut m, &stream).is_empty());
    send(&stream, &[14, 256, 5, 4, 32, 0].map(Word), 10, 0);
    for buffer in [14, 11] {
        submit(&mut m, &stream, 7, buffer, 0, &[]);
        assert!(!m.frame_ready());
        let frame = take(&mut m);
        accept(&mut m, frame);
    }
}

#[test]
fn detach_in_the_same_pump_cannot_present_a_dead_owner() {
    let mut fs = Store::new();
    let (mut m, stream, _) = setup(&mut fs);
    m.slice_deadline = Some(Instant::now() + Duration::from_secs(30));
    for buffer in [11, 0] {
        send(&stream, &[buffer, 0, 0].map(Word), 7, 1);
        send(&stream, &[], 7, 6);
    }
    assert!(!output(&mut m, &stream).is_empty());
    assert!(!m.frame_ready());
}
