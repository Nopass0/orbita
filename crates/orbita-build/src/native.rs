//! Offline conversion of previously built Orbita packages. No code is run.
use orbita_sdk::package::{Image, linked_image};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

const MAX_PACKAGE: u64 = 32 << 20;
const MAX_INPUT: u64 = 512 << 20;
const HEADER: usize = 24;

fn split(package: &[u8]) -> Result<(&[u8], &[u8]), &'static str> {
    let head = package.get(..HEADER).ok_or("short package")?;
    if head[..16] != *b"ORBEXEC\0\x01\0\0\0\x01\0\0\0" {
        return Err("expected unprivileged ORBEXEC version 1");
    }
    let manifest = u32::from_le_bytes(head[16..20].try_into().unwrap()) as usize;
    let payload = u32::from_le_bytes(head[20..24].try_into().unwrap()) as usize;
    if !(1..=65536).contains(&manifest) {
        return Err("invalid manifest length");
    }
    let (meta, data) = package
        .split_at_checked(HEADER + manifest)
        .ok_or("short manifest")?;
    if data.len() != payload {
        return Err("incorrect package length");
    }
    let text = std::str::from_utf8(&meta[HEADER..]).map_err(|_| "invalid manifest")?;
    if !text.lines().any(|s| s.starts_with("name=") && s.len() > 5)
        || !text.lines().any(|s| s == "base=0x10000000")
        || text.contains('\0')
    {
        return Err("expected a linked Orbita application");
    }
    Ok((meta, data))
}

pub(crate) fn bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other("oversized package"));
    }
    Ok(bytes)
}

/// Check the same image contract that the running kernel enforces.
pub(crate) fn check(path: &Path) -> io::Result<()> {
    let bytes = bounded(path, MAX_INPUT + 4096)?;
    if bytes.starts_with(&orbita_linux_abi::image::command::MAGIC) {
        let d = orbita_linux_abi::image::command::validate(&bytes).map_err(io::Error::other)?;
        println!(
            "{}  ORBIMG v5 x86-64  {}  {} libraries  {} helpers  {} resources  {} bytes",
            path.display(),
            d.program.name,
            d.libraries().len(),
            d.helpers().len(),
            d.resources().len(),
            bytes.len()
        );
        return Ok(());
    }
    if bytes.starts_with(b"ORBIMG") {
        let plan = orbita_compat::native::image::read(&bytes)
            .map_err(|e| io::Error::other(format!("bad console image ({e:?})")))?;
        println!(
            "{}  ORBIMG x86-64  {:?} ABI  {} regions  {} bytes  entry {:#x}",
            path.display(),
            plan.platform(),
            plan.regions().len(),
            bytes.len(),
            plan.entry()
        );
        return Ok(());
    }
    if bytes.len() as u64 > MAX_PACKAGE {
        return Err(io::Error::other("oversized package"));
    }
    let (_, data) = split(&bytes).map_err(io::Error::other)?;
    let image = Image::parse(data).map_err(|e| io::Error::other(format!("bad image ({e:?})")))?;
    println!(
        "{}  ORBIMG x86-64  {} regions  {} bytes  entry {:#x}",
        path.display(),
        image.regions().len(),
        data.len(),
        image.entry()
    );
    Ok(())
}

/// Import only a checked console image. Raw files never become privileged
/// SDK packages or receive a manifest, install flags or an autorun entry.
pub(crate) fn import(input: &Path, output: &Path) -> io::Result<()> {
    let source = bounded(input, MAX_INPUT)?;
    let image = orbita_compat::native::image::import(&source)
        .map_err(|e| io::Error::other(format!("unsupported console program ({e:?})")))?;
    let mut new = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    new.write_all(&image)?;
    new.sync_all()?;
    println!(
        "{} -> {} ({} -> {} bytes)",
        input.display(),
        output.display(),
        source.len(),
        image.len()
    );
    Ok(())
}

fn convert(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    let (header, data) = split(bytes)?;
    if Image::parse(data).is_ok() {
        return Err("package already uses the native format");
    }
    let image = linked_image(data)?;
    let mut output = header.to_vec();
    output[20..24].copy_from_slice(&(image.len() as u32).to_le_bytes());
    output.extend_from_slice(&image);
    Ok(output)
}

/// Preserve the original and refuse to replace an existing destination.
pub(crate) fn repack(input: &Path, output: &Path) -> io::Result<()> {
    let bytes = bounded(input, MAX_PACKAGE)?;
    let converted = convert(&bytes).map_err(io::Error::other)?;
    let mut new = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    new.write_all(&converted)?;
    new.sync_all()?;
    println!(
        "{} -> {} ({} -> {} bytes)",
        input.display(),
        output.display(),
        bytes.len(),
        converted.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_import_refuses_to_replace_a_file_and_is_not_an_sdk_package() {
        let temp = std::env::temp_dir().join(format!(
            "orbita-console-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&temp).unwrap();
        let input = temp.join("file");
        let output = temp.join("file.orbimg");
        let bytes = include_bytes!("../../orbita-compat/tests/examples/hello.elf");
        std::fs::write(&input, bytes).unwrap();
        import(&input, &output).unwrap();
        check(&output).unwrap();
        let before = std::fs::read(&output).unwrap();
        assert!(split(&before).is_err());
        assert!(Image::parse(&before).is_err());
        assert!(orbita_compat::native::image::read(&before).is_ok());
        assert_eq!(
            import(&input, &output).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(import(&output, &temp.join("invalid")).is_err());
        assert!(!temp.join("invalid").exists());
        assert_eq!(std::fs::read(&output).unwrap(), before);
        assert_eq!(std::fs::read(&input).unwrap(), bytes);
        std::fs::remove_dir_all(&temp).unwrap();
    }

    #[test]
    fn old_orbita_manifest_is_preserved_and_payload_replaced() {
        let mut package = orbita_sdk::package::machine_code("sample", &[0xc3]).unwrap();
        let prefix = split(&package).unwrap().0.len();
        package.truncate(prefix);
        let mut elf = [0; 121];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (off, value) in [
            (16, 2u16),
            (18, 62),
            (20, 1),
            (32, 64),
            (52, 64),
            (54, 56),
            (56, 1),
            (64, 1),
            (68, 5),
            (72, 120),
            (96, 1),
            (104, 1),
            (112, 1),
        ] {
            elf[off..off + 2].copy_from_slice(&value.to_le_bytes());
        }
        for off in [24, 80, 88] {
            elf[off..off + 8].copy_from_slice(&0x10000000u64.to_le_bytes());
        }
        elf[120] = 0xc3;
        package[20..24].copy_from_slice(&121u32.to_le_bytes());
        package.extend(elf);
        let result = convert(&package).unwrap();
        assert_eq!(
            result,
            orbita_sdk::package::machine_code("sample", &[0xc3]).unwrap()
        );
        assert!(convert(&result).is_err());
        for len in 0..package.len() {
            assert!(convert(&package[..len]).is_err());
        }
        package.push(0);
        assert!(convert(&package).is_err());
        package.pop();
        package[10] = 1;
        assert!(convert(&package).is_err());
    }
}
