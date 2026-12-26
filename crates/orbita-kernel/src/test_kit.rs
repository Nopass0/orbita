//! Read-only observations for the explicitly selected engineering image.
//! Only existing firmware data and driver snapshots are used. In particular
//! demo boot does not open a disk to find its identity or free space.
use crate::boot::FirmwareOutputs;
use alloc::{format, string::String};
use core::fmt::Write;
use orbita_drivers::{BindReport, BindStatus};
use orbita_fs::MemoryVolume;
use orbita_hw::network::NetworkDevice;
use orbita_video::FramebufferInfo;

const LIMIT: usize = 64 * 1024;

pub(crate) struct Machine<'a> {
    pub(crate) outputs: &'a FirmwareOutputs,
    pub(crate) primary: FramebufferInfo,
    pub(crate) drivers: &'a BindReport,
    pub(crate) pci: &'a orbita_hw::PciInventory,
    pub(crate) processors: u32,
    pub(crate) installed: Option<u64>,
    pub(crate) available: u64,
    pub(crate) battery: Option<orbita_mobile::Battery>,
    pub(crate) sectors: Option<u64>,
}

fn cpu() -> String {
    use core::arch::x86_64::__cpuid;
    let mut brand = [0u8; 48];
    if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
        for (i, word) in brand.chunks_exact_mut(16).enumerate() {
            let id = __cpuid(0x8000_0002 + i as u32);
            for (slot, n) in word
                .chunks_exact_mut(4)
                .zip([id.eax, id.ebx, id.ecx, id.edx])
            {
                slot.copy_from_slice(&n.to_le_bytes());
            }
        }
    }
    let name = field(core::str::from_utf8(&brand).unwrap_or_default());
    if name.is_empty() {
        String::from("x86-64")
    } else {
        name
    }
}

fn field(value: &str) -> String {
    value
        .chars()
        .filter(|&c| c != '|' && !c.is_control())
        .take(120)
        .collect::<String>()
        .trim()
        .into()
}

fn line(out: &mut String, group: &str, label: &str, detail: core::fmt::Arguments<'_>) {
    if out.len() >= LIMIT {
        return;
    }
    let start = out.len();
    let _ = writeln!(out, "{group} | {label} | {detail}");
    if out.len() > LIMIT {
        out.truncate(start);
    }
}

impl Machine<'_> {
    pub(crate) fn record(&self, fs: &mut MemoryVolume, nic: Option<&NetworkDevice>) {
        let mut out = String::new();
        line(
            &mut out,
            "CPU",
            &cpu(),
            format_args!("x86-64 · {} online", self.processors),
        );
        if let Some(total) = self.installed {
            line(
                &mut out,
                "Memory",
                "SMBIOS",
                format_args!("{} MiB", total >> 20),
            );
        }
        line(
            &mut out,
            "Memory",
            "UEFI",
            format_args!("{} MiB usable at boot", self.available >> 20),
        );
        for (id, h) in self.outputs.heads().enumerate() {
            let panel = h.panel;
            let size = panel.preferred();
            let name = panel
                .bytes()
                .and_then(orbita_video::edid::capabilities)
                .map(|c| field(&c.name))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("GOP {}", id + 1));
            let description = match size {
                Some((x, y)) => format!("EDID {x}×{y}"),
                None if panel.bytes().is_some() => String::from("EDID"),
                None => String::from("EDID unavailable"),
            };
            line(
                &mut out,
                "Display",
                &name,
                format_args!(
                    "{}×{} · {:?} · stride {} · {description}",
                    h.fb.width, h.fb.height, h.fb.format, h.fb.stride
                ),
            );
        }
        if self.outputs.heads().next().is_none() {
            line(
                &mut out,
                "Display",
                "Orbita VM",
                format_args!(
                    "{}×{} · {:?}",
                    self.primary.width, self.primary.height, self.primary.format
                ),
            );
        }
        if let Some(sectors) = self.sectors {
            line(
                &mut out,
                "Storage",
                "OrbitaFS",
                format_args!("{} MiB · 512 B", sectors / 2048),
            );
        } else if cfg!(feature = "live-usb-ram-only") {
            line(
                &mut out,
                "Storage",
                "Demo",
                format_args!("RAM · internal disks not mounted"),
            );
        }
        if let Some(b) = self.battery {
            line(
                &mut out,
                "Power",
                "Battery",
                format_args!("{}% · {:?} · {:?}", b.percent, b.direction, b.source),
            );
        }
        // Static controller names and bind status must survive link refreshes.
        // Both groups are displayed under Network in the Devices app.
        crate::drivers::ethernet_inventory(self.pci, self.drivers, nic, |name, detail| {
            line(&mut out, "Ethernet", name, format_args!("{detail}"));
        });
        for record in &self.drivers.records {
            let label = field(record.driver);
            let status = match &record.status {
                BindStatus::Bound => String::from("active"),
                BindStatus::AttachFailed(reason) => format!("attach failed · {}", field(reason)),
                BindStatus::StartFailed(reason) => format!("start failed · {}", field(reason)),
            };
            line(
                &mut out,
                "Driver",
                &label,
                format_args!("{} · {status}", field(&record.device)),
            );
        }
        let _ = fs.replace_file_path("/proc/hardware.txt", add_network(out, nic).as_bytes());
        let _ = fs.replace_file_path("/proc/usb.txt", crate::usb::devices().as_bytes());
    }
}

fn add_network(mut data: String, nic: Option<&NetworkDevice>) -> String {
    if let Some(nic) = nic {
        let (vendor, device) = nic.pci_id();
        let state = match (nic.link_up(), nic.speed_mbps()) {
            (false, _) => String::from("no carrier"),
            (true, 0) => String::from("link up"),
            (true, n) => format!("{n} Mbit/s"),
        };
        line(
            &mut data,
            "Network",
            nic.label(),
            format_args!("{vendor:04x}:{device:04x} · {state}"),
        );
    } else {
        line(
            &mut data,
            "Network",
            "Ethernet",
            format_args!("no active PCI driver"),
        );
    }
    data
}

/// Refresh upon explicit inspection only. Never poll buses from a paint pass.
pub(crate) fn current(
    path: &str,
    fs: &mut MemoryVolume,
    nic: Option<&NetworkDevice>,
) -> Option<alloc::vec::Vec<u8>> {
    match path {
        "/proc/usb.txt" => Some(crate::usb::devices().into_bytes()),
        "/proc/hardware.txt" => {
            let meta = fs.metadata_literal_file(path).ok()?;
            if meta.size_bytes > LIMIT as u64 {
                return None;
            }
            let text = String::from_utf8(fs.read_file_path(path).ok()?).ok()?;
            let mut result = String::new();
            for entry in text.lines().filter(|line| !line.starts_with("Network | ")) {
                let _ = writeln!(result, "{entry}");
            }
            Some(add_network(result, nic).into_bytes())
        }
        _ => None,
    }
}
