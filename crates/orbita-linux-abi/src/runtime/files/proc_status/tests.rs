use super::*;
use crate::{runtime::Registers, store::Store};

mod maps;

fn call(m: &mut Machine<'_>, n: u64, args: [u64; 6]) -> Result<u64> {
    let mut r = Registers {
        rax: n,
        ..Default::default()
    };
    m.dispatch(&mut r, args).expect("must not park")
}

fn open(m: &mut Machine<'_>, p: u64, path: &str, flags: u64) -> Result<u64> {
    m.vm.write(p, format!("{path}\0").as_bytes())?;
    call(m, 2, [p, flags, 0, 0, 0, 0])
}

fn read(m: &mut Machine<'_>, p: u64, fd: u64) -> Vec<u8> {
    let n = call(m, 0, [fd, p + 512, 1024, 0, 0, 0]).unwrap();
    m.vm.read(p + 512, n as usize).unwrap()
}

fn status(m: &mut Machine<'_>, p: u64, path: &str) -> String {
    let fd = open(m, p, path, 0).unwrap();
    let data = read(m, p, fd);
    assert!(read(m, p, fd).is_empty());
    call(m, 3, [fd, 0, 0, 0, 0, 0]).unwrap();
    String::from_utf8(data).unwrap()
}

fn field<'a>(s: &'a str, key: &str) -> &'a str {
    let prefix = format!("{key}:\t");
    let mut lines = s.lines().filter_map(|v| v.strip_prefix(&prefix));
    let value = lines.next().expect("required field");
    assert!(lines.next().is_none());
    value
}

fn ids(s: &str, uid: u32, gid: u32) {
    for (key, value) in [("Uid", uid), ("Gid", gid)] {
        assert_eq!(field(s, key), format!("{value}\t{value}\t{value}\t{value}"));
    }
}

#[test]
fn names_cannot_inject_fields_or_disclose_bytes_past_the_first_nul() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"a\nSeccomp:\t2\\\r\0").unwrap();
    call(&mut m, 157, [15, p, 0, 0, 0, 0]).unwrap();
    let s = status(&mut m, p, STATUS);
    assert_eq!(field(&s, "Name"), "a\\nSeccomp:\\t2\\\\\\r");
    assert_eq!(field(&s, "Tgid"), "1");
    assert_eq!(field(&s, "Pid"), "1");
    assert_eq!(field(&s, "PPid"), m.family.parent().to_string());
    assert_eq!(field(&s, "Threads"), "1");
    assert_eq!(field(&s, "NoNewPrivs"), "0");
    assert_eq!(field(&s, "Seccomp"), "0");
    assert_eq!(field(&s, "Seccomp_filters"), "0");
    assert_eq!(field(&s, "Cpus_allowed"), "00000001");
    assert_eq!(field(&s, "Cpus_allowed_list"), "0");
    ids(&s, 1000, 1000);
    m.local.set_name("окно\0secret".as_bytes());
    let s = status(&mut m, p, "/proc/thread-self/status");
    assert_eq!(field(&s, "Name"), "окно");
    assert!(!s.contains("secret"));
    m.local.set_name(b"\xff\xfe");
    let fd = open(&mut m, p, STATUS, 0).unwrap();
    assert!(read(&mut m, p, fd).starts_with(b"Name:\t\xff\xfe\n"));
    assert!(!m.fs.files.contains_key(STATUS));
    assert!(!m.fs.links.contains_key(THREAD_SELF));
}

#[test]
fn leader_and_selected_threads_follow_rotation_aliases_and_exit() {
    let mut fs = Store::new();
    fs.links.insert("/tmp/me".into(), THREAD_SELF.into());
    let mut m = Machine::new(&mut fs, false);
    let mut r = Registers::default();
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    m.local.set_name(b"leader");
    let worker = call(&mut m, 56, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
    assert_eq!(worker, 2);
    let dir = open(&mut m, p, THREAD_SELF, 65536).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, worker);
    m.local.set_name(b"worker");
    call(&mut m, 157, [38, 1, 0, 0, 0, 0]).unwrap();
    let leader = status(&mut m, p, STATUS);
    let me = status(&mut m, p, "/proc/thread-self/status");
    assert_eq!(field(&leader, "Name"), "leader");
    assert_eq!(field(&leader, "Pid"), "1");
    assert_eq!(field(&leader, "NoNewPrivs"), "0");
    assert_eq!(field(&me, "Name"), "worker");
    assert_eq!(field(&me, "Pid"), "2");
    assert_eq!(field(&me, "Tgid"), "1");
    assert_eq!(field(&me, "NoNewPrivs"), "1");
    assert_eq!(field(&me, "Threads"), "2");
    assert_eq!(status(&mut m, p, "/proc/1/status"), leader);
    assert_eq!(status(&mut m, p, "/tmp/me/status"), me);
    assert_eq!(status(&mut m, p, "/proc/1/task/2/status"), me);
    assert_eq!(status(&mut m, p, "/proc/self/task/2/status"), me);
    m.vm.write(p, b"status\0").unwrap();
    let by_dir = call(&mut m, 257, [dir, p, 0, 0, 0, 0]).unwrap();
    assert_eq!(read(&mut m, p, by_dir), leader.as_bytes());
    m.vm.write(p, b"/proc/thread-self\0").unwrap();
    m.vm.write(p + 128, &[0xab; 16]).unwrap();
    assert_eq!(call(&mut m, 89, [p, p + 128, 16, 0, 0, 0]), Ok(8));
    assert_eq!(m.vm.read(p + 128, 9).unwrap(), b"1/task/2\xab");
    let pinned = open(&mut m, p, "/proc/thread-self/status", 0).unwrap();
    m.exit_thread(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.tid, 1);
    assert_eq!(open(&mut m, p, "/proc/self/task/2/status", 0), Err(2));
    assert_eq!(read(&mut m, p, pinned), me.as_bytes());
    assert_eq!(call(&mut m, 5, [pinned, p + 256, 0, 0, 0, 0]), Ok(0));
    let after = status(&mut m, p, "/tmp/me/status");
    assert_eq!(field(&after, "Threads"), "1");
    assert_eq!(field(&after, "Name"), "leader");
}

#[test]
fn proc_status_is_a_read_only_snapshot_with_shared_dup_offset() {
    let mut fs = Store::new();
    fs.links.insert("/tmp/state".into(), STATUS.into());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.local.set_name(b"before");
    let original = status(&mut m, p, STATUS);
    let fd = open(&mut m, p, "/tmp/state", 0).unwrap();
    let dup = call(&mut m, 32, [fd, 0, 0, 0, 0, 0]).unwrap();
    m.local.set_name(b"after");
    assert_eq!(call(&mut m, 0, [fd, u64::MAX, 10, 0, 0, 0]), Err(14));
    assert_eq!(call(&mut m, 0, [fd, p + 256, 10, 0, 0, 0]), Ok(10));
    assert_eq!(m.vm.read(p + 256, 10).unwrap(), original.as_bytes()[..10]);
    assert_eq!(read(&mut m, p, dup), original.as_bytes()[10..]);
    assert_eq!(call(&mut m, 8, [dup, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(read(&mut m, p, fd), original.as_bytes());
    assert_eq!(m.mapping_data(fd as i32), Err(19));
    assert!(call(&mut m, 1, [fd, p, 8, 0, 0, 0]).is_err());
    for name in [
        STATUS,
        "/tmp/state",
        "/proc/thread-self/status",
        "/proc/1/task/1/status",
    ] {
        for flags in [1, 2, 512, 0x20_0000 | 2, 0x20_0000 | 512] {
            assert_eq!(open(&mut m, p, name, flags), Err(13));
        }
        assert_eq!(open(&mut m, p, name, 64 | 128), Err(17));
        assert_eq!(open(&mut m, p, name, 65536), Err(20));
        assert_eq!(call(&mut m, 21, [p, 4, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 21, [p, 2, 0, 0, 0, 0]), Err(13));
        assert_eq!(call(&mut m, 21, [p, 1, 0, 0, 0, 0]), Err(13));
        assert_eq!(call(&mut m, 4, [p, p + 256, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 256 + 24).unwrap() as u32, 0o100444);
        assert_eq!(m.vm.word(p + 256 + 48), Ok(0));
    }
    assert_eq!(open(&mut m, p, "/tmp/state", 0x20000), Err(40));
    assert_eq!(open(&mut m, p, THREAD_SELF, 0x20000), Err(40));
    assert_eq!(call(&mut m, 6, [p, p + 256, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 256 + 24).unwrap() as u32, 0o120777);
    assert_eq!(open(&mut m, p, "/proc/self/status/", 0), Err(20));
    assert_eq!(field(&status(&mut m, p, STATUS), "Name"), "after");
}

#[test]
fn only_current_real_tids_and_canonical_numeric_aliases_are_resolved() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    for path in [
        "/proc/thread-selfish/status",
        "/proc/2/status",
        "/proc/01/status",
        "/proc/+1/status",
        "/proc/self/task/0/status",
        "/proc/self/task/01/status",
        "/proc/self/task/+1/status",
        "/proc/self/task/4294967297/status",
        "/proc/self/task/1/a/status",
        "/proc/self/task/1/status/more",
        "/proc/2/task/1/status",
    ] {
        assert_eq!(open(&mut m, p, path, 0), Err(2), "{path}");
        assert_eq!(call(&mut m, 21, [p, 0, 0, 0, 0, 0]), Err(2), "{path}");
    }
    m.vm.write(p, b"/proc/thread-self/status\0").unwrap();
    assert_eq!(call(&mut m, 89, [p, p + 512, 20, 0, 0, 0]), Err(22));
    m.vm.write(p, b"/proc/thread-self\0").unwrap();
    assert_eq!(call(&mut m, 80, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(status(&mut m, p, "status"), status(&mut m, p, STATUS));
}

#[test]
fn forked_user_namespace_uses_live_ids_and_keeps_an_open_parent_file() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.local.set_name(b"original");
    let original = status(&mut m, p, STATUS);
    let parent_fd = open(&mut m, p, STATUS, 0).unwrap();
    let mut regs = Registers::default();
    let child = call(&mut m, 56, [0x1000_0011, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    m.local.set_name(b"child");
    assert_eq!(m.tid, child);
    assert_eq!(read(&mut m, p, parent_fd), original.as_bytes());
    assert_eq!(open(&mut m, p, "/proc/1/status", 0), Err(2));
    let before = status(&mut m, p, STATUS);
    ids(&before, 65534, 65534);
    assert_eq!(field(&before, "PPid"), "1");
    assert_eq!(field(&before, "Tgid"), child.to_string());
    let old = open(&mut m, p, STATUS, 0).unwrap();
    for (name, value) in [
        ("uid_map", "37 1000 1"),
        ("setgroups", "deny\n"),
        ("gid_map", "42 1000 1"),
    ] {
        let fd = open(&mut m, p, &format!("/proc/self/{name}"), 1).unwrap();
        m.vm.write(p, value.as_bytes()).unwrap();
        assert_eq!(
            call(&mut m, 1, [fd, p, value.len() as u64, 0, 0, 0]),
            Ok(value.len() as u64)
        );
        m.close_fd(fd as i32);
    }
    let after = status(&mut m, p, STATUS);
    ids(&after, 37, 42);
    assert_eq!(read(&mut m, p, old), before.as_bytes());
    assert_eq!(call(&mut m, 231, [0; 6]), Ok(0));
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(status(&mut m, p, STATUS), original);
}

#[test]
fn seccomp_mode_and_depth_describe_the_selected_thread_only() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let mut r = Registers::default();
    call(&mut m, 56, [0x10f00, p + 8192, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, true).unwrap();
    call(&mut m, 157, [38, 1, 0, 0, 0, 0]).unwrap();
    m.vm.put(p, 1).unwrap();
    m.vm.put(p + 8, p + 16).unwrap();
    m.vm.put(p + 16, 6 | (0x7fff_0000u64 << 32)).unwrap();
    for depth in 1..=2 {
        let result = call(&mut m, 317, [1, 0, p, 0, 0, 0]);
        let current = status(&mut m, p + 64, "/proc/thread-self/status");
        if cfg!(feature = "tools") {
            assert_eq!(result, Err(38));
            assert_eq!(field(&current, "Seccomp"), "0");
            assert_eq!(field(&current, "Seccomp_filters"), "0");
        } else {
            assert_eq!(result, Ok(0));
            assert_eq!(field(&current, "Seccomp"), "2");
            assert_eq!(field(&current, "Seccomp_filters"), depth.to_string());
        }
        assert_eq!(field(&current, "NoNewPrivs"), "1");
        let leader = status(&mut m, p + 64, STATUS);
        assert_eq!(field(&leader, "NoNewPrivs"), "0");
        assert_eq!(field(&leader, "Seccomp"), "0");
        assert_eq!(field(&leader, "Seccomp_filters"), "0");
    }
    m.vm.put(p + 16, 0xffff_ffff).unwrap();
    assert!(call(&mut m, 317, [1, 1, p, 0, 0, 0]).is_err());
    let leader = status(&mut m, p + 64, STATUS);
    assert_eq!(field(&leader, "Seccomp_filters"), "0");
    if !cfg!(feature = "tools") {
        m.vm.put(p + 16, 6 | (0x7fff_0000u64 << 32)).unwrap();
        assert_eq!(call(&mut m, 317, [1, 1, p, 0, 0, 0]), Ok(0));
        let leader = status(&mut m, p + 64, STATUS);
        assert_eq!(field(&leader, "NoNewPrivs"), "1");
        assert_eq!(field(&leader, "Seccomp_filters"), "3");
    }
}

#[test]
fn directory_entries_have_the_right_kind_and_reference_the_same_inode() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    for (path, name, kind) in [
        ("/proc", "thread-self", 10),
        ("/proc/self", "status", 8),
        ("/proc/self", "maps", 8),
        ("/proc/thread-self", "maps", 8),
        ("/proc/thread-self", "status", 8),
    ] {
        let fd = open(&mut m, p, path, 65536).unwrap();
        let n = call(&mut m, 217, [fd, p + 4096, 4096, 0, 0, 0]).unwrap();
        let mut offset = 0;
        let mut count = 0;
        while offset < n {
            let at = p + 4096 + offset;
            let len = u16::from_le_bytes(m.vm.read(at + 16, 2).unwrap().try_into().unwrap()) as u64;
            assert!(len >= 24 && offset + len <= n);
            if m.vm.string(at + 19).unwrap() == name {
                assert_eq!(m.vm.read(at + 18, 1).unwrap(), [kind]);
                m.vm.write(p, format!("{name}\0").as_bytes()).unwrap();
                assert_eq!(call(&mut m, 262, [fd, p, p + 128, 256, 0, 0]), Ok(0));
                assert_eq!(m.vm.word(at), m.vm.word(p + 128 + 8));
                count += 1;
            }
            offset += len;
        }
        assert_eq!(count, 1, "{path}");
    }
}

#[test]
fn all_capability_fields_agree_with_capget_and_stay_empty_after_attempted_raises() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    let mut regs = Registers::default();
    let tid = m.thread(&regs, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
    for id in [1, tid] {
        m.vm.put(p, 0x2008_0522 | (id << 32)).unwrap();
        m.vm.write(p + 64, &[0; 24]).unwrap();
        m.vm.put(p + 64, (1 << 21) | (1 << 53)).unwrap();
        assert_eq!(call(&mut m, 126, [p, p + 64, 0, 0, 0, 0]), Err(1));
        assert_eq!(call(&mut m, 125, [p, p + 64, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(p + 64, 24).unwrap(), [0; 24]);
        assert_eq!(call(&mut m, 157, [47, 2, 21, 0, 0, 0]), Err(1));
        for path in ["/proc/self/status", "/proc/thread-self/status"] {
            let text = status(&mut m, p, path);
            for name in ["CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"] {
                assert_eq!(field(&text, name), "0000000000000000");
            }
        }
        m.rotate(&mut regs, true).unwrap();
    }
}
