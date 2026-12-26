//! Read-only Windows requirements for installation diagnostics. Counting
//! known API names does not grant permissions or produce an executable plan.
use crate::{Error, platform::Api};
use object::{
    LittleEndian as LE, pe,
    read::pe::{ImageNtHeaders, ImageOptionalHeader, Import, PeFile, PeFile32, PeFile64},
};

/// Normal (non-delayed) import in a package. The slices borrow the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dependency<'a> {
    /// Module as declared in the file, never loaded from the host.
    pub module: &'a [u8],
    /// Function name or ordinal.
    pub symbol: Symbol<'a>,
    /// The current Rust Win32 dispatcher recognizes this name. The program
    /// can still require additional loader, architecture or UI support.
    pub known: bool,
}

/// Windows permits both named imports and numeric ordinals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol<'a> {
    /// A borrowed ANSI symbol name.
    Name(&'a [u8]),
    /// Numeric export ordinal.
    Ordinal(u16),
}

/// Immutable facts about one PE32 or PE32+ file. Does not include any
/// installer overlays or assume a launchable program from the extension.
#[derive(Debug, PartialEq, Eq)]
pub struct Requirements {
    /// Machine ID from the COFF file header.
    pub machine: u16,
    /// Width of the PE optional header.
    pub bits: u8,
    /// Target subsystem ID, e.g. 2 for a GUI and 3 for a console.
    pub subsystem: u16,
    /// SizeOfImage in virtual memory, not the on-disk length.
    pub image_bytes: u32,
    /// Number of sections.
    pub sections: u16,
    /// This file is a library, not an application.
    pub dll: bool,
    /// TLS here refers to thread-local storage, not network encryption.
    pub thread_local_storage: bool,
    /// The loader also needs to resolve functions at first use.
    pub delay_imports: bool,
    /// A managed runtime is required.
    pub managed: bool,
    /// Count of ordinary import descriptors.
    pub modules: usize,
    /// Count of symbols declared by those descriptors.
    pub imports: usize,
    /// Symbols understood by the existing Rust dispatcher.
    pub known: usize,
}

/// Inspect an immutable file without mapping a single target page. Parsing
/// uses a bounded number of descriptors and thunks even when a file contains
/// overlapping tables. The callback must discard its results on error.
pub fn inspect<'a>(
    bytes: &'a [u8],
    mut visit: impl FnMut(Dependency<'a>),
) -> Result<Requirements, Error> {
    if let Ok(file) = PeFile64::parse(bytes) {
        return read(file, &mut visit);
    }
    read(
        PeFile32::parse(bytes).map_err(|_| Error::Format)?,
        &mut visit,
    )
}

fn read<'a, H: ImageNtHeaders>(
    file: PeFile<'a, H>,
    visit: &mut impl FnMut(Dependency<'a>),
) -> Result<Requirements, Error> {
    let nt = file.nt_headers();
    let header = nt.file_header();
    let optional = nt.optional_header();
    let mut facts = Requirements {
        machine: header.machine.get(LE).0,
        bits: if nt.is_type_64() { 64 } else { 32 },
        subsystem: optional.subsystem().0,
        image_bytes: optional.size_of_image(),
        sections: header.number_of_sections.get(LE),
        dll: header.characteristics.get(LE).contains(pe::IMAGE_FILE_DLL),
        thread_local_storage: file.data_directory(pe::IMAGE_DIRECTORY_ENTRY_TLS).is_some(),
        delay_imports: file
            .data_directory(pe::IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT)
            .is_some(),
        managed: file
            .data_directory(pe::IMAGE_DIRECTORY_ENTRY_COM_DESCRIPTOR)
            .is_some(),
        modules: 0,
        imports: 0,
        known: 0,
    };
    let bad = |_| Error::Format;
    let Some(table) = file.import_table().map_err(bad)? else {
        return Ok(facts);
    };
    let mut modules = table.descriptors().map_err(bad)?;
    while let Some(desc) = modules.next().map_err(bad)? {
        facts.modules += 1;
        if facts.modules > 256 {
            return Err(Error::Limit);
        }
        let module = table.name(desc.name.get(LE)).map_err(bad)?;
        if module.is_empty() || module.len() > 256 {
            return Err(Error::Format);
        }
        let address = match desc.original_first_thunk.get(LE) {
            0 => desc.first_thunk.get(LE),
            n => n,
        };
        if address == 0 {
            return Err(Error::Format);
        }
        let mut thunks = table.thunks(address).map_err(bad)?;
        while let Some(thunk) = thunks.next::<H>().map_err(bad)? {
            facts.imports += 1;
            if facts.imports > 16_384 {
                return Err(Error::Limit);
            }
            let (symbol, known) = match table.import::<H>(thunk).map_err(bad)? {
                Import::Ordinal(n) => (Symbol::Ordinal(n), false),
                Import::Name(_, name) => {
                    if name.is_empty() || name.len() > 1024 {
                        return Err(Error::Format);
                    }
                    (Symbol::Name(name), Api::parse(module, name).is_ok())
                }
            };
            facts.known += usize::from(known);
            visit(Dependency {
                module,
                symbol,
                known,
            });
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAX_FILE, Task};
    const HELLO: &[u8] = include_bytes!("../tests/examples/hello.exe");

    #[test]
    fn review_lists_the_actual_rust_routes_and_performs_no_calls() {
        let mut seen = alloc::vec::Vec::new();
        let info = inspect(HELLO, |dep| seen.push(dep)).unwrap();
        assert_eq!((info.bits, info.machine, info.subsystem), (64, 0x8664, 3));
        assert_eq!((info.modules, info.imports, info.known), (1, 3, 3));
        assert!(
            seen.iter()
                .all(|i| i.module.eq_ignore_ascii_case(b"kernel32.dll") && i.known)
        );
        assert!(seen.iter().any(|i| i.symbol == Symbol::Name(b"WriteFile")));
        assert!(!info.managed && !info.dll && !info.delay_imports);
        let mut original = HELLO.to_vec();
        let pos = original.windows(9).position(|w| w == b"WriteFile").unwrap();
        original[pos] = b'_';
        assert_eq!(inspect(&original, |_| {}).unwrap().known, 2);
        assert_eq!(
            Task::new("a.exe", original, &[])
                .unwrap()
                .inspect()
                .unwrap_err(),
            Error::Import
        );
    }

    #[test]
    fn large_overlay_is_not_a_grant_to_execute_or_allocate_the_declared_image() {
        let mut input = HELLO.to_vec();
        input.resize(MAX_FILE + 1, 0);
        assert_eq!(
            inspect(&input, |_| {}).unwrap(),
            inspect(HELLO, |_| {}).unwrap()
        );
        assert!(matches!(
            Task::new("setup.exe", input, &[]),
            Err(Error::Limit)
        ));
        for len in [0, 2, 64, 128, 256] {
            assert!(inspect(&HELLO[..len], |_| {}).is_err());
        }
    }
}
