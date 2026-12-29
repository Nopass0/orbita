use super::*;
use alloc::{format, sync::Arc};

const DELAY: bool = cfg!(feature = "demand-private");
const EXE: &str = "/home/user/old";
const DIR: &[u8] = b"/home/user/work";
const DENIED: u64 = -13i64 as u64;

fn launch(image: Arc<Vec<u8>>) -> Command {
    let mut command = Command::new();
    let mut linux = Linux::new(14, EXE.as_bytes(), DIR);
    linux.mount_desktop(image, 1000, 1000).unwrap();
    assert_eq!(linux.private_pending(), DELAY);
    command.linux = linux;
    command
}

#[test]
fn stdout_and_home_keep_the_private_namespace_dormant() {
    let image = Arc::new(b"original".to_vec());
    let mut c = launch(image.clone());
    assert_eq!(Arc::strong_count(&image), 2);
    assert_eq!(c.run(186, [0; 4]), 14);
    assert!(!c.linux.desktop_call(1, 1));
    assert!(
        c.linux
            .syscall(&mut c.mem, c.frame, 1, [1, 0, 23, 0, 0, 0])
            .is_none()
    );
    c.fs.create_file_path("/home/user/work/sample", b"actual")
        .unwrap();
    c.mem.write(32, b"sample\0");
    let fd = c.run(2, [32, 0, 0, 0]);
    assert_eq!(fd, 3);
    assert_eq!(c.run(0, [fd, 128, 12, 0]), 6);
    assert_eq!(c.mem.read(128, 6), Some(b"actual".as_slice()));
    assert_eq!(c.run(3, [fd, 0, 0, 0]), 0);
    assert_eq!(c.linux.private_pending(), DELAY);
    assert_eq!(
        c.linux.syscall(&mut c.mem, c.frame, 231, [23; 6]),
        Some(Next::Exit(23))
    );
    drop(c);
    assert_eq!(Arc::strong_count(&image), 1);
}

#[test]
fn first_private_lookup_retains_the_exact_image_and_live_home() {
    let image = Arc::new(b"original".to_vec());
    let mut c = launch(image.clone());
    c.fs.create_file_path(EXE, b"replacement").unwrap();
    c.mem.write(32, b"/home/user\0");
    assert_eq!(c.run(80, [32, 0, 0, 0]), 0);
    assert_eq!(c.linux.private_pending(), DELAY);
    c.mem.write(32, b"/proc/self/exe\0");
    let pin = c.run(2, [32, 0, 0, 0]);
    assert_eq!(pin, 3);
    assert!(!c.linux.private_pending());
    assert_eq!(Arc::strong_count(&image), 2);
    assert_eq!(c.run(0, [pin, 128, 16, 0]), 8);
    assert_eq!(c.mem.read(128, 8), Some(b"original".as_slice()));
    assert_eq!(c.run(2, [32, 1, 0, 0]), DENIED);
    c.mem.write(32, b"old\0");
    let current = c.run(2, [32, 0, 0, 0]);
    assert_eq!(current, 4);
    assert_eq!(c.run(0, [current, 128, 16, 0]), 11);
    assert_eq!(c.mem.read(128, 11), Some(b"replacement".as_slice()));
    assert_eq!(c.run(17, [pin, 128, 8, 0]), 8);
    assert_eq!(c.mem.read(128, 8), Some(b"original".as_slice()));
    assert_eq!(Arc::strong_count(&image), 2);
    drop(c);
    assert_eq!(Arc::strong_count(&image), 1);
}

#[test]
fn first_tmp_open_preserves_umask_and_is_not_shared() {
    let image = Arc::new(b"binary".to_vec());
    let mut c = launch(image.clone());
    assert_eq!(c.run(95, [0o077, 0, 0, 0]), 0o022);
    assert_eq!(c.linux.private_pending(), DELAY);
    c.mem.write(32, b"/tmp/sample\0");
    let fd = c.run(2, [32, 0x42, 0o666, 0]);
    assert_eq!(fd, 3);
    assert!(!c.linux.private_pending());
    assert_eq!(c.run(5, [fd, 128, 0, 0]), 0);
    assert_eq!(number(&c.mem.0[152..]) & 0o777, 0o600);
    let mut second = launch(image);
    second.mem.write(32, b"/tmp/sample\0");
    assert_eq!(second.run(2, [32, 0, 0, 0]), NO_ENTRY);
    assert!(c.fs.stat_path("/tmp/sample").is_err());
}

#[test]
fn absent_or_wrong_desktop_never_materializes_or_falls_back() {
    let image = Arc::new(b"binary".to_vec());
    let mut c = launch(image);
    c.mem.write(32, b"/proc/self/exe\0");
    assert!(c.linux.desktop_call(2, 32));
    assert_eq!(
        call(&mut c.linux, &mut c.mem, c.frame, 2, [32, 0, 0, 0, 0, 0]).value,
        DENIED
    );
    assert_eq!(c.linux.private_pending(), DELAY);
    let mut wrong = Linux::<u32>::new(15, EXE.as_bytes(), DIR);
    wrong
        .mount_desktop(Arc::new(b"another".to_vec()), 1001, 1001)
        .unwrap();
    let mut view = DesktopFiles::bind(&mut c.fs, 1000).unwrap();
    assert_eq!(
        wrong.desktop_syscall(&mut c.mem, 2, [32, 0, 0, 0, 0, 0], &mut view),
        Some(DENIED)
    );
    assert_eq!(wrong.private_pending(), DELAY);
    assert!(
        wrong
            .mount_desktop(Arc::new(Vec::new()), 1001, 1001)
            .is_err()
    );
}

#[test]
fn invalid_or_ambiguous_inputs_still_take_the_checked_eager_path() {
    let image = Arc::new(b"binary".to_vec());
    let long = format!("/home/user/{}", "x".repeat(256));
    for path in ["/home/user/../bad", "/proc/self/exe", &long] {
        let mut linux = Linux::<u32>::new(14, path.as_bytes(), DIR);
        assert!(linux.mount_desktop(image.clone(), 1000, 1000).is_err());
        assert!(!linux.private_pending());
    }
    for (path, cwd, uid, gid) in [
        ("/bin/command", DIR, 1000, 1000),
        (EXE, b"/work", 1000, 1000),
        (EXE, DIR, 0, 0),
        (EXE, DIR, 1001, 1000),
        (EXE, DIR, u32::MAX, u32::MAX),
    ] {
        let mut linux = Linux::<u32>::new(14, path.as_bytes(), cwd);
        linux.mount_desktop(image.clone(), uid, gid).unwrap();
        assert!(!linux.private_pending());
    }
    let mut isolated = Linux::<u32>::new(14, EXE.as_bytes(), DIR);
    isolated.mount(image, "/home/user", 1000, 1000).unwrap();
    assert!(!isolated.private_pending());
}
