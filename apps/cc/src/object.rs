//! One file-backed read/execute segment, aligned with its file offset.
pub(super) fn pack(code: &[u8]) -> Result<Vec<u8>, String> {
    const BASE: u64 = 0x1000_0000;
    if code.is_empty() || code.len() > 512 * 1024 - 120 {
        return Err("image size exceeds classic ELF layout".into());
    }
    let size = (120 + code.len()) as u64;
    let mut data = Vec::with_capacity(size as usize);
    let mut elf = [0u8; 120];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    for (offset, value) in [(16, 2u16), (18, 62), (52, 64), (54, 56), (56, 1)] {
        elf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [(20, 1u32), (64, 1), (68, 5)] {
        elf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [
        (24, BASE + 120),
        (32, 64),
        (80, BASE),
        (88, BASE),
        (96, size),
        (104, size),
        (112, 4096),
    ] {
        elf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    data.extend_from_slice(&elf);
    data.extend_from_slice(code);
    orbita_sdk::package::freestanding("program", &data).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_bounds_and_guest_entry() {
        let data = pack(&[0xc3]).unwrap();
        assert_eq!(&data[..8], b"ORBEXEC\0");
        assert_eq!(u32::from_le_bytes(data[20..24].try_into().unwrap()), 121);
        let offset = 24 + u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;
        assert!(data[24..offset].starts_with(b"name=program\n"));
        let elf = &data[offset..];
        assert_eq!(&elf[..4], b"\x7fELF");
        assert_eq!(
            u64::from_le_bytes(elf[24..32].try_into().unwrap()),
            0x10000078
        );
        assert_eq!(elf[120], 0xc3);
        assert!(pack(&vec![0; 512 * 1024]).is_err());
    }
}
