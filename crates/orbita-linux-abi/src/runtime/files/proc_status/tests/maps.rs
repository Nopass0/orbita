use super::*;
use crate::memory::PAGE;

const VMA: u64 = 0x5356_4d41;

fn name(m: &mut Machine<'_>, start: u64, len: u64, ptr: u64) -> Result<u64> {
    call(m, 157, [VMA, 0, start, len, ptr, 0])
}

#[test]
fn names_follow_protection_splits_and_disappear_on_replacement() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let base = call(&mut m, 9, [0, 3 * PAGE, 0, 0x22, u64::MAX, 0]).unwrap();
    let mid = base + PAGE;
    m.vm.write(p + 256, b"private arena\0").unwrap();
    assert_eq!(name(&mut m, mid, 1, p + 256), Ok(0));
    let frozen = open(&mut m, p, MAPS, 0).unwrap();
    let before = status(&mut m, p, MAPS);
    let line = format!(
        "{mid:08x}-{:08x} ---p 00000000 00:00 0 [anon:private arena]",
        mid + PAGE
    );
    assert!(before.lines().any(|l| l == line));
    assert_eq!(m.vm.read(mid, 1), Err(14));
    assert!(!m.vm.executable_at(mid));
    #[cfg(not(feature = "tools"))]
    assert_eq!(call(&mut m, 10, [mid, PAGE, 7, 0, 0, 0]), Err(13));
    assert_eq!(call(&mut m, 10, [mid, PAGE, 3, 0, 0, 0]), Ok(0));
    m.vm.write(mid, b"Z").unwrap();
    assert_eq!(name(&mut m, base, 3 * PAGE, p + 256), Ok(0));
    let after = status(&mut m, p, MAPS);
    assert_eq!(after.matches("[anon:private arena]").count(), 3);
    assert!(after.contains("rw-p 00000000 00:00 0 [anon:private arena]"));
    assert!(read(&mut m, p, frozen) == before.as_bytes());
    assert_eq!(name(&mut m, base, PAGE, 0), Ok(0));
    assert_eq!(m.vm.read(mid, 1).unwrap(), b"Z");
    assert_eq!(call(&mut m, 9, [mid, PAGE, 3, 0x32, u64::MAX, 0]), Ok(mid));
    assert_eq!(m.vm.read(mid, 1).unwrap(), b"\0");
    assert_eq!(status(&mut m, p, MAPS).matches("[anon:").count(), 1);
    assert_eq!(call(&mut m, 11, [mid + PAGE, PAGE, 0, 0, 0, 0]), Ok(0));
    assert!(!status(&mut m, p, MAPS).contains("[anon:"));
}

#[test]
fn bad_names_holes_and_nonanonymous_targets_leave_existing_names_intact() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let at = call(&mut m, 9, [0, 2 * PAGE, 3, 0x22, u64::MAX, 0]).unwrap();
    m.vm.write(p + 256, &[b'z'; 79]).unwrap();
    assert_eq!(name(&mut m, at, PAGE, p + 256), Ok(0));
    let before = status(&mut m, p, MAPS);
    assert!(before.contains(&"z".repeat(79)));
    m.vm.write(p + 256, &[b'y'; 80]).unwrap();
    assert_eq!(name(&mut m, at, PAGE, p + 256), Err(22));
    for c in [b'[', b']', b'\\', b'$', b'`', b'\n', 0x1f, 0x7f, 0xff] {
        m.vm.write(p + 256, &[c, 0]).unwrap();
        assert_eq!(name(&mut m, at, PAGE, p + 256), Err(22));
    }
    assert_eq!(name(&mut m, at, PAGE, u64::MAX), Err(14));
    assert_eq!(name(&mut m, at + 1, 1, 0), Err(22));
    assert_eq!(name(&mut m, at, u64::MAX, 0), Err(22));
    assert_eq!(name(&mut m, at, 0, 0), Ok(0));
    assert_eq!(name(&mut m, at, 3 * PAGE, 0), Err(12));
    assert_eq!(name(&mut m, p, 1, 0), Err(9));
    assert_eq!(call(&mut m, 157, [VMA, 1, at, PAGE, 0, 0]), Err(22));
    assert!(status(&mut m, p, MAPS) == before);
    m.vm.write(p + 256, &[0]).unwrap();
    assert_eq!(name(&mut m, at, PAGE, p + 256), Ok(0));
    assert!(status(&mut m, p, MAPS).contains("[anon:]"));
    assert_eq!(name(&mut m, at, PAGE, 0), Ok(0));
    assert!(!status(&mut m, p, MAPS).contains("[anon:"));
}

#[test]
fn maps_only_expose_current_owner_and_preserve_shared_anonymous_names() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let at = call(&mut m, 9, [0, PAGE, 3, 0x21, u64::MAX, 0]).unwrap();
    m.vm.write(p + 256, b"shared buffer\0").unwrap();
    assert_eq!(name(&mut m, at, PAGE, p + 256), Ok(0));
    let expected = status(&mut m, p, MAPS);
    assert!(expected.contains("rw-s 00000000 00:00 0 [anon_shmem:shared buffer]"));
    for path in [
        "/proc/thread-self/maps",
        "/proc/1/maps",
        "/proc/self/task/1/maps",
    ] {
        assert!(status(&mut m, p, path) == expected);
        for flags in [1, 2, 512, 0x20_0000 | 2] {
            assert_eq!(open(&mut m, p, path, flags), Err(13));
        }
        assert_eq!(call(&mut m, 4, [p, p + 512, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 512 + 24).unwrap() as u32, 0o100444);
        assert_eq!(m.vm.word(p + 512 + 48), Ok(0));
    }
    for path in [
        "/proc/2/maps",
        "/proc/01/maps",
        "/proc/self/task/2/maps",
        "/proc/self/task/1/a/maps",
    ] {
        assert_eq!(open(&mut m, p, path, 0), Err(2));
    }
    let fd = open(&mut m, p, MAPS, 0).unwrap();
    assert_eq!(m.mapping_data(fd as i32), Err(19));
    let mut regs = Registers::default();
    let child = call(&mut m, 56, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.tid, child);
    assert_eq!(open(&mut m, p, "/proc/1/maps", 0), Err(2));
    assert!(status(&mut m, p, MAPS) == expected);
    assert_eq!(call(&mut m, 0, [fd, p + 512, 10, 0, 0, 0]), Err(13));
    assert_eq!(name(&mut m, at, PAGE, 0), Ok(0));
    assert!(!status(&mut m, p, MAPS).contains("[anon_shmem:"));
    assert_eq!(call(&mut m, 231, [0; 6]), Ok(0));
    m.rotate(&mut regs, false).unwrap();
    assert!(read(&mut m, p, fd) == expected.as_bytes());
    assert!(status(&mut m, p, MAPS) == expected);
}

#[test]
fn vfork_shares_the_pages_but_not_permission_to_read_a_parent_snapshot() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let expected = status(&mut m, p, MAPS);
    let fd = open(&mut m, p, MAPS, 0).unwrap();
    let mut regs = Registers::default();
    let child = call(&mut m, 58, [0; 6]).unwrap();
    regs.rax = child;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(call(&mut m, 0, [fd, p + 512, 10, 0, 0, 0]), Err(13));
    assert!(status(&mut m, p, MAPS) == expected);
    assert_eq!(call(&mut m, 231, [0; 6]), Ok(0));
    m.rotate(&mut regs, false).unwrap();
    assert!(read(&mut m, p, fd) == expected.as_bytes());
}

#[test]
fn exec_replaces_map_authority_even_when_the_pid_does_not_change() {
    let mut fs = Store::new();
    fs.insert("/bin/example", crate::image::tests::sample());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let fd = open(&mut m, p, MAPS, 0).unwrap();
    m.vm.write(p, b"/bin/missing\0").unwrap();
    let mut regs = Registers::default();
    assert_eq!(m.execve(&mut regs, p, 0, 0), Err(2));
    assert!(m.file_data(fd as i32).is_ok());
    m.vm.write(p, b"/bin/example\0").unwrap();
    let pid = m.family.pid();
    m.execve(&mut regs, p, 0, 0).unwrap();
    assert_eq!(m.family.pid(), pid);
    let q = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let current = open(&mut m, q, MAPS, 0).unwrap();
    assert!(m.file_data(current as i32).is_ok());
    assert_eq!(call(&mut m, 0, [fd, q + 512, 10, 0, 0, 0]), Err(13));
}

#[cfg(not(feature = "tools"))]
#[test]
fn prctl_denied_by_seccomp_cannot_rename_a_range() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let at = call(&mut m, 9, [0, PAGE, 3, 0x22, u64::MAX, 0]).unwrap();
    m.vm.write(p + 256, b"arena\0").unwrap();
    assert_eq!(name(&mut m, at, PAGE, p + 256), Ok(0));
    let before = status(&mut m, p, MAPS);
    assert_eq!(call(&mut m, 157, [38, 1, 0, 0, 0, 0]), Ok(0));
    // Load the syscall number and return EACCES only for prctl.
    m.vm.put(p, 4).unwrap();
    m.vm.put(p + 8, p + 16).unwrap();
    m.vm.put(p + 16, 0x20).unwrap();
    m.vm.put(p + 24, 0x15 | (1 << 24) | (157 << 32)).unwrap();
    m.vm.put(p + 32, 6 | (0x0005_000d << 32)).unwrap();
    m.vm.put(p + 40, 6 | (0x7fff_0000 << 32)).unwrap();
    assert_eq!(call(&mut m, 317, [1, 0, p, 0, 0, 0]), Ok(0));
    assert_eq!(name(&mut m, at, PAGE, 0), Err(13));
    assert!(status(&mut m, p, MAPS) == before);
}
