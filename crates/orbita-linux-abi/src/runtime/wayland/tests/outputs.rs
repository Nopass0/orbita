//! Exercise registry binds, completion events and resource lifetimes over
//! the same local stream used by Wayland clients.
use super::*;

fn bind(stream: &Local, name: u32, interface: &str, version: u32, id: u32) {
    send(
        stream,
        &[Word(name), Text(interface), Word(version), Word(id)],
        2,
        0,
    );
}

#[test]
fn advertised_outputs_describe_the_private_desktop_at_the_bound_version() {
    for hd in [false, true] {
        let mut fs = Store::new();
        let (mut m, stream, _) = connected(&mut fs);
        m.display.as_mut().unwrap().client_frame = hd;
        send(&stream, &[Word(2)], 1, 1);
        let globals = output(&mut m, &stream);
        let mut rest = &globals[..];
        let mut displays = Vec::new();
        while let Some((mut r, n)) = Request::read(rest).unwrap() {
            assert_eq!((r.id, r.opcode), (2, 0));
            let name = r.word().unwrap();
            let iface = r.string().unwrap();
            let version = r.word().unwrap();
            r.done().unwrap();
            if matches!(iface, "wl_output" | "zxdg_output_manager_v1") {
                displays.push((name, iface, version));
            }
            rest = &rest[n..];
        }
        assert_eq!(
            displays,
            [(3, "wl_output", 4), (7, "zxdg_output_manager_v1", 3)]
        );

        let (w, h, mm_w, mm_h) = if hd {
            (1920, 1080, 508, 286)
        } else {
            (1280, 720, 339, 191)
        };
        for version in 1..=4 {
            let id = 10 + version;
            bind(&stream, 3, "wl_output", version, id);
            let mut expected = Vec::new();
            event(
                &mut expected,
                id,
                0,
                &[
                    Word(0),
                    Word(0),
                    Word(mm_w),
                    Word(mm_h),
                    Word(0),
                    Text("Orbita"),
                    Text("Desktop"),
                    Word(0),
                ],
            )
            .unwrap();
            event(&mut expected, id, 1, &[3, w, h, 60_000].map(Word)).unwrap();
            if version >= 2 {
                event(&mut expected, id, 3, &[Word(1)]).unwrap();
            }
            if version == 4 {
                event(&mut expected, id, 4, &[Text("ORBITA-1")]).unwrap();
                event(&mut expected, id, 5, &[Text("Orbita Desktop")]).unwrap();
            }
            if version >= 2 {
                event(&mut expected, id, 2, &[]).unwrap();
            }
            assert_eq!(output(&mut m, &stream), expected);
        }

        for (manager_version, core_id, done) in [
            (1, 14, 21),
            (2, 12, 21),
            (3, 11, 21),
            (3, 12, 12),
            (3, 14, 14),
        ] {
            bind(&stream, 7, "zxdg_output_manager_v1", manager_version, 20);
            send(&stream, &[Word(21), Word(core_id)], 20, 1);
            let mut expected = Vec::new();
            event(&mut expected, 21, 0, &[Word(0), Word(0)]).unwrap();
            event(&mut expected, 21, 1, &[Word(w), Word(h)]).unwrap();
            if manager_version >= 2 {
                event(&mut expected, 21, 3, &[Text("ORBITA-1")]).unwrap();
                event(&mut expected, 21, 4, &[Text("Orbita Desktop")]).unwrap();
            }
            event(&mut expected, done, 2, &[]).unwrap();
            // Destroying the factory must leave its child independently usable.
            for id in [20, 21] {
                send(&stream, &[], id, 0);
                event(&mut expected, 1, 1, &[Word(id)]).unwrap();
            }
            assert_eq!(output(&mut m, &stream), expected);
        }
    }
}

#[test]
fn late_and_repeated_output_binds_follow_mapping_and_never_target_recycled_ids() {
    let mut fs = Store::new();
    let (mut m, stream, p) = connected(&mut fs);
    begin(&mut m, &stream);
    send(&stream, &[Word(1)], 8, 4);
    let (fd, _) = shared(&mut m, p);
    let mut create = Vec::new();
    event(&mut create, 4, 0, &[Word(10), Word(8192)]).unwrap();
    stream
        .enqueue(&create, vec![m.capture(fd as i32).unwrap()], 1)
        .unwrap();
    send(&stream, &[11, 0, 1, 1, 4, 1].map(Word), 10, 0);
    bind(&stream, 3, "wl_output", 3, 12);
    assert!(!output(&mut m, &stream).is_empty());

    let attach = |buffer| {
        send(&stream, &[buffer, 0, 0].map(Word), 7, 1);
        send(&stream, &[], 7, 6);
    };
    attach(11);
    let mut expected = Vec::new();
    for id in [6, 12] {
        event(&mut expected, 7, 0, &[Word(id)]).unwrap();
    }
    event(&mut expected, 11, 0, &[]).unwrap();
    assert_eq!(output(&mut m, &stream), expected);

    bind(&stream, 3, "wl_output", 4, 13);
    let reply = output(&mut m, &stream);
    let mut rest = &reply[..];
    while let Some((r, n)) = Request::read(rest).unwrap() {
        assert_eq!(r.id, 13);
        rest = &rest[n..];
        if r.opcode == 2 {
            break;
        }
    }
    expected.clear();
    event(&mut expected, 7, 0, &[Word(13)]).unwrap();
    assert_eq!(rest, expected.as_slice());
    send(&stream, &[], 12, 0);
    expected.clear();
    event(&mut expected, 1, 1, &[Word(12)]).unwrap();
    assert_eq!(output(&mut m, &stream), expected);
    send(&stream, &[Word(12)], 3, 1); // reuse as wl_region
    attach(11);
    attach(0);
    expected.clear();
    event(&mut expected, 11, 0, &[]).unwrap();
    for id in [6, 13] {
        event(&mut expected, 7, 1, &[Word(id)]).unwrap();
    }
    assert_eq!(output(&mut m, &stream), expected);
}

#[test]
fn invalid_output_requests_disconnect_only_the_sender() {
    let mut fs = Store::new();
    let (mut m, valid, p) = connected(&mut fs);
    begin(&mut m, &valid);
    for (version, target) in [(1, 0), (2, 0), (3, 2), (4, 6), (4, 10)] {
        let bad = connect(&mut m, p).unwrap();
        send(&bad, &[Word(2)], 1, 1);
        bind(&bad, 3, "wl_output", version, 10);
        bind(&bad, 7, "zxdg_output_manager_v1", 3, 11);
        assert!(!output(&mut m, &bad).is_empty());
        if target == 0 {
            send(&bad, &[], 10, 0); // release before v3
        } else {
            if target == 10 {
                send(&bad, &[], 10, 0);
            }
            // A registry, another client's output, or a released output.
            send(&bad, &[Word(12), Word(target)], 11, 1);
        }
        m.service_display();
        assert_ne!(bad.ready() & HUP, 0);
        assert_eq!(m.display.as_ref().unwrap().clients.len(), 1);
    }
    send(&valid, &[Word(10)], 1, 0);
    assert!(!output(&mut m, &valid).is_empty());
}
