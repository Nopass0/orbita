//! Describe the CPUs the scheduler actually makes available to this process.
//! A verification helper does not run user tasks. The topology represents
//! schedulable slots (one virtual package), not motherboard/APIC identifiers.
use super::{Machine, Store};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::store::Bytes;
use alloc::rc::Rc;
use core::{arch::x86_64::__cpuid, fmt::Write};

pub(in crate::runtime) const INFO: &str = "/proc/cpuinfo";
pub(super) const SINGLE: u64 = 1;
const ROOT: &str = "/sys/devices/system/cpu";

impl Machine<'_> {
    pub(in crate::runtime) fn affinity_mask(&self) -> u64 {
        #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
        if self.parallel.enabled() {
            return 3;
        }
        SINGLE
    }

    // Query CPUID only when a program actually opens the proc file.
    pub(in crate::runtime) fn cpu_snapshot(&self) -> Bytes {
        Rc::new(cpuinfo(self.affinity_mask()).into())
    }
}

pub(in crate::runtime) fn list(mask: u64) -> &'static str {
    debug_assert!(matches!(mask, 1 | 3));
    if mask == SINGLE { "0" } else { "0-1" }
}

pub(in crate::runtime) fn install(fs: &mut Store, mask: u64) {
    debug_assert!(matches!(mask, 1 | 3));
    let cpus = mask.count_ones();
    let list = format!("{}\n", list(mask));
    // The same private Store may be reused for another command. The first
    // slice confirms parallel availability before entering user mode.
    if mask == SINGLE && fs.dirs.contains("/sys/devices/system/cpu/cpu1") {
        let cpu = "/sys/devices/system/cpu/cpu1";
        fs.files
            .retain(|s, _| !s.starts_with("/sys/devices/system/cpu/cpu1/"));
        fs.dirs
            .retain(|s| s != cpu && !s.starts_with("/sys/devices/system/cpu/cpu1/"));
    }
    fs.insert(INFO, Vec::new());
    for file in ["possible", "present", "online"] {
        fs.insert(&format!("{ROOT}/{file}"), list.as_bytes().to_vec());
    }
    fs.insert(
        &format!("{ROOT}/kernel_max"),
        format!("{}\n", cpus - 1).into_bytes(),
    );
    fs.insert(&format!("{ROOT}/offline"), b"\n".to_vec());
    for cpu in 0..cpus {
        let path = format!("{ROOT}/cpu{cpu}/topology");
        for (name, value) in [("physical_package_id", 0), ("core_id", cpu)] {
            fs.insert(&format!("{path}/{name}"), format!("{value}\n").into_bytes());
        }
        for (name, bits) in [
            ("thread_siblings", 1 << cpu),
            ("core_cpus", 1 << cpu),
            ("core_siblings", mask),
            ("package_cpus", mask),
        ] {
            let ids = if bits == mask {
                list.to_string()
            } else {
                format!("{cpu}\n")
            };
            fs.insert(
                &format!("{path}/{name}"),
                format!("{bits:08x}\n").into_bytes(),
            );
            fs.insert(&format!("{path}/{name}_list"), ids.into_bytes());
        }
    }
}

fn signature(eax: u32) -> (u32, u32, u32) {
    let base = (eax >> 8) & 15;
    let family = if base == 15 {
        base + ((eax >> 20) & 255)
    } else {
        base
    };
    let model = ((eax >> 4) & 15)
        | if matches!(base, 6 | 15) {
            (eax >> 12) & 0xf0
        } else {
            0
        };
    (family, model, eax & 15)
}

fn printable(words: &[u32]) -> String {
    words
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .take_while(|&b| b != 0)
        .map(|b| {
            if b.is_ascii_graphic() {
                char::from(b)
            } else {
                ' '
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

// Only name features that can be used without additional extended state.
// In particular CPUID alone does not establish AVX availability.
fn flags(edx: u32, ecx: u32) -> String {
    let mut names = String::new();
    for (bits, features) in [
        (
            edx,
            &[
                (0, "fpu"),
                (4, "tsc"),
                (8, "cx8"),
                (15, "cmov"),
                (19, "clflush"),
                (23, "mmx"),
                (24, "fxsr"),
                (25, "sse"),
                (26, "sse2"),
            ][..],
        ),
        (
            ecx,
            &[
                (0, "pni"),
                (1, "pclmulqdq"),
                (9, "ssse3"),
                (13, "cx16"),
                (19, "sse4_1"),
                (20, "sse4_2"),
                (22, "movbe"),
                (23, "popcnt"),
                (25, "aes"),
            ][..],
        ),
    ] {
        for &(bit, name) in features {
            if bits & (1u32 << bit) != 0 {
                names.push(' ');
                names.push_str(name);
            }
        }
    }
    names
}

fn cpuinfo(mask: u64) -> Vec<u8> {
    let vendor = __cpuid(0);
    let id = printable(&[vendor.ebx, vendor.edx, vendor.ecx]);
    let leaf = __cpuid(1);
    let (family, model, stepping) = signature(leaf.eax);
    let mut brand = String::new();
    if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
        let mut words = [0; 12];
        for (i, chunk) in words.chunks_exact_mut(4).enumerate() {
            let p = __cpuid(0x8000_0002 + i as u32);
            chunk.copy_from_slice(&[p.eax, p.ebx, p.ecx, p.edx]);
        }
        brand = printable(&words);
    }
    let features = flags(leaf.edx, leaf.ecx);
    let count = mask.count_ones();
    let mut data = String::new();
    for cpu in 0..count {
        let _ = writeln!(
            data,
            "processor\t: {cpu}\nvendor_id\t: {id}\ncpu family\t: {family}\nmodel\t\t: {model}"
        );
        if !brand.is_empty() {
            let _ = writeln!(data, "model name\t: {brand}");
        }
        let _ = writeln!(
            data,
            "stepping\t: {stepping}\nphysical id\t: 0\nsiblings\t: {count}\ncore id\t\t: {cpu}\ncpu cores\t: {count}\nflags\t\t:{features}\n"
        );
    }
    data.into_bytes()
}

#[cfg(test)]
mod tests;
