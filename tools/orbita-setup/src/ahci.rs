//! Eligibility of the PCI parent of a firmware SATA disk. Only copied
//! configuration words are needed. Never size BARs or access the HBA here.
use orbita_fs::provision::Sata;

pub(crate) struct Controller {
    device: u8,
    function: u8,
}

impl Controller {
    /// The installed driver requires PCI 01:06:01 and a nonzero BAR5 MMIO
    /// resource. The first ten configuration dwords include all six BARs.
    pub(crate) fn probe(
        [segment, bus, device, function]: [usize; 4],
        read: impl FnOnce() -> Option<[u32; 10]>,
    ) -> Option<Self> {
        if segment != 0 || bus != 0 || device > 31 || function > 7 {
            return None;
        }
        let config = read()?;
        if config[0] & 0xffff == 0xffff
            || config[2] >> 8 != 0x010601
            || (config[3] >> 16) & 0x7f != 0
        {
            return None;
        }
        // A 64-bit BAR consumes two slots. In particular, the high half of
        // BAR4 must never pass for a standalone ABAR in slot 5.
        let bars = &config[4..];
        let mut slot = 0;
        while slot < 5 {
            slot += if bars[slot] & 7 == 4 { 2 } else { 1 };
        }
        if slot != 5 || bars[5] & 7 != 0 || bars[5] & !0xf == 0 {
            return None;
        }
        Some(Self {
            device: device as u8,
            function: function as u8,
        })
    }

    /// LocateDevicePath must have stopped at the PCI node, leaving exactly
    /// the direct SATA port and end node of the selected whole disk.
    pub(crate) fn serves(&self, sata: Sata, remaining: &[u8]) -> bool {
        self.device == sata.device
            && self.function == sata.function
            && remaining == [3, 0x12, 10, 0, sata.port, 0, 255, 255, 0, 0, 127, 255, 4, 0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LOCATION: [usize; 4] = [0, 0, 31, 2];
    const CONFIG: [u32; 10] = [
        0x2922_8086,
        7,
        0x0106_0102,
        0x0080_0000,
        0,
        0,
        0,
        0,
        0x4021,
        0xfebf_0000,
    ];

    #[test]
    fn controller_must_be_the_direct_parent_of_this_port() {
        let controller = Controller::probe(LOCATION, || Some(CONFIG)).unwrap();
        let sata = Sata {
            device: 31,
            function: 2,
            port: 5,
        };
        let tail = [3, 0x12, 10, 0, 5, 0, 255, 255, 0, 0, 127, 255, 4, 0];
        assert!(controller.serves(sata, &tail));
        assert!(!controller.serves(Sata { device: 4, ..sata }, &tail));
        assert!(!controller.serves(
            Sata {
                function: 0,
                ..sata
            },
            &tail
        ));
        assert!(!controller.serves(Sata { port: 4, ..sata }, &tail));
        assert!(!controller.serves(sata, &tail[10..]));
        assert!(!controller.serves(sata, &tail[..10]));
    }

    #[test]
    fn rejects_other_buses_raid_non_ahci_endpoints_and_absent_functions() {
        for location in [[1, 0, 31, 2], [0, 1, 31, 2], [0, 0, 32, 2], [0, 0, 31, 8]] {
            assert!(Controller::probe(location, || panic!("unexpected PCI access")).is_none());
        }
        assert!(Controller::probe(LOCATION, || None).is_none());
        for (word, value) in [
            (0, u32::MAX),
            (2, 0x0104_0000),
            (2, 0x0106_0000),
            (3, 0x0001_0000),
        ] {
            let mut other = CONFIG;
            other[word] = value;
            assert!(Controller::probe(LOCATION, || Some(other)).is_none());
        }
    }

    #[test]
    fn requires_an_assigned_independent_memory_bar5() {
        let mut config = CONFIG;
        config[4] = 0x1000; // BAR0 cannot substitute for BAR5.
        for bar in [0, 8, 0x4001, 0x4004, u32::MAX] {
            config[9] = bar;
            assert!(Controller::probe(LOCATION, || Some(config)).is_none());
        }
        config[9] = CONFIG[9];
        config[8] = 0x1004; // BAR4 takes slots 4 and 5.
        assert!(Controller::probe(LOCATION, || Some(config)).is_none());
        config[7] = 0x2004; // BAR3 takes slots 3 and 4 instead.
        assert!(Controller::probe(LOCATION, || Some(config)).is_some());
    }
}
