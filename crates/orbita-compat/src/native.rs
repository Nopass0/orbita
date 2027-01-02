//! Import plans for direct x86-64 console processes. Inspection is pure:
//! this crate never maps the input or executes instructions. The kernel
//! separately reserves private pages and uses the plan only in ring 3.
//! The existing reviewed document and GUI actions keep their own policy.

use super::{Error, Platform, Result, image::Plan};
use alloc::{borrow::Cow, vec::Vec};
use object::{
    pe,
    read::pe::{ImageNtHeaders, ImageOptionalHeader, PeFile64},
};

mod arena;
mod callbacks;
pub use callbacks::{Callbacks, DialogStep};
mod ia32;
pub use arena::{WinHeap, WinRegion};
mod console;
pub mod image;
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
mod pie;
// The ORBIMG v2 layout remains the same on both sides of the importer.
const PIE_LOAD: u64 = BASE + (1 << 30);
const PIE_SPAN: u64 = 512 << 20;
pub use console::{Action, AddressSpace, Console, Host};
mod stack;
pub(crate) mod static_tls;
pub use stack::{STACK_BASE, STACK_SIZE, Stack};

/// Page alignment of all mappings in a console launch.
pub const PAGE: u64 = 4096;
/// First eligible low address. Firmware and the AP starter stay inaccessible.
pub const LOW: u64 = 2 << 20;
/// Exclusive limit of the private low memory lease.
pub const END: u64 = 160 << 20;
/// Separate sparse page table slot for relocatable Win64 programs.
pub const BASE: u64 = 80 << 39;
/// Address of the single read-only page of Win64 entry points.
pub const GATES: u64 = BASE + (8 << 20);
/// Size of each native API entry.
pub const STRIDE: u64 = 16;

mod paused;
pub use paused::SavedPages;
mod services;
mod worker;
pub use worker::ScriptProtocols;
mod worker_memory;
pub use worker_memory::{ScriptMemory, ScriptQuota};
mod win64;
pub use win64::WinCall;

/// A range of initialized data followed by zeroes. The memory size is
/// rounded up to whole pages only after checking adjacent sections.
pub struct Region<'a> {
    #[cfg(feature = "source-plan")]
    prefix: u64,
    address: u64,
    length: u64,
    data: Cow<'a, [u8]>,
    rights: u32,
}

impl Region<'_> {
    /// First virtual page of this region.
    pub fn address(&self) -> u64 {
        self.address
    }
    /// Page-rounded length to reserve.
    pub fn length(&self) -> u64 {
        self.length
    }
    /// Bytes to copy before revoking write access to immutable pages.
    pub fn data(&self) -> &[u8] {
        &self.data
    }
    /// The initialized bytes can start after a private zero prefix.
    pub fn initial(&self) -> (u64, &[u8]) {
        #[cfg(feature = "source-plan")]
        let offset = self.prefix;
        #[cfg(not(feature = "source-plan"))]
        let offset = 0;
        (offset, self.data())
    }
    /// Final protection using the Orbita page-operation bit layout.
    pub fn rights(&self) -> u32 {
        self.rights
    }
}

/// The result of validating a whole file. No external address, DLL lookup
/// or file name supplied by the program selects any kernel function.
pub struct Program<'a> {
    entry: u64,
    platform: Platform,
    regions: Vec<Region<'a>>,
    imports: Vec<WinCall>,
    phdr: Option<(u64, u64)>,
    tls_directory: Option<u32>,
}

fn gate_return(short: bool, count: usize, index: u64) -> Option<u64> {
    if index >= count as u64 {
        return None;
    }
    Some(if short {
        ia32::GATES + ia32::STRIDE * index + ia32::RETURN
    } else {
        GATES + STRIDE * index + 10
    })
}

/// Keep the limits of a reviewed home file even though its format also
/// supports much larger system commands. All sizes include zero-fill.
pub(super) fn inspect_image(bytes: &[u8]) -> Result<crate::Info> {
    let program = image::read(bytes)?;
    let mapped = program.regions.iter().try_fold(0usize, |total, region| {
        let n = usize::try_from(region.length()).map_err(|_| Error::Limit)?;
        total.checked_add(n).filter(|&v| v <= crate::MAX_IMAGE).ok_or(Error::Limit)
    })?;
    Ok(crate::Info {
        orbimg: true,
        platform: program.platform,
        bits: 64,
        size: bytes.len(),
        mapped,
        regions: program.regions.len(),
        interface: match program.platform {
            Platform::Linux => "Linux",
            Platform::Windows => "Win64",
        },
        imports: program.imports.iter().map(|call| call.api().name()).collect(),
    })
}

impl<'a> Program<'a> {
    /// Read an ORBIMG console file or import PE32+ input. Linux source
    /// parsing exists only in host tools.
    /// Require non-overlapping, independently protectable page ranges.
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        if bytes.starts_with(b"ORBIMG") {
            return image::read(bytes);
        }
        #[cfg(not(any(target_os = "uefi", target_os = "none")))]
        if bytes.starts_with(b"\x7fELF") && bytes.get(16..18) == Some(&[3, 0]) {
            return pie::read(bytes);
        }
        Self::profile(bytes, false)
    }

    fn profile(bytes: &'a [u8], dialog: bool) -> Result<Self> {
        Self::profile_for(bytes, dialog, false)
    }

    fn profile_for(bytes: &'a [u8], dialog: bool, ia32: bool) -> Result<Self> {
        let (plan, pe64) = Plan::read_native(bytes)?;
        Self::from_plan(bytes, plan, pe64, dialog, ia32)
    }

    fn from_plan(
        bytes: &'a [u8],
        plan: Plan<'a>,
        pe64: Option<PeFile64<'a>>,
        dialog: bool,
        ia32: bool,
    ) -> Result<Self> {
        if plan.word != if ia32 { 4 } else { 8 } || ia32 && plan.platform != Platform::Windows {
            return Err(Error::Architecture);
        }
        if plan.dialog() != dialog || ia32 && !plan.pages.is_empty() {
            return Err(Error::WindowRequired);
        }
        let win = plan.platform == Platform::Windows;
        let (original, base, limit) = if ia32 {
            // Fixed PE32 images use their preferred addresses in the private
            // low lease. Plan already validated section and IAT bounds.
            (0, 0, ia32::GATES)
        } else if win {
            let image = pe64.as_ref().ok_or(Error::Format)?;
            let opt = image.nt_headers().optional_header();
            if !opt
                .dll_characteristics()
                .contains(pe::IMAGE_DLLCHARACTERISTICS_DYNAMIC_BASE)
                || image
                    .nt_headers()
                    .file_header()
                    .characteristics
                    .get(object::LittleEndian)
                    .contains(pe::IMAGE_FILE_RELOCS_STRIPPED)
                || !(opt.subsystem() == pe::IMAGE_SUBSYSTEM_WINDOWS_CUI
                    || dialog && opt.subsystem() == pe::IMAGE_SUBSYSTEM_WINDOWS_GUI)
            {
                return Err(Error::Layout);
            }
            (opt.image_base(), BASE, GATES)
        } else {
            (0, 0, END)
        };
        let rebase = |address: u64| {
            address
                .checked_sub(original)
                .and_then(|rva| base.checked_add(rva))
                .filter(|&p| (if win && !ia32 { BASE } else { LOW }..limit).contains(&p))
                .ok_or(Error::Layout)
        };
        let mut result = Self {
            entry: rebase(plan.entry)?,
            platform: plan.platform,
            regions: Vec::new(),
            imports: Vec::new(),
            phdr: None,
            tls_directory: None,
        };
        result.regions
            .try_reserve_exact(plan.regions.len() + usize::from(plan.tls.is_some()))
            .map_err(|_| Error::Limit)?;
        result.imports.try_reserve_exact(plan.imports.len()).map_err(|_| Error::Limit)?;
        // AT_PHDR must be the actual mapped address, including any file offset.
        #[cfg(not(any(target_os = "uefi", target_os = "none")))]
        let table = if win {
            None
        } else {
            let offset = u64::from_le_bytes(bytes[32..40].try_into().unwrap());
            let count = u64::from(u16::from_le_bytes(bytes[56..58].try_into().unwrap()));
            Some((offset, count))
        };
        for s in plan.regions {
            let start_address = rebase(s.base)?;
            let prefix = start_address % PAGE;
            let address = start_address - prefix;
            let length = (prefix + s.size as u64).next_multiple_of(PAGE);
            if win && prefix != 0 || address + length > limit {
                return Err(Error::Layout);
            }
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            if let Some((offset, count)) = table {
                // Both slices originate from Plan::read in this same input.
                let start = (s.data.as_ptr() as usize)
                    .checked_sub(bytes.as_ptr() as usize)
                    .ok_or(Error::Layout)? as u64;
                if prefix != start % PAGE {
                    return Err(Error::Layout);
                }
                if offset >= start && offset + count * 56 <= start + s.data.len() as u64 {
                    result.phdr = Some((start_address + (offset - start), count));
                }
            }
            // GNU ld can place writable data partway into a new virtual
            // page. Do not copy bytes before p_offset from a previous
            // segment. The overlap check below covers the full page.
            let data = if prefix == 0 || s.data.is_empty() {
                Cow::Borrowed(s.data)
            } else {
                let mut padded = alloc::vec![0; prefix as usize];
                padded.extend_from_slice(s.data);
                Cow::Owned(padded)
            };
            result.regions.push(Region {
                #[cfg(feature = "source-plan")]
                prefix: 0,
                address,
                length,
                data,
                rights: 1 | (u32::from(s.write) << 1) | (u32::from(s.execute) << 2),
            });
        }
        result.regions.sort_unstable_by_key(|s| s.address);
        if result
            .regions
            .windows(2)
            .any(|s| s[0].address + s[0].length > s[1].address)
        {
            return Err(Error::Layout);
        }
        if win {
            if !ia32 {
                result.relocate(bytes, pe64.as_ref().ok_or(Error::Format)?, original)?;
            }
            for (slot, api) in plan.imports {
                let call = WinCall::from_import(api);
                if ia32 {
                    result.import32(rebase(slot)?)?;
                } else {
                    let target = GATES + result.imports.len() as u64 * STRIDE;
                    result.patch(rebase(slot)?, |_| Ok(target))?;
                }
                result.imports.push(call);
            }
            if !result.imports.iter().any(|call| call.exits()) {
                return Err(Error::Import);
            }
            if let Some(layout) = plan.tls {
                result.install_tls(layout.directory, Some(layout))?;
            }
        }
        Ok(result)
    }

    #[inline]
    fn patch(&mut self, slot: u64, change: impl FnOnce(u64) -> Result<u64>) -> Result<()> {
        let region = self
            .regions
            .iter_mut()
            .find(|r| {
                slot >= r.address
                    && slot + 8 <= r.address + r.data.len() as u64
                    && r.address != BASE
            })
            .ok_or(Error::Layout)?;
        let offset = (slot - region.address) as usize;
        let cell = &mut region.data.to_mut()[offset..offset + 8];
        let value = change(u64::from_le_bytes((*cell).try_into().unwrap()))?;
        cell.copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    fn relocate(&mut self, bytes: &'a [u8], pe: &PeFile64<'a>, original: u64) -> Result<()> {
        let size = u64::from(pe.nt_headers().optional_header().size_of_image());
        let Some(mut blocks) = pe
            .data_directories()
            .relocation_blocks(bytes, &pe.section_table())
            .map_err(|_| Error::Format)?
        else {
            return Ok(());
        };
        while let Some(block) = blocks.next().map_err(|_| Error::Format)? {
            for rel in block {
                if rel.typ == pe::IMAGE_REL_BASED_ABSOLUTE {
                    continue;
                }
                if rel.typ != pe::IMAGE_REL_BASED_DIR64 {
                    return Err(Error::Layout);
                }
                self.patch(BASE + u64::from(rel.virtual_address), |old| {
                    let rva = old
                        .checked_sub(original)
                        .filter(|v| *v < size)
                        .ok_or(Error::Layout)?;
                    Ok(BASE + rva)
                })?;
            }
        }
        Ok(())
    }

    /// Win64 is always rebased above the private low lease. PE32 is
    /// accepted only in the lease and only from a reviewed task.
    pub fn ia32(&self) -> bool {
        self.platform == Platform::Windows && self.entry < END
    }

    /// Base of the protected user import page for this instruction set.
    pub fn gate_base(&self) -> u64 {
        if self.ia32() { ia32::GATES } else { GATES }
    }

    fn extra_random(&self) -> bool {
        win64::random_slot(&self.imports, self.ia32()) == Some(self.imports.len())
    }

    /// Address immediately after a particular checked import or export's SYSCALL.
    pub fn gate_return(&self, index: u64) -> Option<u64> {
        let count = self.imports.len() + usize::from(self.extra_random());
        gate_return(self.ia32(), count, index)
    }

    /// Bottom of the committed stack. The adjacent pages stay unmapped.
    pub fn stack_base(&self) -> u64 {
        if self.ia32() { ia32::STACK } else { STACK_BASE }
    }

    /// The selected ABI. This value comes from the file, never its extension.
    pub fn platform(&self) -> Platform {
        self.platform
    }
    /// Validated file-backed entry in the new address space.
    pub fn entry(&self) -> u64 {
        self.entry
    }
    /// All program regions, sorted by virtual address.
    pub fn regions(&self) -> &[Region<'a>] {
        &self.regions
    }
    /// Trusted static imports in IAT order. A resolved, process-local
    /// export may additionally occupy the next free gate.
    pub fn imports(&self) -> &[WinCall] {
        &self.imports
    }

    /// Small, read-only Win64 import thunks. The syscall instruction
    /// preserves the first argument in R10, as required by the x86-64 ABI.
    /// No instruction bytes or API numbers are taken from the source file.
    pub fn gates(&self) -> Vec<u8> {
        if self.ia32() {
            return ia32::gates(&self.imports);
        }
        let count = self.imports.len() + usize::from(self.extra_random());
        let mut bytes = alloc::vec![0xcc; count * STRIDE as usize];
        for (index, slot) in bytes
            .as_chunks_mut::<{ STRIDE as usize }>()
            .0
            .iter_mut()
            .enumerate()
        {
            slot[..4].copy_from_slice(&[0x4c, 0x8b, 0xd1, 0xb8]); // mov r10,rcx; mov eax,imm32
            slot[4..8].copy_from_slice(&(index as u32).to_le_bytes());
            slot[8..11].copy_from_slice(&[0x0f, 0x05, 0xc3]); // syscall; ret
        }
        callbacks::append_gate(&mut bytes, &self.imports);
        bytes
    }

    /// Initial Linux argument vectors and auxiliary values or a Win64
    /// start stack with 32 bytes of caller-provided home space.
    pub fn stack(
        &self,
        arguments: &[u8],
        environment: &[u8],
        uid: u32,
        gid: u32,
        random: Option<[u8; 16]>,
    ) -> Result<Stack> {
        if self.platform == Platform::Windows {
            return Stack::windows(arguments, &self.imports).map(|s| s.at(self.stack_base()));
        }
        Stack::linux(self, arguments, environment, uid, gid, random)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LINUX: &[u8] = include_bytes!("../tests/examples/hello.elf");
    const WINDOWS: &[u8] = include_bytes!("../tests/examples/hello.exe");

    #[test]
    fn gnu_program_maps_original_code_and_aligned_process_stack() {
        let p = Program::parse(LINUX).unwrap();
        assert_eq!((p.platform(), p.entry()), (Platform::Linux, 0x401000));
        assert_eq!(p.regions().len(), 3);
        assert!(p.imports().is_empty());
        assert_eq!(p.regions()[1].rights(), 5);
        assert_eq!(p.regions()[1].data(), &LINUX[4096..4096 + 0x58]);
        let s = p
            .stack(b"./file\0one two\0\0", b"USER=x\0", 17, 19, Some([3; 16]))
            .unwrap();
        let sp = s.pointer();
        assert_eq!(sp % 16, 0);
        let word = |i: usize| u64::from_le_bytes(s.data()[i * 8..i * 8 + 8].try_into().unwrap());
        let open = |n: u64| &s.data()[(n - sp) as usize..];
        assert_eq!(word(0), 3);
        assert!(open(word(1)).starts_with(b"./file\0"));
        assert!(open(word(2)).starts_with(b"one two\0"));
        assert_eq!(open(word(3))[0], 0);
        assert_eq!(word(4), 0);
        assert!(open(word(5)).starts_with(b"USER=x\0"));
        assert_eq!(word(6), 0);
        assert_eq!((word(7), word(8)), (3, 0x400040));
        assert!(s.data().ends_with(&[3; 16]));
        assert!(p.stack(b"", b"", 0, 0, None).is_err());
        assert!(p.stack(b"a\0", b"bad", 0, 0, None).is_err());
    }

    #[test]
    fn partial_linux_data_page_keeps_offsets_without_exposing_file_padding() {
        let mut bytes = LINUX.to_vec();
        let segment = 64 + 2 * 56;
        // Move 17 bytes of initialized data forward inside a new page,
        // with extra zero-fill crossing the next page boundary.
        let original = bytes[0x2000..0x2011].to_vec();
        bytes.resize(0x2251, 0x7d);
        bytes[0x2240..0x2251].copy_from_slice(&original);
        for (field, value) in [(8, 0x2240_u64), (16, 0x402240), (40, 0xe10)] {
            bytes[segment + field..segment + field + 8].copy_from_slice(&value.to_le_bytes());
        }
        let converted = image::import(&bytes).unwrap();
        let p = image::read(&converted).unwrap();
        let r = &p.regions()[2];
        assert_eq!((r.address(), r.length(), r.rights()), (0x402000, 8192, 1));
        assert_eq!(&r.data()[..0x240], &[0; 0x240]);
        assert_eq!(&r.data()[0x240..], &original);
        // Disjoint byte ranges on a shared RX page are still rejected.
        bytes[segment + 16..segment + 24].copy_from_slice(&0x401240_u64.to_le_bytes());
        assert!(matches!(Program::parse(&bytes), Err(Error::Layout)));
        // A declared alignment of one cannot legitimize unequal offsets.
        bytes[segment + 48..segment + 56].copy_from_slice(&1_u64.to_le_bytes());
        bytes[segment + 16..segment + 24].copy_from_slice(&0x402241_u64.to_le_bytes());
        assert!(matches!(Program::parse(&bytes), Err(Error::Layout)));
    }

    #[test]
    fn win64_import_slots_point_only_at_process_local_gates() {
        let p = Program::parse(WINDOWS).unwrap();
        assert_eq!(p.entry(), BASE + 4096);
        assert_eq!(p.platform(), Platform::Windows);
        assert_eq!(
            p.imports(),
            [WinCall::Exit, WinCall::Handle, WinCall::Write]
        );
        let gates = p.gates();
        assert_eq!(gates.len(), 48);
        for (i, slot) in gates.as_chunks::<16>().0.iter().enumerate() {
            assert_eq!(u32::from_le_bytes(slot[4..8].try_into().unwrap()), i as u32);
            assert_eq!(slot[8..11], [0x0f, 0x05, 0xc3]);
        }
        assert_eq!(p.regions()[1].data(), &WINDOWS[0x400..0x486]);
        for (i, word) in p.regions()[2].data()[0x78..0x90]
            .as_chunks::<8>()
            .0
            .iter()
            .enumerate()
        {
            assert_eq!(u64::from_le_bytes(*word), GATES + STRIDE * i as u64);
        }
        let s = p.stack(b"demo.exe\0", b"", 0, 0, None).unwrap();
        assert_eq!((s.pointer() % 16, s.data().len()), (8, 40));
    }

    #[test]
    fn rejects_non_console_or_other_architecture_before_mapping() {
        for input in [
            &include_bytes!("../tests/examples/hello32.exe")[..],
            &include_bytes!("../tests/examples/window.exe")[..],
        ] {
            assert!(Program::parse(input).is_err());
        }
        let mut linux = LINUX.to_vec();
        linux[16] = 3;
        assert!(matches!(Program::parse(&linux), Err(Error::Dynamic)));
        for offset in [0u64, END, 0x10000000, u64::MAX] {
            let mut linux = LINUX.to_vec();
            linux[80..88].copy_from_slice(&offset.to_le_bytes());
            assert!(Program::parse(&linux).is_err());
        }
    }
}
