use super::{
    notice::Center,
    wire::{Message, Reader, Writer},
    *,
};
const GUID: &str = "0123456789abcdef0123456789abcdef";
const AUTH: &[u8] = b"\0AUTH EXTERNAL 31303030\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n";

#[derive(Default)]
struct TestCenter {
    posted: Vec<(u32, String, String)>,
    closed: Vec<u32>,
    deny: bool,
}

impl Center for TestCenter {
    fn post(&mut self, replaces: u32, title: &str, body: &str) -> core::result::Result<u32, i64> {
        if self.deny {
            return Err(-5);
        }
        self.posted.push((replaces, title.into(), body.into()));
        Ok(71)
    }
    fn close(&mut self, id: u32) -> core::result::Result<(), i64> {
        if self.deny {
            return Err(-5);
        }
        self.closed.push(id);
        Ok(())
    }
}

fn call(serial: u32, member: &str, signature: &str, bytes: Writer) -> Vec<u8> {
    let mut header = Writer::header(1, serial);
    header.0[2] = 0;
    if member == "Hello" {
        header.field(1, "/org/freedesktop/DBus");
        header.field(2, "org.freedesktop.DBus");
        header.field(6, "org.freedesktop.DBus");
    } else {
        header.field(1, notice::PATH);
        header.field(2, notice::NAME);
        header.field(6, notice::NAME);
    }
    header.field(3, member);
    header.finish(signature, bytes)
}

fn notification(id: u32, title: &str, body: &str) -> Vec<u8> {
    let mut out = Writer::default();
    out.string("an untrusted app label");
    out.u32(id);
    out.string("/untrusted/icon");
    out.string(title);
    out.string(body);
    out.strings(&["default", "ignore"]);
    out.u32(0);
    out.align(8);
    out.u32(u32::MAX);
    call(2, "Notify", "susssasa{sv}i", out)
}

fn handle(session: &mut Session, center: &mut TestCenter, bytes: &[u8]) {
    session.output.clear();
    for packet in bytes.chunks(3) {
        session.receive(packet, GUID, center).unwrap();
    }
}

fn connected(center: &mut TestCenter) -> Session {
    let mut session = Session::new(1);
    handle(&mut session, center, AUTH);
    assert!(
        session
            .output
            .starts_with(format!("OK {GUID}\r\nERROR ").as_bytes())
    );
    handle(
        &mut session,
        center,
        &call(1, "Hello", "", Writer::default()),
    );
    assert_acquired(&session.output, 1, ":1.1");
    session
}

fn assert_acquired(output: &[u8], serial: u32, own: &str) {
    let n = wire::length(output).unwrap().unwrap();
    let reply = Message::parse(&output[..n]).unwrap();
    let signal = Message::parse(&output[n..]).unwrap();
    assert_eq!((reply.kind, reply.reply, reply.signature), (2, serial, "s"));
    assert_eq!((signal.kind, signal.reply, signal.signature), (4, 0, "s"));
    assert_eq!(signal.serial, reply.serial + 1);
    assert_eq!(signal.path, "/org/freedesktop/DBus");
    assert_eq!(signal.interface, "org.freedesktop.DBus");
    assert_eq!(signal.member, "NameAcquired");
    for message in [reply, signal] {
        assert_eq!(message.dest, own);
        let mut body = Reader::new(message.body);
        assert_eq!(body.string(), Ok(own));
        assert!(body.done());
    }
}

#[test]
fn only_an_accepted_hello_acquires_its_own_name_once() {
    let mut center = TestCenter::default();
    let mut client = Session::new(25);
    handle(&mut client, &mut center, AUTH);
    let mut invalid = Writer::default();
    invalid.string("unrelated");
    handle(&mut client, &mut center, &call(2, "Hello", "s", invalid));
    assert_eq!(Message::parse(&client.output).unwrap().kind, 3);
    let mut hello = call(3, "Hello", "", Writer::default());
    hello[2] = 1;
    handle(&mut client, &mut center, &hello);
    assert_acquired(&client.output, 3, ":1.25");
    handle(
        &mut client,
        &mut center,
        &call(4, "Hello", "", Writer::default()),
    );
    assert_eq!(Message::parse(&client.output).unwrap().kind, 3);
    let mut silent = call(5, "GetCapabilities", "", Writer::default());
    silent[2] = 1;
    handle(&mut client, &mut center, &silent);
    assert!(client.output.is_empty());
    assert!(center.posted.is_empty());
}

#[test]
fn split_auth_wire_no_fds_one_application_may_update_and_close() {
    let mut center = TestCenter::default();
    let mut client = connected(&mut center);
    handle(
        &mut client,
        &mut center,
        &notification(0, "Анна", "Мой текст\nв две строки"),
    );
    let response = Message::parse(&client.output).unwrap();
    assert_eq!(
        (response.kind, response.reply, response.signature),
        (2, 2, "u")
    );
    assert_eq!(Reader::new(response.body).u32(), Ok(71));
    handle(&mut client, &mut center, &notification(71, "Update", "Ok"));
    assert_eq!(
        center.posted,
        [
            (0, "Анна".into(), "Мой текст\nв две строки".into()),
            (71, "Update".into(), "Ok".into())
        ]
    );
    let mut other = connected(&mut center);
    handle(
        &mut other,
        &mut center,
        &notification(71, "Other", "forbidden"),
    );
    assert_eq!(Message::parse(&other.output).unwrap().kind, 3);
    assert_eq!(center.posted.len(), 2);
    let mut body = Writer::default();
    body.u32(71);
    let close = call(3, "CloseNotification", "u", body);
    handle(&mut other, &mut center, &close);
    assert_eq!(Message::parse(&other.output).unwrap().kind, 3);
    handle(&mut client, &mut center, &close);
    let end = wire::length(&client.output).unwrap().unwrap();
    assert_eq!(Message::parse(&client.output[..end]).unwrap().reply, 3);
    let signal = Message::parse(&client.output[end..]).unwrap();
    assert_eq!(
        (signal.kind, signal.member, signal.signature),
        (4, "NotificationClosed", "uu")
    );
    assert_eq!(signal.body, [71, 0, 0, 0, 3, 0, 0, 0]);
    handle(&mut client, &mut center, &close);
    assert_eq!(Message::parse(&client.output).unwrap().kind, 3);
    assert_eq!(center.closed, [71]);
}

#[test]
fn malformed_or_denied_requests_do_not_claim_success() {
    let mut center = TestCenter::default();
    let mut client = connected(&mut center);
    let mut damaged = notification(0, "Size", "x");
    let len = damaged.len();
    damaged[len - 8..len - 4].fill(0xff);
    for req in [
        notification(0, &"я".repeat(81), ""),
        notification(0, "A", &"б".repeat(513)),
        notification(0, "  ", "x"),
        damaged,
        call(4, "Notify", "s", Writer::default()),
        call(6, "CloseNotification", "u", Writer::default()),
    ] {
        handle(&mut client, &mut center, &req);
        assert_eq!(Message::parse(&client.output).unwrap().kind, 3);
    }
    center.deny = true;
    handle(&mut client, &mut center, &notification(0, "A", "B"));
    assert_eq!(Message::parse(&client.output).unwrap().kind, 3);
    assert!(center.posted.is_empty());
}

#[test]
fn invalid_peer_auth_header_sizes_and_descriptors_fail_closed() {
    let mut session = Session::new(1);
    let mut center = TestCenter::default();
    session
        .receive(b"\0AUTH EXTERNAL 30\r\n", GUID, &mut center)
        .unwrap();
    assert_eq!(session.output, b"REJECTED EXTERNAL\r\n");
    assert!(session.receive(&[b'X'; 1024], GUID, &mut center).is_err());
    let mut other = Session::new(2);
    other.receive(AUTH, GUID, &mut center).unwrap();
    assert!(
        other
            .receive(&notification(0, "A", "B"), GUID, &mut center)
            .is_err()
    );
    for offset in [4, 12] {
        let mut payload = notification(0, "A", "B");
        payload[offset..offset + 4].fill(255);
        assert_eq!(wire::length(&payload[..16]), Err(()));
    }
    let mut req = Writer::header(1, 1);
    req.0.push(9);
    req.signature("u");
    req.u32(1);
    assert!(Message::parse(&req.finish("", Writer::default())).is_err());
    let valid = notification(0, "A", "B");
    for n in 0..valid.len() {
        assert!(Message::parse(&valid[..n]).is_err());
    }
    assert!(center.posted.is_empty());
}

#[test]
fn independent_namespace_no_file_overwrite_and_no_host_bus() {
    let mut ns = Namespace::default();
    let mut fs = Store::new();
    let mut env = Vec::new();
    fs.insert(PATH, vec![7]);
    assert!(Bus::start(&mut ns, &fs, &mut env).is_none());
    assert!(env.is_empty());
    fs.files.remove(PATH);
    let service = Bus::start(&mut ns, &fs, &mut env).unwrap();
    assert!(ns.contains(PATH));
    assert_eq!(env, [format!("DBUS_SESSION_BUS_ADDRESS=unix:path={PATH}")]);
    assert!(Bus::start(&mut ns, &fs, &mut Vec::new()).is_none());
    let mut other = Namespace::default();
    assert!(!other.contains(PATH));
    assert!(Bus::start(&mut other, &fs, &mut env).is_none());
    assert!(Bus::start(&mut other, &fs, &mut Vec::new()).is_some());
    drop(service);
}

#[test]
fn busy_private_bus_refuses_before_connect_then_reclaims_departed_clients() {
    use crate::runtime::{Machine, domain::Address};

    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let mut service = Bus::start(&mut m.domain, &m.fs, &mut Vec::new()).unwrap();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let name = format!("\x01\0{PATH}\0");
    m.vm.write(p, name.as_bytes()).unwrap();
    let connect = |socket: &mut Named| {
        let address = Address::read(&m.vm, &m.fs, "/home", p, name.len() as u64, false).unwrap();
        socket.connect(&m.domain, address, 1)
    };
    let mut peers = Vec::new();
    for _ in 0..CLIENTS - 1 {
        let stream = connect(&mut Named::new(1).unwrap()).unwrap();
        stream.enqueue(AUTH, vec![], 1).unwrap();
        peers.push(stream);
        service.pump();
    }
    // The final slot is already reserved for a pending handshake.
    peers.push(connect(&mut Named::new(1).unwrap()).unwrap());
    let mut overflow = Named::new(1).unwrap();
    assert_eq!(connect(&mut overflow).err(), Some(111));
    service.pump();
    assert_eq!(service.clients.len(), CLIENTS);
    assert_eq!(connect(&mut overflow).err(), Some(111));
    drop(peers.remove(0));
    service.pump();
    let new = connect(&mut overflow).unwrap();
    new.enqueue(AUTH, vec![], 1).unwrap();
    service.pump();
    assert_eq!(service.clients.len(), CLIENTS);
    assert_ne!(new.ready() & IN, 0);
    assert_eq!(new.ready() & HUP, 0);
    assert_eq!(service.accepted(), 0);
}

#[test]
fn stream_carries_hello_and_notifications_without_shared_descriptors() {
    let (guest, stream) = Local::connection(1, 1, 2).unwrap();
    let mut client = Client {
        stream,
        session: Session::new(3),
    };
    let mut center = TestCenter::default();
    let mut bytes = AUTH.to_vec();
    bytes.extend(call(1, "Hello", "", Writer::default()));
    bytes.extend(notification(0, "Host", "Body"));
    guest.enqueue(&bytes, vec![], 1).unwrap();
    client.pump(GUID, &mut center).unwrap();
    assert_eq!(center.posted.len(), 1);
    let mut output = [0; 4096];
    let n = guest.recv(&mut output, false).unwrap();
    assert!(n > 80 && output[..n].starts_with(b"OK "));
    drop(guest);
    assert_eq!(client.pump(GUID, &mut center), Err(()));
}

#[path = "peer_tests.rs"]
mod peer;

#[cfg(all(target_os = "linux", feature = "tools"))]
#[path = "interop.rs"]
mod interop;

fn portal_call(
    client: &mut Session,
    interface: &str,
    member: &str,
    sig: &str,
    args: Writer,
) -> Vec<u8> {
    let mut out = Writer::header(1, 13);
    out.0[2] = 0;
    out.field(1, portal::PATH);
    out.field(2, interface);
    out.field(6, portal::NAME);
    out.field(3, member);
    let mut center = TestCenter::default();
    handle(client, &mut center, &out.finish(sig, args));
    assert!(center.posted.is_empty() && center.closed.is_empty());
    core::mem::take(&mut client.output)
}

#[test]
fn portal_settings_are_read_only_and_use_the_documented_variant_depth() {
    const SETTINGS: &str = "org.freedesktop.portal.Settings";
    let mut client = connected(&mut TestCenter::default());
    let read = |client: &mut Session, member, group, key, extra| {
        let mut names = Writer::default();
        names.string(group);
        names.string(key);
        if extra {
            names.string("trailing");
        }
        portal_call(client, SETTINGS, member, "ss", names)
    };
    let group = "org.gnome.desktop.wm.preferences";
    for method in ["ReadOne", "Read"] {
        let bytes = read(&mut client, method, group, "button-layout", false);
        let msg = Message::parse(&bytes).unwrap();
        assert_eq!((msg.kind, msg.reply, msg.signature), (2, 13, "v"));
        let mut r = Reader::new(msg.body);
        if method == "Read" {
            assert_eq!(r.signature(), Ok("v"));
        }
        assert_eq!(r.signature(), Ok("s"));
        assert_eq!(r.string(), Ok(":"));
        assert!(r.done());
    }
    client.client_frame = true;
    let bytes = read(&mut client, "ReadOne", group, "button-layout", false);
    let msg = Message::parse(&bytes).unwrap();
    let mut r = Reader::new(msg.body);
    assert_eq!(r.signature(), Ok("s"));
    assert_eq!(r.string(), Ok(":minimize,maximize,close"));
    assert!(r.done());
    let mut other = connected(&mut TestCenter::default());
    let bytes = read(&mut other, "ReadOne", group, "button-layout", false);
    let msg = Message::parse(&bytes).unwrap();
    let mut r = Reader::new(msg.body);
    assert_eq!(r.signature(), Ok("s"));
    assert_eq!(r.string(), Ok(":"));
    for (method, group, key, extra) in [
        ("ReadOne", group, "button-layout", true),
        ("ReadOne", "untrusted", "button-layout", false),
        ("ReadOne", group, "theme", false),
        ("Set", group, "button-layout", false),
    ] {
        let bytes = read(&mut client, method, group, key, extra);
        assert_eq!(Message::parse(&bytes).unwrap().kind, 3);
    }
    let bytes = portal_call(
        &mut client,
        "org.freedesktop.portal.FileChooser",
        "OpenFile",
        "",
        Writer::default(),
    );
    assert_eq!(Message::parse(&bytes).unwrap().kind, 3);
}

#[test]
fn settings_read_all_handles_padding_empty_list_and_trailing_glob() {
    let mut client = connected(&mut TestCenter::default());
    for (patterns, include) in [
        (&[][..], true),
        (&[""][..], true),
        (&["*"][..], true),
        (&["a", "org.gnome.*"][..], true),
        (&["org.gnome.desktop.wm.preferences"][..], true),
        (&["org.gnom*e"][..], false),
        (&["org.other.*"][..], false),
    ] {
        let mut args = Writer::default();
        args.strings(patterns);
        let bytes = portal_call(
            &mut client,
            "org.freedesktop.portal.Settings",
            "ReadAll",
            "as",
            args,
        );
        let msg = Message::parse(&bytes).unwrap();
        assert_eq!((msg.kind, msg.reply, msg.signature), (2, 13, "a{sa{sv}}"));
        let mut r = Reader::new(msg.body);
        let mut groups = r.array(8).unwrap();
        assert!(r.done());
        if include {
            assert_eq!(groups.string(), Ok("org.gnome.desktop.wm.preferences"));
            let mut props = groups.array(8).unwrap();
            assert_eq!(props.string(), Ok("button-layout"));
            assert_eq!(props.signature(), Ok("s"));
            assert_eq!(props.string(), Ok(":"));
            assert!(props.done());
        }
        assert!(groups.done());
    }
    let mut args = Writer::default();
    args.string("org.freedesktop.portal.Settings");
    let bytes = portal_call(
        &mut client,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        "s",
        args,
    );
    let msg = Message::parse(&bytes).unwrap();
    assert_eq!(msg.signature, "a{sv}");
    let mut props = Reader::new(msg.body).array(8).unwrap();
    assert_eq!(props.string(), Ok("version"));
    assert_eq!(props.signature(), Ok("u"));
    assert_eq!(props.u32(), Ok(2));
    assert!(props.done());
}
