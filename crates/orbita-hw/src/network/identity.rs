//! Read-only PCI identification. A family name is not a programming
//! interface. Driver selection stays in `Model::from_pci` and the individual
//! controllers still check their own register layout and chip revisions.

/// Human-readable family for an inventory entry whose PCI class is 02:00.
/// Unknown IDs are intentionally left unnamed. Use the exact VID:PID in
/// diagnostics even when this function succeeds.
pub const fn pci_name(vendor: u16, device: u16) -> Option<&'static str> {
    Some(match (vendor, device) {
        (0x1af4, 0x1000 | 0x1041) => "Virtio Ethernet",
        (0x1022, 0x2000) => "AMD PCnet32",
        (0x10ec, 0x8139) => "Realtek RTL8139",
        (0x10ec, 0x8136) => "Realtek RTL810x",
        (0x10ec, 0x8168) => "Realtek RTL8111 / RTL8168",
        (0x10ec, 0x8169) => "Realtek RTL8169",
        (0x10ec, 0x8125) => "Realtek RTL8125",
        (0x10ec, 0x8126) => "Realtek RTL8126",
        (0x8086, 0x100c | 0x100d) => "Intel 82544GC",
        (0x8086, 0x100e | 0x1015) => "Intel 82540EM",
        (0x8086, 0x1016 | 0x1017 | 0x101e) => "Intel 82540EP",
        (0x8086, 0x100f) => "Intel 82545EM",
        (0x8086, 0x10d3) => "Intel 82574L",
        (0x8086, 0x10c9) => "Intel 82576",
        (0x8086, 0x10ca) => "Intel 82576 VF",
        (0x8086, 0x153a | 0x153b) => "Intel I217",
        (0x8086, 0x1559 | 0x155a | 0x15a0..=0x15a3) => "Intel I218",
        (
            0x8086,
            0x156f
            | 0x1570
            | 0x15b7..=0x15b9
            | 0x15d7
            | 0x15d8
            | 0x15e3
            | 0x15d6
            | 0x15bb..=0x15be
            | 0x15df..=0x15e2
            | 0x0d4c..=0x0d4f
            | 0x0d53
            | 0x0d55
            | 0x15f9..=0x15fc
            | 0x15f4
            | 0x15f5
            | 0x0dc5..=0x0dc8
            | 0x1a1c..=0x1a1f
            | 0x550a..=0x5511
            | 0x57a0
            | 0x57a1
            | 0x57b3..=0x57ba,
        ) => "Intel I219",
        (0x8086, 0x15f3) => "Intel I225-V",
        (0x8086, 0x15f2 | 0x15f8 | 0x3100 | 0x3101 | 0x5502 | 0x0d9f) => "Intel I225",
        (0x8086, 0x125c) => "Intel I226-V",
        (0x8086, 0x125b | 0x125d | 0x3102 | 0x5503) => "Intel I226",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::pci_name;
    use crate::network::Model;

    #[test]
    fn a_known_name_must_not_enable_the_controller() {
        for (vendor, device, name) in [
            (0x1022, 0x2000, "AMD PCnet32"),
            (0x10ec, 0x8125, "Realtek RTL8125"),
            (0x10ec, 0x8126, "Realtek RTL8126"),
            (0x10ec, 0x8136, "Realtek RTL810x"),
            (0x8086, 0x10ca, "Intel 82576 VF"),
            (0x8086, 0x15be, "Intel I219"),
            (0x8086, 0x15f3, "Intel I225-V"),
            (0x8086, 0x125c, "Intel I226-V"),
        ] {
            assert_eq!(pci_name(vendor, device), Some(name));
            assert_eq!(Model::from_pci(vendor, device), None);
        }
        for (vendor, device) in [
            (0x8086, 0x15ba),
            (0x8086, 0x15fd),
            (0x10ec, 0x15f3),
            (0xfffe, 4),
            (0xffff, 0xffff),
        ] {
            assert_eq!(pci_name(vendor, device), None);
            assert_eq!(Model::from_pci(vendor, device), None);
        }
    }

    #[test]
    fn realtek_family_names_preserve_revision_gating() {
        assert_eq!(pci_name(0x10ec, 0x8168), Some("Realtek RTL8111 / RTL8168"));
        assert_eq!(pci_name(0x10ec, 0x8169), Some("Realtek RTL8169"));
        for device in [0x8168, 0x8169] {
            assert_eq!(
                Model::from_pci(0x10ec, device).is_some(),
                cfg!(feature = "experimental-rtl816x")
            );
        }
    }
}
