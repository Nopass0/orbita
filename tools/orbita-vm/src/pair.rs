//! Launch the two-guest supervisor shipped with the VM tools. Python's
//! standard library handles local sockets for both source and ZIP launches.
//! No argument is evaluated by a shell or joined into a command line.

use std::ffi::OsString;

#[cfg(unix)]
pub(super) fn run(arguments: &[OsString]) -> Result<(), String> {
    use std::{env, os::unix::process::CommandExt, path::Path, process::Command};
    let deployment = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("scripts/orbita_pair.py")));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/orbita_pair.py");
    let entry = deployment.filter(|p| p.is_file()).unwrap_or(source);
    if !entry.is_file() {
        return Err("Missing scripts/orbita_pair.py beside the VM tools".into());
    }
    // Replace the CLI process, so Ctrl+C reaches the owner of both children.
    let error = Command::new("python3")
        .args(["-B", "-E", "-s"])
        .arg(entry)
        .args(arguments)
        .exec();
    Err(format!(
        "Cannot start the Python 3 VM pair supervisor: {error}"
    ))
}

#[cfg(not(unix))]
pub(super) fn run(_: &[OsString]) -> Result<(), String> {
    Err("VM pairs require a Unix host with AF_UNIX sockets and flock".into())
}
