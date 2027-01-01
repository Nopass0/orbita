use super::*;
use crate::runtime::{Store, domain::Address};

mod native;
mod outputs;
mod wait;
#[cfg(not(feature = "tools"))]
mod startup;
#[cfg(not(feature = "tools"))]
mod damage;
#[cfg(not(feature = "tools"))]
mod popup;
#[cfg(not(feature = "tools"))]
mod keyboard;
#[cfg(all(feature = "launch-profile", not(feature = "tools")))]
mod launch;
#[cfg(not(feature = "tools"))]
mod refresh;

fn connected<'a>(fs: &'a mut Store) -> (Machine<'a>, Local, u64) {
    let mut env = super::super::environment(fs);
    let mut m = Machine::new(fs, false);
    m.start_display(&mut env).unwrap();
    assert!(env.iter().any(|x| x == "WAYLAND_DISPLAY=wayland-0"));
    assert!(m.start_display(&mut env).is_err());
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let stream = connect(&mut m, p).unwrap();
    (m, stream, p)
}

fn connect(m: &mut Machine<'_>, p: u64) -> crate::runtime::Result<Local> {
    let name = b"\x01\0/run/user/1000/wayland-0\0";
    m.vm.write(p, name)?;
    let address = Address::read(&m.vm, &m.fs, "/home", p, name.len() as u64, false)?;
    Named::new(1)?.connect(&m.domain, address, m.family.actor())
}

fn output(m: &mut Machine<'_>, stream: &Local) -> Vec<u8> {
    let mut cx = Pixels {
        fs: &m.fs,
        memory: &m.vm,
        family: &m.family,
        locks: &mut m.locks,
    };
    m.display.as_mut().unwrap().pump(&mut cx, false);
    let mut reply = vec![0; 4096];
    let n = match stream.recv(&mut reply, false) {
        Err(11) => 0,
        other => other.unwrap(),
    };
    reply.truncate(n);
    reply
}

fn send(stream: &Local, fields: &[wire::Arg<'_>], object: u32, opcode: u16) {
    let mut bytes = Vec::new();
    event(&mut bytes, object, opcode, fields).unwrap();
    assert_eq!(stream.enqueue(&bytes, vec![], 1), Ok(bytes.len() as u64));
}

#[test]
fn quiet_clients_reserve_slots_until_disconnect() {
    let mut fs = Store::new();
    let (mut m, first, p) = connected(&mut fs);
    m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
    m.service_display();
    let mut peers = vec![first];
    for _ in 1..MAX_CLIENTS {
        peers.push(connect(&mut m, p).unwrap());
    }
    // Queued handshakes reserve slots even before the next service turn.
    assert_eq!(connect(&mut m, p).err(), Some(111));
    m.service_display();
    m.service_display();
    assert_eq!(connect(&mut m, p).err(), Some(111));
    drop(peers.pop());
    m.service_display();
    let replacement = connect(&mut m, p).unwrap();
    send(&replacement, &[Word(2)], 1, 0);
    assert!(!output(&mut m, &replacement).is_empty());
    let display = m.display.as_ref().unwrap();
    assert_eq!(display.clients.len(), MAX_CLIENTS);
    let stats = display.frame.metrics.as_ref().unwrap();
    assert_eq!(stats.connected, MAX_CLIENTS as u64 + 1);
    assert_eq!((stats.requests, stats.errors), (1, 0));
}

#[test]
fn blocked_sync_reply_resumes_without_another_request() {
    use crate::runtime::unix::MAX_QUEUED;

    let mut fs = Store::new();
    let (mut m, stream, _) = connected(&mut fs);
    m.service_display();
    let client = &m.display.as_ref().unwrap().clients[0];
    let mut full = vec![0; MAX_QUEUED];
    assert_eq!(
        client.socket.enqueue(&full, vec![], 1),
        Ok(MAX_QUEUED as u64)
    );
    send(&stream, &[Word(2)], 1, 0);
    m.service_display();
    assert_eq!(stream.recv(&mut full, false), Ok(MAX_QUEUED));
    let mut reply = Vec::new();
    event(&mut reply, 2, 0, &[Word(1)]).unwrap();
    event(&mut reply, 1, 1, &[Word(2)]).unwrap();
    assert_eq!(output(&mut m, &stream), reply);
    assert!(output(&mut m, &stream).is_empty());
}

fn begin(m: &mut Machine<'_>, stream: &Local) {
    configure(m, stream, false)
}

fn configure(m: &mut Machine<'_>, stream: &Local, decorate: bool) {
    let display = m.display.as_ref().unwrap();
    let activated = display.client_frame;
    #[cfg(not(feature = "tools"))]
    let activated = activated || (display.interactive && display.keymap.is_some());
    check_configure(m, stream, decorate, activated);
}

fn check_configure(m: &mut Machine<'_>, stream: &Local, decorate: bool, activated: bool) {
    send(stream, &[Word(2)], 1, 1);
    for (name, class, version, id) in [
        (1, "wl_compositor", 4, 3),
        (2, "wl_shm", 1, 4),
        (5, "xdg_wm_base", 1, 5),
        (3, "wl_output", 2, 6),
    ] {
        send(
            stream,
            &[Word(name), Text(class), Word(version), Word(id)],
            2,
            0,
        );
    }
    send(stream, &[Word(7)], 3, 0);
    send(stream, &[Word(8), Word(7)], 5, 2);
    send(stream, &[Word(9)], 8, 1);
    if decorate {
        send(
            stream,
            &[
                Word(6),
                Text("zxdg_decoration_manager_v1"),
                Word(1),
                Word(15),
            ],
            2,
            0,
        );
        send(stream, &[Word(16), Word(9)], 15, 1);
        send(stream, &[Word(1)], 16, 1);
    }
    send(stream, &[], 7, 6);
    let response = output(m, stream);
    let mut mode = None;
    let mut extent = None;
    let mut serial = None;
    let mut at = 0;
    while let Some((mut r, used)) = Request::read(&response[at..]).unwrap() {
        if (r.id, r.opcode) == (16, 0) {
            mode = Some(r.word().unwrap());
            r.done().unwrap();
        } else if (r.id, r.opcode) == (9, 0) {
            assert_eq!(extent, None);
            extent = Some([r.word().unwrap(), r.word().unwrap()]);
            if activated {
                assert_eq!(r.word().unwrap(), 4);
                assert_eq!(r.word().unwrap(), 4);
            } else {
                assert_eq!(r.word().unwrap(), 0);
            }
            r.done().unwrap();
        } else if (r.id, r.opcode) == (8, 0) {
            let expected = if m.display.as_ref().unwrap().client_frame { 1 } else { 2 };
            assert_eq!(mode, decorate.then_some(expected));
            serial = Some(r.word().unwrap());
            r.done().unwrap();
        }
        at += used;
    }
    let client = m.display.as_ref().unwrap().client_frame;
    assert_eq!(extent, Some(if client { [720, 504] } else { [960, 600] }));
    assert_eq!(serial, Some(1));
}

fn shared(m: &mut Machine<'_>, p: u64) -> (u64, u64) {
    m.vm.write(p, b"pixels\0").unwrap();
    let fd = m.files(319, [p, 1, 0, 0, 0, 0]).unwrap();
    m.files(77, [fd, 8192, 0, 0, 0, 0]).unwrap();
    let addr = m.mmap([0, 8192, 3, 1, fd, 0]).unwrap();
    (fd, addr)
}

fn pool_for(m: &mut Machine<'_>, fd: u64) -> Pool {
    let fd = m.capture(fd as i32).unwrap();
    let mut cx = Pixels {
        fs: &m.fs,
        memory: &m.vm,
        family: &m.family,
        locks: &mut m.locks,
    };
    Pool::open(fd, 8192, &mut cx).unwrap()
}

#[test]
fn surface_commit_reads_sent_inode_after_fd_reuse_and_pool_destruction() {
    let mut fs = Store::new();
    let (mut m, stream, p) = connected(&mut fs);
    assert!(m.display.as_ref().unwrap().frame.metrics.is_none());
    m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
    begin(&mut m, &stream);
    send(&stream, &[Word(1)], 8, 4);
    let (fd, addr) = shared(&mut m, p);
    let mut create = Vec::new();
    event(&mut create, 4, 0, &[Word(10), Word(8192)]).unwrap();
    stream
        .enqueue(&create[..6], vec![m.capture(fd as i32).unwrap()], 1)
        .unwrap();
    assert!(output(&mut m, &stream).is_empty());
    assert!(m.close_fd(fd as i32));
    let (replacement, other) = shared(&mut m, p);
    assert_eq!(replacement, fd);
    m.vm.write(other + 4092, &[255; 20]).unwrap();
    m.vm.write(
        addr + 4092,
        &[
            1, 2, 3, 255, 4, 5, 6, 255, 99, 99, 99, 99, 7, 8, 9, 255, 10, 11, 12, 255,
        ],
    )
    .unwrap();
    m.vm.protect(addr + 4096, 4096, 1).unwrap();
    stream.enqueue(&create[6..], vec![], 1).unwrap();
    send(
        &stream,
        &[Word(11), Word(4092), Word(2), Word(2), Word(12), Word(0)],
        10,
        0,
    );
    send(&stream, &[], 10, 1);
    send(&stream, &[Word(11), Word(0), Word(0)], 7, 1);
    send(&stream, &[Word(12)], 7, 3);
    send(&stream, &[], 7, 6);
    let mut expected = Vec::new();
    event(&mut expected, 7, 0, &[Word(6)]).unwrap();
    event(&mut expected, 11, 0, &[]).unwrap();
    // A second commit in this slice still needs its own release and callback.
    send(&stream, &[Word(11), Word(0), Word(0)], 7, 1);
    send(&stream, &[Word(13)], 7, 3);
    send(&stream, &[], 7, 6);
    let reply = output(&mut m, &stream);
    assert!(reply.windows(expected.len()).any(|w| w == expected));
    let mut at = 0;
    let mut callbacks = Vec::new();
    let mut releases = 0;
    while let Some((r, n)) = Request::read(&reply[at..]).unwrap() {
        match (r.id, r.opcode) {
            (12 | 13, 0) => callbacks.push(r.id),
            (11, 0) => releases += 1,
            _ => {}
        }
        at += n;
    }
    assert_eq!(callbacks, [12, 13]);
    assert_eq!(releases, 2);
    let stats = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
    assert_eq!((stats.connected, stats.errors), (1, 0));
    assert!(stats.requests > 2);
    assert_eq!((stats.commits, stats.bytes, stats.replaced), (2, 40, 1));
    // A client may immediately overwrite the buffer after release. Pixels
    // must have been copied already, even though conversion is deferred.
    m.vm.write(addr + 4092, &[0; 4]).unwrap();
    let frame = m.display.as_mut().unwrap().frame.take().unwrap();
    assert_eq!((frame.width, frame.height), (2, 2));
    assert_eq!(frame.rgb, [3, 2, 1, 6, 5, 4, 9, 8, 7, 12, 11, 10]);
    assert!(output(&mut m, &stream).is_empty());

    // Trailing payload is not a valid commit. It must not become visible.
    send(&stream, &[Word(11), Word(0), Word(0)], 7, 1);
    send(&stream, &[Word(77)], 7, 6);
    output(&mut m, &stream);
    assert!(m.display.as_ref().unwrap().frame.is_none());
    assert!(m.display.as_ref().unwrap().clients.is_empty());
    let stats = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
    assert_eq!((stats.commits, stats.errors), (2, 1));
    assert!(stats.last.is_some());
}

#[cfg(feature = "source-child-proof")]
#[test]
fn first_display_rejection_is_bounded_and_survives_later_disconnects() {
    let mut fs = Store::new();
    let (mut m, stream, p) = connected(&mut fs);
    m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
    begin(&mut m, &stream);
    send(&stream, &[Word(42)], 8, 4);
    output(&mut m, &stream);
    let second = connect(&mut m, p).unwrap();
    send(&second, &[], 0x7fff_fffe, 65535);
    output(&mut m, &second);
    let stats = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
    assert_eq!(stats.errors, 2);
    assert_eq!(stats.rejection, Some([17, 4, 4]));
    assert_eq!(stats.last, Some("unknown object ID"));
    assert_eq!(rejection::request(&Object::Display, 65535, "other"), [1, 32, 0]);
}

#[cfg(feature = "source-child-proof")]
#[test]
fn display_wire_failure_has_no_object_or_opcode() {
    let mut fs = Store::new();
    let (mut m, stream, _) = connected(&mut fs);
    m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
    send(&stream, &[Word(77)], 0x1234, 7);
    output(&mut m, &stream);
    let stats = m.display.as_ref().unwrap().frame.metrics.as_ref().unwrap();
    assert_eq!(stats.rejection, Some([0, 0, 1]));
}

#[test]
fn bad_serial_drops_only_its_session_and_cannot_export_bytes() {
    let mut fs = Store::new();
    let (mut m, stream, _) = connected(&mut fs);
    begin(&mut m, &stream);
    send(&stream, &[Word(42)], 8, 4);
    output(&mut m, &stream);
    assert!(m.display.as_ref().unwrap().clients.is_empty());
    assert!(m.display.as_ref().unwrap().frame.is_none());
    assert_ne!(stream.ready() & HUP, 0);
}

#[test]
fn display_requires_a_readable_file_and_a_matching_live_mapping() {
    let mut fs = Store::new();
    let (mut m, _, p) = connected(&mut fs);
    assert!(m.capture(0).unwrap().into_display_file().is_err());
    let eventfd = m.event_syscall(290, [0; 6]).unwrap();
    assert!(
        m.capture(eventfd as i32)
            .unwrap()
            .into_display_file()
            .is_err()
    );
    m.vm.write(p, b"write-only\0").unwrap();
    let wo = m.files(2, [p, 0x41, 0o600, 0, 0, 0]).unwrap();
    assert!(m.capture(wo as i32).unwrap().into_display_file().is_err());
    let (fd, addr) = shared(&mut m, p);
    let pool = pool_for(&mut m, fd);
    let flag = pool.buffer([0, 2, 1, 8, 1]).unwrap();
    let sample = |m: &mut Machine<'_>| {
        flag.sample(&mut Pixels {
            fs: &m.fs,
            memory: &m.vm,
            family: &m.family,
            locks: &mut m.locks,
        })
    };
    m.vm.protect(addr, 4096, 0).unwrap();
    assert!(sample(&mut m).is_err());
    m.vm.protect(addr, 4096, 3).unwrap();
    m.vm.write(addr, &[5, 6, 7, 0, 8, 9, 10, 0]).unwrap();
    assert_eq!(sample(&mut m).unwrap().rgb, [7, 6, 5, 10, 9, 8]);
    let alpha = pool.buffer([0, 2, 1, 8, 0]).unwrap();
    m.vm.write(addr, &[0, 0, 0, 0, 1, 2, 3, 128]).unwrap();
    let image = alpha
        .sample(&mut Pixels {
            fs: &m.fs,
            memory: &m.vm,
            family: &m.family,
            locks: &mut m.locks,
        })
        .unwrap();
    assert_eq!(image.rgb, [24, 26, 30, 15, 15, 16]);
    m.files(77, [fd, 4, 0, 0, 0, 0]).unwrap();
    assert!(sample(&mut m).is_err());
}

fn sample_pixels(m: &mut Machine<'_>, buffer: &shm::Buffer) -> Result<Frame> {
    buffer.sample(&mut Pixels {
        fs: &m.fs,
        memory: &m.vm,
        family: &m.family,
        locks: &mut m.locks,
    })
}

fn unmap_pixels(m: &mut Machine<'_>, addr: u64, bytes: u64) {
    let mut r = crate::context::Registers { rax: 11, ..Default::default() };
    assert_eq!(m.syscall(&mut r, [addr, bytes, 0, 0, 0, 0]), Ok(0));
}

#[test]
fn pool_keeps_flushed_pixels_after_unmap_and_last_client_close() {
    let mut fs = Store::new();
    let (mut m, _, p) = connected(&mut fs);
    let (fd, addr) = shared(&mut m, p);
    let pool = pool_for(&mut m, fd);
    let source = pool.buffer([4092, 2, 1, 8, 1]).unwrap();
    m.vm.write(addr + 4092, &[1, 2, 3, 0, 4, 5, 6, 0]).unwrap();
    unmap_pixels(&mut m, addr, 4096);
    // A partially mapped buffer must not mix two versions.
    assert!(sample_pixels(&mut m, &source).is_err());
    unmap_pixels(&mut m, addr + 4096, 4096);
    assert!(m.close_fd(fd as i32));
    let (new, other) = shared(&mut m, p);
    assert_eq!(new, fd);
    m.vm.write(other + 4092, &[255; 8]).unwrap();
    drop(pool);
    assert_eq!(sample_pixels(&mut m, &source).unwrap().rgb, [3, 2, 1, 6, 5, 4]);
}

#[test]
fn display_accepts_pwrite_at_offset_without_a_client_mapping() {
    let mut fs = Store::new();
    let (mut m, _, p) = connected(&mut fs);
    m.vm.write(p, b"pixels\0").unwrap();
    let fd = m.files(319, [p, 1, 0, 0, 0, 0]).unwrap();
    m.files(77, [fd, 8192, 0, 0, 0, 0]).unwrap();
    let source = pool_for(&mut m, fd).buffer([88, 1, 1, 4, 1]).unwrap();
    m.vm.write(p, &[44, 55, 66, 0]).unwrap();
    assert_eq!(m.files(18, [fd, p, 4, 88, 0, 0]), Ok(4));
    assert_eq!(sample_pixels(&mut m, &source).unwrap().rgb, [66, 55, 44]);
    m.files(77, [fd, 91, 0, 0, 0, 0]).unwrap();
    assert!(sample_pixels(&mut m, &source).is_err());
}

#[test]
fn stopped_renderer_supplies_current_pixels_after_submitter_reuses_its_address() {
    let mut fs = Store::new();
    let (mut m, _, p) = connected(&mut fs);
    let (fd, addr) = shared(&mut m, p);
    let buffer = pool_for(&mut m, fd).buffer([4092, 2, 1, 8, 1]).unwrap();
    m.vm.write(addr + 4092, &[11; 8]).unwrap();
    let mut r = crate::context::Registers::default();
    let child = m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
    r.rax = child;
    // The producer owns the only remaining mapping. Do not sample
    // the stored bytes or the submitter’s new private page at the same VA.
    unmap_pixels(&mut m, addr, 8192);
    assert_eq!(m.mmap([addr, 8192, 3, 0x32, u64::MAX, 0]), Ok(addr));
    m.vm.write(addr + 4092, &[99; 8]).unwrap();
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), child);
    m.vm.write(addr + 4092, &[1, 2, 3, 0, 4, 5, 6, 0]).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    let captured = sample_pixels(&mut m, &buffer).unwrap();
    assert_eq!(captured.rgb, [3, 2, 1, 6, 5, 4]);
    assert_eq!(m.vm.read(addr + 4092, 8).unwrap(), [99; 8]);
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.family.pid(), child);
    m.vm.write(addr + 4092, &[44; 8]).unwrap();
    m.vm.protect(addr + 4096, 4096, 0).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert!(sample_pixels(&mut m, &buffer).is_err());
    assert_eq!(captured.rgb, [3, 2, 1, 6, 5, 4]);
}

#[test]
fn malformed_pool_extents_fail_before_any_frame_allocation() {
    let mut fs = Store::new();
    let (mut m, _, p) = connected(&mut fs);
    let (fd, _) = shared(&mut m, p);
    let mut pool = pool_for(&mut m, fd);
    for size in [0, 1, 8192, 8193, u32::MAX] {
        let mut cx = Pixels {
            fs: &m.fs,
            memory: &m.vm,
            family: &m.family,
            locks: &mut m.locks,
        };
        assert!(pool.grow(size, &mut cx).is_err());
    }
    for shape in [
        [0, 1, 0, 4, 0],
        [0, 2, 1, 4, 0],
        [0, 1, 1, 4, 2],
        [0, 1, 4, u32::MAX - 3, 0],
        [8188, 2, 1, 8, 0],
        [1, 1, 1, 4, 0],
        [u32::MAX - 3, 1, 1, 4, 0],
        [0, 1281, 1, 5124, 0],
    ] {
        assert!(pool.buffer(shape).is_err());
    }
    let mut raw = [0u8; 4];
    assert!(m.vm.read_shared_range(0, 0, &mut raw).is_err());
    assert!(m.vm.read_shared_range(3, u64::MAX, &mut raw).is_err());
}

#[test]
fn pointer_requires_a_live_presented_extent_and_preserves_logical_pixels() {
    let mut fs = Store::new();
    let (mut m, stream, _) = connected(&mut fs);
    let display = m.display.as_mut().unwrap();
    display.interactive = true;
    for client in &mut display.clients {
        client.interactive = true;
    }
    begin(&mut m, &stream);
    send(
        &stream,
        &[Word(4), Text("wl_seat"), Word(4), Word(12)],
        2,
        0,
    );
    send(&stream, &[Word(13)], 12, 0);
    output(&mut m, &stream);
    let display = m.display.as_mut().unwrap();
    let owner = Rc::new((60, 33));
    let Some(Object::Surface(s)) = display.clients[0].objects.get_mut(&7) else {
        panic!()
    };
    s.owner = Some(owner.clone());
    assert!(!display.click(&Rc::new((60, 33)), 0, 0).unwrap());
    assert!(!display.click(&owner, 60, 0).unwrap());
    assert!(!display.click(&owner, 1, 33).unwrap());
    assert!(display.click(&owner, 50, 31).unwrap());
    let reply = output(&mut m, &stream);
    let mut at = 0;
    let mut previous = 0;
    for opcode in [0, 2, 3, 3] {
        let (mut msg, len) = Request::read(&reply[at..]).unwrap().unwrap();
        assert_eq!((msg.id, msg.opcode), (13, opcode));
        let first = msg.word().unwrap();
        if opcode != 2 {
            assert!(first > previous);
            previous = first;
        }
        match opcode {
            0 | 2 => {
                if opcode == 0 {
                    assert_eq!(msg.word(), Ok(7));
                }
                assert_eq!((msg.word(), msg.word()), (Ok(50 << 8), Ok(31 << 8)));
            }
            3 => {
                let _ms = msg.word().unwrap();
                assert_eq!(msg.word(), Ok(0x110));
                assert_eq!(msg.word(), Ok(if at + len == reply.len() { 0 } else { 1 }));
            }
            _ => unreachable!(),
        }
        msg.done().unwrap();
        at += len;
    }
    assert_eq!(at, reply.len());
    send(&stream, &[Word(0), Word(0), Word(0)], 7, 1);
    send(&stream, &[], 7, 6);
    output(&mut m, &stream);
    assert!(!m.display.as_mut().unwrap().click(&owner, 50, 31).unwrap());
}

#[test]
fn display_without_input_never_exposes_a_pointer() {
    let mut fs = Store::new();
    let (mut m, stream, _) = connected(&mut fs);
    begin(&mut m, &stream);
    send(
        &stream,
        &[Word(4), Text("wl_seat"), Word(4), Word(12)],
        2,
        0,
    );
    let reply = output(&mut m, &stream);
    let (mut msg, _) = Request::read(&reply).unwrap().unwrap();
    assert_eq!((msg.id, msg.opcode, msg.word()), (12, 0, Ok(0)));
    send(&stream, &[Word(13)], 12, 0);
    output(&mut m, &stream);
    assert!(m.display.as_ref().unwrap().clients.is_empty());
}

#[test]
fn desktop_owns_the_title_bar_and_client_must_release_the_decoration_first() {
    for release in [true, false] {
        let mut fs = Store::new();
        let (mut m, stream, _) = connected(&mut fs);
        m.display.as_mut().unwrap().interactive = true;
        configure(&mut m, &stream, true);
        send(&stream, &[Word(1)], 8, 4);
        send(&stream, &[], 15, 0);
        send(&stream, &[], 16, 2);
        if release {
            send(&stream, &[], 16, 0);
        }
        send(&stream, &[], 9, 0);
        output(&mut m, &stream);
        assert_eq!(
            m.display.as_ref().unwrap().clients.len(),
            usize::from(release)
        );
    }
}

#[test]
fn hidden_capture_cannot_bind_the_interactive_decoration_extension() {
    let mut fs = Store::new();
    let (mut m, stream, _) = connected(&mut fs);
    begin(&mut m, &stream);
    send(
        &stream,
        &[
            Word(6),
            Text("zxdg_decoration_manager_v1"),
            Word(1),
            Word(15),
        ],
        2,
        0,
    );
    output(&mut m, &stream);
    assert!(m.display.as_ref().unwrap().clients.is_empty());
}

#[test]
fn presentation_reuses_capacity_and_preserves_a_pending_frame_on_read_failure() {
    let mut fs = Store::new();
    let (mut m, _, p) = connected(&mut fs);
    let (fd, addr) = shared(&mut m, p);
    let pool = pool_for(&mut m, fd);
    let source = pool.buffer([0, 2, 1, 8, 1]).unwrap();
    let mut queue = Queue::default();
    queue.metrics = Some(Box::default());
    let commit = |m: &mut Machine<'_>, queue: &mut Queue| {
        queue
            .commit(
                &source,
                &mut Pixels {
                    fs: &m.fs,
                    memory: &m.vm,
                    family: &m.family,
                    locks: &mut m.locks,
                },
            )
            .map(|_| ())
    };
    m.vm.write(addr, &[0, 1, 2, 3, 4, 5, 6, 7]).unwrap();
    commit(&mut m, &mut queue).unwrap();
    let frame = queue.take().unwrap();
    assert_eq!(frame.rgb, [2, 1, 0, 6, 5, 4]);
    let storage = frame.rgb.as_ptr();
    queue.recycle(frame.rgb);
    m.vm.write(addr, &[9; 8]).unwrap();
    commit(&mut m, &mut queue).unwrap();
    m.vm.protect(addr, 4096, 0).unwrap();
    assert!(commit(&mut m, &mut queue).is_err());
    let frame = queue.take().unwrap();
    assert_eq!(frame.rgb.as_ptr(), storage);
    assert_eq!(frame.rgb, [9; 6]);
    assert!(queue.is_none());
    let stats = queue.metrics.unwrap();
    assert_eq!((stats.commits, stats.reused, stats.replaced), (2, 1, 0));
}

/// Measure CPU work on a synthetic 978x618 XRGB wl_shm stream. Do not
/// interpret host timing as a guarantee about UI or guest frame rates.
#[test]
#[ignore = "manual comparison of immediate versus deferred conversion"]
fn conversion_cost_per_presentation() {
    use core::hint::black_box;
    let mut fs = Store::new();
    let (mut m, _, p) = connected(&mut fs);
    const W: u32 = 978;
    const H: u32 = 618;
    const LEN: u32 = W * H * 4;
    m.vm.write(p, b"rgb\0").unwrap();
    let fd = m.files(319, [p, 1, 0, 0, 0, 0]).unwrap();
    m.files(77, [fd, LEN as u64, 0, 0, 0, 0]).unwrap();
    let addr = m.mmap([0, LEN as u64, 3, 1, fd, 0]).unwrap();
    let pixels = (0..LEN).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    m.vm.write(addr, &pixels).unwrap();
    let file = m.capture(fd as i32).unwrap();
    let mut cx = Pixels {
        fs: &m.fs,
        memory: &m.vm,
        family: &m.family,
        locks: &mut m.locks,
    };
    let pool = Pool::open(file, LEN, &mut cx).unwrap();
    let buffer = pool.buffer([0, W, H, W * 4, 1]).unwrap();
    let mut queue = Queue::default();
    let image = buffer.sample(&mut cx).unwrap();
    queue.commit(&buffer, &mut cx).unwrap();
    let previous = queue.take().unwrap();
    assert_eq!(image.rgb, previous.rgb);
    queue.recycle(previous.rgb);
    for depth in [1, 3] {
        let mut batches = [Vec::new(), Vec::new()];
        for iteration in 0..20 {
            for which in [iteration % 2, 1 - iteration % 2] {
                let start = Instant::now();
                if which == 0 {
                    let mut previous = None;
                    for _ in 0..depth {
                        previous = Some(black_box(buffer.sample(&mut cx).unwrap()));
                    }
                    black_box(previous.unwrap());
                } else {
                    for _ in 0..depth {
                        queue.commit(&buffer, &mut cx).unwrap();
                    }
                    let frame = black_box(queue.take().unwrap());
                    queue.recycle(frame.rgb);
                }
                batches[which].push(start.elapsed().as_nanos());
            }
        }
        for batch in &mut batches {
            batch.sort_unstable();
        }
        std::eprintln!(
            "978x618 commits={depth} trials=20 immediate_median_ns={} deferred_median_ns={}",
            batches[0][10], batches[1][10]
        );
    }
}
