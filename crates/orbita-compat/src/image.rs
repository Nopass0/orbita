//! Read-only object metadata. No page mappings, relocations into host
//! memory, self-modifying code or native entry points are provided.
use super::{Error, Info, MAX_FILE, MAX_IMAGE, Platform, Result, memory::IMAGE_END, platform::Api};
use Error::{Format as Bad, Layout as Invalid};
use alloc::vec::Vec;
use object::{
    LittleEndian as LE, pe,
    read::pe::{ImageNtHeaders, ImageOptionalHeader, Import, PeFile, PeFile32, PeFile64},
};

pub(super) struct Segment<'a> {
    pub base: u64,
    pub size: usize,
    pub data: &'a [u8],
    pub write: bool,
    pub execute: bool,
}

impl Segment<'_> {
    fn end(&self) -> u64 {
        self.base + self.size as u64
    }
}

pub(super) struct Plan<'a> {
    pub platform: Platform,
    pub word: usize,
    pub entry: u64,
    pub regions: Vec<Segment<'a>>,
    pub imports: Vec<(u64, Api)>,
    total: usize,
    pub pages: Vec<crate::wizard::Page>,
    pub tls: Option<crate::native::static_tls::Layout>,
}

impl<'a> Plan<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self> {
        Ok(Self::read_native(bytes)?.0)
    }

    /// The native loader also needs the PE64 headers and relocation table.
    /// Keep that view borrowed from the same immutable input until launch.
    pub(super) fn read_native(bytes: &'a [u8]) -> Result<(Self, Option<PeFile64<'a>>)> {
        if bytes.len() > MAX_FILE {
            return Err(Error::Limit);
        }
        let (plan, image) = match bytes {
            [b'M', b'Z', ..] => match PeFile64::parse(bytes) {
                Ok(file) => (Self::pe(bytes, &file)?, Some(file)),
                Err(_) => (Self::pe(bytes, &PeFile32::parse(bytes).map_err(|_| Bad)?)?, None),
            },
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            [0x7f, b'E', b'L', b'F', ..] => (Self::linux(bytes)?, None),
            _ => return Err(Bad),
        };
        if !plan
            .regions
            .iter()
            .any(|s| s.execute && (s.base..s.base + s.data.len() as u64).contains(&plan.entry))
        {
            return Err(Invalid);
        }
        Ok((plan, image))
    }

    fn new(platform: Platform, entry: u64) -> Self {
        Self {
            platform,
            word: 8,
            entry,
            regions: Vec::new(),
            imports: Vec::new(),
            total: 0,
            pages: Vec::new(),
            tls: None,
        }
    }
    pub fn dialog(&self) -> bool {
        !self.pages.is_empty()
            || self
                .imports
                .iter()
                .any(|(_, api)| matches!(api, Api::MessageBoxA | Api::MessageBoxW))
    }

    pub fn info(&self, size: usize) -> Info {
        let mut advapi = false;
        let (mut crt, mut kernel, mut shell, mut debug) = (false, false, false, false);
        for (_, api) in &self.imports {
            match api {
                Api::Runtime(_) => crt = true,
                Api::ArgvW => shell = true,
                Api::SystemFunction036 => advapi = true,
                Api::UnDecorateSymbolName => debug = true,
                _ => kernel = true,
            }
        }
        Info {
            orbimg: false,
            interface: match (crt, kernel, shell, debug) {
                _ if advapi && self.dialog() => "Win32 · ADVAPI32 · USER32",
                _ if advapi => "Win32 · ADVAPI32",
                _ if shell && self.dialog() => "KERNEL32 · SHELL32 · USER32",
                _ if self.dialog() => "KERNEL32 · USER32",
                (false, false, false, false) => "Linux",
                (true, false, false, false) => "MSVCRT",
                (false, true, false, false) => "KERNEL32",
                (true, true, false, false) => "KERNEL32 · MSVCRT",
                (false, false, true, false) => "SHELL32",
                (false, true, true, false) => "KERNEL32 · SHELL32",
                (true, false, true, false) => "MSVCRT · SHELL32",
                (true, true, true, false) => "KERNEL32 · MSVCRT · SHELL32",
                (false, false, false, true) => "DBGHELP",
                (true, false, false, true) => "MSVCRT · DBGHELP",
                (false, true, false, true) => "KERNEL32 · DBGHELP",
                (true, true, false, true) => "KERNEL32 · MSVCRT · DBGHELP",
                (false, false, true, true) => "SHELL32 · DBGHELP",
                (false, true, true, true) => "KERNEL32 · SHELL32 · DBGHELP",
                (true, false, true, true) => "MSVCRT · SHELL32 · DBGHELP",
                (true, true, true, true) => "KERNEL32 · MSVCRT · SHELL32 · DBGHELP",
            },
            platform: self.platform,
            bits: (self.word * 8) as u8,
            size,
            mapped: self.total,
            regions: self.regions.len() + usize::from(self.tls.is_some()),
            imports: self.imports.iter().map(|(_, api)| api.name()).collect(),
        }
    }
    fn add(
        &mut self,
        base: u64,
        count: u64,
        data: &'a [u8],
        write: bool,
        execute: bool,
    ) -> Result<()> {
        if count > (MAX_IMAGE - self.total) as u64 || self.regions.len() >= 48 {
            return Err(Error::Limit);
        }
        let end = base.checked_add(count).ok_or(Invalid)?;
        if base < 4096
            || end > IMAGE_END
            || count == 0
            || data.len() as u64 > count
            || write && execute
            || self.regions.iter().any(|r| base < r.end() && r.base < end)
        {
            return Err(Invalid);
        }
        self.total += count as usize;
        self.regions.push(Segment {
            base,
            size: count as usize,
            data,
            write,
            execute,
        });
        Ok(())
    }

    // Hosted reference tests exercise the exact imported Linux image used
    // by the shell and UI fixtures. No reference CPU is built for firmware.
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub(crate) fn reference(program: &'a crate::native::Program<'_>) -> Result<Self> {
        if program.platform() != Platform::Linux {
            return Err(Error::Architecture);
        }
        let mut plan = Self::new(program.platform(), program.entry());
        for region in program.regions() {
            plan.add(
                region.address(),
                region.length(),
                region.data(),
                region.rights() & 2 != 0,
                region.rights() & 4 != 0,
            )?;
        }
        Ok(plan)
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    fn linux(bytes: &'a [u8]) -> Result<Self> {
        use object::{elf, read::elf::FileHeader};
        if bytes.len() < 64 {
            return Err(Bad);
        }
        if bytes[4] != 2 || bytes[5] != 1 || !matches!(bytes[7], 0 | 3) {
            return Err(Error::Architecture);
        }
        let header = elf::FileHeader64::<LE>::parse(bytes).map_err(|_| Bad)?;
        if header.e_machine.get(LE) != elf::EM_X86_64 {
            return Err(Error::Architecture);
        }
        if header.e_type.get(LE) == elf::ET_DYN {
            return Err(Error::Dynamic);
        }
        if header.e_type.get(LE) != elf::ET_EXEC
            || header.e_ehsize.get(LE) != 64
            || header.e_version.get(LE) != 1
            || !(1..=64).contains(&header.e_phnum.get(LE))
        {
            return Err(Bad);
        }
        let mut plan = Self::new(Platform::Linux, header.e_entry.get(LE));
        for segment in header.program_headers(LE, bytes).map_err(|_| Bad)? {
            let flags = segment.p_flags.get(LE);
            let executable = flags.contains(elf::PF_X);
            match segment.p_type.get(LE) {
                elf::PT_LOAD => {}
                elf::PT_GNU_STACK if executable => return Err(Invalid),
                elf::PT_NULL
                | elf::PT_PHDR
                | elf::PT_NOTE
                | elf::PT_GNU_STACK
                | elf::PT_GNU_EH_FRAME
                | elf::PT_GNU_RELRO
                | elf::PT_GNU_PROPERTY => continue,
                _ => return Err(Error::Dynamic),
            }
            let address = segment.p_vaddr.get(LE);
            let offset = segment.p_offset.get(LE);
            let align = segment.p_align.get(LE);
            let count = segment.p_filesz.get(LE);
            let end = offset.checked_add(count).ok_or(Bad)?;
            if !flags.contains(elf::PF_R)
                || align > 1 && (!align.is_power_of_two() || address % align != offset % align)
            {
                return Err(Invalid);
            }
            let data = bytes
                .get(
                    usize::try_from(offset).map_err(|_| Bad)?
                        ..usize::try_from(end).map_err(|_| Bad)?,
                )
                .ok_or(Bad)?;
            plan.add(
                address,
                segment.p_memsz.get(LE),
                data,
                flags.contains(elf::PF_W),
                executable,
            )?;
        }
        Ok(plan)
    }

    fn pe<H: ImageNtHeaders>(bytes: &'a [u8], pe: &PeFile<'a, H>) -> Result<Self> {
        let wide = pe.nt_headers().is_type_64();
        let word: u32 = if wide { 8 } else { 4 };
        let machine = if wide {
            pe::IMAGE_FILE_MACHINE_AMD64
        } else {
            pe::IMAGE_FILE_MACHINE_I386
        };
        let end = if wide {
            IMAGE_END
        } else {
            super::memory::IMAGE_END32
        };
        let header = pe.nt_headers().file_header();
        let flags = header.characteristics.get(LE);
        let opt = pe.nt_headers().optional_header();
        if header.machine.get(LE) != machine {
            return Err(Error::Architecture);
        }
        let gui = opt.subsystem() == pe::IMAGE_SUBSYSTEM_WINDOWS_GUI;
        if flags.contains(pe::IMAGE_FILE_DLL)
            || !flags.contains(pe::IMAGE_FILE_EXECUTABLE_IMAGE)
            || (!gui && opt.subsystem() != pe::IMAGE_SUBSYSTEM_WINDOWS_CUI)
            || [
                pe::IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT,
                pe::IMAGE_DIRECTORY_ENTRY_BOUND_IMPORT,
                pe::IMAGE_DIRECTORY_ENTRY_COM_DESCRIPTOR,
            ]
            .into_iter()
            .any(|id| pe.data_directory(id).is_some())
        {
            return Err(Error::Subsystem);
        }
        // Inspect both fields. A nonzero size and a zero RVA must not
        // silently turn an invalid TLS request into a non-TLS program.
        let tls = pe
            .data_directories()
            .iter()
            .nth(pe::IMAGE_DIRECTORY_ENTRY_TLS)
            .map(|d| d.address_range())
            .filter(|&pair| pair != (0, 0));
        if let Some((rva, len)) = tls {
            if !wide || gui {
                return Err(Error::Subsystem);
            }
            if rva == 0 || len != 40 {
                return Err(Invalid);
            }
        }
        let base = opt.image_base();
        let size = u64::from(opt.size_of_image());
        if !(1..=47).contains(&header.number_of_sections.get(LE)) || size > MAX_IMAGE as u64 {
            return Err(Error::Limit);
        }
        if base < 65536 || base % 65536 != 0 || base.checked_add(size).is_none_or(|v| v > end) {
            return Err(Invalid);
        }
        let headers = opt.size_of_headers() as usize;
        let align = opt.section_alignment();
        if headers == 0 || headers as u64 > size || !align.is_power_of_two() {
            return Err(Invalid);
        }
        let mut plan = Self::new(
            Platform::Windows,
            base + u64::from(opt.address_of_entry_point()),
        );
        plan.word = word as usize;
        plan.regions
            .try_reserve_exact(1 + usize::from(header.number_of_sections.get(LE)))
            .map_err(|_| Error::Limit)?;
        plan.add(
            base,
            headers as u64,
            bytes.get(..headers).ok_or(Bad)?,
            false,
            false,
        )?;
        for section in pe.section_table().iter() {
            let attr = section.characteristics.get(LE);
            let rva = section.virtual_address.get(LE);
            let length = u64::from(section.virtual_size.get(LE));
            let file_start = section.pointer_to_raw_data.get(LE) as usize;
            let file_size = section.size_of_raw_data.get(LE) as usize;
            if file_size > 0
                && (file_start < headers
                    || file_start
                        .checked_add(file_size)
                        .is_none_or(|v| v > bytes.len()))
            {
                return Err(Invalid);
            }
            if rva % align != 0
                || u64::from(rva) + length > size
                || !attr.contains(pe::IMAGE_SCN_MEM_READ)
            {
                return Err(Invalid);
            }
            let data = section.pe_data(bytes).map_err(|_| Bad)?;
            plan.add(
                base + u64::from(rva),
                length,
                data,
                attr.contains(pe::IMAGE_SCN_MEM_WRITE),
                attr.contains(pe::IMAGE_SCN_MEM_EXECUTE),
            )?;
        }

        // Import slots are virtual addresses in the target's data sections.
        // They only select predefined Rust operations. No DLL is looked up,
        // no instruction is patched and no target pointer is dereferenced.
        let table = pe.import_table().map_err(|_| Bad)?.ok_or(Error::Import)?;
        const MAX_MODULES: usize = 8;
        const OTHER_IMPORTS: usize = 32;
        // A Win64 console uses the same gate page as an ORBIMG command.
        // Preserve the existing PE32 and dialog limits.
        let max_imports = if wide && !gui {
            (crate::native::PAGE / crate::native::STRIDE) as usize
        } else {
            OTHER_IMPORTS
        };
        // The optional IAT size includes terminators and may be inaccurate.
        // Use it only as a bounded hint. Walk and verify every thunk below.
        if let Some(dir) = pe.data_directory(pe::IMAGE_DIRECTORY_ENTRY_IAT) {
            let (_, bytes) = dir.address_range();
            plan.imports
                .try_reserve_exact(((bytes / word) as usize).min(max_imports))
                .map_err(|_| Error::Limit)?;
        }
        let mut modules = table.descriptors().map_err(|_| Bad)?;
        // Slots of each module form a contiguous, word-aligned range.
        // Compare against earlier modules, not every previously read slot.
        let mut ranges = [(0, 0); MAX_MODULES];
        let mut count = 0;
        while let Some(desc) = modules.next().map_err(|_| Bad)? {
            count += 1;
            if count > MAX_MODULES {
                return Err(Error::Limit);
            }
            let dll = table.name(desc.name.get(LE)).map_err(|_| Bad)?;
            if !dll.eq_ignore_ascii_case(b"kernel32.dll")
                && !dll.eq_ignore_ascii_case(b"user32.dll")
                && !dll.eq_ignore_ascii_case(b"gdi32.dll")
                && !dll.eq_ignore_ascii_case(b"comctl32.dll")
                && !((wide || !gui) && dll.eq_ignore_ascii_case(b"shell32.dll"))
                && (gui
                    || !(dll.eq_ignore_ascii_case(b"msvcrt.dll")
                        || dll.eq_ignore_ascii_case(b"dbghelp.dll")))
            {
                return Err(Error::Import);
            }
            let first = desc.first_thunk.get(LE);
            let lookup = desc.original_first_thunk.get(LE);
            if first == 0 || first % word != 0 {
                return Err(Invalid);
            }
            let mut refs = table
                .thunks(if lookup == 0 { first } else { lookup })
                .map_err(|_| Bad)?;
            let start = base + u64::from(first);
            let mut slot = start;
            while let Some(raw) = refs.next::<H>().map_err(|_| Bad)? {
                if plan.imports.len() >= max_imports {
                    return Err(Error::Limit);
                }
                let Import::Name(_, name) = table.import::<H>(raw).map_err(|_| Bad)? else {
                    return Err(Error::Import);
                };
                let api = Api::parse(dll, name)?;
                if !plan.regions.iter().skip(1).any(|r| {
                    !r.execute
                        && slot >= r.base
                        && slot + u64::from(word) <= r.base + r.data.len() as u64
                }) || ranges[..count - 1]
                    .iter()
                    .any(|&(lo, hi)| lo <= slot && slot < hi)
                {
                    return Err(Invalid);
                }
                plan.imports.try_reserve(1).map_err(|_| Error::Limit)?;
                plan.imports.push((slot, api));
                slot += u64::from(word);
            }
            ranges[count - 1] = (start, slot);
        }
        if plan.imports.len() > OTHER_IMPORTS && plan.dialog() {
            return Err(Error::Limit);
        }
        if plan
            .imports
            .iter()
            .any(|(_, api)| matches!(api, Api::Window(_)))
        {
            if !gui
                || plan.dialog()
                || !plan.imports.iter().any(|(_, api)| {
                    matches!(api, Api::Window(crate::wizard::Call::DialogBoxParamW))
                })
            {
                return Err(Error::Subsystem);
            }
            let (rva, bytes) = pe
                .data_directory(pe::IMAGE_DIRECTORY_ENTRY_RESOURCE)
                .ok_or(Bad)?
                .address_range();
            let start = base.checked_add(u64::from(rva)).ok_or(Invalid)?;
            let end = start.checked_add(u64::from(bytes)).ok_or(Invalid)?;
            if !plan.regions.iter().skip(1).any(|region| {
                !region.execute
                    && !region.write
                    && start >= region.base
                    && end <= region.base + region.data.len() as u64
            }) {
                return Err(Invalid);
            }
            plan.pages = crate::wizard::templates(pe)?;
        }
        if gui && !plan.dialog() {
            return Err(Error::Subsystem);
        }
        if plan.dialog() {
            // Only the original Win64 command may be split for a plain
            // message window. Resource-backed dialogs keep their own profile.
            let has = |kind| plan.imports.iter().any(|(_, api)| *api == kind);
            if !has(Api::ExitProcess)
                || has(Api::ArgvW)
                    && (!wide || !plan.pages.is_empty() || !has(Api::GetCommandLineW))
                || plan
                    .imports
                    .iter()
                    .any(|(_, api)| matches!(api, Api::Runtime(_) | Api::UnDecorateSymbolName))
            {
                return Err(Error::Subsystem);
            }
        }
        if plan.imports.is_empty() {
            return Err(Error::Import);
        }
        if let Some((directory, _)) = tls {
            if plan.dialog() {
                return Err(Error::Subsystem);
            }
            let layout = crate::native::static_tls::from_pe(&plan, base, directory)?;
            if layout.size() > MAX_IMAGE - plan.total {
                return Err(Error::Limit);
            }
            plan.total += layout.size();
            plan.tls = Some(layout);
        }
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{WinCall, image};

    // Grow only the data section of this fixture. The duplicate symbol names
    // occupy distinct IAT cells. This image is parsed, never executed.
    fn win64_imports(count: usize) -> Vec<u8> {
        let mut bytes = include_bytes!("../tests/examples/hello.exe").to_vec();
        let section = bytes.windows(8).position(|s| s == b".rdata\0\0").unwrap();
        assert_eq!(&bytes[0x69a..0x6a6], b"ExitProcess\0");
        bytes.resize(0x1000, 0);
        for offset in [8, 16] {
            bytes[section + offset..section + offset + 4].copy_from_slice(&0xa00u32.to_le_bytes());
        }
        // An omitted lookup table uses the IAT itself, starting at RVA 0x2100.
        bytes[0x630..0x634].fill(0);
        bytes[0x640..0x644].copy_from_slice(&0x2100u32.to_le_bytes());
        for slot in bytes[0x700..0x700 + count * 8].chunks_exact_mut(8) {
            slot.copy_from_slice(&0x2098u64.to_le_bytes());
        }
        let nt = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
        let iat = nt + 24 + 112 + 12 * 8;
        bytes[iat..iat + 4].copy_from_slice(&0x2100u32.to_le_bytes());
        bytes[iat + 4..iat + 8].copy_from_slice(&(8 * (count as u32 + 1)).to_le_bytes());
        bytes
    }

    #[test]
    fn win64_console_and_orbimg_share_one_page_of_imports() {
        use crate::native::{GATES, PAGE, Program, STRIDE};
        let limit = (PAGE / STRIDE) as usize;
        for count in [32, 33, limit] {
            let bytes = win64_imports(count);
            let pe = Program::parse(&bytes).unwrap();
            let encoded = image::import(&bytes).unwrap();
            let other = Program::parse(&encoded).unwrap();
            assert_eq!(pe.imports(), other.imports());
            assert_eq!(pe.imports().len(), count);
            assert!(pe.imports().iter().all(|&c| c == WinCall::Exit));
            assert_eq!(pe.gates(), other.gates());
            assert_eq!(pe.gates().len(), count * STRIDE as usize);
            let last = count as u64 - 1;
            assert_eq!(pe.gate_return(last), Some(GATES + last * STRIDE + 10));
            assert_eq!(pe.gate_return(last + 1), None);
        }
        assert!(matches!(
            Plan::read(&win64_imports(limit + 1)),
            Err(Error::Limit)
        ));

        let mut original = win64_imports(33);
        let nt = u32::from_le_bytes(original[60..64].try_into().unwrap()) as usize;
        let iat = nt + 24 + 112 + 12 * 8;
        original[iat..iat + 8].fill(0);
        assert_eq!(Program::parse(&original).unwrap().imports().len(), 33);
        // A graphical image keeps its original capacity.
        original[nt + 24 + 68..nt + 24 + 70].copy_from_slice(&2u16.to_le_bytes());
        assert!(matches!(Plan::read(&original), Err(Error::Limit)));
    }

    #[test]
    fn win64_uses_disjoint_iat_ranges_across_modules() {
        let mut bytes = win64_imports(33);
        let nt = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
        let import = nt + 24 + 112 + 8;
        bytes[import + 4..import + 8].copy_from_slice(&60u32.to_le_bytes());
        bytes.copy_within(0x630..0x644, 0x644);
        bytes[0x658..0x66c].fill(0);
        bytes[0x644..0x648].copy_from_slice(&0x20d0u32.to_le_bytes());
        bytes[0x6d0..0x6d8].copy_from_slice(&0x2098u64.to_le_bytes());
        // A separate table may sit below or above the first one.
        for first in [0x20e0u32, 0x2220] {
            bytes[0x654..0x658].copy_from_slice(&first.to_le_bytes());
            assert_eq!(Plan::read(&bytes).unwrap().imports.len(), 34);
        }
        for first in [0x2100u32, 0x2180, 0x2200] {
            bytes[0x654..0x658].copy_from_slice(&first.to_le_bytes());
            assert!(matches!(Plan::read(&bytes), Err(Error::Layout)));
        }
    }

    #[test]
    fn win64_message_accepts_the_original_shell_arguments_only() {
        // Parser fixture. Reuse the greeting space of window.rs for
        // three import descriptors and a separate SHELL32 thunk.
        let mut bytes = include_bytes!("../tests/examples/window.exe").to_vec();
        let nt = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
        let import = nt + 24 + 112 + 8;
        assert_eq!(&bytes[import..import + 4], &0x209cu32.to_le_bytes());
        bytes[import..import + 4].copy_from_slice(&0x2000u32.to_le_bytes());
        bytes[import + 4..import + 8].copy_from_slice(&80u32.to_le_bytes());
        let data = &mut bytes[0x600..];
        data[..0x80].fill(0);
        data.copy_within(0x9c..0xc4, 0);
        data[52..56].copy_from_slice(&0x2050u32.to_le_bytes());
        data[56..60].copy_from_slice(&0x2060u32.to_le_bytes());
        data[0x50..0x5c].copy_from_slice(b"SHELL32.dll\0");
        data[0x60..0x68].copy_from_slice(&0x20b0u64.to_le_bytes());
        let split = b"\0\0CommandLineToArgvW\0";
        data[0xb0..0xb0 + split.len()].copy_from_slice(split);
        assert!(matches!(Plan::read(&bytes), Err(Error::Subsystem)));
        let data = &mut bytes[0x600..];
        let command = b"\0\0GetCommandLineW\0";
        data[0x9c..0x9c + command.len()].copy_from_slice(command);
        for at in [0xe0, 0x110] {
            data[at..at + 8].copy_from_slice(&0x209cu64.to_le_bytes());
        }
        let task = crate::Task::new("reader.exe", bytes.clone(), &[]).unwrap();
        let info = task.inspect().unwrap();
        assert_eq!(info.interface, "KERNEL32 · SHELL32 · USER32");
        assert!(info.requires_window() && !info.accepts_window_document());
        assert!(info.imports.contains(&"CommandLineToArgvW"));
        assert_eq!(task.clone().run(), Err(Error::WindowRequired));
        let bound = task.with_window().unwrap();
        let native = bound.native_window().unwrap().unwrap();
        assert!(native.imports().contains(&WinCall::Argv));
        assert!(native.imports().contains(&WinCall::Message));
        assert!(matches!(image::import(&bytes), Err(Error::WindowRequired)));
        bytes[0x6b2..0x6c0].copy_from_slice(b"ShellExecuteW\0");
        assert!(matches!(Plan::read(&bytes), Err(Error::Import)));
    }

    #[test]
    fn dbghelp_is_console_only_and_survives_orbimg_conversion() {
        // Reuse the two descriptors of our window fixture. Its .rdata starts
        // at RVA 0x2000 and contains a spare text area before the import table.
        // Replace the second module and its sole name. Never execute this data.
        let mut bytes = include_bytes!("../tests/examples/window.exe").to_vec();
        let data = &mut bytes[0x600..];
        assert_eq!(&data[0x17d..0x188], b"USER32.dll\0");
        assert_eq!(&data[0x164..0x170], b"MessageBoxW\0");
        let symbol = b"\0\0UnDecorateSymbolName\0";
        data[..12].copy_from_slice(b"DBGHELP.dll\0");
        data[16..16 + symbol.len()].copy_from_slice(symbol);
        data[0xbc..0xc0].copy_from_slice(&0x2000u32.to_le_bytes());
        for at in [0xf8, 0x128] {
            data[at..at + 8].copy_from_slice(&0x2010u64.to_le_bytes());
        }
        assert!(matches!(Plan::read(&bytes), Err(Error::Import)));
        let nt = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
        bytes[nt + 24 + 68..nt + 24 + 70].copy_from_slice(&3u16.to_le_bytes());
        let plan = Plan::read(&bytes).unwrap();
        assert_eq!(plan.info(bytes.len()).interface, "KERNEL32 · DBGHELP");
        let imported = image::import(&bytes).unwrap();
        let program = image::read(&imported).unwrap();
        assert_eq!(program.imports().last(), Some(&WinCall::Undecorate));
        bytes[0x600 + 18] = b'u';
        assert!(matches!(image::import(&bytes), Err(Error::Import)));
    }
}
