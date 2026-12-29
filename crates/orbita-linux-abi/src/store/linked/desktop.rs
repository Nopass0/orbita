//! Immutable system volume for explicit desktop launches. This volume is
//! never the login volume, never mirrored, and has no public mutable handle.
//! Opening a dependency always rechecks its complete, exact pinned version.
use super::{Arc, C_LIBRARY, LOADER, Pin, Sha256, Digest, UNAVAILABLE, catalog};
use crate::prelude::*;
use orbita_fs::{BlockSize, FileSource, FsCapabilities, FsError, InodePermissions, MemoryVolume, VolumeId};

const CLIENT: u16 = 1 << 13;
const FFI: u16 = 1 << 12;
const THREAD_RUNTIME: u16 = (1 << 14) | (1 << 15);
const KEYBOARD: Pin = Pin {
    path: "/system/lib/x86-64/libxkbcommon.so.0.orbimg",
    len: 301_760,
    digest: [
        0x71, 0x75, 0x1a, 0xf4, 0x12, 0x00, 0x83, 0x1b,
        0x41, 0x35, 0x3c, 0x00, 0xda, 0xf0, 0x4c, 0x32,
        0x0f, 0xbd, 0x40, 0xa0, 0x70, 0x72, 0x50, 0x30,
        0xdb, 0xa6, 0xc2, 0xd1, 0x05, 0x93, 0xb7, 0xf2,
    ],
};
const KEYBOARD_PATH: &str = "/usr/lib/x86_64-linux-gnu/libxkbcommon.so.0";
const READ: InodePermissions = InodePermissions(0o444);

#[cfg(feature = "source-tools")]
mod tools;

struct Module(&'static [u8]);

impl FileSource for Module {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        let mut data = Vec::new();
        data.try_reserve_exact(self.0.len()).map_err(|_| FsError::NoSpace)?;
        data.extend_from_slice(self.0);
        Ok(Arc::new(data))
    }
}

/// A private OrbitaFS volume of deferred system files. Only the bundled
/// immutable source is accepted. No application pathname selects a module.
pub struct SourceSystem(MemoryVolume, bool);

impl SourceSystem {
    /// Register the packaged bytes by length, without executing a reader,
    /// loading a dependency or taking a reference to any user's workspace.
    /// Every referenced component is authenticated on actual admission.
    pub fn new(
        linker: &'static [u8], libc: &'static [u8], ffi: &'static [u8], wayland: &'static [u8],
    ) -> Result<Self, &'static str> {
        let mut volume = MemoryVolume::new(
            VolumeId(0x0b17_af51_0627), BlockSize(4096), 1024,
            FsCapabilities { block_size: BlockSize(4096), features: &[] },
        );
        volume.create_dir_all("/system/lib/x86-64").map_err(|_| UNAVAILABLE)?;
        let mut extras = catalog::required(1 | CLIENT)?;
        let pins = [
            &LOADER, &C_LIBRARY, &extras.next().ok_or(UNAVAILABLE)?.pin,
            &extras.next().ok_or(UNAVAILABLE)?.pin,
        ];
        if extras.next().is_some() {
            return Err(UNAVAILABLE);
        }
        let mut files = Self(volume, false);
        for (pin, bytes) in pins.into_iter().zip([linker, libc, ffi, wayland]) {
            files.register(pin, bytes)?;
        }
        Ok(files)
    }

    fn register(&mut self, pin: &Pin, bytes: &'static [u8]) -> Result<(), &'static str> {
        if bytes.len() != pin.len {
            return Err(UNAVAILABLE);
        }
        self.0.install_source(pin.path, pin.len, Arc::new(Module(bytes))).map_err(|_| UNAVAILABLE)?;
        self.0.set_permissions_path(pin.path, READ).map_err(|_| UNAVAILABLE)
    }

    /// Opt into the complete workstation runtime. Consuming self prevents
    /// publishing a partial registration. An empty build keeps the old policy.
    pub fn with_runtime(
        mut self, gcc: &'static [u8], pthread: &'static [u8], keyboard: &'static [u8],
    ) -> Result<Self, &'static str> {
        if self.1 {
            return Err(UNAVAILABLE);
        }
        if gcc.is_empty() && pthread.is_empty() && keyboard.is_empty() {
            return Ok(self);
        }
        let mut modules = catalog::required(1 | THREAD_RUNTIME)?;
        for data in [gcc, pthread] {
            self.register(&modules.next().ok_or(UNAVAILABLE)?.pin, data)?;
        }
        if modules.next().is_some() {
            return Err(UNAVAILABLE);
        }
        self.register(&KEYBOARD, keyboard)?;
        self.1 = true;
        Ok(self)
    }

    pub(super) fn supports(&self, imports: u16) -> bool {
        let permitted = 1 | FFI | CLIENT | if self.1 { THREAD_RUNTIME } else { 0 };
        imports & 1 != 0 && imports & !permitted == 0
    }

    /// Only an explicitly requested desktop window may supply dlopen tools.
    /// Ordinary console commands and disk-only launches retain their policy.
    pub(crate) fn late_client(&self, imports: u16) -> bool {
        self.1 && imports & CLIENT == 0 && self.supports(imports)
    }

    pub(super) fn read(&self, pin: &Pin) -> Result<Arc<Vec<u8>>, &'static str> {
        let meta = self.0.metadata_literal_file(pin.path).map_err(|_| UNAVAILABLE)?;
        if meta.uid != 0 || meta.gid != 0 || meta.permissions != READ || meta.size_bytes != pin.len as u64 {
            return Err(UNAVAILABLE);
        }
        let source = self.0.file_source(pin.path).map_err(|_| UNAVAILABLE)?;
        let bytes = source.load().map_err(|_| UNAVAILABLE)?;
        if bytes.len() != pin.len || Sha256::digest(&**bytes)[..] != pin.digest {
            return Err(UNAVAILABLE);
        }
        Ok(bytes)
    }
}

impl super::System {
    pub(crate) fn desktop_window(files: &SourceSystem, imports: u16) -> Result<Self, &'static str> {
        if !files.late_client(imports) {
            if imports & CLIENT == 0 {
                return Err(UNAVAILABLE);
            }
            return Self::desktop(files, imports);
        }
        // The reviewed Wayland client brings in FFI. The keyboard module
        // has only libc as a direct dependency. Nothing is looked up by name
        // outside the fixed system volume, even for a client using dlopen.
        let mut system = Self::desktop(files, imports | CLIENT)?;
        let bytes = files.read(&KEYBOARD)?;
        super::validate_library(&bytes)?;
        system.extra.try_reserve_exact(1).map_err(|_| UNAVAILABLE)?;
        system.extra.push((KEYBOARD_PATH, bytes));
        Ok(system)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::System;

    static LOADER_BYTES: [u8; 225576] = [0; 225576];
    static LIBC_BYTES: [u8; 1995216] = [0; 1995216];
    static FFI_BYTES: [u8; 47576] = [0; 47576];
    static CLIENT_BYTES: [u8; 77192] = [0; 77192];

    fn volume() -> SourceSystem {
        SourceSystem::new(&LOADER_BYTES, &LIBC_BYTES, &FFI_BYTES, &CLIENT_BYTES).unwrap()
    }

    #[test]
    fn registration_keeps_bytes_deferred_and_admission_checks_real_pins() {
        let files = volume();
        assert!(SourceSystem::new(&LOADER_BYTES, &LIBC_BYTES, &CLIENT_BYTES, &FFI_BYTES).is_err());
        assert!(SourceSystem::new(&[], &LIBC_BYTES, &FFI_BYTES, &CLIENT_BYTES).is_err());
        let pin = Pin { path: LOADER.path, len: LOADER.len, digest: Sha256::digest(&LOADER_BYTES).into() };
        let bytes = files.read(&pin).unwrap();
        assert!(Arc::ptr_eq(&bytes, &files.read(&pin).unwrap()));
        let weak = Arc::downgrade(&bytes);
        drop(bytes);
        assert!(weak.upgrade().is_none());
        assert!(files.read(&LOADER).is_err());
        for mask in [0, 1, 1 | CLIENT, 1 | CLIENT | FFI, 1 | 2, u16::MAX] {
            assert!(System::desktop(&files, mask).is_err());
        }
    }

    #[test]
    fn late_loading_requires_the_entire_opt_in_volume_and_a_known_closure() {
        static GCC: [u8; 182856] = [0; 182856];
        static THREAD: [u8; 14408] = [0; 14408];
        static KEYS: [u8; 301760] = [0; 301760];
        let base = volume().with_runtime(&[], &[], &[]).unwrap();
        assert!(!base.late_client(1));
        assert!(!base.supports(1 | THREAD_RUNTIME));
        assert!(volume().with_runtime(&GCC, &THREAD, &[]).is_err());
        assert!(volume().with_runtime(&THREAD, &GCC, &KEYS).is_err());
        let files = volume().with_runtime(&GCC, &THREAD, &KEYS).unwrap();
        for imports in 0..=u16::MAX {
            let expected = imports & 1 != 0 && imports & !(1 | FFI | THREAD_RUNTIME) == 0;
            assert_eq!(files.late_client(imports), expected);
        }
        assert!(files.read(&KEYBOARD).is_err());
        assert!(System::desktop_window(&files, 1 | THREAD_RUNTIME).is_err());
        assert!(files.with_runtime(&GCC, &THREAD, &KEYS).is_err());
    }

    #[test]
    #[ignore = "requires the seven pinned desktop files in ORBITA_SOURCE_TEST_LIBS"]
    fn late_client_has_real_dependencies_and_does_not_change_a_direct_client() {
        let root = std::path::PathBuf::from(std::env::var_os("ORBITA_SOURCE_TEST_LIBS").unwrap());
        let load = |name: &str| -> &'static [u8] {
            Box::leak(std::fs::read(root.join(name)).unwrap().into_boxed_slice())
        };
        let make = || SourceSystem::new(
            load("source-ld-orbita"), load("source-libc"), load("source-ffi"), load("source-wayland"),
        ).unwrap();
        let base = make();
        assert!(System::desktop_window(&base, 1).is_err());
        let gcc = load("source-gcc");
        let thread = load("source-pthread");
        let keys = load("source-xkbcommon");
        let files = base.with_runtime(gcc, thread, keys).unwrap();
        let direct = System::desktop_window(&files, 1 | CLIENT).unwrap();
        assert_eq!(direct.bytes(), 2_345_560);
        let late = System::desktop_window(&files, 1 | THREAD_RUNTIME).unwrap();
        assert_eq!(late.bytes(), direct.bytes() + gcc.len() + thread.len() + keys.len());
        assert_eq!(late.extra.len(), 5);
        assert_eq!(late.extra.last().unwrap().0, KEYBOARD_PATH);
        assert!(System::desktop_window(&files, 1 | 2).is_err());
        let mut bad = keys.to_vec();
        bad[1] ^= 1;
        let bad = make().with_runtime(gcc, thread, Box::leak(bad.into_boxed_slice())).unwrap();
        assert!(System::desktop_window(&bad, 1).is_err());
        assert!(System::desktop_window(&bad, 1 | CLIENT).is_ok());
        assert!(System::desktop(&bad, 1).unwrap().extra.is_empty());
    }

    #[test]
    fn authority_never_follows_a_mutable_substitute() {
        let mut files = volume();
        let pin = Pin { path: LOADER.path, len: LOADER.len, digest: Sha256::digest(&LOADER_BYTES).into() };
        assert!(files.read(&pin).is_ok());
        files.0.set_owner_path(pin.path, 1000, 1000).unwrap();
        assert!(files.read(&pin).is_err());
        files.0.set_owner_path(pin.path, 0, 0).unwrap();
        files.0.set_permissions_path(pin.path, InodePermissions(0o644)).unwrap();
        assert!(files.read(&pin).is_err());
        files.0.install_version(pin.path, Arc::new(LOADER_BYTES.to_vec())).unwrap();
        files.0.set_permissions_path(pin.path, READ).unwrap();
        assert!(files.read(&pin).is_err());
    }

    #[test]
    #[ignore = "requires the local ORBITA_SOURCE_SYSTEM donor"]
    fn desktop_checks_the_actual_system_closure_without_a_persistent_disk() {
        use orbita_abi::image::command::Directory;
        use std::io::Read;
        let path = std::env::var_os("ORBITA_SOURCE_SYSTEM").unwrap();
        let mut raw = Vec::new();
        std::fs::File::open(path).unwrap().take(2_381_131).read_to_end(&mut raw).unwrap();
        assert_eq!(raw.len(), 2_381_130);
        // The test fixture stands in for the kernel's static .rodata.
        let raw: &'static [u8] = Box::leak(raw.into_boxed_slice());
        let directory = Directory::read(raw).unwrap();
        let mut libs = directory.libraries().map(|m| &raw[m.bytes]);
        let reader = &raw[directory.linker.bytes.clone()];
        let libc = libs.next().unwrap();
        let ffi = libs.next().unwrap();
        let wayland = libs.next().unwrap();
        assert!(libs.next().is_none());
        let files = SourceSystem::new(reader, libc, ffi, wayland).unwrap();
        let command = System::desktop(&files, 1).unwrap();
        assert_eq!(command.bytes(), LOADER.len + C_LIBRARY.len);
        assert!(command.extra.is_empty());
        assert!(System::desktop(&files, 1 | CLIENT | 2).is_err());
        let window = System::desktop(&files, 1 | CLIENT).unwrap();
        assert_eq!(window.bytes(), 2_345_560);
        assert_eq!(window.extra.len(), 2);
        assert_eq!(&**window.extra[0].1, ffi);
        assert_eq!(&**window.extra[1].1, wayland);
        // An invalid transitive module never falls back to its donor or
        // to a mounted user file. A libc-only command does not touch it.
        let bad = SourceSystem::new(reader, libc, &FFI_BYTES, wayland).unwrap();
        assert!(System::desktop(&bad, 1).is_ok());
        assert!(System::desktop(&bad, 1 | CLIENT).is_err());
    }
}
