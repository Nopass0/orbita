//! ORBIMG v2 stores a console application's mapped bytes and ABI profile.
//! Loading it needs neither an input-file parser nor a dynamic linker. The
//! kernel applies its own address limits and builds import gates from IDs.
//! Never pass an imported image to the privileged ORBEXEC v1 installer.
use super::{
    BASE, END, Error, GATES, LOW, PAGE, Platform, Program, Region, Result, STRIDE, WinCall, PIE_LOAD, PIE_SPAN,
};
use alloc::{borrow::Cow, sync::Arc, vec::Vec};

/// Orbita console image, version 2, architecture 1 (x86-64).
pub const MAGIC: [u8; 8] = *b"ORBIMG\x02\x01";
const HEADER: usize = 32;
const REGION: usize = 16;
const LIMIT: usize = 128;
#[cfg(feature = "source-plan")]
pub mod source;

const FIXED: u32 = 1;
const PIE: u32 = 2;
const WIN: u32 = 3;
// Older kernels must reject this image rather than executing it with GS=0.
const WIN_TLS: u32 = 4;
const CALLS: &[WinCall] = WinCall::TABLE;

fn word(bytes: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap())
}

fn add(bytes: &mut Vec<u8>, value: u64) -> Result<()> {
    bytes.extend_from_slice(
        &u32::try_from(value)
            .map_err(|_| Error::Layout)?
            .to_le_bytes(),
    );
    Ok(())
}

fn bounds(profile: u32) -> Result<(u64, u64, u64)> {
    match profile {
        FIXED => Ok((0, LOW, END)),
        PIE => Ok((PIE_LOAD, PIE_LOAD, PIE_LOAD + PIE_SPAN)),
        WIN | WIN_TLS => Ok((BASE, BASE, GATES)),
        _ => Err(Error::Architecture),
    }
}

/// Convert a checked x86-64 executable into an Orbita console image without
/// invoking its entry point. The output has no source file wrapper. Linux
/// startup data referenced by AT_PHDR stays at its original in-memory offset.
pub fn import(bytes: &[u8]) -> Result<Vec<u8>> {
    let output = encode(bytes)?;
    read(&output)?;
    Ok(output)
}

/// A validated console launch tied to its immutable source version.
/// Linux pins the same ORBIMG for /proc/self/exe. Win64 may borrow its
/// original executable directly. Neither field is replaceable.
pub struct ConsoleImage<'a> {
    version: &'a Arc<Vec<u8>>,
    program: Program<'a>,
}

impl<'a> ConsoleImage<'a> {
    /// Borrow the checked mapping and import plan.
    pub fn program(&self) -> &Program<'a> {
        &self.program
    }

    /// Retain the exact source version, including directly borrowed programs.
    pub fn version(&self) -> Arc<Vec<u8>> {
        self.version.clone()
    }
}

/// Validate an explicit Win64 executable or ORBIMG directly from its pinned
/// source. Executable sections remain borrowed unless relocation or import
/// patching requires private data. No serialized image is built for launch.
pub fn prepare<T>(source: &Arc<Vec<u8>>, run: impl FnOnce(ConsoleImage<'_>) -> T) -> Result<T> {
    let program = if source.starts_with(b"ORBIMG") {
        read(source)?
    } else if source.starts_with(b"MZ") {
        direct_pe(source)?
    } else {
        return Err(Error::Format);
    };
    Ok(run(ConsoleImage { version: source, program }))
}

/// A desktop command may run a console program or request review. A
/// windowed image never exposes an executable or an import gate here.
pub enum DesktopPe<'a> {
    /// The ordinary checked command with its original immutable source.
    Console(ConsoleImage<'a>),
    /// Open the trusted Packages sheet. Only its owner may approve a
    /// separately pinned version and bind the dialog to that invocation.
    Review,
}

/// Classify an explicit Win64 desktop command without serializing an image.
/// The selected profile, including relocations and page protections, must
/// validate before the caller can request even a window review.
pub fn desktop_pe(source: &Arc<Vec<u8>>) -> Result<DesktopPe<'_>> {
    if !source.starts_with(b"MZ") {
        return Err(Error::Format);
    }
    let (plan, pe64) = super::Plan::read_native(source)?;
    let dialog = plan.dialog();
    let program = Program::from_plan(source, plan, pe64, dialog, false)?;
    if dialog {
        return Ok(DesktopPe::Review);
    }
    Ok(DesktopPe::Console(ConsoleImage {
        version: source,
        program: check_console_pe(program)?,
    }))
}

// Program::parse validates PE headers, relative addresses, relocation sites,
// imports, TLS and the private TEB. Apply the same console limits as v2 to
// the resulting typed plan without encoding and decoding all its sections.
pub(super) fn direct_pe(bytes: &[u8]) -> Result<Program<'_>> {
    check_console_pe(Program::parse(bytes)?)
}

fn check_console_pe(program: Program<'_>) -> Result<Program<'_>> {
    if program.platform != Platform::Windows || program.ia32() {
        return Err(Error::Architecture);
    }
    if program.regions.len() > LIMIT || program.imports.len() > (PAGE / STRIDE) as usize {
        return Err(Error::Limit);
    }
    if program.phdr.is_some() || program.tls_directory == Some(0) || program.imports.is_empty() {
        return Err(Error::Layout);
    }
    check_imports(true, &program.imports)?;
    // Only the final, kernel-created TLS region lies outside the PE window.
    // All user-provided fields fit in u32 because the entire window does.
    const _: () = assert!(GATES - BASE <= u32::MAX as u64);
    let nr = program.regions.len()
        .checked_sub(usize::from(program.tls_directory.is_some()))
        .ok_or(Error::Layout)?;
    let mut lower = BASE;
    let mut has_entry = false;
    for region in &program.regions[..nr] {
        has_entry |= check_region(region, &mut lower, GATES, program.entry)?;
    }
    if !has_entry {
        return Err(Error::Layout);
    }
    Ok(program)
}

fn check_imports(windows: bool, imports: &[WinCall]) -> Result<()> {
    // A console image cannot request an interactive window capability.
    if imports.iter().any(|call| call.interactive()) {
        return Err(Error::WindowRequired);
    }
    if windows && !imports.iter().any(|call| call.exits()) {
        return Err(Error::Import);
    }
    Ok(())
}

// Check every page, including zero-filled tails, even after finding entry.
fn check_region(region: &Region<'_>, lower: &mut u64, upper: u64, entry: u64) -> Result<bool> {
    let Region { address, length, rights, .. } = *region;
    let initialized = region.data.len() as u64;
    let end = address.checked_add(length).ok_or(Error::Layout)?;
    if address < *lower || end > upper || length == 0 || (address | length) % PAGE != 0
        || initialized > length || !matches!(rights, 1 | 3 | 5)
    {
        return Err(Error::Layout);
    }
    *lower = end;
    Ok(rights == 5 && (address..address + initialized).contains(&entry))
}

fn encode(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.starts_with(b"ORBIMG") {
        return Err(Error::Format);
    }
    let program = Program::parse(bytes)?;
    let profile = match program.platform {
        Platform::Windows if program.tls_directory.is_some() => WIN_TLS,
        Platform::Windows => WIN,
        Platform::Linux if program.entry >= PIE_LOAD => PIE,
        Platform::Linux => FIXED,
    };
    let (base, _, _) = bounds(profile)?;
    let (phdr, count) = program.phdr.unwrap_or((base, 0));
    let entry = program.entry.checked_sub(base).ok_or(Error::Layout)?;
    // Private TEB and TLS data are reconstructed from the validated
    // relocated directory at every launch. Never persist the runtime copy.
    let nr = program.regions.len() - usize::from(program.tls_directory.is_some());
    let ni = program.imports.len();
    let regions = &program.regions[..nr];
    if program.regions.len() > LIMIT || ni > (PAGE / STRIDE) as usize {
        return Err(Error::Limit);
    }
    let size = regions
        .iter()
        .try_fold(HEADER + nr * REGION + ni, |size, r| {
            size.checked_add(r.data.len()).ok_or(Error::Limit)
        })?;
    let mut out = Vec::new();
    out.try_reserve_exact(size).map_err(|_| Error::Limit)?;
    out.extend_from_slice(&MAGIC);
    for n in [
        profile as u64,
        entry,
        nr as u64,
        ni as u64,
        match program.tls_directory {
            Some(rva) => u64::from(rva),
            None => phdr.checked_sub(base).ok_or(Error::Layout)?,
        },
        count,
    ] {
        add(&mut out, n)?;
    }
    for r in regions {
        let flags = match r.rights {
            1 => 4,
            3 => 6,
            5 => 5,
            _ => return Err(Error::Layout),
        };
        let offset = r.address.checked_sub(base).ok_or(Error::Layout)?;
        for n in [offset, r.data.len() as u64, r.length, flags] {
            add(&mut out, n)?;
        }
    }
    for call in &program.imports {
        out.push(CALLS.iter().position(|c| c == call).ok_or(Error::Import)? as u8);
    }
    for r in regions {
        #[cfg(not(any(target_os = "uefi", target_os = "none")))]
        if program.platform != Platform::Windows && r.data.as_ptr() == bytes.as_ptr() && !r.data.is_empty() {
            // The input header can be mapped along with read-only data.
            // Remove it without shifting ABI tables or instruction addresses.
            // Do not change bytes if code or startup tables use this range.
            let keep = r.data.len().min(64);
            let area = r.address..r.address + keep as u64;
            if area.contains(&program.entry) || count != 0 && area.contains(&phdr) {
                return Err(Error::Layout);
            }
            out.resize(out.len() + keep, 0);
            out.extend_from_slice(&r.data[keep..]);
            continue;
        }
        out.extend_from_slice(&r.data);
    }
    Ok(out)
}

fn check_payload(data: &[u8]) -> Result<()> {
    if data.starts_with(b"\x7fELF") {
        return Err(Error::Format);
    }
    Ok(())
}

/// Read only the ORBIMG console format. Reject overlap, unbounded offsets,
/// executable stacks, ambiguous profile fields and all unused trailing data.
pub fn read(bytes: &[u8]) -> Result<Program<'_>> {
    let (head, bytes) = bytes.split_at_checked(HEADER).ok_or(Error::Format)?;
    if head[..8] != MAGIC {
        return Err(Error::Format);
    }
    let profile = word(head, 8);
    let (base, mut lower, upper) = bounds(profile)?;
    let entry = base + u64::from(word(head, 12));
    let nr = word(head, 16) as usize;
    let ni = word(head, 20) as usize;
    let windows = matches!(profile, WIN | WIN_TLS);
    let auxiliary = word(head, 24);
    let phdr = base + u64::from(auxiliary);
    let count = u64::from(word(head, 28));
    if !(1..=LIMIT).contains(&nr) || ni > (PAGE / STRIDE) as usize || count > LIMIT as u64 {
        return Err(Error::Limit);
    }
    if windows != (ni != 0)
        || windows && count != 0
        || profile == PIE && count == 0
        || count == 0 && profile != WIN_TLS && auxiliary != 0
        || profile == WIN_TLS && (auxiliary == 0 || nr == LIMIT)
    {
        return Err(Error::Layout);
    }
    let (descriptors, bytes) = bytes.split_at_checked(nr * REGION).ok_or(Error::Layout)?;
    let (names, mut data) = bytes.split_at_checked(ni).ok_or(Error::Import)?;
    let mut imports = Vec::with_capacity(ni);
    for &name in names {
        imports.push(*CALLS.get(name as usize).ok_or(Error::Import)?);
    }
    check_imports(windows, &imports)?;
    let mut has_entry = false;
    let mut has_table = false;
    let mut regions = Vec::with_capacity(nr);
    for desc in descriptors.as_chunks::<REGION>().0 {
        let address = base + u64::from(word(desc, 0));
        let initialized = u64::from(word(desc, 4));
        let length = u64::from(word(desc, 8));
        let rights = match word(desc, 12) {
            4 => 1,
            5 => 5,
            6 => 3,
            _ => return Err(Error::Layout),
        };
        let (part, rest) = data
            .split_at_checked(initialized as usize)
            .ok_or(Error::Layout)?;
        let region = Region {
            #[cfg(feature = "source-plan")]
            prefix: 0,
            address, length, rights, data: Cow::Borrowed(part),
        };
        has_entry |= check_region(&region, &mut lower, upper, entry)?;
        if !windows {
            check_payload(part)?;
        }
        has_table |= address <= phdr && phdr + 56 * count <= address + initialized;
        regions.push(region);
        data = rest;
    }
    if !has_entry || count != 0 && !has_table || !data.is_empty() {
        return Err(Error::Layout);
    }
    let mut program = Program {
        entry,
        regions,
        imports,
        platform: if windows {
            Platform::Windows
        } else {
            Platform::Linux
        },
        phdr: (count != 0).then_some((phdr, count)),
        tls_directory: None,
    };
    if profile == WIN_TLS {
        program.install_tls(auxiliary, None)?;
    }
    Ok(program)
}

#[cfg(test)]
mod reviewed;

#[cfg(test)]
mod tests {
    use super::*;
    const LINUX: &[u8] = include_bytes!("../../tests/examples/hello.elf");
    const WIN64: &[u8] = include_bytes!("../../tests/examples/hello.exe");

    #[test]
    fn kernel_entry_borrows_checked_orbimg_versions() {
        for input in [LINUX, WIN64] {
            let source = Arc::new(import(input).unwrap());
            prepare(&source, |image| {
                assert!(Arc::ptr_eq(&image.version(), &source));
                assert_eq!(image.program().entry(), read(&source).unwrap().entry());
                for region in image.program().regions() {
                    let bytes = region.data.as_ref();
                    assert!(bytes.is_empty() || source.as_ptr_range().contains(&bytes.as_ptr()));
                }
            }).unwrap();
        }
    }

    #[test]
    fn only_fully_validated_win64_dialogs_can_request_desktop_review() {
        let source = Arc::new(include_bytes!("../../tests/examples/window.exe").to_vec());
        assert!(matches!(desktop_pe(&source), Ok(DesktopPe::Review)));
        assert!(matches!(prepare(&source, |_| panic!()), Err(Error::WindowRequired)));
        let mut invalid = source.as_ref().clone();
        // The original imports still request USER32, but the fixed image
        // can no longer be rebased into the private Win64 address range.
        let flags = word(&invalid, 0x3c) as usize + 24 + 70;
        invalid[flags] &= !0x40;
        assert!(matches!(desktop_pe(&Arc::new(invalid)), Err(Error::Layout)));
        let x86 = Arc::new(include_bytes!("../../tests/examples/window32.exe").to_vec());
        assert!(matches!(desktop_pe(&x86), Err(Error::Architecture)));
        for bytes in [import(WIN64).unwrap(), LINUX.to_vec(), b"MZ".to_vec()] {
            assert!(desktop_pe(&Arc::new(bytes)).is_err());
        }
        let raw = Arc::new(WIN64.to_vec());
        let DesktopPe::Console(image) = desktop_pe(&raw).unwrap() else { panic!() };
        assert!(Arc::ptr_eq(&image.version(), &raw));
        let p = direct_pe(&raw).unwrap();
        assert_eq!(image.program().entry(), p.entry());
        assert_eq!(image.program().imports(), p.imports());
    }

    #[test]
    fn explicit_win64_borrows_the_original_version_and_keeps_patches_private() {
        for input in [WIN64, include_bytes!("../../tests/examples/reader.exe")] {
            let source = Arc::new(input.to_vec());
            let saved = import(input).unwrap();
            let expected = read(&saved).unwrap();
            prepare(&source, |image| {
                assert!(Arc::ptr_eq(&image.version(), &source));
                let plan = image.program();
                assert_eq!(plan.entry(), expected.entry());
                assert_eq!(plan.imports(), expected.imports());
                assert_eq!(plan.regions().len(), expected.regions().len());
                let mut borrowed_code = false;
                let mut private_data = false;
                for (a, b) in plan.regions().iter().zip(expected.regions()) {
                    assert_eq!((a.address, a.length, a.rights), (b.address, b.length, b.rights));
                    assert_eq!(a.data, b.data);
                    borrowed_code |= a.rights == 5 && source.as_ptr_range().contains(&a.data.as_ptr());
                    private_data |= matches!(a.data, Cow::Owned(_));
                }
                assert!(borrowed_code && private_data);
            }).unwrap();
            assert_eq!(source.as_slice(), input);
        }
    }

    #[test]
    fn set_console_mode_imports_on_both_abis_and_appends_one_orbimg_v2_id() {
        check_windows_import("SetConsoleMode", WinCall::SetMode, 69, 8);
    }

    #[test]
    fn file_discovery_imports_keep_the_existing_orbimg_ids_and_stdcall_widths() {
        check_windows_import("FindFirstFileW", WinCall::FindFirst, 22, 8);
        check_windows_import("FindNextFileW", WinCall::FindNext, 23, 8);
        check_windows_import("FindClose", WinCall::FindClose, 24, 4);
        check_windows_import("FindFirstFileExW", WinCall::FindFirstEx, 70, 24);
        check_windows_import("GetFileAttributesW", WinCall::Attributes, 71, 4);
        check_windows_import("GetFileAttributesExW", WinCall::AttributesEx, 72, 12);
    }

    #[test]
    fn snapshot_imports_share_pe32_and_win64_gate_definitions() {
        check_windows_import("CreateFileA", WinCall::OpenA, 73, 28);
        check_windows_import("GetFileAttributesA", WinCall::AttributesA, 74, 4);
        check_windows_import("GetFileAttributesExA", WinCall::AttributesExA, 75, 12);
        check_windows_import("GetFileInformationByHandle", WinCall::Information, 76, 8);
        check_windows_import("GetFinalPathNameByHandleA", WinCall::FinalPathA, 77, 16);
        check_windows_import("GetFinalPathNameByHandleW", WinCall::FinalPathW, 78, 16);
    }

    #[test]
    fn file_moves_append_ids_after_clocks_with_their_own_stdcall_widths() {
        check_windows_import("MoveFileA", WinCall::MoveA, 84, 8);
        check_windows_import("MoveFileW", WinCall::MoveW, 85, 8);
        check_windows_import("MoveFileExA", WinCall::MoveExA, 86, 12);
        check_windows_import("MoveFileExW", WinCall::MoveExW, 87, 12);
    }

    #[test]
    fn file_time_imports_follow_moves_and_use_three_optional_pointers() {
        check_windows_import("GetFileTime", WinCall::GetFileTime, 88, 16);
        check_windows_import("SetFileTime", WinCall::SetFileTime, 89, 16);
    }

    #[test]
    fn file_resize_appends_one_handle_only_import() {
        check_windows_import("SetEndOfFile", WinCall::SetEndOfFile, 90, 4);
    }

    #[test]
    fn extended_file_information_appends_one_four_argument_import() {
        check_windows_import(
            "GetFileInformationByHandleEx",
            WinCall::InformationEx,
            91,
            16,
        );
    }

    #[test]
    fn directory_and_delete_imports_append_stable_ids_with_stdcall_widths() {
        check_windows_import("CreateDirectoryA", WinCall::CreateDirectoryA, 92, 8);
        check_windows_import("CreateDirectoryW", WinCall::CreateDirectoryW, 93, 8);
        check_windows_import("RemoveDirectoryA", WinCall::RemoveDirectoryA, 94, 4);
        check_windows_import("RemoveDirectoryW", WinCall::RemoveDirectoryW, 95, 4);
        check_windows_import("DeleteFileA", WinCall::DeleteFileA, 96, 4);
        check_windows_import("DeleteFileW", WinCall::DeleteFileW, 97, 4);
    }

    #[test]
    fn split_file_offsets_use_dword_results_and_a_single_high_pointer_slot() {
        check_windows_import("GetFileSize", WinCall::GetFileSize, 98, 8);
        check_windows_import("SetFilePointer", WinCall::SetFilePointer, 99, 16);
    }

    #[test]
    fn narrow_process_paths_append_ids_and_match_wide_argument_counts() {
        check_windows_import("GetCurrentDirectoryA", WinCall::DirectoryA, 100, 8);
        check_windows_import("GetFullPathNameA", WinCall::FullPathA, 101, 16);
        check_windows_import("SetCurrentDirectoryA", WinCall::SetCurrentA, 102, 4);
    }

    #[test]
    fn narrow_module_name_appends_a_three_argument_import() {
        check_windows_import("GetModuleFileNameA", WinCall::ModuleA, 103, 12);
    }

    #[test]
    fn narrow_file_search_preserves_wide_ids_and_argument_counts() {
        check_windows_import("FindFirstFileA", WinCall::FindFirstA, 104, 8);
        check_windows_import("FindFirstFileExA", WinCall::FindFirstExA, 105, 24);
        check_windows_import("FindNextFileA", WinCall::FindNextA, 106, 8);
    }

    #[test]
    fn local_free_appends_one_argument_after_the_narrow_message() {
        assert_eq!(WinCall::MessageA as u8, 107);
        check_windows_import("LocalFree", WinCall::LocalFree, 108, 4);
    }

    #[test]
    fn system_information_appends_two_single_pointer_imports() {
        check_windows_import("GetSystemInfo", WinCall::SystemInfo, 109, 4);
        check_windows_import("GetNativeSystemInfo", WinCall::NativeSystemInfo, 110, 4);
    }

    #[test]
    fn virtual_query_appends_three_word_import_without_moving_system_info() {
        check_windows_import("VirtualQuery", WinCall::Query, 111, 12);
    }

    #[test]
    fn library_and_proc_append_one_pointer_and_two_pointer_imports() {
        check_windows_import("LoadLibraryA", WinCall::LoadA, 112, 4);
        check_windows_import("GetProcAddress", WinCall::Resolve, 113, 8);
        assert_eq!(WinCall::SystemRandom as u8, 114);
        assert_eq!(WinCall::SystemRandom.api().x86_cleanup(), 8);
    }

    #[test]
    fn dynamic_export_has_no_iat_slot_or_serialized_import() {
        let win32 = include_bytes!("../../tests/examples/hello32.exe").as_slice();
        for (source, lookup, iat, width) in [(win32, 0x5c, 0x6c, 4), (WIN64, 0x60, 0x80, 8)] {
            let mut bytes = source.to_vec();
            let section = bytes.windows(8).position(|s| s == b".rdata\0\0").unwrap();
            bytes[section + 8..section + 12].copy_from_slice(&0x200u32.to_le_bytes());
            let data = &mut bytes[0x600..0x800];
            for (offset, symbol) in [(0, "LoadLibraryA"), (width, "GetProcAddress")] {
                let at = 0x100 + offset * 8;
                let name = alloc::format!("\0\0{symbol}\0");
                data[at..at + name.len()].copy_from_slice(name.as_bytes());
                for cell in [lookup + offset, iat + offset] {
                    data[cell..cell + 4].copy_from_slice(&(0x2000 + at as u32).to_le_bytes());
                }
            }
            let calls = [WinCall::Exit, WinCall::LoadA, WinCall::Resolve];
            let task = crate::Task::new("tool.exe", bytes.clone(), &[]).unwrap();
            assert_eq!(task.inspect().unwrap().imports.len(), 3);
            let image = if width == 4 {
                task.native_ia32().unwrap().unwrap()
            } else {
                task.native_program().unwrap().unwrap()
            };
            assert_eq!(image.imports(), &calls);
            assert_eq!(image.gates().len(), if width == 4 { 128 } else { 64 });
            assert!(image.gate_return(3).is_some());
            assert_eq!(image.gate_return(4), None);
            if width == 8 {
                let stored = import(&bytes).unwrap();
                let restored = read(&stored).unwrap();
                assert_eq!(restored.imports(), &calls);
                assert_eq!(restored.gates(), image.gates());
            }
        }
    }

    fn check_windows_import(symbol: &str, call: WinCall, id: u8, cleanup: u16) {
        let win32 = include_bytes!("../../tests/examples/hello32.exe").as_slice();
        for (source, lookup, iat) in [(win32, 0x5c, 0x6c), (WIN64, 0x60, 0x80)] {
            // In these test copies extend .rdata into its zero padding.
            // This leaves the greeting and debug/import directories intact
            // even for names longer than the original greeting.
            let mut bytes = source.to_vec();
            let section = bytes.windows(8).position(|s| s == b".rdata\0\0").unwrap();
            assert_eq!(word(&bytes, section + 12), 0x2000);
            assert_eq!(word(&bytes, section + 20), 0x600);
            assert!(word(&bytes, section + 8) <= 0x100);
            assert!(word(&bytes, section + 16) >= 0x200);
            bytes[section + 8..section + 12].copy_from_slice(&0x200u32.to_le_bytes());
            let data = &mut bytes[0x600..0x800];
            let name = alloc::format!("\0\0{symbol}\0");
            assert!(data[0x100..].iter().all(|&b| b == 0));
            data[0x100..0x100 + name.len()].copy_from_slice(name.as_bytes());
            for at in [lookup, iat] {
                data[at..at + 4].copy_from_slice(&0x2100u32.to_le_bytes());
            }
            let calls = [WinCall::Exit, call, WinCall::Write];
            let task = crate::Task::new("mode.exe", bytes.clone(), &[]).unwrap();
            assert_eq!(task.inspect().unwrap().imports[1], symbol);
            if let Some(result) = task.native_ia32() {
                let program = result.unwrap();
                assert_eq!(program.imports(), &calls);
                let second = super::super::ia32::STRIDE as usize;
                assert_eq!(
                    &program.gates()[second + 15..second + 17],
                    &cleanup.to_le_bytes()
                );
            } else {
                let mut encoded = import(&bytes).unwrap();
                let pos = HEADER + word(&encoded, 16) as usize * REGION;
                assert_eq!(&encoded[..8], b"ORBIMG\x02\x01");
                assert_eq!(&encoded[pos..pos + 3], &[8, id, 1]);
                assert_eq!(read(&encoded).unwrap().imports(), &calls);
                encoded[pos + 1] = 68;
                assert_eq!(read(&encoded).unwrap().imports()[1], WinCall::Undecorate);
            }
            bytes[0x702] = bytes[0x702].to_ascii_lowercase();
            assert!(matches!(
                crate::image::Plan::read(&bytes),
                Err(Error::Import)
            ));
        }
    }

    #[test]
    fn iat_size_is_only_a_capacity_hint_and_cannot_authorize_executable_slots() {
        // PE32+ optional header, data directory 12 (IAT).
        let size = word(WIN64, 0x3c) as usize + 24 + 112 + 12 * 8 + 4;
        assert_eq!(word(WIN64, size), 32);
        for hint in [0u32, 1, 8, 32, u32::MAX] {
            let mut bytes = WIN64.to_vec();
            bytes[size..size + 4].copy_from_slice(&hint.to_le_bytes());
            let program = direct_pe(&bytes).unwrap();
            assert_eq!(program.imports(), &[WinCall::Exit, WinCall::Handle, WinCall::Write]);
            assert_eq!(program.gates(), direct_pe(WIN64).unwrap().gates());

            // Change the real FirstThunk to point into the text section.
            assert_eq!(word(&bytes, 0x640), 0x2078);
            bytes[0x640..0x644].copy_from_slice(&0x1000u32.to_le_bytes());
            assert!(matches!(direct_pe(&bytes), Err(Error::Layout)));
        }
    }

    #[test]
    fn malformed_sources_do_not_call_the_console_entry_point() {
        let mut damaged = import(LINUX).unwrap();
        damaged.push(0);
        for bytes in [
            damaged,
            b"ORBIMG".to_vec(),
            b"MZ".to_vec(),
            LINUX[..32].to_vec(),
            LINUX.to_vec(),
        ] {
            let data = Arc::new(bytes);
            assert!(prepare(&data, |_| panic!("invalid image reached launch")).is_err());
        }
    }

    #[test]
    fn native_import_removes_file_wrappers_without_changing_threads_or_code() {
        for input in [LINUX, WIN64] {
            let from = Program::parse(input).unwrap();
            let output = import(input).unwrap();
            assert!(output.starts_with(&MAGIC));
            assert!(import(&output).is_err());
            let to = Program::parse(&output).unwrap();
            assert_eq!(from.entry(), to.entry());
            assert_eq!(from.platform(), to.platform());
            assert_eq!(from.imports(), to.imports());
            assert_eq!(from.gates(), to.gates());
            assert_eq!(from.regions.len(), to.regions.len());
            for (a, b) in from.regions.iter().zip(&to.regions) {
                assert_eq!(
                    (a.address, a.length, a.rights),
                    (b.address, b.length, b.rights)
                );
                if a.data.starts_with(b"\x7fELF") {
                    assert_eq!(&b.data[..64], &[0; 64]);
                    assert_eq!(&a.data[64..], &b.data[64..]);
                } else {
                    assert_eq!(a.data, b.data);
                }
                assert!(matches!(b.data, Cow::Borrowed(_)));
            }
            let stack = |p: &Program<'_>| {
                p.stack(b"app\0arg\0", b"PWD=/\0", 42, 73, Some([3; 16]))
                    .unwrap()
            };
            assert_eq!(stack(&from).data(), stack(&to).data());
        }
    }

    #[test]
    fn reject_truncation_overlaps_data_entry_bad_imports_and_unknown_profiles() {
        for input in [LINUX, WIN64] {
            let output = import(input).unwrap();
            for len in 0..output.len() {
                assert!(read(&output[..len]).is_err(), "len {len}");
            }
            let mut extended = output.clone();
            extended.push(0);
            assert!(read(&extended).is_err());
            let first = word(&output, HEADER);
            for (at, value) in [
                (8, 0),
                (12, first),
                (16, u32::MAX),
                (20, 257),
                (24, u32::MAX),
                (28, u32::MAX),
                (HEADER, first + 1),
                (HEADER + 4, u32::MAX),
                (HEADER + 8, 0),
                (HEADER + 12, 7),
                (HEADER + REGION, first),
            ] {
                let mut bad = output.clone();
                bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
                assert!(read(&bad).is_err(), "at={at} value={value}");
            }
        }
        let mut bytes = import(WIN64).unwrap();
        let pos = HEADER + word(&bytes, 16) as usize * REGION;
        for call in [WinCall::Message, WinCall::MessageA] {
            bytes[pos + 1] = call as u8;
            assert!(matches!(read(&bytes), Err(Error::WindowRequired)));
        }
        bytes[pos] = 255;
        assert!(matches!(read(&bytes), Err(Error::Import)));
        let mut bytes = import(LINUX).unwrap();
        let pos = HEADER + word(&bytes, 16) as usize * REGION;
        bytes[pos..pos + 4].copy_from_slice(b"\x7fELF");
        assert!(matches!(read(&bytes), Err(Error::Format)));
    }
}
