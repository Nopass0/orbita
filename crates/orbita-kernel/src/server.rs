//! Local serial shell and cooperative network pump for the headless image.
//! There is no network command channel. All HTTP binds are explicit.
use crate::disk::{SystemDisk, sync_ram_to_disk};
use crate::hosts::KernelShellHost;
use alloc::string::String;
use orbita_fs::{MemoryVolume, diskfs::OrbitaDiskFs};
use orbita_net::NetworkStack;
use orbita_platform as platform;
use orbita_process::ProcessEngine;
use orbita_shell::{
    ShellEnvironment, ShellOutput, ShellRuntime,
    serial::{Action, SerialInput},
};
use orbita_std::println;

/// Read UEFI load options before opening GOP. No allocation before the heap.
/// The dedicated image always stays headless, even when GOP is available.
pub(crate) fn requested() -> bool {
    if cfg!(feature = "server") {
        return true;
    }
    let Ok(image) = uefi::boot::open_protocol_exclusive::<uefi::proto::loaded_image::LoadedImage>(
        uefi::boot::image_handle(),
    ) else {
        return false;
    };
    let Ok(options) = image.load_options_as_cstr16() else {
        return false;
    };
    options
        .to_u16_slice()
        .split(|c| matches!(*c, 9 | 32))
        .any(|word| word.iter().copied().eq("profile=server".encode_utf16()))
}

struct Output;
impl ShellOutput for Output {
    fn write_line(&mut self, line: &str) {
        platform::log_line(line);
    }
    fn clear(&mut self) {
        platform::log("\x1b[2J\x1b[H");
    }
    fn set_status(&mut self, _: &str) {}
}

pub(crate) fn run(
    fs: &mut MemoryVolume,
    env: &mut ShellEnvironment,
    procs: &mut Option<ProcessEngine>,
    net: &mut NetworkStack,
    nic: &mut Option<orbita_hw::network::NetworkDevice>,
    disk: &mut Option<(OrbitaDiskFs, SystemDisk, String)>,
) -> ! {
    let runtime = ShellRuntime::new();
    env.set_var("TERM", "vt100");
    let mut input = SerialInput::default();
    let mut dhcp_logged = false;
    if nic.is_some() {
        net.dhcp_start();
        net.dhcp6_start();
    }
    platform::log_line("Orbita OS: server ready (COM1, HTTP stopped)");
    platform::log("orbita> ");
    loop {
        if let Some(nic) = nic.as_mut() {
            crate::net_irq::poll_link(nic,net,crate::abi::monotonic_ms());
            dhcp_logged &= net.dhcp_bound;
            nic.drain_rx_with(|frame| {
                net.receive(frame);
            });
            if net.dhcp_bound && !dhcp_logged {
                dhcp_logged = true;
                println!("Orbita OS: dhcp bound ok (server)");
            }
        }
        net.tcp_tick(crate::abi::monotonic_ms());
        crate::tcp_echo_service(net);
        if let Some(nic) = nic.as_mut() {
            net.dispatch_tx(|frames, recycle| nic.send_queued_recycling(frames, recycle));
        }
        for _ in 0..32 {
            let byte = match platform::poll_console() {
                Ok(None) => break,
                Ok(byte) => byte,
                Err(_) => None,
            };
            match input.push(byte) {
                Action::None => continue,
                Action::Echo(b) => {
                    platform::echo_byte(b);
                    continue;
                }
                Action::Erase => {
                    platform::log("\x08 \x08");
                    continue;
                }
                Action::Cancel => platform::log_line("^C"),
                Action::Discard => platform::log_line("\nInvalid or overlong command discarded"),
                Action::Submit(line) => {
                    platform::log_line("");
                    if !line.trim().is_empty() {
                        let mut host = KernelShellHost {
                            #[cfg(feature = "test-source-return")]
                            terminal: None,
                            vpn_name: None,
                            preferences: None,
                            background: None,
                            process_engine: procs,
                            net_stack: net,
                            live_nic: nic,
                            system_disk: disk.as_mut().map(|(fs, disk, _)| (fs, disk)),
                        };
                        runtime.execute_line(env, fs, &mut Output, &mut host, &line);
                        if let Some((diskfs, disk, _)) = disk.as_mut() {
                            sync_ram_to_disk(diskfs, disk, fs);
                        }
                    }
                }
            }
            platform::log("orbita> ");
        }
        // The UART has no receive IRQ. Use at most one millisecond of
        // APIC sleep between polls when the e1000 wakeup path was verified.
        if !net.take_network_change() {
            crate::net_irq::idle_serial(nic.as_ref());
        }
    }
}
