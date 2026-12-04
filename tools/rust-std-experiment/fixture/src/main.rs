use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::process::ExitCode;

/// Exercise the descriptor interface only in the normal ring-3 pass.
fn check_read_only_fs() {
    const SAMPLE: &str = "/apps/std-probe.orbpkg";
    let cs: u16;
    // SAFETY: reading CS has no side effects or memory accesses.
    unsafe { std::arch::asm!("mov {0:x}, cs", out(reg) cs, options(nomem, nostack, preserves_flags)); }
    if cs & 3 != 3 { return; }

    assert_eq!(File::open("/apps/file-not-present.bin").unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(File::open("/apps/invalid\0path").unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(File::options().read(true).write(true).open(SAMPLE).unwrap_err().kind(), io::ErrorKind::Unsupported);
    let mut first = File::open(SAMPLE).unwrap();
    let mut second = File::open(SAMPLE).unwrap();
    assert_eq!(first.read(&mut []).unwrap(), 0);
    let mut signature = [0; 8];
    first.read_exact(&mut signature[..3]).unwrap();
    first.read_exact(&mut signature[3..]).unwrap();
    assert_eq!(&signature, b"ORBEXEC\0");
    assert_eq!(first.seek(SeekFrom::Start(0)).unwrap_err().kind(), io::ErrorKind::Unsupported);
    second.read_exact(&mut signature).unwrap();
    assert_eq!(&signature, b"ORBEXEC\0");
    let config = fs::read("/etc/orbita.conf").unwrap();
    assert!(config.starts_with(b"hostname=orbita\n"));
    let mut large = vec![0; 64 * 1024 + 1];
    assert_eq!(second.read(&mut large).unwrap(), 64 * 1024);

    let hash = |bytes: &[u8], state| {
        bytes.iter().fold(state, |state: u64, byte| (state ^ u64::from(*byte)).wrapping_mul(0x100000001b3))
    };
    let mut digest = hash(b"ORBEXEC\0", 0xcbf29ce484222325);
    let mut buffer = [0; 1024];
    let mut offset = 8;
    loop {
        let n = first.read(&mut buffer).unwrap();
        if n == 0 { break; }
        if offset < 8 + 64 * 1024 {
            let overlap = n.min(8 + 64 * 1024 - offset);
            assert_eq!(&buffer[..overlap], &large[offset - 8..offset - 8 + overlap]);
        }
        digest = hash(&buffer[..n], digest);
        offset += n;
    }
    assert!(offset > 64 * 1024);
    println!("std-probe fs bytes: {offset}:{digest:016x}");
    drop(first);
    drop(second);
    let mut descriptors: Vec<_> = (0..16).map(|_| File::open(SAMPLE).unwrap()).collect();
    assert_eq!(File::open(SAMPLE).unwrap_err().kind(), io::ErrorKind::Other);
    drop(descriptors.pop().unwrap());
    assert!(File::open(SAMPLE).is_ok());
    println!("std-probe fs: binary, EOF, NotFound, Drop");
}

fn main() -> ExitCode {
    let items = Vec::from(["Строка", "Orbita"]);
    let rendered = items.join(" ");
    assert_eq!(rendered, String::from("Строка Orbita"));
    println!("std-probe stdout: {rendered}");
    io::stderr()
        .write_all("std-probe stderr shared\n".as_bytes())
        .unwrap();
    let bad = io::stderr().write(&[0xff]).unwrap_err();
    assert_eq!(bad.kind(), io::ErrorKind::InvalidData);
    let err = io::stdin().read(&mut [0u8; 1]).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    check_read_only_fs();
    ExitCode::from(37)
}
