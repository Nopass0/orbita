//! Convert a single checked operating-system module during a desktop build.
//! This host tool has no command-line path or application conversion mode.
//! Stdin and stdout carry exactly one shared library or the pinned linker.
use orbita_linux_abi::image::{import_library, import_member, validate_library};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};

const BOUND: usize = 16 << 20;
const LINKER: &str = include_str!("../../orbita-linux-abi/profiles/rtld.lock");

fn convert(kind: &str, bytes: &mut Vec<u8>) -> Result<(), &'static str> {
    if bytes.len() > BOUND || !bytes.starts_with(b"\x7fELF") {
        return Err("invalid system module");
    }
    match kind {
        "library" => {
            import_library(bytes)?;
            validate_library(bytes)
        }
        "linker" => {
            let id = format!("{} {:x}", bytes.len(), Sha256::digest(&*bytes));
            if id != LINKER.trim() {
                return Err("unrecognized linker build");
            }
            // The stock Debian slot is 96 bytes longer than the pinned
            // editor. The native plan binds this complete, zero-filled slot.
            if bytes.len() > 225_672 {
                return Err("linker exceeds the system slot");
            }
            bytes.resize(225_672, 0);
            import_member(bytes)
        }
        _ => Err("expected library or linker"),
    }
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 2 {
        return Err(io::Error::other("expected one component type"));
    }
    let mut bytes = Vec::new();
    io::stdin().take(BOUND as u64 + 1).read_to_end(&mut bytes)?;
    convert(&args[1], &mut bytes).map_err(io::Error::other)?;
    io::stdout().write_all(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_application_mode_or_arbitrary_linker() {
        for kind in ["program", "file", "linker", "library", ""] {
            let mut fake = Vec::from(*b"\x7fELF");
            assert!(convert(kind, &mut fake).is_err());
        }
        assert!(convert("linker", &mut vec![0; 225_576]).is_err());
    }
}
