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

#[test]
fn private_directories_count_creation_and_failures_without_probing_any_file() {
    let mut fs = Store::new();
    fs.mkdir_all("/home/user/.config/discord");
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mkdir = |m: &mut Machine<'_>, path: &[u8], at: bool| {
        m.vm.write(p, path).unwrap();
        let (n, args) = if at {
            (258, [(-100_i64) as u64, p, 0o700, 0, 0, 0])
        } else {
            (83, [p, 0o700, 0, 0, 0, 0])
        };
        m.dispatch(&mut Registers { rax: n, ..Default::default() }, args).unwrap()
    };
    assert_eq!(mkdir(&mut m, b"/home/.config/discord/logs\0", false), Err(2));
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    assert_eq!(mkdir(&mut m, b"/home/user/.config/discord/logs\0", true), Ok(0));
    assert_eq!(mkdir(&mut m, b"/home/.config\0", false), Ok(0));
    assert_eq!(mkdir(&mut m, b"/home/.config\0", true), Err(17));
    assert_eq!(m.tail.origin.masks, [4096, 4096, 0, 0, 0, 0]);
    assert_eq!(mkdir(&mut m, b"/home/.config/Discord/logs\0", false), Err(2));
    assert_eq!(m.tail.origin.masks, [4096, 4096, 0, 0, 4096, 0]);
    assert_eq!(mkdir(&mut m, b"/home/.config/Discord\0", true), Ok(0));
    assert_eq!(mkdir(&mut m, b"/home/.config/Discord/logs\0", false), Ok(0));
    let report = m.tail.outcome(m.family.current_lookups()).to_string();
    assert!(report.ends_with(" assets=4096/4096/4096/4096/593920"), "{report}");
    for detail in ["/home", ".config", "Discord", "discord", "logs"] {
        assert!(!report.contains(detail));
    }
}

#[test]
fn first_directory_failure_has_a_fixed_stage_and_reason() {
    for (stage, path) in ["/home/.config", "/home/.config/Discord", "/home/.config/discord/logs"]
        .into_iter().enumerate()
    {
        for (code, reason) in [(2, 1), (1, 2), (13, 2), (20, 3), (5, 4)] {
            let mut assets = Assets::default();
            for (name, error) in [(path, 17), (path, code), ("/home/.config/Discord", 5)] {
                assets.begin(258);
                assets.resolved(name);
                assets.complete(Some(error));
            }
            assert_eq!(assets.status >> 4, 4 * stage as u8 + reason);
            assert_eq!(assets.masks, [4096, 0, 0, 0, 4096, 0]);
        }
    }
}

#[test]
fn ordinary_stats_cannot_be_mistaken_for_private_directory_creation() {
    let mut assets = Assets::default();
    for n in [2, 4, 21, 88, 89, 257, 262, 266, 267, 269, 332, 439] {
        assets.begin(n);
        assets.resolved("/home/.config/discord/logs");
        assets.complete(None);
    }
    for path in ["/home/.config/other/logs", "/opt/Discord/resources/app.asar"] {
        assets.begin(83);
        assets.resolved(path);
        assets.complete(None);
    }
    assert_eq!(assets.masks, [0; 6]);
    assets.begin(83);
    assets.resolved("/home/.config/discord/logs");
    assets.complete(None);
    assert_eq!(assets.masks, [4096, 0, 0, 4096, 0, 0]);
}

#[test]
fn first_direct_child_reporter_exec_after_archive_open_is_scoped_and_final() {
    let mut fs = Store::new();
    fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 32]);
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/opt/Discord/chrome_crashpad_handler\0").unwrap();
    m.vm.write(p + 128, b"/opt/Discord/resources/app.asar\0").unwrap();
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    let exec = |m: &mut Machine<'_>| {
        m.dispatch(&mut Registers { rax: 59, ..Default::default() }, [p, 0, 0, 0, 0, 0])
    };
    assert_eq!(exec(&mut m), Some(Err(2)));
    assert!(m.dispatch(&mut Registers { rax: 2, ..Default::default() },
                       [p + 128, 0, 0, 0, 0, 0]).unwrap().is_ok());
    assert_eq!(exec(&mut m), Some(Err(2)));
    assert_eq!(m.tail.origin.masks, [0, 1, 0, 0, 0, 0]);
    let mut regs = Registers::default();
    regs.rax = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    assert_ne!(m.family.pid(), 1);
    assert_eq!(exec(&mut m), Some(Err(2)));
    assert_eq!(m.tail.origin.masks, [0, 1, 0, 0, 0, 4096]);
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    let report = m.tail.outcome(m.family.current_lookups()).to_string();
    assert!(report.ends_with(" assets=0/1/0/0/0/4096"), "{report}");
    assert!(!report.contains("Discord") && !report.contains("crashpad"));
}

#[test]
fn reporter_rejects_unrelated_paths_and_keeps_only_the_first_result() {
    for (error, expected) in [(None, 32768), (Some(2), 4096), (Some(13), 36864)] {
        let mut assets = Assets::default();
        let root = "/opt/Discord";
        let path = "./chrome_crashpad_handler";
        assets.reporter(path, root);
        assets.complete(None);
        assert_eq!(assets.masks, [0; 6]);
        assets.begin(2);
        assets.resolved("/opt/Discord/resources/app.asar");
        assets.complete(None);
        for (request, cwd) in [(path, "/other"), ("./other", root), ("../chrome_crashpad_handler", root)] {
            assets.reporter(request, cwd);
            assets.complete(None);
        }
        assets.reporter(path, root);
        assets.resolved("/opt/Discord/resources/build_info.json");
        assets.complete(error);
        assets.reporter(path, root);
        assets.complete(Some(6));
        assert_eq!(assets.masks, [0, 1, 0, 0, 0, expected]);
    }
}

#[cfg(feature = "source-key-proof")]
#[test]
fn post_archive_forks_distinguish_preparation_rejected_and_loaded_images() {
    let mut fs = Store::new();
    fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 32]);
    fs.insert("/opt/Discord/resources/build_info.json", vec![0x42; 32]);
    fs.insert("/bin/helper", crate::image::tests::sample());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/opt/Discord/chrome_crashpad_handler\0").unwrap();
    m.vm.write(p + 128, b"/opt/Discord/resources/app.asar\0").unwrap();
    m.vm.write(p + 256, b"/opt/Discord/resources/build_info.json\0").unwrap();
    m.vm.write(p + 384, b"/bin/helper\0").unwrap();
    m.vm.put(p + 512, p + 384).unwrap();
    m.vm.put(p + 600, 1).unwrap();
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    let call = |m: &mut Machine<'_>, n, args| {
        m.dispatch(&mut Registers { rax: n, ..Default::default() }, args).unwrap()
    };
    assert_eq!(call(&mut m, 41, [16, 0x80003, 0, 0, 0, 0]), Err(97));
    assert_eq!(call(&mut m, 53, [1, 5, 0, p + 640, 0, 0]), Ok(0));
    assert!(!m.startup_activity().to_string().contains(" forks="));
    call(&mut m, 2, [p + 128, 0, 0, 0, 0, 0]).unwrap();
    assert!(m.startup_activity().to_string().contains(" forks=0/0/0/"));
    call(&mut m, 2, [p + 256, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 41, [16, 0x80003, 0, 0, 0, 0]), Err(97));
    assert_eq!(call(&mut m, 53, [1, 5, 0, p + 640, 0, 0]), Ok(0));
    let fd = u32::from_le_bytes(m.vm.read(p + 640, 4).unwrap().try_into().unwrap());
    assert_eq!(call(&mut m, 54, [u64::from(fd), 1, 16, p + 600, 4, 0]), Ok(0));
    // Invalid thread-only clone requests do not count as process failures.
    m.vm.put(p + 720, 0x10000).unwrap();
    assert_eq!(call(&mut m, 435, [p + 720, 88, 0, 0, 0, 0]), Err(22));
    assert_eq!(call(&mut m, 56, [0x1011, 0, 0, 0, 0, 0]), Err(14));
    let id = call(&mut m, 57, [0; 6]).unwrap();
    let mut regs = Registers { rax: id, ..Default::default() };
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), id);
    assert_eq!(call(&mut m, 72, [1023, 1, 0, 0, 0, 0]), Err(9));
    assert_eq!(call(&mut m, 59, [p, 0, 0, 0, 0, 0]), Err(2));
    assert_eq!(call(&mut m, 59, [u64::MAX, 0, 0, 0, 0, 0]), Err(14));
    assert_eq!(call(&mut m, 59, [p + 384, p + 512, 0, 0, 0, 0]), Ok(0));
    // A later request from the new image is not part of the handoff.
    assert!(call(&mut m, 59, [0; 6]).is_err());
    let result = m.startup_activity().to_string();
    assert!(result.contains(" forks=1/1/1/1/0/0/1/2/0/64/17/56/14/72/9/2/1/1/0/0/72/9/0/1/0/0/14/84 assets="), "{result}");
    assert!(!result.contains("Discord") && !result.contains("helper"));
}

#[cfg(feature = "source-key-proof")]
#[test]
fn post_archive_double_fork_inherits_only_the_pending_image_observation() {
    let mut fs = Store::new();
    fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 32]);
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
    m.vm.write(p + 128, b"relative\0").unwrap();
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    let call = |m: &mut Machine<'_>, n, args| {
        m.dispatch(&mut Registers { rax: n, ..Default::default() }, args).unwrap()
    };
    call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
    // Give clone3 an explicit SIGCHLD and a private address space.
    m.vm.put(p + 256 + 32, 17).unwrap();
    let child = call(&mut m, 435, [p + 256, 88, 0, 0, 0, 0]).unwrap();
    let mut regs = Registers { rax: child, ..Default::default() };
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    let grandchild = call(&mut m, 57, [0; 6]).unwrap();
    regs.rax = grandchild;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), grandchild);
    assert_eq!(call(&mut m, 59, [p + 128, 0, 0, 0, 0, 0]), Err(2));
    let result = m.startup_activity().to_string();
    assert!(result.contains(" forks=0/0/1/0/0/1/0/1/0/0/128/0/0/0/0/2/1/0/0/0/0/0/0/0/0/0/0/0 assets="), "{result}");
}

#[cfg(feature = "source-key-proof")]
#[test]
fn archive_observation_excludes_older_processes_and_counts_actual_vfork_exits() {
    let mut fs = Store::new();
    fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 32]);
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    let call = |m: &mut Machine<'_>, n, args| {
        m.dispatch(&mut Registers { rax: n, ..Default::default() }, args).unwrap()
    };
    let early = call(&mut m, 57, [0; 6]).unwrap();
    call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
    let mut regs = Registers { rax: early, ..Default::default() };
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), early);
    assert!(call(&mut m, 59, [0; 6]).is_err());
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(call(&mut m, 53, [1, 5, 0, 0, 0, 0]), Err(14));
    let child = call(&mut m, 58, [0; 6]).unwrap();
    regs.rax = child;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    call(&mut m, 231, [0; 6]).unwrap();
    let result = m.startup_activity().to_string();
    assert!(result.contains(" forks=0/0/1/0/1/0/0/0/1/0/0/53/14/0/0/0/1/0/0/0/0/0/0/1/0/0/14/0 assets="), "{result}");
    assert!(core::mem::size_of_val(&m.tail.forks) <= 36);
}

#[cfg(feature = "source-key-proof")]
#[test]
fn a_second_exec_is_scoped_to_the_last_success_and_does_not_hide_setup_errors() {
    let mut fs = Store::new();
    fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 32]);
    fs.insert("/bin/one", crate::image::tests::sample());
    fs.insert("/bin/two", crate::image::tests::sample());
    let mut m = Machine::new(&mut fs, false);
    let mut regs = m.load(&["/bin/one".into()], &[]).unwrap();
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
    m.vm.write(p + 64, b"/proc/self/exe\0").unwrap();
    m.vm.put(p + 128, p + 64).unwrap();
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    let call = |m: &mut Machine<'_>, n, args| {
        m.dispatch(&mut Registers { rax: n, ..Default::default() }, args).unwrap()
    };
    call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
    let child = call(&mut m, 57, [0; 6]).unwrap();
    regs.rax = child;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    for signal in [9, 19] {
        assert_eq!(call(&mut m, 13, [signal, p + 256, 0, 8, 0, 0]), Err(22));
    }
    assert_eq!(call(&mut m, 72, [1023, 1, 0, 0, 0, 0]), Err(9));
    assert_eq!(call(&mut m, 59, [p + 64, p + 128, 0, 0, 0, 0]), Ok(0));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/opt/Discord/chrome_crashpad_handler\0").unwrap();
    m.vm.write(p + 64, b"/bin/two\0").unwrap();
    m.vm.put(p + 128, p + 64).unwrap();
    assert_eq!(call(&mut m, 59, [p, 0, 0, 0, 0, 0]), Err(2));
    assert_eq!(call(&mut m, 59, [p + 64, p + 128, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 59, [0; 6]), Err(14));
    let report = m.startup_activity().to_string();
    assert!(report.contains(" forks=0/0/1/0/0/0/1/0/0/2/0/0/0/13/22/0/1/0/0/3/72/9/64/17/64/16/2/0 assets="),
            "{report}");
}

#[cfg(feature = "source-key-proof")]
#[test]
fn profile_files_are_observed_only_after_the_archive_in_the_original_process() {
    let mut fs = Store::new();
    fs.insert("/opt/Discord/resources/app.asar", vec![0x41; 32]);
    fs.mkdir_all("/home/.config/discord/logs");
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let call = |m: &mut Machine<'_>, n, args| {
        m.dispatch(&mut Registers { rax: n, ..Default::default() }, args).unwrap()
    };
    let cwd = (-100i64) as u64;
    let lookup = [cwd, p, 0, 0x7ff, p + 512, 0];
    let open = [cwd, p, 0, 0, 0, 0];
    let create = [cwd, p, 66, 0o600, 0, 0];
    m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    m.vm.write(p, b"/home/.config/discord/logs\0").unwrap();
    assert_eq!(call(&mut m, 332, lookup), Ok(0));
    assert!(!m.startup_activity().to_string().contains(" probes="));
    m.vm.write(p, b"/opt/Discord/resources/app.asar\0").unwrap();
    call(&mut m, 257, open).unwrap();
    m.vm.write(p, b"/home/user/.config/discord/settings.json\0").unwrap();
    let _ = call(&mut m, 257, open);
    m.vm.write(p, b"/home/.config/discord/settings.json.private\0").unwrap();
    assert_eq!(call(&mut m, 257, open), Err(2));
    m.vm.write(p, b"/home/.config/discord/logs\0").unwrap();
    call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
    let empty = " probes=0/0/0/0/0/0/0 forks=";
    assert!(m.startup_activity().to_string().contains(empty));
    assert_eq!(call(&mut m, 332, lookup), Ok(0));
    m.vm.write(p, b"/home/.config/discord/settings.json\0").unwrap();
    assert_eq!(call(&mut m, 257, open), Err(2));
    call(&mut m, 257, create).unwrap();
    assert_eq!(call(&mut m, 332, [cwd, p, 0, 0, u64::MAX, 0]), Err(14));
    m.vm.write(p, b"/opt/Discord/resources/modules\0").unwrap();
    assert_eq!(call(&mut m, 332, lookup), Err(2));
    let report = m.startup_activity().to_string();
    assert!(report.contains(" probes=1/69/1/4/65/0/1 forks="), "{report}");
    assert!(!report.contains("discord"));
    let id = call(&mut m, 57, [0; 6]).unwrap();
    let mut regs = Registers { rax: id, ..Default::default() };
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), id);
    m.vm.write(p, b"/home/.config/discord/Local State\0").unwrap();
    assert_eq!(call(&mut m, 257, open), Err(2));
    assert!(m.startup_activity().to_string().contains(" probes=1/69/1/4/65/0/1 forks="));
}
