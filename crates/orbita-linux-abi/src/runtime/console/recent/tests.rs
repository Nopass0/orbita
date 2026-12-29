use super::*;
use crate::runtime::{Machine, Registers, Store, console::Channel};

fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> Result<u64, i32> {
    let mut r = Registers {
        rax: nr,
        ..Registers::default()
    };
    let result = m.dispatch(&mut r, args).unwrap();
    m.record_completion(nr, &args, result);
    result
}

fn setup(store: &mut Store) -> (Machine<'_>, u64) {
    let mut m = Machine::new(store, false);
    m.metrics = Some(Box::default());
    Capture::watch_window(&mut m);
    let at = m.vm.allocate(8192, 4096, 3).unwrap();
    (m, at)
}

fn stop(m: &mut Machine<'_>) -> String {
    m.note_breakpoint();
    m.metrics.as_ref().unwrap().breakpoints.origin.clone()
}

#[test]
fn writev_uses_the_completed_call_and_original_description_even_after_dup() {
    let mut store = Store::new();
    let (mut m, p) = setup(&mut store);
    let fd = call(&mut m, 32, [2, 0, 0, 0, 0, 0]).unwrap();
    call(&mut m, 3, [2, 0, 0, 0, 0, 0]).unwrap();
    let a = b"[WARNING:wayland_display.cc:1] private\n[91:92:1229/105413.123:ERROR:mojo/";
    let b = format!(
        "channel_posix.cc(71)] {} Broken pipe (32)\n",
        "secret".repeat(75)
    );
    m.vm.write(p + 64, a).unwrap();
    m.vm.write(p + 256, b.as_bytes()).unwrap();
    let len = (a.len() + b.len()) as u64;
    for (i, word) in [p + 64, a.len() as u64, p + 256, b.len() as u64]
        .into_iter()
        .enumerate()
    {
        m.vm.put(p + 8 * i as u64, word).unwrap();
    }
    assert_eq!(call(&mut m, 20, [fd, p, 2, 0, 0, 0]), Ok(len));
    let before = m.capture.as_ref().unwrap().diagnostic();
    assert_eq!(before.len(), 2);
    assert!(before[0].contains("WARNING"));
    assert!(!before[1].contains("Broken pipe"));
    let first = stop(&mut m);
    assert!(first.ends_with(" stderr=Before last_write=Latest/Writev/Error/Ipc/Pipe"));
    for private in ["secret", "private", "91:92", "channel_posix", "Broken pipe"] {
        assert!(!first.contains(private));
    }
    assert_eq!(call(&mut m, 1, [fd, p, 4096, 0, 0, 0]), Ok(4096));
    assert_eq!(stop(&mut m), first);
    assert_eq!(m.capture.as_ref().unwrap().diagnostic(), before);
}

#[test]
fn an_unrelated_final_write_does_not_become_stderr_even_on_fd_two() {
    for earlier in [true, false] {
        let mut store = Store::new();
        let (mut m, p) = setup(&mut store);
        let line = b"[ERROR:base/unknown.cc:1] Permission denied\n";
        let len = line.len() as u64;
        m.vm.write(p, line).unwrap();
        if earlier {
            assert_eq!(call(&mut m, 1, [2, p, len, 0, 0, 0]), Ok(len));
        }
        assert_eq!(call(&mut m, 33, [1, 2, 0, 0, 0, 0]), Ok(2));
        assert_eq!(call(&mut m, 1, [2, p, len, 0, 0, 0]), Ok(len));
        let stamp = stop(&mut m);
        if earlier {
            assert!(stamp.ends_with(" stderr=Before last_write=Earlier/Write/Error/Base/Denied"));
        } else {
            assert!(stamp.ends_with(" stderr=Empty"));
        }
    }
}

#[test]
fn zero_and_faulted_writes_never_relabel_the_previous_error_as_adjacent() {
    for (address, len, expected) in [(0, 0, Ok(0)), (u64::MAX, 4, Err(14))] {
        let mut store = Store::new();
        let (mut m, p) = setup(&mut store);
        let msg = b"[FATAL:unknown.cc(7)] Check failed: private\n";
        m.vm.write(p, msg).unwrap();
        call(&mut m, 1, [2, p, msg.len() as u64, 0, 0, 0]).unwrap();
        assert_eq!(call(&mut m, 1, [2, address, len, 0, 0, 0]), expected);
        assert!(stop(&mut m).ends_with(" last_write=Earlier/Write/Fatal/Other/Check"));
    }
}

#[test]
fn writer_identity_is_local_and_never_inferred_from_the_message_prefix() {
    let mut c = Capture {
        window: true,
        ..Capture::default()
    };
    c.begin_call();
    let msg = b"[1:1:1201/143300.900:ERROR:ui/unknown.cc(3)] private\n";
    let n = c.write(Channel::Error, msg).unwrap();
    c.finish_write(7, 19, 1, Ok(n));
    assert_eq!(c.before_breakpoint(), Some("Before"));
    for (pid, tid, tag) in [(7, 19, "Latest"), (7, 1, "Sibling"), (1, 19, "Process")] {
        let mut out = String::new();
        c.append_last_write(&mut out, pid, tid);
        assert_eq!(out, format!(" last_write={tag}/Write/Error/Ui/Other"));
    }
    for result in [Err(13), Ok(0), Ok(n - 1), Ok(n + 1)] {
        let mut c = Capture {
            window: true,
            ..Capture::default()
        };
        c.begin_call();
        c.write(Channel::Error, msg).unwrap();
        c.finish_write(1, 1, 1, result);
        c.before_breakpoint();
        let mut out = String::new();
        c.append_last_write(&mut out, 1, 1);
        assert!(out.is_empty());
    }
}

#[test]
fn classification_needs_a_complete_record_and_never_splices_two_writers() {
    let tag = |bytes: &[u8]| record::classify(bytes, false, false).to_string();
    for raw in [
        &b"INFO:fake [ERROR:dbus/bus.cc:2] private"[..],
        b"[12:34:x:ERROR:dbus/bus.cc:1] private",
        b"[ERROR:bus.cc(private)] secret",
        b"[ERROR:/home/private/bus.cc(4)] secret",
        b"[ERROR:bus.cc(4)]\0private",
        b"[ERROR:bus.cc:5] \xff",
        b"[ERROR:bus.cc:5] secret\rprivate",
        b"[ERROR:bus.cc:5 no closing delimiter",
    ] {
        assert_eq!(tag(raw), "Opaque");
    }
    assert_eq!(tag(b"\r\n "), "Blank");
    let line = b"[WARNING:wayland_window.cc:9] No such file or directory\r\n";
    assert_eq!(tag(line), "Warning/Wayland/Missing");
    assert_eq!(record::classify(line, false, true).to_string(), "Fragment");
    assert_eq!(record::classify(line, true, false).to_string(), "Clipped");
    assert_eq!(
        record::classify(
            b"x\n[ERROR:dbus/bus.cc(5)] Failed to connect\n\n",
            true,
            true
        )
        .to_string(),
        "Error/Dbus/Connect"
    );
    assert_eq!(
        tag(b"[INFO:ipc/channel.cc(5)] [FATAL:bus.cc:9] arbitrary"),
        "Info/Ipc/Other"
    );
}

#[test]
fn the_retained_suffix_of_one_large_write_cannot_invent_a_header() {
    let mut store = Store::new();
    let (mut m, p) = setup(&mut store);
    let mut data = vec![b'x'; WINDOW_TAIL + 1];
    let fake = b"[ERROR:bus.cc:1] Broken pipe ";
    data[1..1 + fake.len()].copy_from_slice(fake);
    m.vm.write(p, &data).unwrap();
    call(&mut m, 1, [2, p, data.len() as u64, 0, 0, 0]).unwrap();
    assert!(stop(&mut m).ends_with(" last_write=Latest/Write/Clipped"));
}
