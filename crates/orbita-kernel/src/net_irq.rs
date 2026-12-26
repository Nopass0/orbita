//! BSP receive interrupt setup and socket wait.
use crate::{gui, println};
use core::sync::atomic::{AtomicU32, Ordering};
use orbita_arch_x86_64::{cpu, user_timer};
use orbita_hw::{IoApicInfo, PciInventory, RX_IRQ, network::NetworkDevice};
use orbita_net::{Ipv4Address, NetworkStack};

static TICKS_MS: AtomicU32 = AtomicU32::new(0);

/// The tested Intel INTx route on a Q35 root bus.
pub(crate) fn q35_e1000(pci: &PciInventory, nic: &NetworkDevice) -> bool {
    nic.pci_id() == (0x8086, 0x100e)
        && nic.address().bus == 0
        && orbita_hw::read_config_u32(nic.address(), 0x2c) == 0x1100_1af4
        && pci.devices().iter().any(|d| d.vendor_device_id() == (0x8086, 0x29c0))
}

/// Poll carrier from the BSP's normal service loop and while in socket syscalls.
pub(crate) fn poll_link(nic: &mut NetworkDevice, stack: &mut NetworkStack, now_ms: u64) {
    if let Some(up) = nic.poll_link(now_ms) {
        stack.ethernet_carrier(up);
        println!("Orbita OS: ethernet carrier={} link={} speed_mbps={}",
            nic.label(), up, nic.speed_mbps());
    }
}

pub(crate) fn init(
    pci: &PciInventory,
    io: IoApicInfo,
    bsp: u8,
    nic: &mut NetworkDevice,
    stack: &mut NetworkStack,
) {
    if !q35_e1000(pci, nic) || !nic.link_up() {
        return;
    }
    let address = nic.address();
    let Some(nic) = nic.interrupt_controller() else { return };
    let pin = orbita_hw::read_config_u8(address, 0x3d);
    if address.device >= 25 || pin != 1 {
        return;
    }
    let gsi = 20 + address.device % 4;
    // SAFETY: BSP boot, GDT/IDT and both APICs installed, IF clear. The
    // identity-mapped NIC lives until shutdown. No user timer is active.
    unsafe {
        let start = gui::now_s();
        if start == 0.0 {
            return;
        }
        let count = user_timer::measure_ticks(|| {
            while gui::now_s() - start < 0.005 {
                core::hint::spin_loop();
            }
        });
        let rate = (count as f64 / ((gui::now_s() - start) * 1000.0)) as u32;
        if rate == 0 {
            return;
        }
        nic.rx_interrupts(false);
        nic.clear_interrupts();
        cpu::set_net_cause(nic.interrupt_cause_address());
        if !orbita_hw::route_net_irq(io, gsi, bsp, false) {
            return;
        }
        cpu::take_net_events();
        nic.rx_interrupts(true);
        let gateway = Ipv4Address::new([10, 0, 2, 2]);
        stack.send_arp_request(gateway);
        while let Some(frame) = stack.take_tx_frame() {
            nic.send(&frame);
        }
        user_timer::sleep_irq(rate.saturating_mul(2000));
        nic.rx_interrupts(false);
        let events = cpu::take_net_events();
        let cause = nic.clear_interrupts();
        let mut frames = 0;
        nic.drain_rx_with(|frame| {
            frames += 1;
            stack.receive(frame);
        });
        let ok = events & RX_IRQ != 0 && frames != 0 && stack.arp.lookup(gateway.0).is_some();
        println!(
            "Orbita OS: e1000 irq gsi={} rate={} events={:x} cause={:x} frames={} ready={}",
            gsi, rate, events, cause, frames, ok
        );
        if ok {
            TICKS_MS.store(rate, Ordering::Release);
            nic.rx_interrupts(true);
        } else {
            orbita_hw::route_net_irq(io, gsi, bsp, true);
        }
    }
}

/// Wait for work or an absolute deadline. A runnable sibling may only check
/// the interrupt latch and deadlines, never put the entire address space to sleep.
pub(crate) fn wait(stack: &mut NetworkStack, until: u64, check_only: bool) -> i64 {
    let rate = TICKS_MS.load(Ordering::Acquire);
    if rate == 0 {
        return -(orbita_abi::AbiStatus::Unsupported as i64);
    }
    let ptr = crate::LIVE_NIC.load(Ordering::Relaxed);
    if ptr.is_null() {
        return -(orbita_abi::AbiStatus::Unsupported as i64);
    }
    let deadline = stack
        .network_deadline()
        .into_iter()
        .chain((until != 0).then_some(until))
        .min();
    let now = (gui::now_s() * 1000.0) as u64;
    if stack.take_network_change()
        || deadline.is_some_and(|t| t <= now)
        || cpu::take_net_events() & RX_IRQ != 0
    {
        return 1;
    }
    if check_only {
        return 0;
    }
    // RX interrupts alone cannot wake us when the cable is removed.
    let delay = deadline.map_or(250, |end| (end - now).min(250));
    let ticks = delay.saturating_mul(rate as u64).min(u32::MAX as u64) as u32;
    // SAFETY: live BSP NIC and xAPIC, gate masks IF. IRQ entry only accesses
    // ICR and the cause latch. A packet arriving after DD is tested is
    // delivered immediately after STI/HLT. No Rust callback runs in IRQ context.
    unsafe {
        if !(*ptr).rx_pending() {
            user_timer::sleep_irq(ticks);
            if cpu::take_net_events() & RX_IRQ != 0 {
                static REPORTED: core::sync::atomic::AtomicBool =
                    core::sync::atomic::AtomicBool::new(false);
                if !REPORTED.swap(true, Ordering::Relaxed) {
                    println!("Orbita OS: socket wait: e1000 RX IRQ");
                }
            }
        }
    }
    1
}

/// Idle for at most a millisecond when COM1 must be polled. Only use HLT
/// after the boot probe has proven the BSP timer and NIC interrupt path.
pub(crate) fn idle_serial(nic: Option<&NetworkDevice>) {
    let rate = TICKS_MS.load(Ordering::Acquire);
    if rate != 0 && nic.is_some_and(|n| !n.rx_pending()) {
        // SAFETY: called on the BSP with IF clear and the same installed
        // IRQ gates as wait(). The LAPIC deadline also wakes for UART input.
        unsafe { user_timer::sleep_irq(rate); }
    } else {
        core::hint::spin_loop();
    }
}
