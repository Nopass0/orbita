//! Self-relocating executables. The kernel maps the requested load segments
//! exactly once. The program's own startup code handles TLS and relocations.
//! A binary that needs an interpreter or any shared object is ineligible.
use super::{Error, PAGE, PIE_LOAD as LOAD, PIE_SPAN as SPAN, Platform, Program, Region, Result};
use alloc::{borrow::Cow, vec::Vec};
use object::{LittleEndian as LE, elf, read::elf::FileHeader};

const HEADER: u64 = 56;
const BAD: Error = Error::Layout;

fn section(bytes: &[u8], offset: u64, size: u64) -> Result<&[u8]> {
    let end = offset.checked_add(size).ok_or(BAD)?;
    bytes
        .get(usize::try_from(offset).map_err(|_| BAD)?..usize::try_from(end).map_err(|_| BAD)?)
        .ok_or(BAD)
}

fn dynamic(table: &[u8]) -> Result<()> {
    // DT_FLAGS_1 must mark this as an executable. A bare shared library
    // with an entry point is not an implicit authorization to run it.
    if table.len() > 64 * 1024 || table.len() % 16 != 0 {
        return Err(BAD);
    }
    let mut pie = false;
    for row in table.as_chunks::<16>().0.iter() {
        let tag = u64::from_le_bytes(row[..8].try_into().unwrap());
        let value = u64::from_le_bytes(row[8..].try_into().unwrap());
        match tag {
            0 => return pie.then_some(()).ok_or(Error::Dynamic),
            1 | 22 | 0x7ffffffd | 0x7fffffff => return Err(Error::Dynamic),
            30 if value & 4 != 0 => return Err(Error::Dynamic), // DF_TEXTREL
            0x6fff_fffb => pie = value & 0x0800_0000 != 0,
            _ => {}
        }
    }
    Err(BAD)
}

pub(super) fn read(bytes: &[u8]) -> Result<Program<'_>> {
    if bytes.len() as u64 > SPAN {
        return Err(Error::Limit);
    }
    if !bytes.starts_with(b"\x7fELF\x02\x01\x01") || !matches!(bytes.get(7), Some(0 | 3)) {
        return Err(Error::Architecture);
    }
    let header = elf::FileHeader64::<LE>::parse(bytes).map_err(|_| Error::Format)?;
    let count = u64::from(header.e_phnum.get(LE));
    let offset = header.e_phoff.get(LE);
    if header.e_machine.get(LE) != elf::EM_X86_64
        || header.e_type.get(LE) != elf::ET_DYN
        || header.e_version.get(LE) != 1
        || header.e_ehsize.get(LE) != 64
        || header.e_phentsize.get(LE) != HEADER as u16
        || !(1..=128).contains(&count)
    {
        return Err(Error::Format);
    }
    section(bytes, offset, count * HEADER)?;
    let entry = header.e_entry.get(LE);
    let mut phdr = None;
    let mut dynamic_range = None;
    let mut segments = Vec::new();
    let mut has_entry = false;
    let mut tls = false;
    for part in header
        .program_headers(LE, bytes)
        .map_err(|_| Error::Format)?
    {
        let at = part.p_vaddr.get(LE);
        let file = part.p_offset.get(LE);
        let init = part.p_filesz.get(LE);
        let size = part.p_memsz.get(LE);
        let align = part.p_align.get(LE);
        let flags = part.p_flags.get(LE);
        let execute = flags.contains(elf::PF_X);
        let write = flags.contains(elf::PF_W);
        match part.p_type.get(LE) {
            elf::PT_NULL
            | elf::PT_PHDR
            | elf::PT_NOTE
            | elf::PT_GNU_EH_FRAME
            | elf::PT_GNU_RELRO
            | elf::PT_GNU_PROPERTY => continue,
            elf::PT_GNU_STACK if !execute => continue,
            elf::PT_GNU_STACK => return Err(BAD),
            elf::PT_INTERP => return Err(Error::Dynamic),
            elf::PT_TLS | elf::PT_LOAD | elf::PT_DYNAMIC => {}
            _ => return Err(Error::Dynamic),
        }
        let end = at.checked_add(size).filter(|n| *n <= SPAN).ok_or(BAD)?;
        if init > size
            || (align > 1
                && (!align.is_power_of_two() || align > SPAN || at % align != file % align))
        {
            return Err(BAD);
        }
        let bytes_in_file = section(bytes, file, init)?;
        match part.p_type.get(LE) {
            elf::PT_TLS => {
                if tls || execute {
                    return Err(BAD);
                }
                tls = true;
                continue;
            }
            elf::PT_DYNAMIC => {
                if dynamic_range.is_some() || init != size {
                    return Err(BAD);
                }
                dynamic(bytes_in_file)?;
                dynamic_range = Some((at, file, init));
                continue;
            }
            _ => {}
        }
        if size == 0 {
            continue;
        }
        if !flags.contains(elf::PF_R) || execute && write || at % PAGE != file % PAGE {
            return Err(BAD);
        }
        let prefix = at % PAGE;
        let page = at - prefix;
        let data = if init == 0 {
            &[][..]
        } else {
            section(bytes, file - prefix, init + prefix)?
        };
        has_entry |= execute && (at..at + init).contains(&entry);
        if file <= offset && offset + count * HEADER <= file + init {
            if phdr.is_some() {
                return Err(BAD);
            }
            phdr = Some((LOAD + at + (offset - file), count));
        }
        segments.push((
            Region {
                #[cfg(feature = "source-plan")]
                prefix: 0,
                address: LOAD + page,
                length: end.next_multiple_of(PAGE) - page,
                data: Cow::Borrowed(data),
                rights: 1 | u32::from(write) << 1 | u32::from(execute) << 2,
            },
            at,
            file,
            init,
        ));
    }
    let (dva, dfile, dsize) = dynamic_range.ok_or(Error::Dynamic)?;
    if !has_entry
        || phdr.is_none()
        || !segments.iter().any(|&(_, va, file, init)| {
            dva >= va && dfile >= file && dva - va == dfile - file && dfile + dsize <= file + init
        })
    {
        return Err(BAD);
    }
    let mut regions: Vec<_> = segments.into_iter().map(|(r, ..)| r).collect();
    regions.sort_unstable_by_key(|r| r.address);
    if regions
        .windows(2)
        .any(|w| w[0].address + w[0].length > w[1].address)
    {
        return Err(BAD);
    }
    Ok(Program {
        entry: LOAD + entry,
        platform: Platform::Linux,
        regions,
        imports: Vec::new(),
        phdr,
        tls_directory: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn fixture() -> Vec<u8> {
        let mut b = vec![0; 0x1100];
        b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        b[16..24].copy_from_slice(&[3, 0, 62, 0, 1, 0, 0, 0]);
        b[24..32].copy_from_slice(&0x2080u64.to_le_bytes());
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[52..58].copy_from_slice(&[64, 0, 56, 0, 3, 0]);
        for (i, (kind, rights, off, va, len, size)) in [
            (1u8, 4u8, 0u64, 0u64, 0x1000u64, 0x1000u64),
            (1, 5, 0x1080, 0x2080, 0x30, 0x100),
            (2, 4, 0x200, 0x200, 32, 32),
        ]
        .into_iter()
        .enumerate()
        {
            let at = 64 + i * 56;
            b[at] = kind;
            b[at + 4] = rights;
            for (j, word) in [off, va, va, len, size, 8].into_iter().enumerate() {
                b[at + 8 + j * 8..at + 16 + j * 8].copy_from_slice(&word.to_le_bytes());
            }
        }
        b[0x200..0x208].copy_from_slice(&0x6fff_fffbu64.to_le_bytes());
        b[0x208..0x210].copy_from_slice(&0x0800_0000u64.to_le_bytes());
        b[0x1080] = 0xc3;
        b
    }

    #[test]
    fn static_pie_preserves_in_page_offsets_without_allocating_the_image() {
        let b = fixture();
        let image = Program::parse(&b).unwrap();
        assert_eq!(image.entry(), LOAD + 0x2080);
        assert_eq!(image.phdr, Some((LOAD + 64, 3)));
        assert_eq!(image.regions()[1].address(), LOAD + 0x2000);
        assert_eq!(image.regions()[1].data()[0x80], 0xc3);
        assert_eq!(image.regions()[1].length(), PAGE);
        assert_eq!(image.regions()[1].data().as_ptr(), b[0x1000..].as_ptr());
        let space = image.address_space();
        assert!(space.allows(image.entry(), 1, false));
        assert!(!space.allows(image.entry(), 1, true));
        assert!(space.allows(super::super::STACK_BASE, 1, true));
    }

    #[test]
    fn imported_pie_starts_from_native_regions_and_retains_abi_table() {
        let input = fixture();
        let mut bytes = super::super::image::import(&input).unwrap();
        let program = super::super::image::read(&bytes).unwrap();
        assert_eq!(program.entry(), LOAD + 0x2080);
        assert_eq!(program.phdr, Some((LOAD + 64, 3)));
        assert_eq!(program.regions()[0].data()[..64], [0; 64]);
        assert_eq!(program.regions()[0].data()[64..], input[64..0x1000]);
        assert_eq!(program.regions()[1].data()[0x80], 0xc3);
        bytes[24..28].copy_from_slice(&0x1000u32.to_le_bytes());
        assert!(super::super::image::read(&bytes).is_err());
    }

    #[test]
    fn excludes_libraries_interpreters_writable_code_aliases_and_truncated_sections() {
        let fixture = fixture();
        for (index, replacement) in [
            (0x20b, 0),  // DF_1_PIE absent
            (176, 3),    // PT_INTERP
            (124, 7),    // RWX
            (137, 0),    // aliases the header
            (136, 0),    // page offset mismatch
            (24, 0),     // entry before code
            (0x210, 1),  // DT_NEEDED
            (0x210, 22), // DT_TEXTREL
            (159, 255),  // ranges cannot wrap
            (199, 255),  // invalid dynamic virtual address
        ] {
            let mut b = fixture.clone();
            b[index] = replacement;
            assert!(Program::parse(&b).is_err(), "accepted change at {index}");
        }
        for end in [0, 7, 63, 180, 0x200, 0x1000, 0x10af] {
            assert!(Program::parse(&fixture[..end]).is_err());
        }
    }
}
