//! Metadata descriptors still support stat and the five fd-management
//! commands. A rejected operation must not alter flags, data or owner mode.
use super::{CLOEXEC, Machine};
use crate::store::Store;

const PATH: u64 = 0x20_0000;

fn each(mut check: impl FnMut(&mut Machine<'_>, u64, u64)) {
    let mut fs = Store::new();
    fs.insert("/tmp/item", b"value".to_vec());
    fs.links.insert("/tmp/alias".into(), "item".into());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    for (path, extra) in [
        (b"/tmp/item\0".as_slice(), 0),
        (b"/tmp\0", 0x1_0000),
        (b"/tmp/alias\0", 0x2_0000),
    ] {
        m.vm.write(p, path).unwrap();
        let fd = m.files(2, [p, PATH | extra | CLOEXEC, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(5, [fd, p + 128, 0, 0, 0, 0]), Ok(0));
        let mode = m.vm.word(p + 152).unwrap();
        assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(72, [fd, 2, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(0));
        for command in [0, 1030] {
            let alias = m.files(72, [fd, command, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(72, [alias, 1, 0, 0, 0, 0]), Ok(u64::from(command == 1030)));
            check(&mut m, alias, p + 256);
            assert_eq!(m.files(72, [fd, 3, 0, 0, 0, 0]), Ok(PATH | extra));
            assert_eq!(m.files(5, [alias, p + 128, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(p + 152).unwrap(), mode);
            assert_eq!(m.fs.file("/tmp/item").unwrap().as_slice(), b"value");
        }
    }
}

#[test]
fn path_only_cannot_change_file_permissions_or_length() {
    each(|m, fd, p| {
        for (number, a, b, c) in [
            (91, 0o400, 0, 0), (77, 0, 0, 0), (285, 0, 0, 1),
            (0, p, 1, 0), (1, p, 1, 0),
        ] {
            assert_eq!(m.files(number, [fd, a, b, c, 0, 0]), Err(9), "syscall {number}");
        }
    });
}

#[test]
fn path_only_cannot_mutate_shared_flags_or_take_locks() {
    each(|m, fd, p| {
        for (cmd, arg) in [(4, 0x800), (5, p), (6, u64::MAX), (8, 0), (9, 0), (1034, 0)] {
            assert_eq!(m.files(72, [fd, cmd, arg, 0, 0, 0]), Err(9), "fcntl {cmd}");
        }
        assert_eq!(m.files(73, [fd, 6, 0, 0, 0, 0]), Err(9));
    });
}

#[test]
fn ioctl_and_empty_vectors_fail_before_accessing_a_caller_buffer() {
    each(|m, fd, p| {
        m.vm.put(p, 1).unwrap();
        for request in [0x5421, 0x541b, 0] {
            for ptr in [p, u64::MAX] {
                assert_eq!(m.files(16, [fd, request, ptr, 0, 0, 0]), Err(9));
            }
        }
        assert_eq!(m.vm.word(p).unwrap(), 1);
        for number in [19, 20] {
            assert_eq!(m.files(number, [fd, 0, 0, 0, 0, 0]), Err(9));
            assert_eq!(m.files(number, [fd, u64::MAX, 1, 0, 0, 0]), Err(9));
        }
    });
}
