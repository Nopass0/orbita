//! Read a fixed worker resource, without touching ordinary package deliveries.
use super::python_host;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::Stdio,
};

const CHECK: &str = include_str!("../../../scripts/check-v8-worker.py");
const MEMBERS: &str = include_str!("../../../apps/elf/src/runtime/v8/server.paths");
const STATIC: &str = include_str!("../../../apps/elf/src/runtime/v8/server-15.paths");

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
