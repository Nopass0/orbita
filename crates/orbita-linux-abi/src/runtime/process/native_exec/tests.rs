use super::*;
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::{context::Registers, image::tests::sample, store::Store};

fn exec(m: &mut Machine<'_>, args: &[&str]) -> Result<u64> {
    let argv = m.vm.allocate(4096, 4096, 3)?;
    let first = argv + 512;
    let mut ptr = first;
    for (index, word) in args.iter().enumerate() {
        m.vm.put(argv + index as u64 * 8, ptr)?;
        m.vm.write(ptr, format!("{word}\0").as_bytes())?;
        ptr += word.len() as u64 + 1;
    }
    m.vm.put(argv + args.len() as u64 * 8, 0)?;
    m.execve(&mut Registers::default(), first, argv, 0)
}

#[test]
fn stdout_is_hidden_before_builtins_and_recovered_on_failure() {
    let mut root = Store::new();
    root.insert("/tmp/output", b"keep".to_vec());
    let mut m = Machine::new(&mut root, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, b"/tmp/output\0").unwrap();
    let fd = m.files(2, [p, 1, 0, 0, 0, 0]).unwrap();
    m.files(292, [fd, 1, 0x80000, 0, 0, 0]).unwrap();
    assert_eq!(exec(&mut m, &["/bin/echo", "discard"]), Err(9));
    assert_eq!(m.fs.file("/tmp/output").unwrap().as_slice(), b"keep");
    assert_eq!(m.files(72, [1, 1, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(1, [1, p, 1, 0, 0, 0]), Ok(1));
    assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(1));
    assert_eq!(exec(&mut m, &["/bin/true"]), Ok(0));
    assert!(!m.fds.contains_key(&1));
    assert!(m.fds.contains_key(&(fd as i32)));
}

#[test]
fn a_hidden_event_cannot_reply_before_the_descriptor_lookup() {
    let mut root = Store::new();
    let mut m = Machine::new(&mut root, false);
    let fd = m.event_syscall(290, [3, 0, 0, 0, 0, 0]).unwrap();
    m.files(292, [fd, 1, 0x80000, 0, 0, 0]).unwrap();
    assert_eq!(exec(&mut m, &["/bin/printf", "12345678"]), Err(9));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    assert_eq!(m.files(0, [1, p, 8, 0, 0, 0]), Ok(8));
    assert_eq!(m.vm.word(p), Ok(3));
    assert_eq!(exec(&mut m, &["/bin/true"]), Ok(0));
    assert!(!m.events.has(1));
    assert!(m.events.has(fd as i32));
}

#[test]
fn late_image_failure_rolls_back_stdio_flags_and_cwd() {
    let mut root = Store::new();
    root.insert("/bin/bad", vec![1]);
    let mut m = Machine::new(&mut root, false);
    m.files(292, [1, 25, 0x80000, 0, 0, 0]).unwrap();
    let cwd = m.cwd.clone();
    let out = m.fds[&1].path.clone();
    assert_eq!(
        exec(&mut m, &["/bin/sh", "-c", "cd /tmp; exec /bin/bad > sink"]),
        Err(8)
    );
    assert_eq!(m.fds[&1].path, out);
    assert_eq!(m.cwd, cwd);
    assert_eq!(m.files(72, [25, 1, 0, 0, 0, 0]), Ok(1));
    assert_eq!(m.exit, None);
}

#[test]
fn an_explicit_redirect_reuses_the_hidden_number_in_a_tail_image() {
    let mut root = Store::new();
    root.insert("/bin/tool", sample());
    let mut m = Machine::new(&mut root, false);
    m.files(72, [1, 2, 1, 0, 0, 0]).unwrap();
    m.files(292, [2, 25, 0x80000, 0, 0, 0]).unwrap();
    assert_eq!(
        exec(&mut m, &["/bin/sh", "-c", "exec /bin/tool > /tmp/out"]),
        Ok(0)
    );
    assert_eq!(m.fds[&1].path, "/tmp/out");
    assert!(!m.fds[&1].cloexec);
    assert!(!m.fds.contains_key(&25));
}
