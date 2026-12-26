use super::*;
use alloc::vec;

fn fixture() -> (alloc::vec::Vec<u32>, Registers) {
    let mut page = vec![0u32; BAR_BYTES as usize / 4];
    page[EECD / 4] = NVM_PRESENT | AUTO_READ;
    page[RAL / 4] = 0x7100_5452;
    page[RAH / 4] = 0x8000_0100;
    let regs = Registers {
        base: page.as_mut_ptr() as usize,
        mac: [0x52, 0x54, 0, 0x71, 0, 1],
        emulated: false,
    };
    (page, regs)
}

#[test]
fn only_revision_one_express_with_assigned_mmio32() {
    let base = 0x8102_0000;
    assert!(allowed(1, 0, 6, base, true).is_ok());
    for (rev, interface, command, addr, express) in [
        (0, 0, 6, base, true),
        (2, 0, 6, base, true),
        (1, 1, 6, base, true),
        (1, 0, 6, base, false),
        (1, 0, 4, base, true),
        (1, 0, 0xffff, base, true),
        (1, 0, 6, 0, true),
        (1, 0, 6, base + 4, true),
        (1, 0, 6, 1 << 32, true),
    ] {
        assert!(allowed(rev, interface, command, addr, express).is_err());
    }
}

#[test]
fn preflight_refuses_active_pf_vfs_firmware_and_incomplete_nvm_without_writes() {
    for (offset, value) in [
        (STATUS, 1 << 18),
        (STATUS, 1 << 14),
        (STATUS, u32::MAX),
        (MRQC, 1),
        (VT_CTL, 1),
        (CTRL_EXT, DRIVER_LOADED),
        (CTRL_EXT, 1 << 22),
        (TCTL, ENGINE_ENABLE),
        (RCTL, ENGINE_ENABLE),
        (MANC, 2),
        (CTRL, FUNCTION_RESET),
        (EECD, NVM_PRESENT),
        (EECD, AUTO_READ),
        (EECD, u32::MAX),
    ] {
        let (page, regs) = fixture();
        regs.write(offset, value);
        let before = page.clone();
        assert!(regs.idle().is_err(), "accepted {offset:#x}={value:#x}");
        assert_eq!(page, before);
    }
    let (_page, mut regs) = fixture();
    regs.write(EECD, NVM_PRESENT);
    regs.emulated = true;
    assert!(regs.idle().is_ok());
    assert_eq!(regs.receive_address().unwrap(), regs.mac);
    regs.write(RAH, 0x100);
    assert!(regs.receive_address().is_err());
    regs.write(RAH, 1 << 31);
    regs.write(RAL, 0);
    assert!(regs.receive_address().is_err());
    regs.write(RAL, 3);
    assert!(regs.receive_address().is_err());
}

#[test]
fn closed_or_disconnected_pf_is_not_reported_as_a_working_link() {
    let (_page, regs) = fixture();
    for (status, speed) in [
        (0, 0),
        (0x80, 0),
        (2, 10),
        (0x42, 100),
        (0x82, 1000),
        (u32::MAX, 0),
    ] {
        regs.write(STATUS, status);
        assert_eq!(regs.speed(), speed);
    }
    assert!(!regs.stop());
}

#[test]
fn queue_zero_preserves_high_addresses_and_releases_only_after_quiescence() {
    let (_page, regs) = fixture();
    regs.start(0x1_0002_0000, 0x4_4000_0080).unwrap();
    assert_eq!(regs.read(RX), 0x20000);
    assert_eq!(regs.read(RX + 4), 1);
    assert_eq!(regs.read(TX + 4), 4);
    assert_eq!(regs.read(TX), 0x4000_0080);
    assert_eq!(regs.read(SRRCTL), 0x0200_0002);
    assert_eq!(regs.read(RX + QUEUE_TAIL), RX_TAIL);
    assert_eq!(regs.read(TX + QUEUE_TAIL), 0);
    assert_eq!(regs.read(RCTL) & (1 << 3), 0);
    assert_ne!(regs.read(CTRL_EXT) & DRIVER_LOADED, 0);
    regs.write(STATUS, MASTER_ACTIVE);
    assert!(!regs.stop());
    assert_eq!(regs.read(TX + 8), LENGTH);
    assert_eq!(regs.read(RX + 8), LENGTH);
    regs.write(STATUS, 0);
    assert!(regs.stop());
    for base in [RX, TX] {
        for offset in [0, 4, 8] {
            assert_eq!(regs.read(base + offset), 0);
        }
    }
    assert_eq!(regs.read(CTRL_EXT) & DRIVER_LOADED, 0);
}

#[test]
fn missing_reset_acknowledgement_never_publishes_descriptors() {
    let (_page, regs) = fixture();
    assert_eq!(regs.reset(), Err("igb: function reset timeout"));
    assert_eq!(regs.read(RX + 8), 0);
    assert_eq!(regs.read(TX + 8), 0);
}

#[test]
fn emulated_pf_restarts_only_a_ready_autonegotiating_phy() {
    let mut trace = alloc::vec::Vec::new();
    restart_emulated_phy(|cmd| {
        trace.push(cmd);
        Some(0x1140)
    })
    .unwrap();
    assert_eq!(trace, [0x0820_0000, 0x0420_1340]);
    for reply in [
        None,
        Some(0),
        Some(0xffff),
        Some(0x5000),
        Some(0x1800),
        Some(0x1400),
    ] {
        let mut commands = 0;
        assert!(
            restart_emulated_phy(|_| {
                commands += 1;
                reply
            })
            .is_err()
        );
        assert_eq!(commands, 1);
    }
    assert!(restart_emulated_phy(|cmd| (cmd == 0x0820_0000).then_some(0x1140)).is_err());
    let (_page, regs) = fixture();
    regs.write(MDIC, 0x1122_3344);
    regs.start(0x1000, 0x2000).unwrap();
    assert_eq!(regs.read(MDIC), 0x1122_3344);
}
