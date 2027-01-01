//! Lookup must use the native volume's real inode, including an unlinked
//! open file. Never identify a replacement by reusing the old pathname.
use super::*;

#[test]
fn native_description_keeps_its_identity_after_unlink_and_recreation() {
    let mut fs = desktop();
    let mut root = Store::new();
    root.insert("/tmp/private", vec![44]);
    let (mut m, p) = process(&mut root, &mut fs);
    let (buf, id, stat) = (p + 128, p + 192, p + 256);
    let cwd = (-100i64) as u64;
    let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
    m.vm.put(buf, 12).unwrap();
    assert_eq!(m.files(303, [cwd, p, buf, id, 0, 0]), Ok(0));
    let native = m.vm.read(buf, 20).unwrap();
    assert_eq!(m.vm.word(id), Ok(2));
    assert_eq!(m.files(332, [cwd, p, 0, 0x1000, stat, 0]), Ok(0));
    assert_eq!(m.vm.word(id), m.vm.word(stat + 144));
    assert_eq!(m.vm.word(buf + 12), m.vm.word(stat + 32));
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    let new = m.files(2, [p, 0x42, 0o600, 0, 0, 0]).unwrap();
    assert_ne!(new, fd);
    assert_eq!(m.files(303, [cwd, p, buf, id, 0, 0]), Ok(0));
    assert_ne!(m.vm.read(buf, 20).unwrap(), native);
    assert_eq!(m.files(303, [fd, p + 4, buf, id, 0x1201, 0]), Ok(0));
    assert_eq!(m.vm.read(buf, 20).unwrap(), native);
    assert_eq!(m.files(332, [fd, p + 4, 0x1000, 0x4000, stat, 0]), Ok(0));
    assert_eq!(m.vm.word(id), m.vm.word(stat + 144));
    m.vm.write(p, b"/tmp/private\0").unwrap();
    assert_eq!(m.files(303, [cwd, p, buf, id, 0, 0]), Ok(0));
    assert_eq!(m.vm.read(id, 4).unwrap(), 1u32.to_le_bytes());
    assert_ne!(m.vm.read(buf, 20).unwrap(), native);
}
