//! Pure image construction. The host entry accepts only a new regular file.
use crate::{
    Error, Result, Volume, fat,
    payload::{Manifest, Role, SIZE, x64_efi},
};
use orbita_fs::provision::Layout;

const CHUNK: usize = 512 * 1024;

/// A setup bundle checked before the output file is opened.
pub struct Kit<'a> {
    layout: Layout,
    files: [fat::File<'a>; 3],
}

impl<'a> Kit<'a> {
    /// The host generates a fresh GPT GUID. The loader embeds the expected
    /// lengths and digests, therefore stale or swapped payloads are rejected.
    pub fn new(id: [u8; 16], loader: &'a [u8], demo: &'a [u8], system: &'a [u8]) -> Result<Self> {
        if ![loader, demo, system].iter().all(|b| x64_efi(b)) || demo == system {
            return Err(Error::Payload);
        }
        let matches = loader
            .windows(SIZE)
            .filter(|w| w.starts_with(b"OrbitaSetup-v1\0\0"))
            .any(|record| {
                let manifest = Manifest(record.try_into().unwrap());
                manifest.check(Role::Demo, demo).is_ok()
                    && manifest.check(Role::System, system).is_ok()
            });
        if !matches {
            return Err(Error::Payload);
        }
        let layout = Layout::setup(id).ok_or(Error::Entropy)?;
        let files = [
            fat::File::boot(loader),
            fat::File::root(*b"DEMO    EFI", demo),
            fat::File::root(*b"SYSTEM  EFI", system),
        ];
        fat::Plan::new(layout.esp(), &files)?;
        Ok(Self { layout, files })
    }
    /// Required exact file length in bytes.
    pub fn bytes(&self) -> u64 {
        u64::from(self.layout.sectors()) * 512
    }

    /// Write to a new, zero-filled image of exactly [Self::bytes] bytes.
    /// The caller owns the image. The installer never calls this method.
    pub fn write_image<D: Volume>(&self, disk: &mut D) -> Result<()> {
        let plan = fat::Plan::new(self.layout.esp(), &self.files)?;
        let mut transfer = Transfer::new()?;
        transfer.files(disk, &plan, |_| {})?;
        publish(disk, self.layout)
    }
}

/// A bounded readback buffer reused for every file and table.
pub(crate) struct Transfer(alloc::vec::Vec<u8>);
impl Transfer {
    pub(crate) fn new() -> Result<Self> {
        Ok(Self(crate::buffer(CHUNK)?))
    }
    pub(crate) fn files<D: Volume>(
        &mut self,
        disk: &mut D,
        plan: &fat::Plan,
        mut progress: impl FnMut(u16),
    ) -> Result<()> {
        for verify in [false, true] {
            let total = plan.written_sectors();
            let mut done = 0;
            plan.visit(|at, bytes| {
                for (i, part) in bytes.chunks(CHUNK).enumerate() {
                    let offset = at + (i * (CHUNK / 512)) as u32;
                    if verify {
                        let got = &mut self.0[..part.len()];
                        if !disk.read_sectors(offset, got) {
                            return Err(Error::Read);
                        }
                        if got != part {
                            return Err(Error::Verify);
                        }
                    } else if !disk.write_sectors(offset, part) {
                        return Err(Error::Write);
                    }
                    done += part.len() as u32 / 512;
                    progress(
                        u16::from(verify) * 500
                            + ((u64::from(done) * 500) / u64::from(total)) as u16,
                    );
                }
                Ok(())
            })?;
            debug_assert_eq!(done, total);
            if !verify && !disk.flush() {
                return Err(Error::Write);
            }
        }
        Ok(())
    }
}

pub(crate) fn publish<D: Volume>(disk: &mut D, layout: Layout) -> Result<()> {
    layout.metadata(|at, b| {
        if !disk.write_sectors(at, b) || !disk.flush() {
            return Err(Error::Write);
        }
        Ok(())
    })?;
    if !layout.matches(disk) {
        return Err(Error::Verify);
    }
    Ok(())
}
