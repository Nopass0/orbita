//! Read a fixed worker resource, without touching ordinary package deliveries.
use super::python_host;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::Stdio,
};

const CHECK: &str = include_str!("../../../scripts/check-v8-worker.py");
const MEMBERS: &str = include_str!("../../../crates/orbita-linux-abi/src/runtime/v8/server.paths");
const STATIC: &str = include_str!("../../../crates/orbita-linux-abi/src/runtime/v8/server-15.paths");

/// Reject files which change size while reading. Pass the same bytes to the
/// archive validator and the FAT planner, so there is no reopen in between.
pub(super) fn bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    let len = metadata.len();
    if !metadata.is_file() || !(24..=limit).contains(&len) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::with_capacity(len as usize + 1);
    file.take(len + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

pub(super) fn archive(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = bounded(path, 64 << 20)?;
    let mut child = python_host::command()
        .map_err(io::Error::other)?
        .args(["-I", "-c", CHECK])
        .args(MEMBERS.lines())
        .args(STATIC.lines())
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = child.stdin.take().expect("piped stdin").write_all(&bytes);
    if !child.wait()?.success() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a trusted v8-fixture.py --worker or --worker-15 archive",
        ));
    }
    sent?;
    Ok(bytes)
}

/// The dedicated native worker has no loader, library archive or SDK host.
/// This is a structural check only. The caller must trust the build input.
pub(super) fn native(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = bounded(path, 128 << 20)?;
    validate_native(&bytes)?;
    Ok(bytes)
}

fn validate_native(bytes: &[u8]) -> io::Result<()> {
    use orbita_compat::{Platform, native::image};
    if image::read(bytes).is_ok_and(|program| program.platform() == Platform::Linux) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a static x86-64 V8 worker from v8-fixture.py --native-15",
        ))
    }
}

#[cfg(test)]
mod native_tests {
    use super::*;
    use orbita_compat::native::image;

    #[test]
    fn only_a_complete_installed_linux_image_can_be_pinned_as_a_worker() {
        let linux = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
        let windows = include_bytes!("../../orbita-compat/tests/examples/hello.exe");
        let bytes = image::import(linux).unwrap();
        validate_native(&bytes).unwrap();
        assert!(validate_native(linux).is_err());
        assert!(validate_native(&bytes[..bytes.len() - 1]).is_err());
        assert!(validate_native(&image::import(windows).unwrap()).is_err());
    }
}
