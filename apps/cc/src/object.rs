//! Emit native Orbita machine code directly, without a linker or intermediate file.
pub(super) fn pack(code: &[u8]) -> Result<Vec<u8>, String> {
    orbita_sdk::package::machine_code("program", code).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_bounds_and_guest_entry() {
        let data = pack(&[0xc3]).unwrap();
        assert_eq!(&data[..8], b"ORBEXEC\0");
        let offset = 24 + u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;
        assert!(data[24..offset].starts_with(b"name=program\n"));
        let image = orbita_sdk::package::Image::parse(&data[offset..]).unwrap();
        assert_eq!(image.entry(), 0x10000000);
        assert_eq!(image.regions().next().unwrap().data, &[0xc3]);
        assert!(pack(&[]).is_err());
        assert!(pack(&vec![0; 512 * 1024 + 1]).is_err());
    }
}
