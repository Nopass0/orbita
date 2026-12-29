//! A spawned reporter inherits two selected endpoints. It can send one
//! over the other before it exits. The caller reaps before receiving.
use super::*;
use crate::image::tests::sample;

const PIPE: u64 = 13;
const BLOCKED: u64 = 1 << 14;

fn disposition(m: &mut Machine<'_>, p: u64, sig: u64, new: Option<[u64; 4]>) -> [u64; 4] {
    let mut r = Registers { rax: 13, ..Default::default() };
    let at = if let Some(words) = new {
        for (i, word) in words.into_iter().enumerate() {
            m.vm.put(p + i as u64 * 8, word).unwrap();
        }
        p
    } else { 0 };
    m.syscall(&mut r, [sig, at, p + 32, 8, 0, 0]).unwrap();
    core::array::from_fn(|i| m.vm.word(p + 32 + i as u64 * 8).unwrap())
}

fn reporter(m: &mut Machine<'_>, p: u64, clear: u64) -> (Registers, u64) {
    m.vm.put(p, VM | VFORK | clear).unwrap();
    m.vm.put(p + 32, SIGCHLD).unwrap();
    m.vm.put(p + 40, p + 4096).unwrap();
    m.vm.put(p + 48, 4096).unwrap();
    let mut r = Registers::default();
    let pid = m.clone3(&r, p, 88).unwrap();
    r.rax = pid;
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), pid);
    (r, pid)
}

#[test]
fn ignored_signal_discards_old_image_metadata_but_preserves_blocked_set() {
    for clear in [0, 1 << 32] {
        let mut fs = Store::new();
        fs.insert("/bin/reporter", sample());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        m.vm.write(p + 128, b"/bin/reporter\0/missing\0").unwrap();
        // SA_RESTART | SA_ONSTACK | SA_RESTORER and SIGUSR2 in sa_mask.
        let ignored = [1, 0x1c00_0000, p + 1024, 1 << 11];
        let clean = [1, 0, 0, 0];
        disposition(&mut m, p + 160, PIPE, Some(ignored));
        disposition(&mut m, p + 160, 10, Some([p + 1536, 0, 0, 0]));
        m.vm.put(p + 224, BLOCKED).unwrap();
        let mut mask = Registers { rax: 14, ..Default::default() };
        assert_eq!(m.syscall(&mut mask, [2, p + 224, 0, 8, 0, 0]), Ok(0));
        let (mut r, id) = reporter(&mut m, p, clear);
        let inherited = if clear == 0 { ignored } else { clean };
        assert_eq!(disposition(&mut m, p + 160, PIPE, None), inherited);
        assert_eq!(m.execve(&mut r, p + 142, 0, 0), Err(2));
        assert_eq!(disposition(&mut m, p + 160, PIPE, None), inherited);
        assert_eq!(m.execve(&mut r, p + 128, 0, 0), Ok(0));
        let q = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(disposition(&mut m, q, PIPE, None), clean);
        assert_eq!(disposition(&mut m, q, 10, None), [0; 4]);
        assert_eq!(m.syscall(&mut mask, [0, 0, q, 8, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(q), Ok(BLOCKED));
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(disposition(&mut m, p + 160, PIPE, None), ignored);
        assert_eq!(m.waitid([1, id, 0, 4, 0, 0]), Ok(0));
    }
}

fn message(m: &mut Machine<'_>, p: u64, capacity: u64) {
    for (offset, value) in [(16, p+128), (24, 1), (32, p+64), (40, capacity), (128, p+144), (136, 4)] {
        m.vm.put(p + offset, value).unwrap();
    }
}

#[test]
fn child_credentials_and_rights_survive_exec_and_waitid_without_leaking_other_fds() {
    let mut fs = Store::new();
    fs.insert("/bin/reporter", sample());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(8192, 4096, 3).unwrap();
    m.vm.write(p + 128, b"/bin/reporter\0").unwrap();
    // Two SOCK_SEQPACKET pairs, all four slots start with FD_CLOEXEC.
    for at in [p + 160, p + 168] {
        m.network(53, [1, 5 | 0x8_0000, 0, at, 0, 0]).unwrap();
    }
    assert_eq!(m.vm.word(p + 160), Ok(3 | (4 << 32)));
    assert_eq!(m.vm.word(p + 168), Ok(5 | (6 << 32)));
    m.vm.put(p + 176, 1).unwrap();
    m.network(54, [3, 1, 16, p + 176, 4, 0]).unwrap();
    let (mut r, id) = reporter(&mut m, p, 1 << 32);
    for fd in [4, 5] {
        assert_eq!(m.files(72, [fd, 2, 0, 0, 0, 0]), Ok(0));
    }
    assert_eq!(m.execve(&mut r, p + 128, 0, 0), Ok(0));
    for fd in [3, 6] {
        assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Err(9));
    }
    let q = m.vm.allocate(4096, 4096, 3).unwrap();
    message(&mut m, q, 24);
    m.vm.put(q + 64, 20).unwrap();
    m.vm.put(q + 72, 1 | (1 << 32)).unwrap();
    m.vm.put(q + 80, 5).unwrap();
    m.vm.write(q + 144, b"ping").unwrap();
    assert_eq!(m.message(4, q, 0x4000, true), Ok(4));
    m.exit = Some(0);
    m.rotate(&mut r, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    for fd in [4, 5] {
        assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(1));
        m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
    }
    assert_eq!(m.waitid([1, id, p + 512, 4 | 0x0100_0000, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 528), Ok(id | (1000 << 32)));
    assert_eq!(m.waitid([1, id, 0, 4, 0, 0]), Ok(0));
    assert_eq!(m.waitid([1, id, 0, 4, 0, 0]), Err(10));
    let q = p + 256;
    message(&mut m, q, 56);
    assert_eq!(m.message(3, q, 0x4000_0000, false), Ok(4));
    assert_eq!(m.vm.read(q + 144, 4).unwrap(), b"ping");
    assert_eq!(m.vm.word(q + 40), Ok(56));
    assert_eq!(m.vm.word(q + 72), Ok(1 | (2 << 32)));
    assert_eq!(m.vm.word(q + 80), Ok(id | (1000 << 32)));
    assert_eq!(m.vm.word(q + 104), Ok(1 | (1 << 32)));
    let delivered = m.vm.word(q + 112).unwrap();
    assert_eq!(m.files(72, [delivered, 1, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.files(1, [delivered, q + 144, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.files(0, [6, q + 160, 4, 0, 0, 0]), Ok(4));
    assert_eq!(m.vm.read(q + 160, 4).unwrap(), b"ping");
}
