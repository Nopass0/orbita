//! Validate the complete EFI image before opening a disk or an emulator.
//! Both execution paths install the same sections at the same guest addresses.
use super::Error;
#[cfg(feature = "software")]
use super::{Prot, Unicorn};
use object::{Object, ObjectSection, read::pe::PeFile64};
use orbita_proto::vm::*;
use std::io::Read;
use std::path::Path;

struct Segment {
    address: u64,
    span: u64,
    bytes: Vec<u8>,
    #[cfg(feature = "software")]
    protection: Prot,
}

pub(super) struct Image {
    pub(super) entry: u64,
    segments: Vec<Segment>,
}

impl Image {
    pub(super) fn load(kernel: &Path) -> Result<Self, Error> {
        let file = std::fs::File::open(kernel)?;
        if !file.metadata()?.is_file() {
            return Err("expected a kernel file".into());
        }
        let mut bytes = Vec::new();
        file.take(IMAGE_LIMIT + 1).read_to_end(&mut bytes)?;
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() as u64 > IMAGE_LIMIT {
            return Err("kernel image too large".into());
        }
        let pe = PeFile64::parse(bytes)?;
        if pe.architecture() != object::Architecture::X86_64
            || pe.relative_address_base() != IMAGE_BASE
        {
            return Err("expected an x86-64 Orbita kernel at its preferred address".into());
        }
        let entry = pe
            .exports()?
            .into_iter()
            .find(|e| e.name() == ENTRY)
            .ok_or("kernel lacks orbita_vm_boot_v1, rebuild with cargo kernel --locked")?
            .address();
        let mut segments = Vec::<Segment>::new();
        let mut executable = false;
        for section in pe.sections() {
            let address = section.address();
            let len = section.size();
            if len == 0 {
                continue;
            }
            let end = address.checked_add(len).ok_or("invalid PE section")?;
            if address < IMAGE_BASE || end > IMAGE_BASE + IMAGE_LIMIT || address % 4096 != 0 {
                return Err("section outside aligned guest kernel memory".into());
            }
            let span = len.next_multiple_of(4096);
            if segments
                .iter()
                .any(|s| address < s.address + s.span && s.address < address + span)
            {
                return Err("overlapping guest kernel sections".into());
            }
            let data = section.data()?;
            if data.len() as u64 > len {
                return Err("invalid section data length".into());
            }
            let object::SectionFlags::Coff { characteristics } = section.flags() else {
                return Err("invalid PE section flags".into());
            };
            #[cfg(feature = "software")]
            let mut protection = Prot::READ;
            if characteristics & object::pe::IMAGE_SCN_MEM_EXECUTE != 0 {
                #[cfg(feature = "software")]
                {
                    protection |= Prot::EXEC;
                }
                executable |= (address..address + data.len() as u64).contains(&entry);
            }
            #[cfg(feature = "software")]
            if characteristics & object::pe::IMAGE_SCN_MEM_WRITE != 0 {
                protection |= Prot::WRITE;
            }
            segments.push(Segment {
                address,
                span,
                bytes: data.into(),
                #[cfg(feature = "software")]
                protection,
            });
        }
        if !executable {
            return Err("VM entry outside loaded code".into());
        }
        Ok(Self { entry, segments })
    }

    #[cfg(all(
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ))]
    pub(super) fn prepare_hardware(
        &self,
        devices: &super::Devices,
        low: &mut [u8],
        high: &mut [u8],
    ) -> Result<(), Error> {
        if low.len() != RAM_END as usize || high.len() != IMAGE_LIMIT as usize {
            return Err("incorrect guest RAM size".into());
        }
        tables(low);
        let seed = super::entropy::fresh()?;
        low[SEED_BUFFER as usize..SEED_BUFFER as usize + SEED_SIZE].copy_from_slice(&*seed);
        drop(seed);
        low[ADAPTER_NAME as usize..ADAPTER_NAME as usize + 256]
            .copy_from_slice(&devices.adapter_name());
        for segment in &self.segments {
            // Validated in parse(). The backend has zeroed both memory slots.
            let off = (segment.address - IMAGE_BASE) as usize;
            high[off..off + segment.bytes.len()].copy_from_slice(&segment.bytes);
        }
        Ok(())
    }

    #[cfg(feature = "software")]
    pub(super) fn install<T>(&self, cpu: &mut Unicorn<T>) -> Result<(), Error> {
        for segment in &self.segments {
            cpu.mem_map(segment.address, segment.span, segment.protection)?;
            cpu.mem_write(segment.address, &segment.bytes)?;
        }
        Ok(())
    }
}

/// Initial identity mapping. The second-level page tables still restrict
/// the guest to the private low RAM and kernel slots. The guest replaces
/// this GDT during architecture initialization.
#[cfg(any(
    test,
    all(
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    )
))]
fn tables(low: &mut [u8]) {
    use super::{GDT, GDT_LIMIT, PML4};
    const PAGE: u64 = 4096;
    const PDPT: u64 = PML4 + PAGE;
    let mut entry = |addr: u64, value: u64| {
        low[addr as usize..addr as usize + 8].copy_from_slice(&value.to_le_bytes());
    };
    entry(PML4, PDPT | 3);
    for gib in 0..6 {
        let pd = PDPT + PAGE * (gib + 1);
        entry(PDPT + gib * 8, pd | 3);
        for n in 0..512 {
            entry(pd + n * 8, ((gib * 512 + n) << 21) | 0x83);
        }
    }
    const {
        assert!(GDT_LIMIT == 3 * 8 - 1 && PDPT + PAGE * 7 <= GDT);
    }
    entry(GDT, 0);
    entry(GDT + 8, 0x00af_9b00_0000_ffff);
    entry(GDT + 16, 0x00cf_9300_0000_ffff);
}

#[cfg(test)]
mod tests {
    #[test]
    fn boot_tables_cover_low_and_high_ram_without_overlapping_mailboxes() {
        use super::super::{GDT, PML4};
        use orbita_proto::vm::*;
        let mut low = vec![0; GDT as usize + 24];
        super::tables(&mut low);
        let entry = |addr: u64| {
            u64::from_le_bytes(low[addr as usize..addr as usize + 8].try_into().unwrap())
        };
        let pdpt = entry(PML4) - 3;
        for addr in [
            0,
            FRAME,
            STACK_TOP - 40,
            RAM_END - 1,
            IMAGE_BASE,
            IMAGE_BASE + IMAGE_LIMIT - 1,
        ] {
            let pd = entry(pdpt + 8 * (addr >> 30)) - 3;
            assert_eq!(
                entry(pd + 8 * ((addr >> 21) & 511)),
                (addr & !0x1f_ffff) | 0x83
            );
        }
        assert_eq!(entry(pdpt + 6 * 8), 0);
        assert_eq!(entry(GDT + 8), 0x00af_9b00_0000_ffff);
        assert!(low[..PML4 as usize].iter().all(|&b| b == 0));
    }

    #[test]
    fn invalid_efi_never_provisions_a_volume() {
        let dir = std::env::temp_dir().join(format!("orbita-vm-efi-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("guest.efi");
        let disk = dir.join("guest.img");
        std::fs::write(&file, b"This is not a boot image").unwrap();
        assert!(super::super::boot(&file, &disk, Default::default()).is_err());
        assert!(!disk.exists());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
