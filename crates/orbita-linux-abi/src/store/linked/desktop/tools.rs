//! Runtime additions for an explicitly authorized child. Registration alone
//! does not load modules into a process. A failed pair adds neither library.
use super::{catalog, Pin, SourceSystem, THREAD_RUNTIME, UNAVAILABLE};
use super::super::{System, validate_library};
#[cfg(test)]
use crate::prelude::Box;

// Catalog numbers are different in the large-file and compact readers.
// Desktop bits: libc 0, dl 1, math 2, pthread 3, libgcc 29.
const IMPORTS: u64 = (1 << 29) | 0x0f;
const MATH: u16 = 1 << 4;
const DL_GUEST: &str = "/usr/lib/x86_64-linux-gnu/libdl.so.2";
const DL: Pin = Pin {
    path: "/system/lib/x86-64/libdl.so.2.orbimg",
    len: 14_408,
    digest: [
        0x80, 0x37, 0x2b, 0x62, 0x9d, 0x20, 0x23, 0x76,
        0x15, 0xf8, 0xff, 0xf8, 0xa5, 0x03, 0x33, 0x1d,
        0xbe, 0x2e, 0x64, 0xf8, 0xa5, 0xf0, 0x4b, 0xa7,
        0x55, 0xe8, 0x0d, 0x1e, 0x6a, 0x5c, 0x43, 0x7f,
    ],
};

fn math_pin() -> Result<&'static catalog::Library, &'static str> {
    let mut modules = catalog::required(1 | MATH)?;
    let math = modules.next().ok_or(UNAVAILABLE)?;
    if math.guest != "/usr/lib/x86_64-linux-gnu/libm.so.6" || modules.next().is_some() {
        return Err(UNAVAILABLE);
    }
    Ok(math)
}

impl SourceSystem {
    /// Register the two optional libraries on the private immutable source
    /// volume. No caller-provided name or application directory is searched.
    pub fn with_tool_runtime(
        mut self, dl: &'static [u8], math: &'static [u8],
    ) -> Result<Self, &'static str> {
        if !self.1 {
            return Err(UNAVAILABLE);
        }
        self.register(&DL, dl)?;
        self.register(&math_pin()?.pin, math)?;
        Ok(self)
    }
}

impl System {
    /// The parent has already authenticated libc, the linker and its
    /// own direct dependencies. Complete the child's exact set atomically.
    pub(crate) fn admits_source_tool(&mut self, imports: u64, files: &SourceSystem) -> bool {
        imports == IMPORTS && self.install_tool_modules(files).is_ok()
    }

    fn install_tool_modules(&mut self, files: &SourceSystem) -> Result<(), &'static str> {
        let math = math_pin()?;
        let present = |name: &str| self.extra.iter().any(|(path, _)| *path == name);
        if !files.1 || present(DL_GUEST) || present(math.guest)
            || !catalog::required(1 | THREAD_RUNTIME)?.all(|entry| present(entry.guest))
        {
            return Err(UNAVAILABLE);
        }
        let dl_bytes = files.read(&DL)?;
        let math_bytes = files.read(&math.pin)?;
        validate_library(&dl_bytes)?;
        validate_library(&math_bytes)?;
        self.extra.try_reserve_exact(2).map_err(|_| UNAVAILABLE)?;
        self.extra.extend([(DL_GUEST, dl_bytes), (math.guest, math_bytes)]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_ids_do_not_reuse_the_small_clients_dependency_bits() {
        let math = math_pin().unwrap();
        assert_eq!(math.pin.len, 977_112);
        assert_ne!(math.pin.path, DL.path);
        assert_ne!(math.guest, DL_GUEST);
        assert_eq!(IMPORTS.count_ones(), 5);
        assert_eq!(IMPORTS & u64::from(THREAD_RUNTIME | MATH), 0);
    }

    #[test]
    #[ignore = "requires the nine pinned modules in ORBITA_SOURCE_TEST_LIBS"]
    fn child_adds_exactly_two_libraries_only_after_both_hashes_and_all_imports_match() {
        let root = std::path::PathBuf::from(std::env::var_os("ORBITA_SOURCE_TEST_LIBS").unwrap());
        let load = |name: &str| -> &'static [u8] {
            Box::leak(std::fs::read(root.join(name)).unwrap().into_boxed_slice())
        };
        let slots = ["source-ld-orbita", "source-libc", "source-ffi", "source-wayland",
            "source-gcc", "source-pthread", "source-xkbcommon", "source-dl", "source-math"];
        let [ld, c, ffi, wayland, gcc, pthread, keyboard, dl, math] = slots.map(load);
        let fresh = || SourceSystem::new(ld, c, ffi, wayland).unwrap();
        let donor = || fresh().with_runtime(gcc, pthread, keyboard).unwrap();
        assert!(fresh().with_tool_runtime(dl, math).is_err());
        assert!(donor().with_tool_runtime(math, dl).is_err());
        let files = donor().with_tool_runtime(dl, math).unwrap();
        let mut ordinary = System::desktop_window(&files, 1).unwrap();
        assert!(!ordinary.admits_source_tool(IMPORTS, &files));
        let mut sys = System::desktop_window(&files, 1 | THREAD_RUNTIME).unwrap();
        let start = sys.bytes();
        for bit in 0..64 {
            assert!(!sys.admits_source_tool(IMPORTS ^ (1 << bit), &files));
        }
        let mut bad = math.to_vec();
        *bad.last_mut().unwrap() ^= 1;
        let bad = donor().with_tool_runtime(dl, Box::leak(bad.into_boxed_slice())).unwrap();
        assert!(!sys.admits_source_tool(IMPORTS, &bad));
        assert_eq!(sys.bytes(), start);
        assert!(sys.admits_source_tool(IMPORTS, &files));
        assert_eq!(sys.bytes(), start + dl.len() + math.len());
        assert!(!sys.admits_source_tool(IMPORTS, &files));
        assert_eq!(sys.extra.iter().filter(|(n, _)| *n == DL_GUEST).count(), 1);
    }
}
