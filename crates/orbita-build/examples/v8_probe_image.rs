//! Combine locally built browser, terminal and worker bundles with a trusted
//! worker resource on a fresh test disk. No bundle may start automatically.
#[path = "../src/python_host.rs"]
mod python_host;
#[path = "../src/v8_probe.rs"]
mod v8_probe;

use orbita_fs::fat_writer::{PkgFile, plan_pkg_image};
use std::{
    env,
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
};

fn valid(bytes: &[u8], name: &str) -> bool {
    let manifest = format!(
        "name={name}\nentry=orb_main\nbase=0x10000000\nversion=0.1.0\nauto=0\nrequires=ring3\n"
    );
    let start = 24 + manifest.len();
    bytes.len() >= start + 64
        && bytes[..16] == *b"ORBEXEC\0\x01\0\0\0\x01\0\0\0"
        && bytes[16..20] == (manifest.len() as u32).to_le_bytes()
        && bytes[20..24] == ((bytes.len() - start) as u32).to_le_bytes()
        && bytes[24..start] == *manifest.as_bytes()
        && bytes[start..].starts_with(b"\x7fELF\x02\x01\x01")
        && bytes[start + 16..start + 20] == [2, 0, 62, 0]
}

fn package(path: &Path, name: &str) -> io::Result<Vec<u8>> {
    let bytes = v8_probe::bounded(path, 24 << 20)?;
    if !valid(&bytes, name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected local ring3 package {name}"),
        ));
    }
    Ok(bytes)
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [browser, terminal, engine, archive, output] = args.as_slice() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected browser.orbpkg terminal.orbpkg v8-engine.orbpkg v8.tgz new.img",
        ));
    };
    let browser = package(browser.as_ref(), "browser")?;
    let terminal = package(terminal.as_ref(), "terminal")?;
    let engine = package(engine.as_ref(), "v8-engine")?;
    let archive = v8_probe::archive(archive.as_ref())?;
    let files = [
        PkgFile {
            name: "browser.orbpkg",
            data: &browser,
        },
        PkgFile {
            name: "terminal.orbpkg",
            data: &terminal,
        },
        PkgFile {
            name: "v8-engine.orbpkg",
            data: &engine,
        },
        PkgFile {
            name: "v8.tgz",
            data: &archive,
        },
    ];
    let disk = plan_pkg_image(&files);
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)?;
    for part in disk.parts() {
        out.write_all(part)?;
    }
    out.flush()?;
    println!("V8 probe delivery: {} bytes", disk.byte_len());
    Ok(())
}

#[test]
fn strict_app_identity_size_and_privileges() {
    let manifest =
        b"name=v8-engine\nentry=orb_main\nbase=0x10000000\nversion=0.1.0\nauto=0\nrequires=ring3\n";
    let mut package = b"ORBEXEC\0\x01\0\0\0\x01\0\0\0".to_vec();
    package.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    package.extend_from_slice(&64u32.to_le_bytes());
    package.extend_from_slice(manifest);
    let mut elf = [0; 64];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    elf[16..20].copy_from_slice(&[2, 0, 62, 0]);
    package.extend_from_slice(&elf);
    assert!(valid(&package, "v8-engine"));
    assert!(!valid(&package, "browser"));
    for end in 0..package.len() {
        assert!(!valid(&package[..end], "v8-engine"));
    }
    let auto = package.windows(6).position(|a| a == b"auto=0").unwrap();
    package[auto + 5] = b'1';
    assert!(!valid(&package, "v8-engine"));
}
