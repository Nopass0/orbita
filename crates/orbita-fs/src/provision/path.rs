//! Match a UEFI device path without allocating or retaining a firmware pointer.
//! Only segment zero, PCI root bus zero, direct SATA, no port multiplier.
//! This deliberately excludes USB, ATAPI, NVMe and unresolved PCI bridges.
use super::{ESP_MIB, MIB, valid_id};

/// Controller and port which the firmware used for a SATA disk.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Sata {
    /// PCI device on the root bus.
    pub device: u8,
    /// PCI function number.
    pub function: u8,
    /// Physical SATA port index.
    pub port: u8,
}

/// Identity of the ESP containing the running installed loader.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    /// Exact controller and port, not an ordinal from disk enumeration.
    pub sata: Sata,
    /// GPT partition GUID in disk byte order.
    pub guid: [u8; 16],
}

fn node<'a>(s: &mut &'a [u8], kind: u8, sub: u8, size: u8) -> Option<&'a [u8]> {
    let (head, tail) = s.split_at_checked(size.into())?;
    if !head.starts_with(&[kind, sub, size, 0]) {
        return None;
    }
    *s = tail;
    Some(&head[4..])
}

fn controller(s: &mut &[u8]) -> Option<Sata> {
    let root = node(s, 2, 1, 12)?;
    if !matches!(
        u32::from_le_bytes(root[..4].try_into().ok()?),
        0x0a0341d0 | 0x0a0841d0
    ) || root[4..] != [0; 4]
    {
        return None;
    }
    let pci = node(s, 1, 1, 6)?;
    let sata = node(s, 3, 0x12, 10)?;
    if pci[0] > 7 || pci[1] > 31 || sata[0] >= 32 || sata[1..] != [0, 0xff, 0xff, 0, 0] {
        return None;
    }
    Some(Sata {
        device: pci[1],
        function: pci[0],
        port: sata[0],
    })
}
fn end(s: &[u8]) -> bool {
    s == [0x7f, 0xff, 4, 0]
}

impl Sata {
    /// Match a whole disk only. A logical partition is never a target.
    pub fn disk(mut path: &[u8]) -> Option<Self> {
        let disk = controller(&mut path)?;
        end(path).then_some(disk)
    }
}

impl Origin {
    /// Accept only partition 1, with the expected GPT signature type,
    /// location and length. Verification of the tables follows separately.
    pub fn parse(mut path: &[u8]) -> Option<Self> {
        let sata = controller(&mut path)?;
        let partition = node(&mut path, 4, 1, 42)?;
        let guid = partition[20..36].try_into().ok()?;
        if !end(path)
            || partition[0..4] != 1u32.to_le_bytes()
            || partition[4..12] != u64::from(MIB).to_le_bytes()
            || partition[12..20] != u64::from(ESP_MIB * MIB).to_le_bytes()
            || partition[36..] != [2, 2]
            || !valid_id(guid)
        {
            return None;
        }
        Some(Self { sata, guid })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn separate_whole_disk_from_installed_volume_and_reject_other_buses() {
        let mut disk = vec![
            2, 1, 12, 0, 0xd0, 0x41, 3, 10, 0, 0, 0, 0, 1, 1, 6, 0, 2, 31, 3, 0x12, 10, 0, 5, 0,
            255, 255, 0, 0,
        ];
        let hd = disk.len();
        disk.extend_from_slice(&[127, 255, 4, 0]);
        let sata = Sata {
            device: 31,
            function: 2,
            port: 5,
        };
        assert_eq!(Sata::disk(&disk), Some(sata));
        assert!(Origin::parse(&disk).is_none());
        let mut guid = [12; 16];
        guid[7] = 0x49;
        guid[8] = 0x82;
        let mut esp = disk[..hd].to_vec();
        esp.extend_from_slice(&[4, 1, 42, 0, 1, 0, 0, 0]);
        esp.extend_from_slice(&u64::from(MIB).to_le_bytes());
        esp.extend_from_slice(&u64::from(ESP_MIB * MIB).to_le_bytes());
        esp.extend_from_slice(&guid);
        esp.extend_from_slice(&[2, 2, 127, 255, 4, 0]);
        assert!(Sata::disk(&esp).is_none());
        assert_eq!(Origin::parse(&esp), Some(Origin { sata, guid }));
        for at in 0..esp.len() {
            assert!(Origin::parse(&esp[..at]).is_none());
        }
        for i in [
            0,
            8,
            12,
            14,
            18,
            19,
            22,
            23,
            25,
            27,
            hd,
            hd + 4,
            hd + 8,
            hd + 16,
            hd + 31,
            hd + 40,
            hd + 41,
            hd + 43,
        ] {
            let mut other = esp.clone();
            other[i] ^= 0xff;
            assert!(Origin::parse(&other).is_none(), "offset {i}");
        }
        esp.extend_from_slice(&disk);
        assert!(Origin::parse(&esp).is_none());
    }
}
