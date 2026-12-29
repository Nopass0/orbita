//! The user-mode reader already checked the dependency profile. The kernel
//! never resolves a client string on the system disk. Each component
//! must be present on the selected volume and pinned in full.
use super::{Content, Store};
use crate::{
    image::{command::{INTERPRETER, plan::Code}, validate_library},
    prelude::*,
};
use alloc::sync::Arc;
use orbita_fs::diskfs::{OrbitaDiskFs, SectorDevice};
use sha2::{Digest, Sha256};

#[cfg(feature = "source-catalog")]
mod catalog;
#[cfg(feature = "source-system")]
pub(crate) mod desktop;

const LIBC: &str = "/usr/lib/x86_64-linux-gnu/libc.so.6";
const UNAVAILABLE: &str = "run: verified system components unavailable";

struct Pin {
    path: &'static str,
    len: usize,
    digest: [u8; 32],
}

const LOADER: Pin = Pin {
    path: "/system/lib/x86-64/ld-orbita.orbimg",
    len: 225576,
    digest: [
        0x44, 0xef, 0x48, 0x55, 0x97, 0x45, 0x18, 0xde,
        0x0d, 0x72, 0x4c, 0xbb, 0x73, 0x36, 0x3d, 0x11,
        0x0c, 0xae, 0x78, 0xf9, 0x59, 0xf8, 0x16, 0x7f,
        0x60, 0xd9, 0x37, 0x9a, 0xeb, 0xba, 0xc3, 0x0a,
    ],
};
const C_LIBRARY: Pin = Pin {
    path: "/system/lib/x86-64/libc.so.6.orbimg",
    len: 1995216,
    digest: [
        0xf4, 0x66, 0x20, 0x55, 0x5b, 0xc3, 0x6d, 0xbc,
        0x5d, 0xbb, 0xfc, 0x83, 0x83, 0x79, 0xa9, 0x35,
        0xdd, 0xb1, 0x6b, 0xdd, 0xd8, 0xbf, 0xb9, 0x0b,
        0xb1, 0x41, 0x7e, 0xad, 0x67, 0x65, 0x16, 0x31,
    ],
};

pub(crate) const SYSTEM_BYTES: usize = LOADER.len + C_LIBRARY.len;

#[derive(Default)]
struct Checks {
    #[cfg(feature = "source-disk")]
    counts: orbita_fs::diskfs::ScanCounts,
}

impl Checks {
    fn read<D: SectorDevice>(
        &mut self, pin: &Pin, fs: &OrbitaDiskFs, device: &mut D,
    ) -> Result<Arc<Vec<u8>>, &'static str> {
        #[cfg(feature = "source-disk")]
        let (data, digest) = {
            let mut hash = Sha256::new();
            let (data, counts) = fs.read_file_observed(device, pin.path, pin.len, &mut |chunk| {
                hash.update(chunk);
            }).map_err(|_| UNAVAILABLE)?;
            self.counts.requests += counts.requests;
            self.counts.sectors += counts.sectors;
            self.counts.callback_bytes += counts.callback_bytes;
            (data, hash.finalize())
        };
        #[cfg(not(feature = "source-disk"))]
        let (data, digest) = {
            let data = fs.read_file_checked(device, pin.path, pin.len).map_err(|_| UNAVAILABLE)?;
            let digest = Sha256::digest(&data);
            (data, digest)
        };
        if data.len() != pin.len || digest[..] != pin.digest {
            return Err(UNAVAILABLE);
        }
        Ok(Arc::new(data))
    }
}

#[cfg(test)]
impl Pin {
    fn read<D: SectorDevice>(
        &self, fs: &OrbitaDiskFs, device: &mut D,
    ) -> Result<Arc<Vec<u8>>, &'static str> {
        Checks::default().read(self, fs, device)
    }
}

pub(crate) struct System {
    linker: Arc<Code>,
    libc: Arc<Vec<u8>>,
    #[cfg(feature = "source-catalog")]
    extra: Vec<(&'static str, Arc<Vec<u8>>)>,
    #[cfg(feature = "source-disk")]
    pub(crate) counts: orbita_fs::diskfs::ScanCounts,
}

impl System {
    pub(crate) fn open<D: SectorDevice>(
        fs: &OrbitaDiskFs, device: &mut D, imports: u16,
    ) -> Result<Self, &'static str> {
        Self::checked(imports, |pin, checks| checks.read(pin, fs, device))
    }

    #[cfg(feature = "source-system")]
    pub(crate) fn desktop(files: &desktop::SourceSystem, imports: u16) -> Result<Self, &'static str> {
        if !files.supports(imports) {
            return Err(UNAVAILABLE);
        }
        Self::checked(imports, |pin, _| files.read(pin))
    }

    fn checked(
        imports: u16,
        mut read: impl FnMut(&Pin, &mut Checks) -> Result<Arc<Vec<u8>>, &'static str>,
    ) -> Result<Self, &'static str> {
        #[cfg(feature = "source-catalog")]
        let selected = catalog::required(imports)?;
        #[cfg(not(feature = "source-catalog"))]
        if imports != 1 {
            return Err(UNAVAILABLE);
        }
        let mut checks = Checks::default();
        let linker = Arc::new(Code::system_linker(read(&LOADER, &mut checks)?)?);
        let libc = read(&C_LIBRARY, &mut checks)?;
        validate_library(&libc)?;
        #[cfg(feature = "source-catalog")]
        let extra = {
            let mut extra = Vec::new();
            for library in selected {
                let bytes = read(&library.pin, &mut checks)?;
                validate_library(&bytes)?;
                extra.push((library.guest, bytes));
            }
            extra
        };
        Ok(Self {
            linker, libc,
            #[cfg(feature = "source-catalog")]
            extra,
            #[cfg(feature = "source-disk")]
            counts: checks.counts,
        })
    }

    pub(crate) fn bytes(&self) -> usize {
        let size = SYSTEM_BYTES;
        #[cfg(feature = "source-catalog")]
        let size = size + self.extra.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
        size
    }

    pub(crate) fn mount(self, path: &str, main: Arc<Vec<u8>>) -> Store {
        let mut fs = Store::new();
        let end = main.len();
        fs.install(path, Content::window(main, 0..end));
        fs.install(INTERPRETER, Content::program(&self.linker));
        fs.install(LIBC, Content::window(self.libc, 0..C_LIBRARY.len));
        for key in [path, INTERPRETER, LIBC] {
            fs.modes.insert(key.into(), 0o555);
        }
        #[cfg(feature = "source-catalog")]
        for (key, bytes) in self.extra {
            let end = bytes.len();
            fs.install(key, Content::window(bytes, 0..end));
            fs.modes.insert(key.into(), 0o555);
        }
        // /proc/self/exe may be read. No raw program, writable file, COW
        // copy or alias can be passed to the kernel image reader via exec.
        fs.command_images.insert(INTERPRETER.into(), fs.files[INTERPRETER].clone());
        fs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::command::{Directory, tests::helper_fixture};
    use orbita_fs::diskfs::SECTOR;

    struct Device {
        data: Vec<[u8; SECTOR]>,
        reads: usize,
        fail: bool,
    }

    impl SectorDevice for Device {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            self.reads += 1;
            if self.fail {
                return false;
            }
            *out = self.data[lba as usize];
            true
        }

        fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
            self.data[lba as usize] = *data;
            true
        }
    }

    #[test]
    fn disk_pins_require_complete_bytes_and_reopen_without_a_cache() {
        let mut d = Device { data: vec![[0; SECTOR]; 4096], reads: 0, fail: false };
        OrbitaDiskFs::format(&mut d, 4096).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut d).unwrap();
        let mut bytes = vec![0x57; SECTOR + 7];
        let pin = Pin {
            path: LOADER.path, len: bytes.len(), digest: Sha256::digest(&bytes).into(),
        };
        assert!(fs.write_file(&mut d, "/home/user/ld-orbita.orbimg", &bytes));
        assert!(fs.write_file(&mut d, C_LIBRARY.path, &bytes));
        let before = d.reads;
        assert!(pin.read(&fs, &mut d).is_err());
        assert!(System::open(&fs, &mut d, 1).is_err());
        assert_eq!(d.reads, before);
        assert!(fs.write_file(&mut d, pin.path, &bytes));
        let saved = pin.read(&fs, &mut d).unwrap();
        assert_eq!(*saved, bytes);
        // The real production pin rejects valid reads with the wrong size.
        assert!(System::open(&fs, &mut d, 1).is_err());
        d.fail = true;
        assert!(pin.read(&fs, &mut d).is_err());
        d.fail = false;
        bytes[SECTOR] ^= 1;
        assert!(fs.write_file(&mut d, pin.path, &bytes));
        assert!(pin.read(&fs, &mut d).is_err());
        assert_eq!(saved[SECTOR], 0x57);
        bytes.push(0);
        assert!(fs.write_file(&mut d, pin.path, &bytes));
        let before = d.reads;
        assert!(pin.read(&fs, &mut d).is_err());
        assert_eq!(d.reads, before);
        assert!(fs.delete_file(&mut d, pin.path));
        assert!(fs.create_dir(&mut d, pin.path));
        assert!(pin.read(&fs, &mut d).is_err());
    }

    #[cfg(feature = "source-window")]
    #[test]
    fn split_layout_libraries_reject_same_length_substitutes_on_orbitafs() {
        let mut d = Device { data: vec![[0; SECTOR]; 4096], reads: 0, fail: false };
        OrbitaDiskFs::format(&mut d, 4096).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut d).unwrap();
        let mut seen = 0;
        for lib in catalog::required(0xc001).unwrap() {
            let pin = &lib.pin;
            let mut bytes = vec![0x57; pin.len];
            assert!(fs.write_file(&mut d, pin.path, &bytes));
            let control = Pin {
                path: pin.path, len: bytes.len(), digest: Sha256::digest(&bytes).into(),
            };
            assert_eq!(*control.read(&fs, &mut d).unwrap(), bytes);
            assert_eq!(pin.read(&fs, &mut d).unwrap_err(), UNAVAILABLE);
            bytes[pin.len - 1] ^= 1;
            assert!(fs.write_file(&mut d, pin.path, &bytes));
            assert_eq!(control.read(&fs, &mut d).unwrap_err(), UNAVAILABLE);
            assert_eq!(pin.read(&fs, &mut d).unwrap_err(), UNAVAILABLE);
            seen += 1;
        }
        assert_eq!(seen, 2);
    }

    #[test]
    fn invalid_or_disabled_sets_do_not_touch_the_volume() {
        let mut d = Device { data: vec![[0; SECTOR]; 4096], reads: 0, fail: false };
        OrbitaDiskFs::format(&mut d, 4096).unwrap();
        let fs = OrbitaDiskFs::mount(&mut d).unwrap();
        let before = d.reads;
        for invalid in [0, 2, 0x4000, 0xfffe] {
            assert!(System::open(&fs, &mut d, invalid).is_err());
        }
        #[cfg(not(feature = "source-catalog"))]
        assert!(System::open(&fs, &mut d, 3).is_err());
        assert_eq!(d.reads, before);
    }

    #[test]
    fn only_a_standalone_unmodified_linker_can_reach_the_code_reader() {
        let volume = helper_fixture();
        let dir = Directory::read(&volume).unwrap();
        let nested = Arc::new(volume[dir.program.bytes].to_vec());
        assert!(Code::system_linker(nested).is_err());
        let linker = Arc::new(volume[dir.linker.bytes].to_vec());
        let mut wrong = (*linker).clone();
        wrong[0] ^= 1;
        assert!(Code::system_linker(Arc::new(wrong)).is_err());
        let code = Code::system_linker(linker.clone()).unwrap();
        assert_eq!(code.name(), crate::image::command::LINKER);
        let path = "/usr/bin/inspect";
        let source = Arc::new(vec![0x48; 8192]);
        let system = System {
            linker: Arc::new(code), libc: Arc::new(vec![0; C_LIBRARY.len]),
            #[cfg(feature = "source-catalog")]
            extra: vec![("/usr/lib/x86_64-linux-gnu/libm.so.6", Arc::new(vec![0xa5; 100]))],
            #[cfg(feature = "source-disk")]
            counts: Default::default(),
        };
        let mut fs = system.mount(path, source.clone());
        assert_eq!(fs.files[path].as_ptr(), source.as_ptr());
        assert_eq!(fs.code_file(path, false), Err(13));
        assert_eq!(fs.code_file(LIBC, false), Err(13));
        #[cfg(feature = "source-catalog")]
        {
            let key = "/usr/lib/x86_64-linux-gnu/libm.so.6";
            assert_eq!(fs.files[key].as_slice(), [0xa5; 100]);
            assert_eq!(fs.modes[key], 0o555);
            assert_eq!(fs.code_file(key, true), Err(13));
            assert!(!fs.files.contains_key("/usr/lib/x86_64-linux-gnu/libtinfo.so.6"));
        }
        assert_eq!(fs.code_file(INTERPRETER, false), Err(13));
        let original = fs.code_file(INTERPRETER, true).unwrap();
        assert_eq!(original.as_ptr(), linker.as_ptr());
        assert!(original.plan().is_some());
        fs.links.insert("/tmp/link".into(), INTERPRETER.into());
        assert_eq!(fs.code_file("/tmp/link", true), Err(13));
        fs.insert(INTERPRETER, linker.to_vec());
        fs.modes.insert(INTERPRETER.into(), 0o555);
        assert_eq!(fs.code_file(INTERPRETER, true), Err(13));
    }
}
