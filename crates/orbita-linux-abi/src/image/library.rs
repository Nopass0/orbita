//! ORBIMG 4. A library contains loadable pages and typed records for the
//! application linker. Unlike a program it can have no entry point. The
//! kernel never enters any of these objects as an executable.
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use super::field;
#[cfg(all(not(feature = "tools"), not(any(target_os = "uefi", target_os = "none"))))]
use crate::prelude::*;

const ID: &[u8; 8] = b"ORBIMG\x04\x01";
const HEADER: usize = 64;
const WIDTH: usize = 28;
const LIMIT: usize = 24;
const MAX: u32 = 0x8000_0000;
const BAD: &str = "invalid Orbita library";
const LOAD: u32 = 1;
const DYNAMIC: u32 = 2;
const TLS: u32 = 3;
const STACK: u32 = 6;
const RO: u32 = 1;
const RW: u32 = 3;
const RX: u32 = 5;
type Record = [u32; 7];

fn valid(rows: &[Record], length: u32, entry: u32) -> bool {
    if rows.is_empty() || rows.len() > LIMIT || length > MAX {
        return false;
    }
    let mut end = 0;
    let mut dynamic = false;
    let mut executable = false;
    let mut start = entry == 0;
    let mut unique = 0u32;
    for &[tag, rights, off, addr, n, total, align] in rows {
        if !(1..=9).contains(&tag)
            || !matches!(rights, RO | RW | RX)
            || (align != 0 && (!align.is_power_of_two() || align > 2 << 20))
            || n > total
            || off > length
            || n > length - off
            || addr >= MAX
            || total > MAX - addr
        {
            return false;
        }
        if !matches!(tag, LOAD | 7) {
            if unique & (1 << tag) != 0 {
                return false;
            }
            unique |= 1 << tag;
        }
        if tag == LOAD {
            if total == 0 || addr < end || (off ^ addr) & (align.max(4096) - 1) != 0 {
                return false;
            }
            if end == 0
                && (addr != 0
                    || off != 0
                    || rights != RO
                    || (n as usize) < HEADER + rows.len() * WIDTH)
            {
                return false;
            }
            end = (addr + total).next_multiple_of(4096);
            if rights == RX && n > 0 {
                executable = true;
                start |= (addr..addr + n).contains(&entry);
            }
            continue;
        }
        if tag == STACK {
            if rights != RW || n != 0 || total != 0 {
                return false;
            }
            continue;
        }
        if tag == DYNAMIC {
            if n == 0 || !n.is_multiple_of(16) || total != n {
                return false;
            }
            dynamic = true;
        }
        if tag == TLS && align == 0 {
            return false;
        }
        if !rows.iter().any(|&[kind, _, offset, base, bytes, mem, _]| {
            kind == LOAD
                && addr >= base
                && off >= offset
                && addr - base == off - offset
                && off + n <= offset.saturating_add(bytes)
                && addr + total <= base.saturating_add(mem)
        }) {
            return false;
        }
    }
    executable && start && dynamic
}

/// Verify a complete ORBIMG v4 module, including the ranges of auxiliary
/// records used for linking, before sealing the desktop package.
pub fn validate_library(file: &[u8]) -> Result<(), &'static str> {
    #[cfg(all(test, not(feature = "tools")))]
    super::command::passes::count(|n| n.v4 += 1);
    validate_directory(file, file.len(), |_| {})
}

#[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
impl<R: crate::profile::TelegramSectors> crate::profile::TelegramDirectory<R> {
    pub(crate) const LIBRARY_PREFIX: usize = HEADER + LIMIT * WIDTH;

    // Expose read-only file extents only after checking *all* records, including
    // the auxiliary linker tables. A rejected suffix never leaves a usable plan.
    pub(crate) fn library_prefix(
        bytes: &[u8],
        size: usize,
        region: impl FnMut(u32, u32, u32, u32, bool),
    ) -> Result<(), &'static str> {
        immutable_directory(bytes, size, region)
    }

    /// Check the complete ORBIMG4 record directory against the actual file
    /// extent. This does not attest to unread payload blocks.
    pub fn check_library(&mut self, path: &str) -> Result<(), &'static str> {
        let size = self.size(path)?;
        let prefix = size.min(Self::LIBRARY_PREFIX);
        Self::library_prefix(&self.span(path, 0..prefix)?, size, |_, _, _, _, _| {})
    }
}

#[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
pub(crate) fn immutable_directory(
    bytes: &[u8],
    size: usize,
    mut region: impl FnMut(u32, u32, u32, u32, bool),
) -> Result<(), &'static str> {
    validate_directory(bytes, size, |rows| {
        for (i, &[tag, rights, offset, address, n, _, _]) in rows.iter().enumerate() {
            if tag == LOAD && matches!(rights, RO | RX) && n >= 4096 {
                // Virtual ranges cannot overlap. File ranges may, even
                // for a writable load too short to supply a full page.
                // Test against the entire checked table before filtering.
                let unique =
                    !rows
                        .iter()
                        .enumerate()
                        .any(|(j, &[other, _, off, _, len, _, _])| {
                            j != i
                                && other == LOAD
                                && len != 0
                                && off < offset + n
                                && offset < off + len
                        });
                region(address, offset, n, rights, unique);
            }
        }
    })
}

// The bounded range caller supplies a checked size from the same pinned
// member. Never infer that size from an unvalidated ORBIMG prefix.
fn validate_directory(
    file: &[u8],
    size: usize,
    accept: impl FnOnce(&[Record]),
) -> Result<(), &'static str> {
    let h = file.get(..HEADER).ok_or(BAD)?;
    let word = |at| u32::from_le_bytes(h[at..at + 4].try_into().unwrap());
    let count = word(16) as usize;
    if !file.starts_with(ID)
        || file.len() > size
        || word(12) as usize != size
        || !(1..=LIMIT).contains(&count)
        || word(20) as usize != HEADER + count * WIDTH
        || h[24..].iter().any(|&v| v != 0)
    {
        return Err(BAD);
    }
    let mut rows = [[0u32; 7]; LIMIT];
    for (r, block) in rows.iter_mut().zip(
        file.get(HEADER..HEADER + count * WIDTH)
            .ok_or(BAD)?
            .chunks_exact(WIDTH),
    ) {
        for (v, b) in r.iter_mut().zip(block.chunks_exact(4)) {
            *v = u32::from_le_bytes(b.try_into().unwrap());
        }
    }
    if !valid(&rows[..count], word(12), word(8)) {
        return Err(BAD);
    }
    accept(&rows[..count]);
    Ok(())
}

/// Convert one x86-64 position-independent shared object in place. The
/// mapping offsets and payload remain fixed. The disk header, source table,
/// and trailing section directory are removed. A failed parse changes no
/// byte. Source support is not compiled for the UEFI target.
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
pub fn import_library(file: &mut [u8]) -> Result<(), &'static str> {
    let h = file.get(..HEADER).ok_or(BAD)?;
    if !h.starts_with(b"\x7fELF\x02\x01\x01")
        || !matches!(h[7], 0 | 3)
        || h[8..16].iter().any(|&v| v != 0)
        || u16::from_le_bytes(field(h, 16)?) != 3
        || u16::from_le_bytes(field(h, 18)?) != 62
        || u32::from_le_bytes(field(h, 20)?) != 1
        || u64::from_le_bytes(field(h, 32)?) != 64
        || u32::from_le_bytes(field(h, 48)?) != 0
        || u16::from_le_bytes(field(h, 52)?) != 64
        || u16::from_le_bytes(field(h, 54)?) != 56
    {
        return Err(BAD);
    }
    let value = |bytes: &[u8], at| -> Result<u32, &'static str> {
        u32::try_from(u64::from_le_bytes(field(bytes, at)?)).map_err(|_| BAD)
    };
    let entry = value(h, 24)?;
    let count = u16::from_le_bytes(field(h, 56)?) as usize;
    let length = u32::try_from(file.len()).map_err(|_| BAD)?;
    if !(1..=LIMIT).contains(&count) {
        return Err(BAD);
    }
    let mut rows = Vec::with_capacity(count);
    let mut last = 0;
    let first = HEADER + count * 56;
    for p in file.get(HEADER..first).ok_or(BAD)?.chunks_exact(56) {
        let role = match u32::from_le_bytes(field(p, 0)?) {
            1 => LOAD,
            2 => DYNAMIC,
            7 => TLS,
            0x6474e550 => 4,
            0x6474e552 => 5,
            0x6474e551 => STACK,
            4 => 7,
            0x6474e553 => 8,
            3 => 9,
            // The link editor constructs its own ABI records, so this pointer
            // to the source file's table is no longer applicable.
            6 => continue,
            _ => return Err(BAD),
        };
        let rights = match u32::from_le_bytes(field(p, 4)?) {
            4 => RO,
            6 => RW,
            5 => RX,
            _ => return Err(BAD),
        };
        let offset = value(p, 8)?;
        let address = value(p, 16)?;
        let n = value(p, 32)?;
        if value(p, 24)? != address
            || (n > 0
                && (offset as usize) < first
                && (role != LOAD || offset != 0 || (n as usize) < first))
        {
            return Err(BAD);
        }
        last = last.max(offset.checked_add(n).ok_or(BAD)?);
        rows.push([
            role,
            rights,
            offset,
            address,
            n,
            value(p, 40)?,
            value(p, 48)?,
        ]);
    }
    if !valid(&rows, length, entry) {
        return Err(BAD);
    }
    file[..first].fill(0);
    file[last as usize..].fill(0);
    file[..8].copy_from_slice(ID);
    let metadata = (HEADER + rows.len() * WIDTH) as u32;
    for (word, part) in [entry, length, rows.len() as u32, metadata]
        .iter()
        .zip(file[8..24].chunks_exact_mut(4))
    {
        part.copy_from_slice(&word.to_le_bytes());
    }
    for (r, block) in rows.iter().zip(file[HEADER..].chunks_exact_mut(WIDTH)) {
        for (word, part) in r.iter().zip(block.chunks_exact_mut(4)) {
            part.copy_from_slice(&word.to_le_bytes());
        }
    }
    debug_assert!(validate_library(file).is_ok());
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::image) fn elf() -> Vec<u8> {
        let mut f = vec![0; 0x3000];
        f[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        f[16] = 3;
        f[18] = 62;
        f[20] = 1;
        f[32] = 64;
        f[52] = 64;
        f[54] = 56;
        f[56] = 4;
        for (i, (kind, rights, off, n, align)) in [
            (1u32, 4u32, 0u64, 512u64, 4096u64),
            (1, 5, 0x1000, 16, 4096),
            (1, 6, 0x2000, 128, 4096),
            (2, 6, 0x2000, 64, 8),
        ]
        .into_iter()
        .enumerate()
        {
            let r = &mut f[HEADER + 56 * i..HEADER + 56 * (i + 1)];
            r[..4].copy_from_slice(&kind.to_le_bytes());
            r[4..8].copy_from_slice(&rights.to_le_bytes());
            for (data, v) in r[8..].chunks_exact_mut(8).zip([off, off, off, n, n, align]) {
                data.copy_from_slice(&v.to_le_bytes());
            }
        }
        f[0x1000] = 0xc3;
        f[0x2040] = 42;
        f[0x2500..].fill(69);
        f
    }

    #[test]
    fn zero_entry_libraries_keep_code_and_data_but_not_source_tables() {
        let mut f = elf();
        import_library(&mut f).unwrap();
        validate_library(&f).unwrap();
        assert_eq!(&f[..8], ID);
        assert_eq!(&f[8..12], [0; 4]);
        assert!(
            f[HEADER + 4 * WIDTH..HEADER + 4 * 56]
                .iter()
                .all(|&b| b == 0)
        );
        assert_eq!(f[0x1000], 0xc3);
        assert_eq!(f[0x2040], 42);
        assert!(f[0x2080..].iter().all(|&b| b == 0));
        assert!(super::super::Image::parse(&f).is_err());
        assert!(import_library(&mut f).is_err());
    }

    #[test]
    fn invalid_inputs_never_change_and_a_library_cannot_be_a_program() {
        for index in [
            0, 4, 5, 6, 7, 8, 16, 18, 20, 24, 32, 48, 54, 56, 64, 68, 72, 80, 88, 96, 105, 112,
            120, 124,
        ] {
            let mut f = elf();
            f[index] = 0xff;
            let copy = f.clone();
            assert!(
                import_library(&mut f).is_err(),
                "unexpected success at {index}"
            );
            assert_eq!(f, copy);
        }
        let mut f = elf();
        assert!(validate_library(&f).is_err());
        for end in 0..HEADER + 4 * 56 {
            assert!(import_library(&mut f[..end]).is_err());
        }
    }

    #[test]
    fn malformed_region_tables_cannot_describe_overlapping_or_writable_code() {
        let mut f = elf();
        import_library(&mut f).unwrap();
        for end in 0..f.len() {
            assert!(validate_library(&f[..end]).is_err());
        }
        for (index, value) in [
            (0, 0u32),
            (8, 1),
            (12, 128),
            (16, 25),
            (20, 80),
            (24, 1),
            (64, 0),
            (68, 7),
            (64 + WIDTH + 4, 7),
            (64 + WIDTH + 12, 0),
            (64 + WIDTH + 20, u32::MAX),
            (64 + 2 * WIDTH + 24, 3),
            (64 + 3 * WIDTH + 8, 0),
            (64 + 3 * WIDTH + 12, 0x1000),
            (64 + 3 * WIDTH + 16, 15),
            (64 + 3 * WIDTH, 1),
        ] {
            let mut bad = f.clone();
            bad[index..index + 4].copy_from_slice(&value.to_le_bytes());
            assert!(
                validate_library(&bad).is_err(),
                "unexpected success at {index}"
            );
        }
    }
}
