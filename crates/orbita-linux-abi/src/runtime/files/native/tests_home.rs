//! Verify the volume after returning its exclusive borrow, independently
//! of the shell, transient package tree and descriptor table.
use super::*;
use crate::{context::Registers, store::Store};
use orbita_fs::{
    BlockSize, DesktopFiles, FsCapabilities, InodePermissions, MemoryVolume, VolumeId,
};

const HOME: &str = "/home/user";

fn volume() -> MemoryVolume {
    let mut v = MemoryVolume::new(
        VolumeId(7),
        BlockSize(512),
        512,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    );
    v.create_dir_all("/home/user/empty").unwrap();
    v.create_file_path("/home/user/seed", b"first\nsecond\n")
        .unwrap();
    v
}

fn machine<'a>(s: &'a mut Store, v: &'a mut MemoryVolume) -> Machine<'a> {
    let mut m = Machine::new(s, false);
    m.bind_files(DesktopFiles::bind(v, 1000).unwrap(), HOME, &mut Vec::new());
    m
}

fn sh(m: &mut Machine<'_>, line: &str) -> Result<i32> {
    match m.native(
        "sh",
        &["/bin/sh".into(), "-ec".into(), line.into()],
        &["HOME=/home/user".into(), "PWD=/home/user".into()],
        0,
    )? {
        Launch::Exit(n) => Ok(n),
        Launch::Image(..) => Err(8),
    }
}

#[test]
fn files_and_directories_are_visible_after_the_command_returns() {
    let mut v = volume();
    let mut s = Store::new();
    {
        let mut m = machine(&mut s, &mut v);
        let script = "mkdir -p a/b && cd a/b && touch draft && test -f draft && \
                      echo original > draft && echo next >> draft && test -s draft && \
                      cat draft > direct && cp direct .. && rm draft && rm -f absent && \
                      echo $PWD > dir && cd && test -d a/b && pwd > cwd";
        assert_eq!(sh(&mut m, script), Ok(0));
        assert_eq!(m.cwd, HOME);
        assert_eq!(m.fds.len(), 3);
        assert!(!m.fs.files.keys().any(|key| key.starts_with("/home/user/")));
        assert!(!m.fs.dirs.contains(HOME));
    }
    for path in ["/home/user/a/b/direct", "/home/user/a/direct"] {
        assert_eq!(v.read_file_path(path).unwrap(), b"original\nnext\n");
    }
    assert!(v.read_file_path("/home/user/a/b/draft").is_err());
    assert_eq!(
        v.read_file_path("/home/user/a/b/dir").unwrap(),
        b"/home/user/a/b\n"
    );
    assert_eq!(v.read_file_path("/home/user/cwd").unwrap(), b"/home/user\n");
}

#[test]
fn input_and_output_share_one_shell_view_and_restore_on_failure() {
    let mut v = volume();
    v.create_file_path("/home/user/blocked", b"keep").unwrap();
    v.set_permissions_path("/home/user/blocked", InodePermissions(0o444))
        .unwrap();
    let mut s = Store::new();
    {
        let mut m = machine(&mut s, &mut v);
        let input = m.fds[&0].path.clone();
        let output = m.fds[&1].path.clone();
        assert_eq!(
            sh(
                &mut m,
                "read -r v < seed; echo saved:$v > output; cat < seed >> output"
            ),
            Ok(0)
        );
        assert_eq!(sh(&mut m, "cat < seed > blocked"), Err(13));
        assert_eq!(sh(&mut m, "echo fail > new > other"), Err(95));
        assert_eq!(m.fds[&0].path, input);
        assert_eq!(m.fds[&1].path, output);
        assert_eq!(m.fds.len(), 3);
        assert_eq!(
            sh(
                &mut m,
                "cp seed /tmp/x; cp /tmp/x empty; cat empty/x > copy"
            ),
            Ok(0)
        );
        assert_eq!(sh(&mut m, "cp seed ./seed"), Ok(1));
        assert_eq!(sh(&mut m, "touch seed"), Ok(1));
    }
    assert_eq!(
        v.read_file_path("/home/user/output").unwrap(),
        b"saved:first\nfirst\nsecond\n"
    );
    assert_eq!(
        v.read_file_path("/home/user/copy").unwrap(),
        b"first\nsecond\n"
    );
    assert_eq!(v.read_file_path("/home/user/blocked").unwrap(), b"keep");
    assert!(v.read_file_path("/home/user/new").is_err());
}

#[test]
fn no_private_name_or_link_is_a_fallback_for_home_data() {
    let mut v = volume();
    let mut s = Store::new();
    s.insert("/home/user/seed", b"private".to_vec());
    s.insert("/home/user/missing", b"hidden".to_vec());
    s.insert("/tmp/safe", b"private link target".to_vec());
    s.links
        .insert("/home/user/result".into(), "/tmp/safe".into());
    {
        let mut m = machine(&mut s, &mut v);
        assert_eq!(
            sh(&mut m, "cat seed > result; cp seed other; rm seed"),
            Ok(0)
        );
        assert_eq!(sh(&mut m, "test -f missing"), Ok(1));
        assert_eq!(sh(&mut m, "cat missing"), Ok(127));
        assert_eq!(sh(&mut m, "rm -f missing"), Ok(0));
        assert_eq!(sh(&mut m, "test -f seed"), Ok(1));
        assert_eq!(sh(&mut m, "cat result/../missing"), Ok(1));
    }
    assert!(v.read_file_path("/home/user/seed").is_err());
    assert_eq!(
        v.read_file_path("/home/user/result").unwrap(),
        b"first\nsecond\n"
    );
    assert_eq!(
        v.read_file_path("/home/user/other").unwrap(),
        b"first\nsecond\n"
    );
    assert_eq!(s.file("/home/user/seed").unwrap().as_slice(), b"private");
    assert_eq!(s.file("/home/user/missing").unwrap().as_slice(), b"hidden");
    assert_eq!(
        s.file("/tmp/safe").unwrap().as_slice(),
        b"private link target"
    );
}

#[test]
fn permissions_and_private_desktop_preferences_are_enforced_before_use() {
    let mut v = volume();
    v.create_file_path("/home/user/.orbita-browser", b"preference")
        .unwrap();
    v.create_file_path("/home/user/empty/locked", b"keep")
        .unwrap();
    v.set_permissions_path("/home/user/empty", InodePermissions(0o600))
        .unwrap();
    let mut s = Store::new();
    s.insert("/home/user/empty/locked", b"shadow".to_vec());
    s.insert("/home/user/.orbita-browser", b"private".to_vec());
    {
        let mut m = machine(&mut s, &mut v);
        for script in [
            "test -e .orbita-browser",
            "test -r empty/locked",
            "cd empty",
            "cat empty/locked",
            "cp empty/locked duplicate",
            "rm -f empty/locked",
            "mkdir -p empty/dir",
            "touch empty/locked",
            "rm .orbita-browser",
            "cp seed .orbita-browser",
            "cat .orbita-browser",
            "rm seed/",
        ] {
            assert_eq!(sh(&mut m, script), Ok(1), "{script}");
        }
        for script in [
            "echo denied > .orbita-browser",
            "cat < empty/locked",
            "read x < .orbita-browser",
            "echo denied > empty/../seed",
        ] {
            assert_eq!(sh(&mut m, script), Err(13), "{script}");
        }
        assert_eq!(m.cwd, HOME);
        assert_eq!(m.fds.len(), 3);
    }
    assert_eq!(
        v.read_file_path("/home/user/.orbita-browser").unwrap(),
        b"preference"
    );
    assert_eq!(
        v.read_file_path("/home/user/empty/locked").unwrap(),
        b"keep"
    );
    assert_eq!(
        v.read_file_path("/home/user/seed").unwrap(),
        b"first\nsecond\n"
    );
    assert!(v.read_file_path("/home/user/duplicate").is_err());
    assert_eq!(
        s.file("/home/user/empty/locked").unwrap().as_slice(),
        b"shadow"
    );
}

#[test]
fn stdin_consumes_the_native_open_description_and_respects_cloexec() {
    let mut v = volume();
    let mut s = Store::new();
    {
        let mut m = machine(&mut s, &mut v);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"seed\0/bin/cat\0").unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        m.files(33, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(
            sh(&mut m, "read line; echo $line > first; cat - > rest"),
            Ok(0)
        );
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(13));
        m.files(8, [fd, 0, 0, 0, 0, 0]).unwrap();
        m.files(72, [0, 2, 1, 0, 0, 0]).unwrap();
        assert_eq!(m.execve(&mut Registers::default(), p + 5, 0, 0), Err(9));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [0, 1, 0, 0, 0, 0]), Ok(1));
    }
    assert_eq!(v.read_file_path("/home/user/first").unwrap(), b"first\n");
    assert_eq!(v.read_file_path("/home/user/rest").unwrap(), b"second\n");
}

#[test]
fn noexec_applies_to_aliases_interpreters_and_nested_shells() {
    let mut v = volume();
    let mut s = Store::new();
    s.insert("/home/user/seed", b"echo wrong > /tmp/wrong".to_vec());
    s.insert("/tmp/program", b"#!/home/user/seed\n".to_vec());
    s.links
        .insert("/tmp/alias".into(), "/home/user/seed".into());
    s.links
        .insert("/home/user/command".into(), "/bin/true".into());
    s.links
        .insert("/tmp/shadow".into(), "/home/user/command".into());
    let mut m = machine(&mut s, &mut v);
    for key in [
        "seed",
        "/tmp/alias",
        "/tmp/program",
        "/home/user/command",
        "/tmp/shadow",
    ] {
        assert_eq!(scripts::resolve(&m, key, &[], &[]), Err(13), "{key}");
        assert!(m.load(&[key.into()], &[]).is_err());
    }
    assert_eq!(sh(&mut m, "sh seed"), Ok(1));
    assert_eq!(sh(&mut m, "sh /tmp/alias"), Ok(1));
    assert_eq!(sh(&mut m, "env PATH=/home/user command"), Ok(1));
    assert!(!m.fs.has_file("/tmp/wrong"));
}
