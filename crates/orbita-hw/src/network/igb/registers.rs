//! 82576 copper PF register protocol, queue zero only. No NVM,
//! SR-IOV configuration, global device reset or interrupt enable writes.
use super::ring::{LENGTH, RX_TAIL};
use crate::pci::{PciBarKind, PciCapabilityId, PciDevice, read_config_u32};
use core::sync::atomic::{Ordering, fence};

const CTRL: usize = 0;
const STATUS: usize = 8;
const EECD: usize = 0x10;
const CTRL_EXT: usize = 0x18;
const MDIC: usize = 0x20;
const IMC: usize = 0xd8;
const EIMC: usize = 0x1528;
const RCTL: usize = 0x100;
const TCTL: usize = 0x400;
const RX: usize = 0x2800;
const TX: usize = 0x3800;
const QUEUE_CTRL: usize = 0x28;
const QUEUE_TAIL: usize = 0x18;
const SRRCTL: usize = RX + 0xc;
const RAL: usize = 0x5400;
const RAH: usize = 0x5404;
const MRQC: usize = 0x5818;
const VT_CTL: usize = 0x581c;
const MANC: usize = 0x5820;

const MASTER_DISABLE: u32 = 1 << 2;
const MASTER_ACTIVE: u32 = 1 << 19;
const FUNCTION_RESET: u32 = 1 << 26;
const DRIVER_LOADED: u32 = 1 << 28;
const QUEUE_ENABLE: u32 = 1 << 25;
const ENGINE_ENABLE: u32 = 2;
const IOV_AND_VFS: u32 = 0x1f << 14;
const NVM_PRESENT: u32 = 1 << 8;
const AUTO_READ: u32 = 1 << 9;
const BAR_BYTES: u64 = 0x2_0000;

pub(in crate::network) struct Registers {
    base: usize,
    emulated: bool,
    pub(super) mac: [u8; 6],
}

fn allowed(
    revision: u8,
    interface: u8,
    command: u32,
    base: u64,
    express: bool,
) -> Result<(), &'static str> {
    if revision != 1 || interface != 0 || !express {
        return Err("igb: unsupported PCIe revision or interface");
    }
    if command == 0xffff
        || command & 2 == 0
        || !base.is_multiple_of(BAR_BYTES)
        || !(0x10_0000..=0x1_0000_0000 - BAR_BYTES).contains(&base)
    {
        return Err("igb: disabled MMIO or invalid BAR0 aperture");
    }
    Ok(())
}

/// QEMU's 82576 clears STATUS.LU and cancels the PHY timer on PF reset.
/// Restart auto-negotiation only when the PHY is already configured for
/// it. Never force carrier or touch a physical board's shared MDIO bus.
fn restart_emulated_phy(mut request: impl FnMut(u32) -> Option<u16>) -> Result<(), &'static str> {
    const PHY1_BMCR: u32 = 1 << 21;
    const READ: u32 = 1 << 27;
    const WRITE: u32 = 1 << 26;
    const AUTO_NEGOTIATE: u16 = 1 << 12;
    const RESTART: u16 = 1 << 9;
    let control = request(PHY1_BMCR | READ).ok_or("igb: PHY read failed")?;
    if control & AUTO_NEGOTIATE == 0 || control & !0x3140 != 0 {
        return Err("igb: unexpected PHY control mode");
    }
    request(PHY1_BMCR | WRITE | u32::from(control | RESTART))
        .ok_or("igb: PHY negotiation rejected")?;
    Ok(())
}

impl Registers {
    /// Validate the assigned BAR and ownership before PCI command writes.
    /// Caller provides the exclusive, identity-mapped PCI function.
    pub(in crate::network) unsafe fn check(
        dev: &PciDevice,
        base: u64,
        command: u32,
    ) -> Result<Self, &'static str> {
        if dev.vendor_device_id() != (0x8086, 0x10c9)
            || !dev.bars[0].is_some_and(|bar| bar.kind == PciBarKind::Mmio32 && bar.base == base)
        {
            return Err("igb: unsupported PCI identity or BAR type");
        }
        let express = dev
            .capabilities()
            .iter()
            .flatten()
            .any(|c| c.id == PciCapabilityId::Other(0x10));
        allowed(
            dev.revision,
            dev.class_code.programming_interface,
            command,
            base,
            express,
        )?;
        let mut regs = Self {
            base: base as usize,
            emulated: read_config_u32(dev.address, 0x2c) == 0x1100_1af4,
            mac: [0; 6],
        };
        regs.idle()?;
        regs.mac = regs.receive_address()?;
        Ok(regs)
    }

    fn read(&self, offset: usize) -> u32 {
        debug_assert!(offset.is_multiple_of(4) && offset < BAR_BYTES as usize);
        unsafe { core::ptr::read_volatile((self.base + offset) as *const u32) }
    }

    fn write(&self, offset: usize, value: u32) {
        debug_assert!(offset.is_multiple_of(4) && offset < BAR_BYTES as usize);
        unsafe { core::ptr::write_volatile((self.base + offset) as *mut u32, value) }
    }

    fn wait(&self, offset: usize, mask: u32, expected: u32) -> bool {
        for _ in 0..65_536 {
            let value = self.read(offset);
            if value == u32::MAX {
                return false;
            }
            if value & mask == expected {
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }

    fn idle(&self) -> Result<(), &'static str> {
        if self.read(STATUS) & IOV_AND_VFS != 0 || self.read(MRQC) != 0 || self.read(VT_CTL) != 0 {
            return Err("igb: virtualization or multiple queues active");
        }
        if self.read(CTRL_EXT) & (DRIVER_LOADED | (3 << 22)) != 0
            || (self.read(TCTL) | self.read(RCTL)) & ENGINE_ENABLE != 0
            || self.read(MANC) & 0x1006_0003 != 0
        {
            return Err("igb: non-copper or controller already claimed");
        }
        if self.read(CTRL) & FUNCTION_RESET != 0 || !self.nvm_ready() {
            return Err("igb: NVM not ready");
        }
        Ok(())
    }

    fn nvm_ready(&self) -> bool {
        // QEMU igb implements EECD.PRES but not AUTO_RD. Even there the
        // unicast address must be valid and stable across the PF reset.
        let eecd = self.read(EECD);
        eecd != u32::MAX && eecd & NVM_PRESENT != 0 && (self.emulated || eecd & AUTO_READ != 0)
    }

    fn receive_address(&self) -> Result<[u8; 6], &'static str> {
        let lo = self.read(RAL).to_le_bytes();
        let high = self.read(RAH);
        let mac = [lo[0], lo[1], lo[2], lo[3], high as u8, (high >> 8) as u8];
        if high == u32::MAX || high & (1 << 31) == 0 || !super::super::valid_mac(mac) {
            return Err("igb: invalid receive address");
        }
        Ok(mac)
    }

    fn quiesce(&self) -> bool {
        let ctrl = self.read(CTRL);
        if ctrl == u32::MAX || self.read(STATUS) & IOV_AND_VFS != 0 {
            return false;
        }
        self.write(IMC, u32::MAX);
        self.write(EIMC, u32::MAX);
        self.write(RCTL, 0);
        self.write(TCTL, 0);
        self.write(RX + QUEUE_CTRL, 0);
        self.write(TX + QUEUE_CTRL, 0);
        self.write(CTRL, ctrl | MASTER_DISABLE);
        self.wait(STATUS, MASTER_ACTIVE, 0)
            && self.wait(RX + QUEUE_CTRL, QUEUE_ENABLE, 0)
            && self.wait(TX + QUEUE_CTRL, QUEUE_ENABLE, 0)
    }

    pub(super) fn reset(&self) -> Result<(), &'static str> {
        if !self.quiesce() {
            return Err("igb: bus master stop timeout");
        }
        self.write(CTRL, self.read(CTRL) | FUNCTION_RESET);
        if !self.wait(CTRL, FUNCTION_RESET, 0)
            || (!self.emulated && !self.wait(EECD, AUTO_READ, AUTO_READ))
        {
            return Err("igb: function reset timeout");
        }
        self.idle()?;
        if self.receive_address()? != self.mac {
            return Err("igb: MAC changed during reset");
        }
        // Queue zero can default to enabled. Disable it before writing
        // either base address, including immediately after a PF reset.
        if !self.quiesce() {
            return Err("igb: queue stop timeout");
        }
        Ok(())
    }

    fn queue(&self, base: usize, address: u64, thresholds: u32) -> bool {
        self.write(base, address as u32);
        self.write(base + 4, (address >> 32) as u32);
        self.write(base + 8, LENGTH);
        self.write(base + 0x10, 0);
        self.write(base + QUEUE_TAIL, 0);
        if self.read(base) != address as u32
            || self.read(base + 4) != (address >> 32) as u32
            || self.read(base + 8) != LENGTH
        {
            return false;
        }
        self.write(base + QUEUE_CTRL, QUEUE_ENABLE | thresholds);
        self.wait(base + QUEUE_CTRL, QUEUE_ENABLE, QUEUE_ENABLE)
    }

    /// Called with PCI bus mastering disabled until both queues are valid.
    pub(super) fn start(&self, rx: u64, tx: u64) -> Result<(), &'static str> {
        self.write(CTRL_EXT, self.read(CTRL_EXT) | DRIVER_LOADED);
        self.write(MRQC, 0);
        self.write(0x5000, 0); // RXCSUM: software checksums
        self.write(0x5004, 1518); // RLPML: standard Ethernet MTU
        let mode = 0x0200_0000 | 2; // Advanced one-buffer, 2 KiB
        self.write(SRRCTL, mode);
        if self.read(SRRCTL) != mode || !self.queue(RX, rx, 0x01_08_08) {
            return Err("igb: RX queue configuration rejected");
        }
        if !self.queue(TX, tx, 0x00_01_08) {
            return Err("igb: TX queue configuration rejected");
        }
        // Copper, auto negotiation, link up. Never force speed or duplex.
        let ctrl = self.read(CTRL) & !(MASTER_DISABLE | (1 << 3) | (3 << 11) | (1 << 30));
        self.write(CTRL, ctrl | (1 << 5) | (1 << 6));
        if self.emulated && self.speed() == 0 {
            restart_emulated_phy(|command| {
                const READY: u32 = 1 << 28;
                const ERROR: u32 = 1 << 30;
                self.write(MDIC, command);
                if !self.wait(MDIC, READY, READY) {
                    return None;
                }
                let result = self.read(MDIC);
                (result & (ERROR | READY | 0x03ff_0000) == READY | (1 << 21))
                    .then_some(result as u16)
            })?;
        }
        self.write(0x410, 8 | (8 << 10) | (6 << 20)); // Copper TIPG
        self.write(TCTL, ENGINE_ENABLE | 8 | (15 << 4) | (1 << 24));
        // Accept own unicast, multicast and broadcast, strip the FCS.
        self.write(RCTL, ENGINE_ENABLE | (1 << 4) | (1 << 15) | (1 << 26));
        self.rx_tail(RX_TAIL);
        if !self.wait(RCTL, ENGINE_ENABLE, ENGINE_ENABLE)
            || !self.wait(TCTL, ENGINE_ENABLE, ENGINE_ENABLE)
        {
            return Err("igb: datapath enable timeout");
        }
        Ok(())
    }

    pub(super) fn stop(&self) -> bool {
        if !self.quiesce() {
            return false;
        }
        // Forget all buffer addresses before returning ownership to PCI.
        for base in [RX, TX] {
            self.write(base + 8, 0);
            self.write(base, 0);
            self.write(base + 4, 0);
            if self.read(base + 8) != 0 || self.read(base) != 0 || self.read(base + 4) != 0 {
                return false;
            }
        }
        self.write(CTRL_EXT, self.read(CTRL_EXT) & !DRIVER_LOADED);
        self.read(STATUS) & MASTER_ACTIVE == 0
    }

    pub(super) fn rx_tail(&self, tail: u32) {
        fence(Ordering::Release);
        self.write(RX + QUEUE_TAIL, tail);
    }

    pub(super) fn tx_tail(&self, tail: u32) {
        fence(Ordering::Release);
        self.write(TX + QUEUE_TAIL, tail);
    }

    pub(super) fn speed(&self) -> u16 {
        let status = self.read(STATUS);
        if status == u32::MAX || status & 2 == 0 {
            return 0;
        }
        match (status >> 6) & 3 {
            0 => 10,
            1 => 100,
            _ => 1000,
        }
    }
}

#[cfg(test)]
mod tests;
