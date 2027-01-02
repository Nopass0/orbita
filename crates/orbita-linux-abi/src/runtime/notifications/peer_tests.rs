use super::*;

const BUS: &str = "org.freedesktop.DBus";

fn request(dest: &str, path: &str, member: &str, signature: &str, body: Writer) -> Vec<u8> {
    let mut header = Writer::header(1, 9);
    header.0[2] = 0;
    header.field(1, path);
    header.field(2, "org.freedesktop.DBus.Peer");
    header.field(3, member);
    header.field(6, dest);
    header.finish(signature, body)
}

#[test]
fn ping_checks_the_actual_destination_and_keeps_the_reply_private() {
    let mut center = TestCenter::default();
    let mut client = connected(&mut center);
    for (name, sender) in [
        (BUS, BUS),
        (notice::NAME, notice::ID),
        (notice::ID, notice::ID),
        (portal::NAME, portal::ID),
        (portal::ID, portal::ID),
    ] {
        for path in ["/", "/org/freedesktop/DBus", "/other/name_2"] {
            let mut req = request(name, path, "Ping", "", Writer::default());
            handle(&mut client, &mut center, &req);
            let reply = Message::parse(&client.output).unwrap();
            assert_eq!((reply.kind, reply.reply, reply.dest), (2, 9, ":1.1"));
            assert!(reply.body.is_empty() && reply.signature.is_empty());
            let mut field = Writer::default();
            field.field(7, sender);
            assert!(client.output.windows(field.0.len()).any(|w| w == field.0));
            req[2] = 1;
            handle(&mut client, &mut center, &req);
            assert!(client.output.is_empty());
        }
    }
    assert!(center.posted.is_empty() && center.closed.is_empty());
}

#[test]
fn unknown_peers_unavailable_methods_and_invalid_data_never_succeed() {
    let mut center = TestCenter::default();
    let mut client = connected(&mut center);
    let mut extra = Writer::default();
    extra.u32(1);
    for req in [
        request("unavailable.service", "/", "Ping", "", Writer::default()),
        request(":1.1", "/", "Ping", "", Writer::default()),
        request(BUS, "/x/", "Ping", "", Writer::default()),
        request(BUS, "/x//y", "Ping", "", Writer::default()),
        request(BUS, "/x.y", "Ping", "", Writer::default()),
        request(portal::NAME, "other", "Ping", "", Writer::default()),
        request(portal::ID, "/", "Ping", "s", Writer::default()),
        request(notice::ID, notice::PATH, "Ping", "", extra),
        request(
            BUS,
            "/org/freedesktop/DBus",
            "GetMachineId",
            "",
            Writer::default(),
        ),
    ] {
        handle(&mut client, &mut center, &req);
        let reply = Message::parse(&client.output).unwrap();
        assert_eq!((reply.kind, reply.reply), (3, 9));
    }
    assert!(center.posted.is_empty() && center.closed.is_empty());
}

#[test]
fn peer_probe_does_not_substitute_for_hello() {
    let mut client = Session::new(3);
    let mut center = TestCenter::default();
    handle(&mut client, &mut center, AUTH);
    client.output.clear();
    let req = request(BUS, "/", "Ping", "", Writer::default());
    assert_eq!(client.receive(&req, GUID, &mut center), Err(()));
    assert!(client.output.is_empty());
}
