//! Validate the complete EFI image before opening a disk or an emulator.
//! Both execution paths install the same sections at the same guest addresses.
use super::{Devices, Error, Prot, Unicorn};
use object::{Object, ObjectSection, read::pe::PeFile64};
use orbita_proto::vm::*;
use std::io::Read;
use std::path::Path;

struct Segment {
    address: u64,
    span: u64,
    bytes: Vec<u8>,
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
            let mut protection = Prot::READ;
            if characteristics & object::pe::IMAGE_SCN_MEM_EXECUTE != 0 {
                protection |= Prot::EXEC;
                executable |= (address..address + data.len() as u64).contains(&entry);
            }
            if characteristics & object::pe::IMAGE_SCN_MEM_WRITE != 0 {
                protection |= Prot::WRITE;
            }
            segments.push(Segment {
                address,
                span,
                bytes: data.into(),
                protection,
            });
        }
        if !executable {
            return Err("VM entry outside loaded code".into());
        }
        Ok(Self { entry, segments })
    }

    pub(super) fn install(&self, cpu: &mut Unicorn<Devices>) -> Result<(), Error> {
        for segment in &self.segments {
            cpu.mem_map(segment.address, segment.span, segment.protection)?;
            cpu.mem_write(segment.address, &segment.bytes)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
