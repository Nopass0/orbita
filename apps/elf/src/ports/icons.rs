//! PNG metadata for checked desktop packages. The package and the extracted
//! image have independent pins. No system path or icon comes from user code.
use super::{Artifact, BufReader, File, OpenOptions, Path, Read, Store, Write, io, packages};
use sha2::{Digest, Sha256};

struct Icon {
    package: &'static str,
    sha: &'static str,
    png: &'static str,
    len: usize,
    src: Source,
}

enum Source {
    QtResource {
        offset: usize,
        executable_len: usize,
        tar_data: u64,
    },
}

pub(crate) struct App {
    pub title: &'static str,
    name: &'static str,
    icon: Icon,
}

const TELEGRAM: App = App {
    name: "telegram",
    title: "Telegram Desktop · Linux",
    icon: Icon {
        package: "telegram",
        sha: "90431460a80947853ce4b5974da3b30fadbbb8968554ae25daa5b43100d8daf9",
        png: "44af9a76a532559ef8cb450b48096713be819103ab79a19d7e4abb9b32ff4cb7",
        len: 21447,
        src: Source::QtResource {
            // Telegram Desktop 7.5.4 linux-x64, original 256×256 Qt PNG.
            offset: 208_220_205,
            executable_len: 279_234_536,
            tar_data: 14_761_984,
        },
    },
};

pub(crate) fn profile(name: &str) -> Option<&'static App> {
    match name {
        "telegram" => Some(&TELEGRAM),
        _ => None,
    }
}

impl orbita_linux_abi::runtime::wayland::WindowProfile for App {
    fn title(&self) -> &str {
        self.title
    }

    fn png<'a>(&self, fs: &'a Store, program: &str) -> Option<&'a [u8]> {
        self.png(fs, program)
    }
}

impl App {
    fn package(&self) -> Option<Artifact> {
        packages(self.name).find(|p| p.id == self.icon.package && p.sha == self.icon.sha)
    }

    pub(crate) fn png<'a>(&self, fs: &'a Store, program: &str) -> Option<&'a [u8]> {
        self.package()?;
        if super::entry(self.name)? != program || fs.resolve(program).ok()? != program {
            return None;
        }
        let bytes = match self.icon.src {
            Source::QtResource {
                offset,
                executable_len,
                ..
            } => {
                let exe = fs.files.get(program)?;
                if exe.len() != executable_len {
                    return None;
                }
                exe.get(offset..offset.checked_add(self.icon.len)?)?
            }
        };
        self.icon.matches(bytes).then_some(bytes)
    }

    fn read_installed(&self, source: File) -> io::Result<Vec<u8>> {
        match self.icon.src {
            Source::QtResource {
                tar_data,
                offset,
                executable_len,
            } => {
                if self.icon.len > 256 << 10
                    || offset
                        .checked_add(self.icon.len)
                        .is_none_or(|n| n > executable_len)
                {
                    return Err(io::Error::other("invalid resource bounds"));
                }
                // Stream the pinned prefix only. Avoid creating a second
                // copy of the 279 MB binary just to obtain a 21 KiB icon.
                let mut stream = lzma_rust2::XzReader::new_mem_limit(
                    BufReader::with_capacity(65536, source),
                    false,
                    96 << 10,
                );
                let skip = tar_data
                    .checked_add(offset as u64)
                    .ok_or(io::Error::other("invalid offset"))?;
                if io::copy(&mut stream.by_ref().take(skip), &mut io::sink())? != skip {
                    return Err(io::Error::other("truncated application archive"));
                }
                let mut image = vec![0; self.icon.len];
                stream.read_exact(&mut image)?;
                Ok(image)
            }
        }
    }

    pub(super) fn export(&self) -> io::Result<()> {
        let archive = self
            .package()
            .ok_or(io::Error::other("icon does not match this release"))?;
        let input = archive.file();
        let output = input.with_extension("png");
        self.export_at(archive, &input, &output)
    }

    fn export_at(&self, archive: Artifact, input: &Path, output: &Path) -> io::Result<()> {
        if let Ok(f) = File::open(output) {
            let mut data = Vec::new();
            f.take(self.icon.len as u64 + 1).read_to_end(&mut data)?;
            if self.icon.matches(&data) {
                return Ok(());
            }
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "different file at icon path",
            ));
        }
        let png = self.read_installed(archive.validate(input)?)?;
        if !self.icon.matches(&png) {
            return Err(io::Error::other("icon checksum mismatch"));
        }
        // Create exclusively, even if another job finished first.
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(output)?;
        file.write_all(&png)?;
        file.flush()
    }
}

impl Icon {
    fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.len
            && (33..=256 << 10).contains(&bytes.len())
            && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            && format!("{:x}", Sha256::digest(bytes)) == self.png
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_a_path_or_a_header_cannot_choose_an_icon() {
        assert!(profile("telegram -quit").is_none());
        assert!(profile("/Telegram/Telegram").is_none());
        let mut fs = Store::new();
        let key = "/Telegram/Telegram";
        let mut fake = vec![0; TELEGRAM.icon.len];
        fake[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        assert!(!TELEGRAM.icon.matches(&fake));
        fs.insert(key, fake);
        assert!(TELEGRAM.png(&fs, key).is_none());
        assert!(TELEGRAM.png(&fs, "/other").is_none());
        assert_eq!(
            TELEGRAM.package().unwrap().file().with_extension("png"),
            Path::new("/home/.ports/telegram-90431460a8094785.png")
        );
    }

    #[test]
    #[ignore = "requires verified Telegram Desktop archive in ORBITA_TELEGRAM_CACHE"]
    fn export_original_telegram_icon_without_executing_the_client() {
        use std::{env, fs, path::PathBuf};
        let archive = TELEGRAM.package().unwrap();
        let input = PathBuf::from(env::var_os("ORBITA_TELEGRAM_CACHE").unwrap())
            .join(archive.url.rsplit('/').next().unwrap());
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let dir = env::temp_dir().join(format!(
            "orbita-elf-png-{:032x}",
            u128::from_le_bytes(nonce)
        ));
        fs::create_dir(&dir).unwrap();
        let output = dir.join("app.png");
        TELEGRAM.export_at(archive, &input, &output).unwrap();
        let bytes = fs::read(&output).unwrap();
        assert!(TELEGRAM.icon.matches(&bytes));
        assert_eq!(&bytes[16..24], &[0, 0, 1, 0, 0, 0, 1, 0]);
        // The verified sidecar is reusable even if the payload has moved.
        TELEGRAM
            .export_at(archive, &dir.join("missing"), &output)
            .unwrap();
        fs::write(&output, b"keep").unwrap();
        let err = TELEGRAM.export_at(archive, &input, &output).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&output).unwrap(), b"keep");
        fs::remove_file(&output).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
