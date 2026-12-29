//! Desktop image mappings. The application owns its dynamic linking,
//! relocations, TLS and constructors. Source imports are a build operation.
pub mod command;
mod desktop;
#[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
mod direct;
mod library;
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub use library::import_library;
pub use library::validate_library;
#[cfg(all(feature = "source-desktop-index", not(any(feature = "tools", target_os = "orbita"))))]
pub(crate) use library::immutable_directory;
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub use desktop::import_member;
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::memory::{Memory, PAGE, down, up};
use crate::store::Bytes;

#[derive(Clone, Copy, Debug)]
struct Segment {
    address: u64,
    offset: usize,
    file: usize,
    memory: u64,
    flags: u32,
}

impl Segment {
    fn protection(self) -> u32 {
        (self.flags & 2) | ((self.flags & 1) << 2) | ((self.flags & 4) >> 2)
    }

    // Header validation rejects overlapping PT_LOAD bytes. A complete
    // aligned file page therefore cannot include part of another segment.
    fn immutable_len(self) -> Option<u64> {
        let len = down(self.file as u64);
        (matches!(self.flags, 4 | 5)
            && self.address % PAGE == 0
            && self.offset % PAGE as usize == 0
            && self.memory == self.file as u64
            && len != 0)
            .then_some(len)
    }
}

#[derive(Clone, Debug)]
/// Validated load ranges and startup state for an x86-64 executable.
pub struct Image {
    fixed: Option<u64>,
    segments: Vec<Segment>,
    /// Absolute path of the requested dynamic loader, when present.
    pub interpreter: Option<String>,
    entry: u64,
    phdr: u64,
    phnum: u16,
    alignment: u64,
    end: u64,
}

/// Addresses published to the program and its interpreter.
pub struct Loaded {
    /// Relocation bias. Fixed images have a zero bias.
    pub base: u64,
    /// First instruction in the program.
    pub entry: u64,
    /// End of the program mapping, rounded up to a page boundary.
    pub end: u64,
    /// Mapped program header table used to build AT_PHDR.
    pub phdr: u64,
    /// Number of program headers published in AT_PHNUM.
    pub phnum: u64,
}

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
fn field<const N: usize>(bytes: &[u8], offset: usize) -> Result<[u8; N], &'static str> {
    bytes
        .get(offset..)
        .and_then(|s| s.get(..N))
        .ok_or("short ELF header")
        .map(|b| b.try_into().unwrap())
}

impl Image {
    // Call only after resolving the current file. This borrows a decoded
    // plan, not permission to execute. A COW edit, replacement or untyped
    // file still goes through the ordinary image reader.
    pub(crate) fn from_file(file: &Bytes) -> Result<alloc::borrow::Cow<'_, Self>, &'static str> {
        #[cfg(not(feature = "tools"))]
        if let Some(plan) = file.plan() {
            #[cfg(test)]
            command::passes::count(|n| n.borrowed += 1);
            return Ok(alloc::borrow::Cow::Borrowed(plan));
        }
        Self::parse(file).map(alloc::borrow::Cow::Owned)
    }

    /// Check the entry, segment bounds, alignment and interpreter name before allocating.
    pub fn parse(file: &[u8]) -> Result<Self, &'static str> {
        #[cfg(not(any(target_os = "uefi", target_os = "none")))]
        if !file.starts_with(b"ORBIMG") {
            return Self::source(file);
        }
        desktop::read(file)
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    fn source(file: &[u8]) -> Result<Self, &'static str> {
        let hdr = file.get(..64).ok_or("missing ELF header")?;
        if &hdr[..7] != b"\x7fELF\x02\x01\x01"
            || u16::from_le_bytes(field(hdr, 18)?) != 62
            || u32::from_le_bytes(field(hdr, 20)?) != 1
        {
            return Err("expected little endian x86_64 ELF");
        }
        let is_fixed = match u16::from_le_bytes(field(hdr, 16)?) {
            3 => false,
            2 => true,
            _ => return Err("expected an ET_DYN or ET_EXEC application"),
        };
        let entry = u64::from_le_bytes(field(hdr, 24)?);
        let offset = u64::from_le_bytes(field(hdr, 32)?);
        let count = u16::from_le_bytes(field(hdr, 56)?);
        if count == 0
            || count > 512
            || u16::from_le_bytes(field(hdr, 52)?) != 64
            || u16::from_le_bytes(field(hdr, 54)?) != 56
        {
            return Err("invalid program header table");
        }
        let table = file
            .get(offset as usize..)
            .and_then(|s| s.get(..56 * count as usize))
            .ok_or("truncated program headers")?;
        let mut segments = Vec::new();
        let mut interpreter = None;
        let mut end = 0;
        let mut phdr = None;
        let mut alignment = PAGE;
        let mut executable = false;
        for ph in table.chunks_exact(56) {
            let kind = u32::from_le_bytes(field(ph, 0)?);
            if !matches!(kind, 1 | 3) {
                continue;
            }
            let flags = u32::from_le_bytes(field(ph, 4)?);
            let off = u64::from_le_bytes(field(ph, 8)?);
            let addr = u64::from_le_bytes(field(ph, 16)?);
            let size = u64::from_le_bytes(field(ph, 32)?);
            let mem = u64::from_le_bytes(field(ph, 40)?);
            let align = u64::from_le_bytes(field(ph, 48)?);
            let slice = file
                .get(off as usize..)
                .and_then(|s| s.get(..size as usize))
                .ok_or("truncated segment")?;
            if kind == 3 {
                if interpreter.is_some() || !(2..=4096).contains(&size) || slice[0] != b'/' {
                    return Err("invalid interpreter");
                }
                interpreter = Some(
                    core::ffi::CStr::from_bytes_with_nul(slice)
                        .ok()
                        .and_then(|v| v.to_str().ok())
                        .ok_or("bad interpreter path")?
                        .to_string(),
                );
                continue;
            }
            let last = addr
                .checked_add(mem)
                .filter(|n| *n <= 0x8000_0000)
                .ok_or("oversized image")?;
            if size > mem
                || (align > 1
                    && (!align.is_power_of_two() || align > 2 << 20 || addr % align != off % align))
                || addr % PAGE != off % PAGE
            {
                return Err("invalid PT_LOAD");
            }
            if mem == 0 {
                continue;
            }
            if segments
                .iter()
                .any(|s: &Segment| s.address < last && addr < s.address + s.memory)
            {
                return Err("overlapping PT_LOAD");
            }
            if off <= offset && offset + table.len() as u64 <= off + size {
                phdr = Some(addr + (offset - off))
            }
            executable |= flags & 1 != 0 && addr <= entry && entry < addr + size;
            end = end.max(last);
            alignment = alignment.max(align);
            segments.push(Segment {
                address: addr,
                offset: off as usize,
                file: size as usize,
                memory: mem,
                flags,
            });
        }
        if !executable {
            return Err("entry outside executable bytes");
        }
        let fixed = if is_fixed {
            let base = down(segments.iter().map(|s| s.address).min().unwrap());
            if base < crate::context::FIXED_BASE || end > crate::context::FIXED_END {
                return Err("image outside the fixed address window");
            }
            Some(base)
        } else {
            None
        };
        Ok(Self {
            fixed,
            segments,
            interpreter,
            entry,
            phdr: phdr.ok_or("program headers not mapped")?,
            phnum: count,
            alignment,
            end: up(end).unwrap(),
        })
    }
    // This experiment admits only the first, aligned RX region of a PIE.
    // Exclude the header, the full AT_PHDR table and the initial PC.
    #[cfg(all(any(feature = "pinned-rx", feature = "demand-primary"),
        feature = "desktop-profile", not(feature = "tools")))]
    pub(crate) fn primary_text(&self) -> Option<(core::ops::Range<usize>, usize)> {
        let first = self.segments.first()?;
        let len = first.immutable_len()?;
        let headers = up(self.phdr.checked_add(u64::from(self.phnum) * 56)?)?;
        if self.fixed.is_some()
            || first.address != 0
            || first.offset != 0
            || first.protection() != 5
            || headers >= len
            || self.entry >= len
        {
            return None;
        }
        Some((headers as usize..len as usize, down(self.entry) as usize))
    }

    /// Populate a fresh mapping from the same bytes supplied to [Self::parse].
    pub fn load(&self, file: &[u8], vm: &mut Memory) -> Result<Loaded, &'static str> {
        #[cfg(all(not(feature = "tools"), not(target_os = "orbita")))]
        if self.fixed.is_none() && vm.slot() == 0 && file.starts_with(&desktop::MAGIC) {
            return self.load_private(file, vm);
        }
        let base = if let Some(start) = self.fixed {
            vm.map(start, self.end - start, 3)
                .map_err(|_| "fixed window unavailable or occupied")?;
            0
        } else {
            vm.allocate(self.end, self.alignment, 3)
                .map_err(|_| "no memory for executable")?
        };
        self.populate(file, vm, base, &[])
    }

    /// Load the primary program, optionally reusing immutable pages of
    /// the same file in stopped siblings. Return the actual reused bytes.
    pub fn load_program<'p>(
        &self,
        file: &Bytes,
        vm: &mut Memory,
        parked: impl Iterator<Item = &'p Memory> + Clone,
    ) -> Result<(Loaded, u64), &'static str> {
        if self.fixed.is_some() {
            return self.load(file, vm).map(|image| (image, 0));
        }
        let mut imports = Vec::new();
        for (i, p) in self.segments.iter().enumerate() {
            let Some(len) = p.immutable_len() else {
                continue;
            };
            let source = parked.clone().find_map(|peer| {
                peer.program_source(file, p.address, len, p.protection())
                    .map(|from| (peer, from))
            });
            if let Some((peer, from)) = source {
                imports.push((i, peer, from, len));
            }
        }
        let (image, reused) = if imports.is_empty() {
            (self.load(file, vm)?, 0)
        } else {
            // The full virtual span is reserved, but only writable regions,
            // partial file pages, gaps and BSS need permanent new backing.
            imports.sort_unstable_by_key(|&(i, _, _, _)| self.segments[i].address);
            let base = vm
                .allocate(self.end, self.alignment, 0)
                .map_err(|_| "no address range for executable")?;
            let mut skip = vec![0; self.segments.len()];
            let import = (|| -> crate::memory::Result<()> {
                let mut cursor = 0;
                for (i, peer, from, len) in imports {
                    let p = self.segments[i];
                    if cursor < p.address {
                        vm.protect(base + cursor, p.address - cursor, 3)?;
                    }
                    vm.import_program(peer, from, base + p.address, len, p.protection())?;
                    skip[i] = len;
                    cursor = p.address + len;
                }
                if cursor < self.end {
                    vm.protect(base + cursor, self.end - cursor, 3)?;
                }
                Ok(())
            })();
            if import.is_ok() {
                (self.populate(file, vm, base, &skip)?, skip.iter().sum())
            } else {
                // Never execute a partially imported image. A private retry
                // also works if the kernel cannot allocate alias metadata.
                vm.release(base, self.end)
                    .map_err(|_| "image rollback failed")?;
                (self.load(file, vm)?, 0)
            }
        };
        for p in &self.segments {
            if let Some(len) = p.immutable_len() {
                vm.freeze_program(file, image.base, p.address, len, p.protection());
            }
        }
        Ok((image, reused))
    }

    fn populate(
        &self,
        file: &[u8],
        vm: &mut Memory,
        base: u64,
        imported: &[u64],
    ) -> Result<Loaded, &'static str> {
        for (i, p) in self.segments.iter().enumerate() {
            let skip = imported.get(i).copied().unwrap_or(0);
            let offset = p.address - down(p.address);
            let bytes = file
                .get(p.offset - offset as usize + skip as usize..p.offset + p.file)
                .ok_or("segment changed")?;
            vm.write(base + down(p.address) + skip, bytes)
                .map_err(|_| "segment copy failed")?;
        }
        for p in &self.segments {
            let prot = p.protection();
            let start = down(p.address);
            vm.protect(
                base + start,
                up(p.address + p.memory).unwrap() - start,
                prot,
            )
            .map_err(|_| "memory protection failed")?;
        }
        Ok(self.addresses(base))
    }

    fn addresses(&self, base: u64) -> Loaded {
        Loaded {
            base,
            entry: base + self.entry,
            end: base + self.end,
            phdr: base + self.phdr,
            phnum: self.phnum as u64,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(crate) fn sample() -> Vec<u8> {
        let mut bytes = vec![0u8; 512];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (i, v) in [
            (16, 3u16),
            (18, 62),
            (20, 1),
            (24, 128),
            (32, 64),
            (52, 64),
            (54, 56),
            (56, 1),
            (64, 1),
            (68, 5),
            (96, 512),
            (104, 8192),
            (112, 4096),
        ] {
            bytes[i..i + 2].copy_from_slice(&v.to_le_bytes());
        }
        bytes[128] = 0xcc;
        bytes
    }
    #[test]
    fn verifies_exec_entry_maps_file_and_zero_bss_then_protects_text() {
        let bytes = sample();
        let img = Image::parse(&bytes).unwrap();
        let mut vm = Memory::default();
        let loaded = img.load(&bytes, &mut vm).unwrap();
        assert_eq!(loaded.entry, loaded.base + 128);
        assert_eq!(loaded.phdr, loaded.base + 64);
        assert_eq!(vm.read(loaded.entry, 1), Ok(vec![0xcc]));
        assert_eq!(vm.word(loaded.base + 8184), Ok(0));
        assert!(vm.write(loaded.base + 128, b"x").is_err());
        assert!(vm.read(loaded.end, 1).is_err());
    }
    #[test]
    fn rejects_truncated_headers_wrong_abi_non_file_entry_and_wraparound() {
        let bytes = sample();
        for n in 0..bytes.len() {
            assert!(Image::parse(&bytes[..n]).is_err())
        }
        for (i, v) in [
            (4, 1u8),
            (16, 2),
            (18, 0),
            (32, 255),
            (68, 2),
            (25, 2),
            (73, 1),
            (104, 1),
            (105, 0),
        ] {
            let mut b = sample();
            if i == 104 {
                b[105] = 0;
            }
            b[i] = v;
            assert!(Image::parse(&b).is_err(), "offset {i}");
        }
        let mut b = sample();
        b[80..88].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(Image::parse(&b).is_err());
    }
}
