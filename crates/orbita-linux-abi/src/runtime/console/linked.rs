//! Execute a checked, unconverted position-independent main with native
//! system components. No code or service from the reader remains resident.
use super::{Instant, MAX_FOREGROUND_MS, Output, argv, execute};
use crate::{
    image::{Loaded, command::{INTERPRETER, valid_name}},
    memory::{Memory, PAGE},
    prelude::*,
    store::linked::System,
};
use alloc::sync::Arc;
use orbita_compat::native::image::source::LinkedImage;
use orbita_fs::{DesktopFiles, diskfs::{OrbitaDiskFs, SectorDevice}};

#[cfg(feature = "source-window")]
mod window;
#[cfg(feature = "source-window")]
pub use window::SourceWindow;
#[cfg(any(feature = "source-tools", feature = "source-reexec"))]
pub(crate) use window::Main as SourceMain;
#[cfg(feature = "source-system")]
pub use crate::store::linked::desktop::SourceSystem;

/// Minimum system payload for a linked command, including the linker and libc.
pub const SYSTEM_BYTES: usize = crate::store::linked::SYSTEM_BYTES;

/// One foreground admission. The source plan and verified components
/// cannot be replaced by a pathname or rebound between mapping and entry.
pub struct Linked<'a> {
    opened: Instant,
    budget_ms: u64,
    main: LinkedImage<'a>,
    path: String,
    system: System,
}

impl<'a> Linked<'a> {
    /// Begin the deadline before opening any pinned system component.
    pub fn open<D: SectorDevice>(
        main: LinkedImage<'a>, path: &str, fs: &OrbitaDiskFs, device: &mut D, budget_ms: u64,
    ) -> Result<Self, &'static str> {
        Self::admit(main, path, budget_ms, |imports| System::open(fs, device, imports))
    }

    /// Same command admission with the immutable desktop volume only.
    #[cfg(feature = "source-system")]
    pub fn desktop(
        main: LinkedImage<'a>, path: &str, files: &SourceSystem, budget_ms: u64,
    ) -> Result<Self, &'static str> {
        Self::admit(main, path, budget_ms, |imports| System::desktop(files, imports))
    }

    fn admit(
        main: LinkedImage<'a>, path: &str, budget_ms: u64,
        open: impl FnOnce(u16) -> Result<System, &'static str>,
    ) -> Result<Self, &'static str> {
        if budget_ms == 0 || budget_ms > MAX_FOREGROUND_MS {
            return Err("invalid foreground time limit");
        }
        let opened = Instant::now();
        let name = path.rsplit('/').next().filter(|s| valid_name(s)).ok_or("invalid command name")?;
        let path = format!("/usr/bin/{name}");
        let system = open(main.imports())?;
        Ok(Self { opened, budget_ms, main, path, system })
    }

    /// Exact bytes of all verified system files in this admission.
    pub fn system_bytes(&self) -> usize {
        self.system.bytes()
    }

    /// Aggregate logical reads for the exact set of verified system components.
    #[cfg(feature = "source-disk")]
    pub fn disk_counts(&self) -> orbita_fs::diskfs::ScanCounts {
        self.system.counts
    }

    /// Consume the checked plan in an already isolated high-address root.
    /// The callback marks the original linker mapping before the first entry.
    pub fn run(
        self, args: &[String], input: Option<Arc<Vec<u8>>>, home: (DesktopFiles<'_>, &str),
        mapped: impl FnOnce(),
    ) -> Result<Output, String> {
        let fs = self.system.mount(&self.path, self.main.version());
        let args = argv(self.path, args)?;
        execute(fs, args, input, Some(home), self.opened, self.budget_ms, |machine, args, env| {
            let path = &args[0];
            machine.local.set_name(path.rsplit('/').next().unwrap_or(path).as_bytes());
            let main = install(&mut machine.vm, &self.main)?;
            let regs = machine.start_loaded(path, args, env, Some(INTERPRETER), main)?;
            mapped();
            Ok(regs)
        })
    }
}

// Use the same alignment ceiling as the reader. Leave holes uncommitted,
// skip the wrapper, and zero any bytes preceding a shifted segment. No page
// is ever writable and executable, even during partial-page initialization.
fn install(vm: &mut Memory, main: &LinkedImage<'_>) -> Result<Loaded, &'static str> {
    let program = main.program();
    let origin = main.origin();
    let last = program.regions().last().ok_or("missing source ranges")?;
    let size = last.address() - origin + last.length();
    map(vm, size, origin, program.entry(), main.auxiliary(), |vm, base| {
        let mut scratch = Vec::new();
        for region in program.regions() {
            let offset = region.address() - origin;
            let (skip, bytes) = region.initial();
            commit(vm, base + offset, region.length(), region.rights(), skip, bytes, &mut scratch)?;
        }
        Ok(())
    })
}

// Foreground mains borrow the reader's source. A queued window holds only
// the checked offsets into its own immutable version. Both use this exact
// reservation, rollback and entry calculation.
fn map(
    vm: &mut Memory, size: u64, origin: u64, entry: u64, auxiliary: (u64, u64),
    populate: impl FnOnce(&mut Memory, u64) -> Result<(), &'static str>,
) -> Result<Loaded, &'static str> {
    let base = vm.allocate(size, 2 << 20, 0).map_err(|_| "no linked address range")?;
    let mapped = populate(vm, base).map(|()| {
        let (phdr, phnum) = auxiliary;
        Loaded {
            base,
            entry: base + (entry - origin),
            end: base + size,
            phdr: base + (phdr - origin),
            phnum,
        }
    });
    if mapped.is_err() {
        vm.release(base, size).map_err(|_| "linked mapping rollback failed")?;
    }
    mapped
}

fn commit(
    vm: &mut Memory, at: u64, size: u64, rights: u32, skip: u64, data: &[u8], scratch: &mut Vec<u8>,
) -> Result<(), &'static str> {
    const ERROR: &str = "linked image initialization failed";
    if skip == 0 {
        return vm.commit_image(at, size, rights, data).map_err(|_| ERROR);
    }
    if skip >= PAGE || size < PAGE || data.len() as u64 > size - skip {
        return Err(ERROR);
    }
    let n = data.len().min((PAGE - skip) as usize);
    scratch.clear();
    scratch.try_reserve_exact(skip as usize + n).map_err(|_| ERROR)?;
    scratch.resize(skip as usize, 0);
    scratch.extend_from_slice(&data[..n]);
    vm.commit_image(at, PAGE, rights, scratch).map_err(|_| ERROR)?;
    if size > PAGE {
        vm.commit_image(at + PAGE, size - PAGE, rights, &data[n..]).map_err(|_| ERROR)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_compat::native::{Action, Console, Host, image::{read, source::Launch}};

    struct Buffer([u8; 5120]);
    impl Host for Buffer {
        fn read(&self, at: u64, len: usize) -> Option<&[u8]> {
            self.0.get(at as usize..)?.get(..len)
        }
        fn write(&mut self, at: u64, bytes: &[u8]) -> bool {
            self.0[at as usize..][..bytes.len()].copy_from_slice(bytes);
            true
        }
        fn random(&mut self, _: &mut [u8]) -> bool { panic!() }
        fn nanos(&self) -> u64 { panic!() }
        fn unix(&self) -> Option<u64> { panic!() }
    }

    // Reproduce the reader's bounded protocol. No raw source parser or
    // unchecked constructor is needed, including on the host test path.
    pub(super) fn consume<const N: usize>(
        source: Arc<Vec<u8>>, reply: &[u8], reads: [(u64, u64); N],
        run: impl FnOnce(LinkedImage<'_>),
    ) {
        let mut v2 = Vec::from(*b"ORBIMG\x02\x01");
        for word in [1u32, 0x400000, 1, 0, 0, 0, 0x400000, 1, 4096, 5] {
            v2.extend_from_slice(&word.to_le_bytes());
        }
        v2.push(0xcc);
        let mut c = Console::new(&read(&v2).unwrap(), 2, 1000, 1000);
        c.bind_source(source).unwrap();
        let mut data = Buffer([0; 5120]);
        let n = u32::from_le_bytes(reply[12..16].try_into().unwrap()) as u64 * 56;
        assert_eq!(c.linux(&mut data, 0, [0, 0, 64, 0, 0, 0]), Action::Resume(64));
        assert_eq!(c.linux(&mut data, 0, [0, 64, n, 0, 0, 0]), Action::Resume(n));
        for (len, at) in reads {
            assert_eq!(c.linux(&mut data, 17, [0, 0, len, at, 0, 0]), Action::Resume(len));
        }
        data.0[4096..][..reply.len()].copy_from_slice(reply);
        let len = reply.len() as u64;
        assert_eq!(c.linux(&mut data, 1, [1, 4096, len, 0, 0, 0]), Action::Resume(len));
        assert_eq!(c.linux(&mut data, 60, [0; 6]), Action::Exit(0));
        c.source_launch(0, |launch, _| {
            let Launch::Linked(main) = launch else { panic!() };
            run(main)
        }).unwrap();
    }

    #[test]
    fn linked_prefix_holes_final_rights_and_rollback() {
        let version = Arc::new((0..0x4ff1).map(|i| (i % 251) as u8).collect::<Vec<_>>());
        let mut reply = Vec::from(*b"ORBRNG\x01\x01");
        for word in [
            0x2011u32, 7, 3, 2,
            0, 0, 0xa00, 0xb00, 4,
            0x2011, 0x1011, 0x1111, 0x1111, 5,
            0x51d0, 0x31d0, 0x1e21, 0x30f0, 6,
        ] {
            reply.extend_from_slice(&word.to_le_bytes());
        }
        let reads = [(32, 0x3200), (28, 480), (10, 516), (16, 528), (48, 544)];
        consume(version.clone(), &reply, reads, |main| {
            assert!(Arc::ptr_eq(&main.version(), &version));
            let mut m = Memory::default();
            let expected = m.allocate(PAGE * 9, 2 << 20, 0).unwrap();
            m.release(expected, PAGE * 9).unwrap();
            m.page_probe = Some(|op, _, _, protection| {
                op != crate::context::COMMIT || protection != 3
            });
            assert!(install(&mut m, &main).is_err());
            m.page_probe = None;
            let loaded = install(&mut m, &main).unwrap();
            let p = loaded.base;
            assert_eq!(p, expected);
            assert_eq!(loaded.entry, p + 0x2011);
            assert_eq!(loaded.end, p + 0x9000);
            assert_eq!((loaded.phdr, loaded.phnum), (p + 64, 7));
            assert_eq!(m.read(p, 64).unwrap(), [0; 64]);
            assert_eq!(m.read(p + 64, 0xa00 - 64).unwrap(), version[64..0xa00]);
            assert!(m.write(p + 64, &[1]).is_err());
            assert!(m.read(p + 0x1000, 1).is_err());
            assert_eq!(m.read(p + 0x2000, 17).unwrap(), [0; 17]);
            assert!(m.executable_at(loaded.entry));
            assert!(m.write(loaded.entry, &[1]).is_err());
            assert_eq!(m.read(loaded.entry, 0x1111).unwrap(), version[0x1011..0x2122]);
            assert!(m.read(p + 0x4000, 1).is_err());
            assert_eq!(m.read(p + 0x5000, 0x1d0).unwrap(), [0; 0x1d0]);
            assert_eq!(m.read(p + 0x51d0, 0x1e21).unwrap(), version[0x31d0..0x4ff1]);
            assert_eq!(m.read(p + 0x6ff1, 0x200f).unwrap(), vec![0; 0x200f]);
            assert!(!m.executable_at(p + 0x51d0));
            m.write(p + 0x51d0, &[64]).unwrap();
            assert_eq!(version[0x31d0], (0x31d0 % 251) as u8);
            m.release(p, 0x9000).unwrap();
            assert!(m.read(loaded.entry, 1).is_err());
        });
        assert_eq!(Arc::strong_count(&version), 1);
    }
}
