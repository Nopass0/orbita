//! Resolve a pinned V8 worker for stock package deliveries.
use super::v8_probe::native;
use sha2::{Digest, Sha256};
use std::{io, path::Path, process::Stdio};

/// Use the same build and selection policy as Live USB and Setup. Pass the
/// current binary to the importer so that Cargo never recursively builds it.
pub(super) fn stock(root: &Path) -> io::Result<Vec<u8>> {
    let status = super::python_host::command()
        .map_err(io::Error::other)?
        .arg("-B")
        .arg(root.join("scripts/native_v8.py"))
        .arg("--import-using")
        .arg(std::env::current_exe()?)
        .env("PYTHONIOENCODING", "utf-8")
        .stderr(Stdio::inherit())
        .output()?;
    if !status.status.success() {
        return Err(io::Error::other(
            "V8 build failed. Supply a trusted local worker in ORBITA_V8_NATIVE or build on Linux x86-64",
        ));
    }
    let output = std::str::from_utf8(&status.stdout).map_err(io::Error::other)?;
    let (digest, path) = receipt(output)?;
    let bytes = native(path)?;
    require_stock_protocols(&bytes)?;
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(io::Error::other("V8 worker changed during packaging"));
    }
    Ok(bytes)
}

pub(super) fn require_stock_protocols(bytes: &[u8]) -> io::Result<()> {
    use orbita_compat::native::{ScriptProtocols, image};
    if image::read(bytes)
        .ok()
        .and_then(|p| ScriptProtocols::inspect(&p))
        .is_some_and(ScriptProtocols::complete)
    {
        Ok(())
    } else {
        Err(io::Error::other(
            "rebuild V8 with modules, inspector, terminal and SDK client support",
        ))
    }
}

fn receipt(output: &str) -> io::Result<(&str, &Path)> {
    let (digest, file) = output
        .lines()
        .last()
        .and_then(|line| line.split_once(' '))
        .ok_or_else(|| io::Error::other("missing V8 worker receipt"))?;
    let path = Path::new(file);
    if digest.len() != 64
        || !digest.bytes().all(|c| c.is_ascii_hexdigit())
        || !path.is_absolute()
        || path.extension().is_none_or(|s| s != "orbimg")
    {
        return Err(io::Error::other("invalid V8 worker receipt"));
    }
    Ok((digest, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_compat::native::image;

    #[test]
    fn receipt_allows_spaces_but_never_infers_a_path_from_build_logs() {
        let worker = std::env::current_dir()
            .unwrap()
            .join("two names")
            .join("v8.orbimg");
        let digest = "f1".repeat(32);
        let log = format!("Building\n{digest} {}\r\n", worker.display());
        assert_eq!(receipt(&log).unwrap(), (digest.as_str(), worker.as_path()));
        for bad in [
            String::new(),
            format!("missing {}", worker.display()),
            format!("{digest} relative.orbimg"),
            format!("{log}untrusted line\n"),
            log.replace("v8.orbimg", "v8.tgz"),
            log.replace("f1", "zz"),
        ] {
            assert!(receipt(&bad).is_err());
        }
    }

    #[test]
    fn a_valid_command_does_not_make_a_complete_browser_worker() {
        let bytes = image::import(include_bytes!(
            "../../orbita-compat/tests/examples/hello.elf"
        ))
        .unwrap();
        assert!(require_stock_protocols(&bytes).is_err());
    }
}
