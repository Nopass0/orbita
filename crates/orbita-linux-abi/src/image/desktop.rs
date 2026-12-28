//! Orbita desktop images for x86-64 programs and command linkers. The payload
//! retains its original page offsets and Linux auxiliary-table data. Mapping
//! is described by Orbita records outside the mapped bytes. The kernel never
//! infers placement or permissions from the application's runtime data.
use super::{Image, PAGE, Segment, down, up};
use crate::context::{FIXED_BASE, FIXED_END};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;

pub(super) const MAGIC: [u8; 8] = *b"ORBIMG\x03\x01";
const HEADER: usize = 64;
const REGION: usize = 20;
const LIMIT: u64 = 0x8000_0000;
const BAD: &str = "invalid Orbita desktop image";
const REGION_ERROR: &str = "invalid Orbita desktop region";

fn word(row: &[u8], at: usize) -> u64 {
    u32::from_le_bytes(row[at..at + 4].try_into().unwrap()).into()
}

fn loader(bytes: &[u8]) -> Result<Option<String>, &'static str> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let path = core::str::from_utf8(bytes).map_err(|_| BAD)?;
    if bytes.len() > 4095
        || !path.starts_with('/')
        || path.contains('\0')
        || path[1..].split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return Err("invalid desktop loader name");
    }
    Ok(Some(path.into()))
}

pub(super) fn read(file: &[u8]) -> Result<Image, &'static str> {
    #[cfg(all(test, not(feature = "tools")))]
    super::command::passes::count(|n| n.v3 += 1);
    read_directory(file.get(..HEADER).ok_or(BAD)?, file.len(), |range| {
        file.get(range).ok_or(BAD)
    })
}

#[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
impl<R: crate::profile::TelegramSectors> crate::profile::pages::Window<R> {
    /// Read the checked plan of one archive member without mapping it.
    pub(crate) fn read_program(
        &mut self,
        file: core::ops::Range<usize>,
    ) -> Result<Image, &'static str> {
        if file.len() < HEADER || file.end > self.body_len() {
            return Err(BAD);
        }
        let mut header = [0; HEADER];
        header.copy_from_slice(&self.span(file.start..file.start + HEADER)?);
        read_directory(&header, file.len(), |r| {
            self.span(file.start + r.start..file.start + r.end)
        })
    }
}

#[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
impl Image {
    pub(crate) fn text_entry(&self) -> Option<(u64, core::ops::Range<usize>)> {
        let at = down(self.entry);
        Some((self.entry, self.text_range(at..at + PAGE)?))
    }

    // Only whole file-backed RX pages of one PIE region qualify. Do not
    // round outwards into a prefix, a zero tail, a gap or another region.
    pub(crate) fn text_range(
        &self,
        pages: core::ops::Range<u64>,
    ) -> Option<core::ops::Range<usize>> {
        if self.fixed.is_some()
            || pages.start >= pages.end
            || !pages.start.is_multiple_of(PAGE)
            || !pages.end.is_multiple_of(PAGE)
        {
            return None;
        }
        let i = self
            .segments
            .partition_point(|s| s.address + s.memory <= pages.start);
        let s = self.segments.get(i)?;
        if s.protection() != 5 || pages.start < s.address || pages.end > s.address + s.file as u64 {
            return None;
        }
        // read_directory already bounded the entire segment by the member.
        let from = s.offset + (pages.start - s.address) as usize;
        Some(from..from + (pages.end - pages.start) as usize)
    }
}

// Only the header, region plan and interpreter name are metadata. The
// contiguous reader and the sector window share every check.
fn read_directory<D: AsRef<[u8]>>(
    h: &[u8],
    size: usize,
    read: impl FnOnce(core::ops::Range<usize>) -> Result<D, &'static str>,
) -> Result<Image, &'static str> {
    if h.len() != HEADER {
        return Err(BAD);
    }
    if h[..8] != MAGIC || h[44..].iter().any(|b| *b != 0) || word(h, 36) != size as u64 {
        return Err(BAD);
    }
    let entry = word(h, 8);
    let alignment = word(h, 12);
    let phdr = word(h, 16);
    let phnum = word(h, 20);
    let count = word(h, 24) as usize;
    let path = word(h, 28) as usize;
    let plan = word(h, 32) as usize;
    // Older v3 images always carry zero here. A fixed primary command
    // stores absolute guest addresses throughout the plan. It can never
    // supply a linker or a fixed dependency of its own.
    let base = word(h, 40);
    let limit = if base == 0 { LIMIT } else { FIXED_END };
    if (base != 0 && (!(FIXED_BASE..FIXED_END).contains(&base) || !base.is_multiple_of(PAGE)))
        || !(1..=512).contains(&count)
        || !(1..=512).contains(&phnum)
        || !(PAGE..=2 << 20).contains(&alignment)
        || !alignment.is_power_of_two()
        || phdr < base + HEADER as u64
        || entry < base + HEADER as u64
        || path > 4095
        || plan < HEADER
        || !plan.is_multiple_of(8)
        || size as u64 > LIMIT
    {
        return Err(BAD);
    }
    let bytes = count * REGION + path;
    let end = plan.checked_add(bytes).filter(|&n| n <= size).ok_or(BAD)?;
    let directory = read(plan..end)?;
    if directory.as_ref().len() != bytes {
        return Err(BAD);
    }
    let (table, name) = directory.as_ref().split_at(count * REGION);
    let interpreter = loader(name)?;
    if base != 0 && interpreter.as_deref() != Some(super::command::INTERPRETER) {
        return Err("fixed address requires a primary glibc command");
    }
    let mut segments: Vec<Segment> = Vec::with_capacity(count);
    let (mut last, mut file_end) = (0, 0);
    let (mut code, mut startup) = (false, false);
    for row in table.chunks_exact(REGION) {
        let address = word(row, 0);
        let offset = word(row, 4);
        let data = word(row, 8);
        let memory = word(row, 12);
        let prot = word(row, 16) as u32;
        // Inputs are u32, sums below are u64. Reject page overlap too,
        // otherwise the last loader operation could change an older range.
        if address + memory > limit
            || offset + data > plan as u64
            || memory == 0
            || data > memory
            || address % PAGE != offset % PAGE
            || !matches!(prot, 1 | 3 | 5)
            || down(address) < last
            || segments.is_empty() && (address != base || offset != 0 || data < HEADER as u64)
        {
            return Err(REGION_ERROR);
        }
        code |= prot == 5 && address <= entry && entry < address + data;
        startup |= address <= phdr && phdr + 56 * phnum <= address + data;
        file_end = file_end.max(offset + data);
        last = up(address + memory).ok_or(REGION_ERROR)?;
        segments.push(Segment {
            address,
            offset: offset as usize,
            file: data as usize,
            memory,
            flags: (prot & 2) | ((prot & 1) << 2) | ((prot & 4) >> 2),
        });
    }
    if !code || !startup || file_end.next_multiple_of(8) != plan as u64 {
        return Err(BAD);
    }
    Ok(Image {
        fixed: (base != 0).then_some(base),
        segments,
        interpreter,
        entry,
        phdr,
        phnum: phnum as u16,
        alignment,
        end: last,
    })
}

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
fn push(out: &mut Vec<u8>, value: u64) -> Result<(), &'static str> {
    out.extend_from_slice(&u32::try_from(value).map_err(|_| BAD)?.to_le_bytes());
    Ok(())
}

/// Import a pinned PIE in place into an existing tar member. Unmapped
/// section and symbol data become space for the mapping plan. Keeping the
/// extent avoids a second copy of the complete desktop volume. On error
/// discard the destination. Source packages are never modified.
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub fn import_member(file: &mut [u8]) -> Result<(), &'static str> {
    convert(file, false)
}

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub(super) fn convert(file: &mut [u8], command: bool) -> Result<(), &'static str> {
    let mut image = Image::source(file)?;
    if (!command && image.fixed.is_some()) || file.len() as u64 > LIMIT {
        return Err("expected a desktop PIE");
    }
    image.segments.sort_unstable_by_key(|s| s.address);
    let end = image
        .segments
        .iter()
        .map(|s| s.offset + s.file)
        .max()
        .ok_or(BAD)?;
    let plan = end.next_multiple_of(8);
    let path = image.interpreter.as_deref().unwrap_or("").as_bytes();
    let mut table = Vec::with_capacity(image.segments.len() * REGION + path.len());
    for r in &image.segments {
        if r.flags > 7 {
            return Err(REGION_ERROR);
        }
        for word in [
            r.address,
            r.offset as u64,
            r.file as u64,
            r.memory,
            r.protection() as u64,
        ] {
            push(&mut table, word)?;
        }
    }
    table.extend_from_slice(path);
    if end < HEADER || plan + table.len() > file.len() {
        return Err("desktop member has no room for its mapping plan");
    }
    let mut header = Vec::from(MAGIC);
    for word in [
        image.entry,
        image.alignment,
        image.phdr,
        u64::from(image.phnum),
        image.segments.len() as u64,
        path.len() as u64,
        plan as u64,
        file.len() as u64,
        image.fixed.unwrap_or(0),
    ] {
        push(&mut header, word)?;
    }
    header.resize(HEADER, 0);
    file[..HEADER].copy_from_slice(&header);
    file[end..].fill(0);
    file[plan..plan + table.len()].copy_from_slice(&table);
    let converted = read(file)?;
    if (image.fixed, image.entry, image.end, &image.interpreter)
        != (
            converted.fixed,
            converted.entry,
            converted.end,
            &converted.interpreter,
        )
    {
        return Err(BAD);
    }
    Ok(())
}

#[cfg(all(test, feature = "desktop-profile", not(feature = "tools"), not(target_os = "orbita")))]
mod page_probe;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::Memory;

    fn sample() -> Vec<u8> {
        let mut bytes = super::super::tests::sample();
        bytes.resize(640, 0x33);
        bytes
    }

    fn set(file: &mut [u8], at: usize, n: u32) {
        file[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }

    #[test]
    fn in_place_conversion_removes_source_header_and_unmapped_section_bytes() {
        let mut bytes = sample();
        let startup = bytes[64..512].to_vec();
        import_member(&mut bytes).unwrap();
        assert_eq!(&bytes[..8], &MAGIC);
        assert!(bytes[532..].iter().all(|b| *b == 0));
        assert_eq!(bytes[64..512], startup);
        assert!(Image::source(&bytes).is_err());
        let img = Image::parse(&bytes).unwrap();
        let mut memory = Memory::default();
        let loaded = img.load(&bytes, &mut memory).unwrap();
        assert_eq!(loaded.phdr, loaded.base + 64);
        assert_eq!(memory.read(loaded.entry, 1).unwrap(), [0xcc]);
        assert_eq!(memory.word(loaded.base + 8184), Ok(0));
        assert!(memory.write(loaded.entry, &[1]).is_err());
        assert_eq!(memory.read(loaded.base, 8).unwrap(), MAGIC);
        // A ported link editor reads the native header unchanged.
        assert_eq!(memory.read(loaded.base, 64).unwrap(), bytes[..64]);
        // The serialized plan remains unchanged for subsequent launches.
        assert_eq!(word(&bytes, 32), 512);
    }

    #[test]
    fn descriptor_lengths_addresses_permissions_and_entry_are_validated_afresh() {
        let mut file = sample();
        import_member(&mut file).unwrap();
        for n in 0..file.len() {
            assert!(read(&file[..n]).is_err());
        }
        for (at, val) in [
            (0, 0),
            (8, 63),
            (8, 512),
            (12, 513),
            (16, 500),
            (20, 513),
            (24, 0),
            (28, 1),
            (32, 520),
            (36, 0),
            (40, 1),
            (512, 4096),
            (516, 1),
            (520, 513),
            (524, 0),
            (524, u32::MAX),
            (528, 7),
            (528, 1),
        ] {
            let mut bad = file.clone();
            set(&mut bad, at, val);
            assert!(read(&bad).is_err(), "offset={at} value={val}");
        }
        assert!(import_member(&mut sample()[..512]).is_err());
    }

    #[test]
    fn loader_path_is_independent_of_application_bytes_and_cannot_escape() {
        let mut file = sample();
        set(&mut file, 24, 256);
        file[56] = 2;
        file[120..176].fill(0);
        set(&mut file, 120, 3);
        set(&mut file, 128, 200);
        set(&mut file, 152, 8);
        file[200..208].copy_from_slice(b"/lib/ld\0");
        import_member(&mut file).unwrap();
        file[200..208].fill(0);
        assert_eq!(read(&file).unwrap().interpreter.as_deref(), Some("/lib/ld"));
        for bad in [b"../evil", b"/../bin", b"/lib/\0x", b"/lib/./", b"/lib//x"] {
            file[532..539].copy_from_slice(bad);
            assert!(read(&file).is_err());
        }
    }

    #[test]
    fn two_regions_may_not_share_a_page_even_when_their_bytes_are_disjoint() {
        let mut file = sample();
        import_member(&mut file).unwrap();
        set(&mut file, 24, 2);
        set(&mut file, 520, 256);
        set(&mut file, 524, 256);
        for (i, n) in [256, 256, 256, 256, 3].into_iter().enumerate() {
            set(&mut file, 532 + 4 * i, n);
        }
        assert_eq!(read(&file).unwrap_err(), REGION_ERROR);
    }
}
