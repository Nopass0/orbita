//! Own a reader result until the BSP binds the window's actual page tables.
//! No user address, borrowed input, volume or mutable descriptor survives
//! admission. The payload itself is never copied into the queued plan.
use super::*;
use crate::{context::Registers, image::command::delivery_name, runtime::Machine, store::Store};
use core::ops::Range;

const WAYLAND_CLIENT: u16 = 1 << 13;
const INVALID: &str = "invalid source window";

struct Span {
    offset: u64,
    size: u64,
    rights: u32,
    skip: u64,
    data: Range<usize>,
}

pub(in crate::runtime) struct Main {
    version: Arc<Vec<u8>>,
    spans: Vec<Span>,
    size: u64,
    origin: u64,
    entry: u64,
    auxiliary: (u64, u64),
}

impl Main {
    fn own(image: LinkedImage<'_>) -> Result<Self, &'static str> {
        let version = image.version();
        let program = image.program();
        let origin = image.origin();
        let last = program.regions().last().ok_or(INVALID)?;
        let size = last.address() - origin + last.length();
        let mut spans = Vec::new();
        spans.try_reserve_exact(program.regions().len()).map_err(|_| INVALID)?;
        for region in program.regions() {
            let (skip, bytes) = region.initial();
            // Validate provenance by exact slice identity, including the
            // leading 64-byte exclusion and potentially empty initial data.
            let begin = bytes.as_ptr().addr().checked_sub(version.as_ptr().addr()).ok_or(INVALID)?;
            let data = begin..begin.checked_add(bytes.len()).ok_or(INVALID)?;
            if !core::ptr::eq(version.get(data.clone()).ok_or(INVALID)?, bytes) {
                return Err(INVALID);
            }
            spans.push(Span {
                offset: region.address() - origin, size: region.length(),
                rights: region.rights(), skip, data,
            });
        }
        Ok(Self {
            version, spans, size, origin, entry: program.entry(), auxiliary: image.auxiliary(),
        })
    }

    fn install(&self, vm: &mut Memory) -> Result<Loaded, &'static str> {
        map(vm, self.size, self.origin, self.entry, self.auxiliary, |vm, base| {
            let mut scratch = Vec::new();
            for span in &self.spans {
                let bytes = self.version.get(span.data.clone()).ok_or(INVALID)?;
                commit(vm, base + span.offset, span.size, span.rights, span.skip, bytes, &mut scratch)?;
            }
            Ok(())
        })
    }

    pub(in crate::runtime) fn enter(
        self, machine: &mut Machine<'_>, args: &[String], env: &[String],
    ) -> Result<Registers, String> {
        let path = args.first().ok_or(INVALID)?;
        machine.local.set_name(path.rsplit('/').next().unwrap_or(path).as_bytes());
        let image = self.install(&mut machine.vm)?;
        machine.start_loaded(path, args, env, Some(INTERPRETER), image)
    }
}

/// Owned, single-use window admission. No raw bytes or launch addresses
/// can be supplied independently of a validated, pinned reader result.
pub struct SourceWindow {
    name: String,
    main: Main,
    system: System,
}

impl SourceWindow {
    /// Check the command and every required system module before queueing.
    /// Only an exact direct Wayland import enables the private display path.
    pub fn open<D: SectorDevice>(
        image: LinkedImage<'_>, path: &str, fs: &OrbitaDiskFs, device: &mut D,
    ) -> Result<Self, &'static str> {
        Self::admit(image, path, |imports| System::open(fs, device, imports))
    }

    /// Keep the same client and dependency checks without a system disk.
    #[cfg(feature = "source-system")]
    pub fn desktop(
        image: LinkedImage<'_>, path: &str, files: &SourceSystem,
    ) -> Result<Self, &'static str> {
        Self::admit(image, path, |imports| System::desktop(files, imports))
    }

    fn admit(
        image: LinkedImage<'_>, path: &str, open: impl FnOnce(u16) -> Result<System, &'static str>,
    ) -> Result<Self, &'static str> {
        let name = path.rsplit('/').next().ok_or(INVALID)?;
        if !delivery_name(name) || name.eq_ignore_ascii_case("telegram")
            || image.imports() & WAYLAND_CLIENT == 0
        {
            return Err(INVALID);
        }
        let imports = image.imports();
        let main = Main::own(image)?;
        let system = open(imports)?;
        Ok(Self { name: name.into(), main, system })
    }

    /// Safe ASCII basename for the desktop caption.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Reauthorize this exact immutable file when the desktop job starts.
    pub fn version(&self) -> Arc<Vec<u8>> {
        self.main.version.clone()
    }

    /// Total verified system payload, including transitive dependencies.
    pub fn system_bytes(&self) -> usize {
        self.system.bytes()
    }

    /// Verified system file reads for this launch only.
    #[cfg(feature = "source-disk")]
    pub fn disk_counts(&self) -> orbita_fs::diskfs::ScanCounts {
        self.system.counts
    }

    pub(in crate::runtime) fn into_parts(self) -> (Store, String, Main) {
        let path = format!("/usr/bin/{}", self.name);
        let fs = self.system.mount(&path, self.main.version.clone());
        (fs, path, self.main)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::consume;
    use orbita_fs::diskfs::SECTOR;

    struct Disk(Vec<[u8; SECTOR]>, bool);
    impl SectorDevice for Disk {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            assert!(!self.1, "unapproved profile touched the volume");
            *out = self.0[lba as usize];
            true
        }

        fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
            assert!(!self.1);
            self.0[lba as usize] = *data;
            true
        }
    }

    fn submit(version: Arc<Vec<u8>>, mask: u32, run: impl FnOnce(LinkedImage<'_>)) {
        let mut reply = Vec::from(*b"ORBRNG\x01\x01");
        for word in [
            0x2011u32, 7, 3, 3 | mask << 8,
            0, 0, 0xa00, 0xb00, 4,
            0x2011, 0x1011, 0x1111, 0x1111, 5,
            0x51d0, 0x31d0, 0x1e21, 0x30f0, 6,
        ] {
            reply.extend_from_slice(&word.to_le_bytes());
        }
        consume(version, &reply, [(32, 0x3200), (28, 480), (256, 516)], run);
    }

    #[test]
    fn window_requires_a_direct_display_import_and_an_ordinary_basename() {
        let mut disk = Disk(vec![[0; SECTOR]; 4096], false);
        OrbitaDiskFs::format(&mut disk, 4096).unwrap();
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        disk.1 = true;
        let version = Arc::new(vec![0x48; 0x4ff1]);
        for (mask, path) in [
            (0x011, "old"), (0x1001, "old"), (0x2001, "TeLeGram"),
            (0x2001, "elf"), (0x2001, "v8-engine"), (0x2001, "missing/"),
        ] {
            submit(version.clone(), mask, |main| {
                assert!(matches!(SourceWindow::open(main, path, &fs, &mut disk), Err(INVALID)));
            });
        }
    }

    #[test]
    fn queued_spans_keep_the_original_and_map_on_the_new_root_only() {
        let mut original = Arc::new(vec![0x48; 0x4ff1]);
        let mut queued = None;
        submit(original.clone(), 0x2001, |main| queued = Some(Main::own(main).unwrap()));
        let mut main = queued.unwrap();
        assert!(Arc::ptr_eq(&main.version, &original));
        Arc::make_mut(&mut original).fill(0xc3);
        assert_eq!(main.version[0x1011], 0x48);
        let mut m = Memory::default();
        let expected = m.allocate(main.size, 2 << 20, 0).unwrap();
        m.release(expected, main.size).unwrap();
        let valid = main.spans[2].data.clone();
        main.spans[2].data = 0..main.version.len() + 1;
        assert!(main.install(&mut m).is_err());
        assert!(m.read(expected, 1).is_err());
        main.spans[2].data = valid;
        let loaded = main.install(&mut m).unwrap();
        assert_eq!(loaded.base, expected);
        assert_eq!(loaded.entry, expected + 0x2011);
        assert_eq!(loaded.phdr, expected + 64);
        assert_eq!(m.read(expected, 64).unwrap(), [0; 64]);
        assert_eq!(m.read(expected + 64, 64).unwrap(), [0x48; 64]);
        assert_eq!(m.read(expected + 0x2000, 17).unwrap(), [0; 17]);
        assert_eq!(m.read(loaded.entry, 128).unwrap(), [0x48; 128]);
        assert!(m.executable_at(loaded.entry));
        assert!(m.write(loaded.entry, &[0]).is_err());
        assert!(m.read(expected + 0x4000, 1).is_err());
        let data = expected + 0x51d0;
        assert!(!m.executable_at(data));
        m.write(data, &[0]).unwrap();
        assert_eq!(main.version[0x31d0], 0x48);
        assert_eq!(m.read(expected + 0x6ff1, 128).unwrap(), [0; 128]);
        m.release(expected, main.size).unwrap();
        assert!(m.read(loaded.entry, 1).is_err());
    }
}
