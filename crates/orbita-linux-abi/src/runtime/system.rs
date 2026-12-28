//! Report Orbita's actual memory and uptime to ELF tools. CPUID and uname
//! describe the executable ABI. The OS name identifies its real provider.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Machine, Result, Store};
use orbita_abi::system::Ram;

pub(super) mod cpu;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Memory {
    total: u64,
    free: Option<u64>,
}

fn summary() -> String {
    #[cfg(target_os = "orbita")]
    return orbita_sdk::sys::os::info();
    #[cfg(not(feature = "tools"))]
    return crate::kernel::services().map(|s| (s.memory_info)()).unwrap_or_default();
    #[cfg(all(feature = "tools", not(target_os = "orbita")))]
    String::new()
}

impl Memory {
    fn parse(raw: &str) -> Option<Self> {
        let total = match Ram::from_info(raw)? {
            Ram::Installed(kib) | Ram::BootUsable(kib) => kib,
        };
        let free = raw.split('|').find_map(|s| {
            let (key, value) = s.split_once('=')?;
            if key.trim() == "free_kib" {
                value.trim().parse::<u64>().ok().filter(|n| *n <= total)
            } else {
                None
            }
        });
        Some(Self { total, free })
    }

    fn meminfo(self) -> Vec<u8> {
        let mut out = format!("MemTotal:       {:>8} kB\n", self.total);
        if let Some(kib) = self.free {
            out.push_str(&format!(
                "MemFree:        {kib:>8} kB\nMemAvailable:   {kib:>8} kB\n"
            ));
        }
        out.push_str("SwapTotal:             0 kB\nSwapFree:              0 kB\n");
        out.into_bytes()
    }

    fn system(self, secs: u64, procs: u16) -> [u8; 112] {
        let mut data = [0; 112];
        data[..8].copy_from_slice(&secs.to_le_bytes());
        data[32..40].copy_from_slice(&self.total.to_le_bytes());
        data[40..48].copy_from_slice(&self.free.unwrap_or_default().to_le_bytes());
        data[80..82].copy_from_slice(&procs.to_le_bytes());
        data[104..108].copy_from_slice(&1024u32.to_le_bytes());
        data
    }
}

pub(super) fn refresh(fs: &mut Store) {
    if let Some(memory) = Memory::parse(&summary()) {
        fs.insert("/proc/meminfo", memory.meminfo());
        fs.modes.insert("/proc/meminfo".into(), 0o444);
    }
}

pub(super) fn install(fs: &mut Store) {
    cpu::install(fs, cpu::SINGLE);
    fs.insert(
        "/etc/os-release",
        b"NAME=\"Orbita OS\"\nID=orbita\nPRETTY_NAME=\"Orbita OS\"\n".to_vec(),
    );
    fs.modes.insert("/etc/os-release".into(), 0o444);
    for (path, limit) in super::events::inotify::PROC_LIMITS {
        fs.insert(path, format!("{limit}\n").into_bytes());
    }
    refresh(fs);
}

impl Machine<'_> {
    pub(super) fn sysinfo(&mut self, address: u64) -> Result<u64> {
        let memory = Memory::parse(&summary()).ok_or(38)?;
        #[cfg(feature = "tools")]
        let seconds = orbita_sdk::sys::time::now_ms() / 1000;
        #[cfg(not(feature = "tools"))]
        let seconds = (crate::kernel::services().ok_or(38)?.now_ns)() / 1_000_000_000;
        self.vm.write(
            address,
            &memory.system(seconds, self.family.process_count()),
        )?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_comes_from_the_guest_not_the_host_or_heap() {
        let mem = Memory::parse(
            "Orbita | cpus=4 | heap_pages=16384 | ram_kib=2621440 | free_kib=    1452093",
        )
        .unwrap();
        assert_eq!(mem.total, 2621440);
        let info = String::from_utf8(mem.meminfo()).unwrap();
        assert!(info.contains("2621440 kB"));
        assert!(info.contains("1452093 kB"));
        let data = mem.system(12, 3);
        assert_eq!(&data[0..8], &12u64.to_le_bytes());
        assert_eq!(&data[32..40], &2621440u64.to_le_bytes());
        assert_eq!(&data[40..48], &1452093u64.to_le_bytes());
        assert_eq!(&data[80..82], &3u16.to_le_bytes());
        assert_eq!(&data[104..108], &1024u32.to_le_bytes());
    }

    #[test]
    fn unavailable_values_do_not_create_a_fictitious_memory_device() {
        assert_eq!(Memory::parse("heap_pages=65536"), None);
        let old = Memory::parse("usable_kib=65000 | free_kib=70000").unwrap();
        assert_eq!(old.free, None);
        assert!(
            !String::from_utf8(old.meminfo())
                .unwrap()
                .contains("MemFree")
        );
        let mut tree = Store::new();
        install(&mut tree);
        assert!(!tree.files.contains_key("/proc/meminfo"));
        assert!(
            String::from_utf8_lossy(&tree.file("/etc/os-release").unwrap()).contains("ID=orbita")
        );
    }
}
