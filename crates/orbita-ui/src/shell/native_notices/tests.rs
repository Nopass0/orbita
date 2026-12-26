use super::*;

fn window(d: &mut Desktop, owner: u32, name: &str) -> u64 {
    let w = d.open_native(name);
    d.windows.last_mut().unwrap().owner = Some(owner);
    w
}

#[test]
fn port_name_comes_from_bundle_and_exact_startup() {
    for argv in [
        b"elf\0--bundle\0telegram\0" as &[u8],
        b"elf\0--offline\0telegram\0",
        b"elf\0telegram\0",
    ] {
        assert_eq!(Channel::launch(true, "elf", argv), Channel::Telegram);
        assert_eq!(Channel::launch(false, "elf", argv), Channel::Orbita);
        assert_eq!(Channel::launch(true, "other", argv), Channel::Orbita);
    }
    for argv in [
        b"elf\0--bundle\0telegram\0\0" as &[u8],
        b"elf\0telegram\0--root\0",
        b"elf\0",
        b"elf\0--root\0telegram\0",
        b"elf\0telegram",
    ] {
        assert_eq!(Channel::launch(true, "elf", argv), Channel::Linux);
    }
}

#[test]
fn replace_and_close_only_within_origin_and_never_replay_sound() {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    let a = window(&mut d, 81, "elf");
    let b = window(&mut d, 82, "editor");
    let mut tg = Outbox::new(Channel::Telegram);
    let mut ed = Outbox::new(Channel::Orbita);
    assert!(tg.post(2, 0, "Alice", "first").is_err());
    assert!(!tg.sync(&mut d, 81, a, "elf"));
    assert!(!ed.sync(&mut d, 82, b, "editor"));
    let before = d.notices.len();
    let first = tg.post(2, 0, "Alice", "one").unwrap();
    assert_eq!(ed.post(2, 0, "Editor", "two"), Ok(first));
    assert_eq!(tg.post(3, first, "Alice", "three"), Ok(first));
    assert!(ed.sync(&mut d, 82, b, "editor"));
    assert!(tg.sync(&mut d, 81, a, "elf"));
    assert_eq!(d.notices.len(), before + 2);
    assert_eq!(d.notices[0].title, "Telegram · Alice");
    assert_eq!(d.notices[0].text, "three");
    let global = d.notices[0].id;
    let toasts = d.toasts.clone();
    tg.post(4, first, "Alice", "four").unwrap();
    assert!(tg.sync(&mut d, 81, a, "elf"));
    assert_eq!(d.toasts, toasts);
    assert_eq!(d.notices[0].id, global);
    assert_eq!(d.notices[0].text, "four");
    let ticket = d.notices[0].origin.unwrap();
    d.set_minimized(a, true);
    focus(&mut d, ticket);
    assert_eq!(d.windows.last().unwrap().id, a);
    assert!(tg.close(first).is_ok());
    assert!(tg.sync(&mut d, 81, a, "elf"));
    assert!(!d.toasts.contains(&global));
    assert_eq!(d.notices[0].text, "two");
    assert!(tg.close(first).is_err());
    d.close(a);
    let count = d.windows.len();
    focus(&mut d, ticket);
    assert_eq!(d.windows.len(), count);
    tg.sync(&mut d, 81, a, "elf");
    assert!(tg.post(1000, 0, "late", "late").is_err());
}

#[test]
fn delivery_is_bounded_and_never_resurrects_dismissed_items() {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.settings.dnd = true;
    let w = window(&mut d, 97, "elf");
    let mut queue = Outbox::new(Channel::Linux);
    queue.sync(&mut d, 97, w, "elf");
    let before = d.toasts.clone();
    let a = queue.post(1, 0, "withdrawn", "").unwrap();
    queue.close(a).unwrap();
    assert!(!queue.sync(&mut d, 97, w, "elf"));
    for _ in 0..7 {
        queue.post(1, 0, "Queued", "").unwrap();
    }
    assert_eq!(queue.post(1, 0, "Burst", ""), Err(-11));
    assert!(queue.sync(&mut d, 97, w, "elf"));
    assert_eq!(d.toasts, before);
    let id = d.notices.remove(0).origin.unwrap().id;
    queue.post(251, id, "new", "").unwrap();
    assert!(!queue.sync(&mut d, 97, w, "elf"));
    d.settings.blocked_notices = Channel::Linux.bit();
    queue.post(501, 0, "skipped", "").unwrap();
    assert!(!queue.sync(&mut d, 97, w, "elf"));
    assert_eq!(queue.post(751, 0, "Blocked", ""), Err(-12));
    queue.sync(&mut d, 98, w, "elf");
    assert_eq!(queue.post(1001, 0, "Owner", ""), Err(-12));
}

#[test]
fn channel_permissions_roundtrip_without_changing_other_settings() {
    use crate::shell::{Settings, profile};
    for id in 0..=7 {
        let mut original = Settings::default();
        original.blocked_notices = id;
        original.look.hide_phone_labels = true;
        original.media_policy.restore(3);
        let data = profile::encode(&original);
        let mut restored = Settings::default();
        assert!(profile::restore(&mut restored, &data));
        assert_eq!(restored.blocked_notices, id);
        assert_eq!(restored.media_policy, original.media_policy);
        assert!(restored.look.hide_phone_labels);
        assert_eq!(profile::encode(&restored), data);
    }
}
