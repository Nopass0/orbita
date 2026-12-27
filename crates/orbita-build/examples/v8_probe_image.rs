//! Combine locally built browser, terminal and worker bundles with a trusted
//! worker resource on a fresh test disk. No bundle may start automatically.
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
    bytes.len() >= start
        && bytes[..16] == *b"ORBEXEC\0\x01\0\0\0\x01\0\0\0"
        && bytes[16..20] == (manifest.len() as u32).to_le_bytes()
        && bytes[20..24] == ((bytes.len() - start) as u32).to_le_bytes()
        && bytes[24..start] == *manifest.as_bytes()
        && orbita_sdk::package::Image::parse(&bytes[start..]).is_ok()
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
    let [browser, terminal, native, output] = args.as_slice() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected browser.orbpkg terminal.orbpkg v8-engine.orbimg new.img",
        ));
    };
    let engine = v8_probe::native(native.as_ref())?;
    let browser = package(browser.as_ref(), "browser")?;
    let terminal = package(terminal.as_ref(), "terminal")?;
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
            name: "v8-engine.orbimg",
            data: &engine,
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
    let mut package = orbita_sdk::package::machine_code("terminal", &[0xc3]).unwrap();
    assert!(valid(&package, "terminal"));
    assert!(!valid(&package, "browser"));
    for end in 0..package.len() {
        assert!(!valid(&package[..end], "terminal"));
    }
    let auto = package.windows(6).position(|a| a == b"auto=0").unwrap();
    package[auto + 5] = b'1';
    assert!(!valid(&package, "terminal"));
}
