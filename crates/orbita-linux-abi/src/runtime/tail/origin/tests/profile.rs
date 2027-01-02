//! Verify the existing request masks using admitted guest calls. No file
//! outside a synthetic invocation is opened by this test.
use super::*;

#[test]
fn only_the_private_lock_name_contributes_link_outcomes() {
    let mut fs = Store::new();
    fs.mkdir_all("/home/.config/discord");
    fs.mkdir_all("/home/user/.config/discord");
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let (target, out, cwd) = (p + 256, p + 512, (-100_i64) as u64);
    m.vm.write(target, b"private-12345\0").unwrap();
    m.vm.write(p, b"/home/.config/discord/SingletonLock\0")
        .unwrap();
    let call = |m: &mut Machine<'_>, n, args| {
        m.dispatch(
            &mut Registers {
                rax: n,
                ..Default::default()
            },
            args,
        )
        .unwrap()
    };
    assert_eq!(call(&mut m, 89, [p, out, 128, 0, 0, 0]), Err(2));
    assert_eq!(m.tail.origin.masks, [0; 6]);
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    assert_eq!(call(&mut m, 267, [cwd, p, out, 128, 0, 0]), Err(2));
    assert_eq!(call(&mut m, 88, [target, p, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 89, [p, out, 128, 0, 0, 0]), Ok(13));
    assert_eq!(m.vm.read(out, 13).unwrap(), b"private-12345");
    assert_eq!(call(&mut m, 266, [target, cwd, p, 0, 0, 0]), Err(17));
    assert_eq!(m.tail.origin.masks, [32768, 32768, 32768, 32768, 0, 0]);
    m.vm.write(p, b"/home/user/.config/discord/SingletonLock\0")
        .unwrap();
    assert_eq!(call(&mut m, 266, [target, cwd, p, 0, 0, 0]), Ok(0));
    m.vm.write(p, b"/home/.config/discord/test.node\0").unwrap();
    assert_eq!(call(&mut m, 88, [target, p, 0, 0, 0, 0]), Ok(0));
    let report = m.tail.outcome(m.family.current_lookups()).to_string();
    assert!(report.ends_with(" assets=32768/32768/32768/32768/0"));
    for detail in [
        "private",
        "12345",
        "/home",
        "discord",
        "SingletonLock",
        "test.node",
    ] {
        assert!(!report.contains(detail));
    }
}

#[test]
fn private_module_queries_remain_separate_from_verified_addons_and_lock_probes() {
    let mut a = Assets::default();
    for (nr, path, err) in [
        (88, "/home/.config/Discord/SingletonLock", Some(13)),
        (
            262,
            "/home/.config/discord/1/modules/private/index.js",
            Some(2),
        ),
        (
            257,
            "/home/.config/discord/1/modules/private/plugin.node",
            Some(2),
        ),
        (257, "/opt/Discord/updater.node", None),
        (
            21,
            "/home/.config/discord/1/modules/private/package.json",
            None,
        ),
        (
            21,
            "/home/.config/discord/1/modules/private/plugin.node",
            None,
        ),
        (257, "/home/user/.config/discord/plugin.node", Some(2)),
        (257, "/home/.config/discord-beta/plugin.node", Some(13)),
        (257, "/home/.config/discord/notmodules/index.js", Some(13)),
        (267, "/tmp/SingletonLock", Some(22)),
        (267, "/home/.config/discord/1/SingletonLock", Some(22)),
        (4, "/home/.config/discord/SingletonLock", None),
        (266, "/opt/Discord/updater.node", Some(17)),
    ] {
        a.begin(nr);
        a.resolved(path);
        a.complete(err);
    }
    assert_eq!(a.masks, [0, 128, 24576, 0, 32768, 24576]);
}
