//! Real wire requests, two independent wl_shm pools, padded 6x4 buffers.
use super::*;

#[cfg(feature = "frame-turn")]
mod turn;

const LEN: usize = 3 * 32 + 6 * 4;

pub(super) fn setup(fs: &mut Store) -> (Machine<'_>, Local, [u64; 2]) {
    let (mut m, stream, p) = connected(fs);
    let display = m.display.as_mut().unwrap();
    display.interactive = true;
    display.client_frame = true;
    display.frame.metrics = Some(Box::default());
    begin(&mut m, &stream);
    send(&stream, &[Word(1)], 8, 4);
    let addresses = [10, 12].map(|pool| {
        let (fd, at) = shared(&mut m, p);
        let mut create = Vec::new();
        event(&mut create, 4, 0, &[Word(pool), Word(8192)]).unwrap();
        stream
            .enqueue(&create, vec![m.capture(fd as i32).unwrap()], 1)
            .unwrap();
        send(&stream, &[pool + 1, 0, 6, 4, 32, 0].map(Word), pool, 0);
        at
    });
    assert!(output(&mut m, &stream).is_empty());
    (m, stream, addresses)
}

fn submit(
    m: &mut Machine<'_>,
    stream: &Local,
    surface: u32,
    buffer: u32,
    dx: u32,
    damage: &[(u16, [u32; 4])],
) {
    send(stream, &[buffer, dx, 0].map(Word), surface, 1);
    for &(opcode, rect) in damage {
        send(stream, &rect.map(Word), surface, opcode);
    }
    send(stream, &[], surface, 6);
    let reply = output(m, stream);
    let (mut at, mut released) = (0, 0);
    while let Some((r, n)) = Request::read(&reply[at..]).unwrap() {
        released += usize::from((r.id, r.opcode) == (buffer, 0));
        at += n;
    }
    assert_eq!(released, 1);
}

fn take(m: &mut Machine<'_>) -> WindowFrame {
    m.display
        .as_mut()
        .unwrap()
        .frame
        .take_window(&mut None)
        .unwrap()
}

fn accept(m: &mut Machine<'_>, frame: WindowFrame) {
    m.display.as_mut().unwrap().frame.recycle_window(frame);
}

fn totals(m: &Machine<'_>) -> (u64, u64) {
    m.display.as_ref().unwrap().frame.copy_totals()
}

fn initial(m: &mut Machine<'_>, stream: &Local) {
    submit(m, stream, 7, 11, 0, &[(9, [2, 1, 1, 1])]);
    let first = take(m);
    assert_eq!(first.rows().len(), LEN);
    assert_eq!(totals(m), (LEN as u64, 0));
    accept(m, first);
}

#[cfg(any(feature = "syscall-tail", feature = "input-profile"))]
#[test]
fn gesture_distinguishes_stream_drain_and_actual_frame_acceptance() {
    use pointer::Input;
    fn trace(m: &Machine<'_>) -> String {
        m.display.as_ref().unwrap().frame.input.report().unwrap().to_string()
    }
    let mut fs = Store::new();
    let (mut m, stream, _) = setup(&mut fs);
    send(&stream, &[Word(4), Text("wl_seat"), Word(4), Word(30)], 2, 0);
    send(&stream, &[Word(31)], 30, 0);
    output(&mut m, &stream);
    submit(&mut m, &stream, 7, 11, 0, &[]);
    let display = m.display.as_mut().unwrap();
    let mut shown = None;
    let first = display.frame.take_window(&mut shown).unwrap();
    display.frame.recycle_window(first);
    let owner = shown.unwrap();
    assert!(!display.click(&Rc::new(*owner), 1, 1).unwrap());
    assert!(display.pointer(&owner, 1, 1, Input::Move).unwrap());
    assert!(display.frame.input.report().is_none());
    assert!(display.pointer(&owner, 1, 1, Input::Press).unwrap());
    assert_eq!(trace(&m), "press=Queued at_press=1 release=Missing at_release=0 first_commit=0 accepted_commit=0");
    assert!(!output(&mut m, &stream).is_empty());
    let display = m.display.as_mut().unwrap();
    assert!(display.pointer(&owner, 1, 1, Input::Release).unwrap());
    display.clients[0].flush().unwrap();
    assert!(stream.recv(&mut [0; 256], true).unwrap() > 0);
    assert_eq!(trace(&m), "press=Drained at_press=1 release=Sent at_release=1 first_commit=0 accepted_commit=0");
    // Queue a surface commit before consuming the release. The read inside
    // submit happens after this commit and cannot make it count retroactively.
    submit(&mut m, &stream, 7, 13, 0, &[]);
    let earlier = take(&mut m);
    accept(&mut m, earlier);
    assert_eq!(trace(&m), "press=Drained at_press=1 release=Drained at_release=1 first_commit=0 accepted_commit=0");
    submit(&mut m, &stream, 7, 11, 0, &[]);
    let skipped = take(&mut m);
    submit(&mut m, &stream, 7, 13, 0, &[]);
    let accepted = take(&mut m);
    accept(&mut m, skipped);
    assert!(trace(&m).ends_with(" first_commit=3 accepted_commit=0"));
    #[cfg(feature = "input-profile")]
    assert!(m.display.as_ref().unwrap().frame.input.response().is_none());
    accept(&mut m, accepted);
    assert!(trace(&m).ends_with(" first_commit=3 accepted_commit=4"));
    #[cfg(feature = "input-profile")]
    {
        let snapshot = |m: &Machine<'_>| {
            m.display.as_ref().unwrap().frame.input.response().unwrap().to_string()
        };
        let measured = snapshot(&m);
        assert!(measured.starts_with("at_press=1 at_release=1 first_commit=3 accepted_commit=4 "));
        assert!(measured.ends_with(" possible_animation=1"));
        let elapsed: Vec<u64> = measured.split_whitespace().skip(4).take(3)
            .map(|item| item.split_once('=').unwrap().1.parse().unwrap()).collect();
        assert!(elapsed[0] <= elapsed[1] && elapsed[1] <= elapsed[2] && elapsed[2] != 0);
        submit(&mut m, &stream, 7, 11, 0, &[]);
        let later = take(&mut m);
        accept(&mut m, later);
        assert_eq!(snapshot(&m), measured);
    }
}

#[cfg(feature = "input-profile")]
#[test]
fn two_same_stream_gestures_need_independent_reads_and_accepted_snapshots() {
    use pointer::Input;
    let mut fs = Store::new();
    let (mut m, stream, _) = setup(&mut fs);
    send(&stream, &[Word(4), Text("wl_seat"), Word(4), Word(30)], 2, 0);
    send(&stream, &[Word(31)], 30, 0);
    output(&mut m, &stream);
    submit(&mut m, &stream, 7, 11, 0, &[]);
    let d = m.display.as_mut().unwrap();
    let mut shown = None;
    let first = d.frame.take_window(&mut shown).unwrap();
    d.frame.recycle_window(first);
    let owner = shown.unwrap();
    for i in [1, 2] {
        let d = m.display.as_mut().unwrap();
        assert!(d.pointer(&owner, 1, 1, Input::Press).unwrap());
        assert!(d.pointer(&owner, 1, 1, Input::Release).unwrap());
        d.frame.input.consume(|_| panic!("unread release"));
        assert!(!output(&mut m, &stream).is_empty());
        submit(&mut m, &stream, 7, if i == 1 { 13 } else { 11 }, 0, &[]);
        let pending = take(&mut m);
        m.display.as_mut().unwrap().frame.input.consume(|_| panic!("unaccepted snapshot"));
        accept(&mut m, pending);
        let input = &mut m.display.as_mut().unwrap().frame.input;
        let mut captured = None;
        input.consume(|reply| captured = Some(reply.to_string()));
        let text = captured.unwrap();
        let next = i + 1;
        assert!(text.starts_with(&format!(
            "at_press={i} at_release={i} first_commit={next} accepted_commit={next} "
        )));
        assert!(text.ends_with(" possible_animation=1"));
        input.consume(|_| panic!("duplicate response"));
        assert!(input.report().is_none());
    }
}

#[cfg(feature = "input-profile")]
#[test]
fn a_combined_click_or_a_different_surface_cannot_supply_a_response() {
    use pointer::Input;
    for combined in [true, false] {
        let mut fs = Store::new();
        let (mut m, stream, _) = setup(&mut fs);
        send(&stream, &[Word(4), Text("wl_seat"), Word(4), Word(30)], 2, 0);
        send(&stream, &[Word(31)], 30, 0);
        output(&mut m, &stream);
        submit(&mut m, &stream, 7, 11, 0, &[]);
        let d = m.display.as_mut().unwrap();
        let mut shown = None;
        let first = d.frame.take_window(&mut shown).unwrap();
        d.frame.recycle_window(first);
        let owner = shown.unwrap();
        if combined {
            assert!(d.click(&owner, 1, 1).unwrap());
        } else {
            assert!(d.pointer(&owner, 1, 1, Input::Press).unwrap());
            assert!(d.pointer(&owner, 1, 1, Input::Release).unwrap());
        }
        assert!(!output(&mut m, &stream).is_empty());
        if combined {
            submit(&mut m, &stream, 7, 13, 0, &[]);
            let next = take(&mut m);
            accept(&mut m, next);
        } else {
            let other = Rc::new(*owner);
            let trace = &mut m.display.as_mut().unwrap().frame.input;
            trace.committed(Some(&other), 2);
            trace.accepted(Some(&owner), 2);
            assert!(trace.response().is_none());
            trace.committed(Some(&owner), 3);
            trace.accepted(Some(&other), 3);
        }
        assert!(m.display.as_ref().unwrap().frame.input.response().is_none());
    }
}

#[test]
fn alternating_buffers_use_the_accepted_surface_and_freeze_damage_before_release() {
    let mut fs = Store::new();
    let (mut m, stream, [a, b]) = setup(&mut fs);
    let mut expected = [17; LEN];
    m.vm.write(a, &expected).unwrap();
    initial(&mut m, &stream);
    m.vm.write(a, &[55; LEN]).unwrap();
    expected[36..40].fill(42);
    expected[80..84].fill(27);
    m.vm.write(b, &expected).unwrap();
    submit(
        &mut m,
        &stream,
        7,
        13,
        0,
        &[(2, [4, 2, 1, 1]), (2, [1, 1, 1, 1])],
    );
    m.vm.write(b, &[99; LEN]).unwrap();
    let second = take(&mut m);
    assert_eq!(second.rows(), expected);
    assert_eq!(totals(&m), (LEN as u64 + 48, 1));
    accept(&mut m, second);
    expected[LEN - 4..].fill(88);
    m.vm.write(a, &expected).unwrap();
    submit(&mut m, &stream, 7, 11, 0, &[(9, [5, 3, 1, 1])]);
    assert_eq!(take(&mut m).rows(), expected);
    assert_eq!(totals(&m), (LEN as u64 + 52, 2));
    let stats = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
    assert_eq!(
        (stats.bytes, stats.commits, stats.reused),
        (3 * LEN as u64, 3, 2)
    );
}

#[test]
fn superseded_and_unaccepted_frames_cannot_supply_a_stale_baseline() {
    let mut fs = Store::new();
    let (mut m, stream, [a, _]) = setup(&mut fs);
    initial(&mut m, &stream);
    let mut expected = [0; LEN];
    for x in 0..2 {
        expected[x * 4..x * 4 + 4].fill(1 + x as u8);
        m.vm.write(a, &expected).unwrap();
        submit(&mut m, &stream, 7, 11, 0, &[(9, [x as u32, 0, 1, 1])]);
    }
    let late = take(&mut m);
    assert_eq!(late.rows(), expected);
    assert_eq!(totals(&m), (2 * LEN as u64 + 4, 1));
    expected[8..12].fill(44);
    m.vm.write(a, &expected).unwrap();
    submit(&mut m, &stream, 7, 11, 0, &[(9, [2, 0, 1, 1])]);
    let third = take(&mut m);
    assert_eq!(third.rows(), expected);
    assert_eq!(totals(&m), (3 * LEN as u64 + 4, 1));
    accept(&mut m, third);
    accept(&mut m, late);
    expected[12..16].fill(52);
    m.vm.write(a, &expected).unwrap();
    submit(&mut m, &stream, 7, 11, 0, &[(9, [3, 0, 1, 1])]);
    assert_eq!(take(&mut m).rows(), expected);
    assert_eq!(totals(&m), (3 * LEN as u64 + 8, 2));
}

#[test]
fn invalid_mixed_absent_or_unattached_damage_forces_a_complete_copy() {
    let mut fs = Store::new();
    let (mut m, stream, [a, _]) = setup(&mut fs);
    initial(&mut m, &stream);
    let valid = (9, [0, 0, 1, 1]);
    let cases: &[&[(u16, [u32; 4])]] = &[
        &[],
        &[(2, [0, 0, 1, 1]), valid],
        &[(9, [u32::MAX, 0, 1, 1]), valid],
        &[valid, (9, [0, u32::MAX, 1, 1])],
        &[(9, [0, 0, u32::MAX, 1])],
        &[(2, [0, 1, 1, 0])],
        &[(9, [0, 0, 0, 1])],
        &[(9, [5, 0, 2, 1])],
        &[(2, [0, 3, 1, 2])],
        &[(2, [2, 1, i32::MAX as u32, 2])],
    ];
    for (i, request) in cases.iter().enumerate() {
        let content = [i as u8 + 1; LEN];
        m.vm.write(a, &content).unwrap();
        submit(&mut m, &stream, 7, 11, 0, request);
        let frame = take(&mut m);
        assert_eq!(frame.rows(), content);
        accept(&mut m, frame);
    }
    send(&stream, &[5, 3, 1, 1].map(Word), 7, 9);
    send(&stream, &[], 7, 6);
    submit(&mut m, &stream, 7, 11, 0, &[valid]);
    assert_eq!(totals(&m), ((cases.len() + 2) as u64 * LEN as u64, 0));
}

#[test]
fn offsets_geometry_format_and_raw_layout_changes_break_the_reference() {
    let mut fs = Store::new();
    let (mut m, stream, _) = setup(&mut fs);
    initial(&mut m, &stream);
    for shape in [
        [14, 256, 6, 4, 32, 0],
        [15, 256, 6, 4, 32, 1],
        [16, 256, 6, 4, 36, 1],
        [17, 256, 5, 4, 36, 1],
    ] {
        send(&stream, &shape.map(Word), 10, 0);
    }
    let update = |m: &mut Machine<'_>, buffer, dx| {
        submit(m, &stream, 7, buffer, dx, &[(9, [1, 1, 1, 1])]);
        let frame = take(m);
        accept(m, frame);
    };
    update(&mut m, 11, 1);
    update(&mut m, 11, 0);
    // A rejected explicit crop also yields None. It cannot be mistaken
    // for the original surface with no geometry.
    send(&stream, &[u32::MAX, 0, 4, 2].map(Word), 8, 3);
    update(&mut m, 11, 0);
    update(&mut m, 11, 0);
    for x in [0, 1] {
        send(&stream, &[x, 1, 4, 2].map(Word), 8, 3);
        update(&mut m, 11, 0);
    }
    for buffer in 14..=17 {
        update(&mut m, buffer, 0);
    }
    assert_eq!(totals(&m).1, 0);
    update(&mut m, 17, 0);
    assert_eq!(totals(&m).1, 1);
}

#[test]
fn unsupported_transforms_and_scales_cannot_publish_partial_buffers() {
    for (opcode, value) in [(7, 1), (8, 2), (8, 0)] {
        let mut fs = Store::new();
        let (mut m, stream, _) = setup(&mut fs);
        initial(&mut m, &stream);
        send(&stream, &[11, 0, 0].map(Word), 7, 1);
        send(&stream, &[0, 0, 1, 1].map(Word), 7, 9);
        send(&stream, &[Word(value)], 7, opcode);
        send(&stream, &[], 7, 6);
        output(&mut m, &stream);
        let display = m.display.as_ref().unwrap();
        assert!(display.clients.is_empty());
        assert!(display.frame.is_none());
        assert_eq!(totals(&m), (LEN as u64, 0));
    }
}

#[test]
fn same_size_foreign_surfaces_never_inherit_the_previous_windows_pixels() {
    let mut fs = Store::new();
    let (mut m, stream, [a, b]) = setup(&mut fs);
    m.vm.write(a, &[44; LEN]).unwrap();
    m.vm.write(b, &[99; LEN]).unwrap();
    initial(&mut m, &stream);
    send(&stream, &[Word(20)], 3, 0);
    send(&stream, &[21, 20].map(Word), 5, 2);
    send(&stream, &[Word(22)], 21, 1);
    send(&stream, &[], 20, 6);
    send(&stream, &[Word(2)], 21, 4);
    for (surface, buffer, value) in [(20, 13, 99), (7, 11, 44)] {
        submit(&mut m, &stream, surface, buffer, 0, &[(2, [0, 0, 1, 1])]);
        let frame = take(&mut m);
        assert_eq!(frame.rows(), [value; LEN]);
        accept(&mut m, frame);
    }
    assert_eq!(totals(&m), (3 * LEN as u64, 0));
}
