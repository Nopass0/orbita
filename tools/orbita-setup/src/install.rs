//! Verified blank-disk installation. No formatting, repair or migration of
//! existing installations. A single-use permit binds confirmation to the
//! target, media generation, exact partition sizes and volume identities.
use crate::{
    Error, Result, Volume, buffer, fat,
    media::{Transfer, publish},
    payload::Verified,
    settings::Records,
};
use orbita_fs::{
    diskfs::OrbitaDiskFs,
    provision::{Extent, Layout, MIN_DATA_MIB, Sata},
};
use sha2::{Digest, Sha256};

/// Firmware-derived identity, never a drive number or screen row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Opaque token identifying the block handle within this boot.
    pub handle: usize,
    /// Removable media change IDs must not be ignored even on fixed drives.
    pub generation: u32,
    /// Controller and physical port.
    pub sata: Sata,
    /// Total number of 512 B logical sectors.
    pub sectors: u32,
}

impl Target {
    /// Convert a firmware path to a supported whole disk. The adapter must
    /// also report present, fixed, writable, native 512 B sector media.
    pub fn direct(handle: usize, generation: u32, path: &[u8], sectors: u64) -> Option<Self> {
        let sata = Sata::disk(path)?;
        let sectors = u32::try_from(sectors).ok()?;
        if handle == 0 || Layout::max_data_mib(sectors) < MIN_DATA_MIB {
            return None;
        }
        Some(Self {
            handle,
            generation,
            sata,
            sectors,
        })
    }
}

/// Firmware adapter. Re-read the media identity on every call. The adapter
/// also supplies the bound media ID to each individual block operation.
pub trait Device: Volume {
    /// None when absent, detached, read-only, port changed or media unsupported.
    fn current(&self) -> Option<Target>;

    /// Resolve the disk again after the full scan, before the first write.
    /// Firmware adapters also recheck that its parent controller can be
    /// driven by the installed kernel. Keep this lookup out of the scan loop.
    fn writable_target(&self) -> Option<Target> {
        self.current()
    }
}

/// Exact geometry awaiting explicit user confirmation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Proposal {
    target: Target,
    layout: Layout,
    challenge: [u8; 4],
}

/// Accepted once by [install]. Not cloneable, no default.
pub struct Permit(Proposal);

impl Proposal {
    /// The disk GUID comes from a fresh firmware random sample.
    pub fn new(target: Target, data_mib: u32, id: [u8; 16]) -> Result<Self> {
        let layout = Layout::system(target.sectors, id, data_mib).ok_or(Error::Capacity)?;
        let mut hash = Sha256::new();
        hash.update(target.handle.to_le_bytes());
        hash.update(target.generation.to_le_bytes());
        hash.update([target.sata.device, target.sata.function, target.sata.port]);
        hash.update(target.sectors.to_le_bytes());
        hash.update(data_mib.to_le_bytes());
        hash.update(id);
        let mut challenge = [0; 4];
        for (to, from) in challenge.iter_mut().zip(hash.finalize()) {
            *to = b'0' + from % 10;
        }
        Ok(Self {
            target,
            layout,
            challenge,
        })
    }
    /// Target whose controller, port and capacity are shown at review.
    pub fn target(self) -> Target {
        self.target
    }
    /// Plan shown before any writes.
    pub fn layout(self) -> Layout {
        self.layout
    }
    /// Confirmation digits. This guards against stray clicks, not access control.
    pub fn digits(&self) -> &str {
        core::str::from_utf8(&self.challenge).unwrap()
    }
    /// Bind the response to the exact displayed proposal.
    pub fn confirm(self, input: &str) -> Option<Permit> {
        (input.as_bytes() == self.challenge).then_some(Permit(self))
    }
}

/// Unit and cancellation boundary for the firmware progress display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Read every sector. Stopping here cannot leave a partial installation.
    Scan,
    /// Install, flush and read back the independent boot volume.
    System,
    /// Format OrbitaFS, create the owner and verify the four desktop records.
    Data,
    /// Publish and verify the mirrored GPT.
    Publish,
    /// Everything has been read back successfully.
    Done,
}

/// Progress is measured in thousandths within a phase. Only Scan can be stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// Operation being measured.
    pub phase: Phase,
    /// Work already completed within this operation, from 0 through 1000.
    pub amount: u16,
}
impl Progress {
    fn at(phase: Phase, amount: u16) -> Self {
        Self { phase, amount }
    }
}

fn unchanged(disk: &impl Device, id: Target) -> Result<()> {
    (disk.current() == Some(id))
        .then_some(())
        .ok_or(Error::Changed)
}

fn blank(
    disk: &mut impl Device,
    id: Target,
    progress: &mut impl FnMut(Progress) -> bool,
) -> Result<()> {
    let mut block = buffer(512 * 1024)?;
    let mut at = 0u32;
    loop {
        let step = ((at as u64 * 1000) / u64::from(id.sectors)) as u16;
        if !progress(Progress::at(Phase::Scan, step)) {
            return Err(Error::Cancelled);
        }
        unchanged(disk, id)?;
        if at == id.sectors {
            break;
        }
        let count = (id.sectors - at).min((block.len() / 512) as u32);
        let bytes = &mut block[..count as usize * 512];
        if !disk.read_sectors(at, bytes) {
            return Err(Error::Read);
        }
        // No sampling: a single nonzero byte, including in gaps and the
        // unclaimed tail, rejects the entire operation with zero writes.
        if bytes
            .as_chunks::<8>()
            .0
            .iter()
            .fold(0u64, |v, w| v | u64::from_ne_bytes(*w))
            != 0
        {
            return Err(Error::Occupied);
        }
        at += count;
    }
    // Refresh the ends once more immediately before the first write.
    for at in [0, id.sectors - 1] {
        let mut page = [0; 512];
        if !disk.read_sector(at, &mut page) {
            return Err(Error::Read);
        }
        if page != [0; 512] {
            return Err(Error::Occupied);
        }
    }
    unchanged(disk, id)
}

fn data(
    disk: &mut impl Device,
    area: Extent,
    records: &Records,
    mut report: impl FnMut(u16),
) -> Result<()> {
    {
        let mut device = area.view(disk);
        OrbitaDiskFs::format(&mut device, area.sectors()).map_err(|_| Error::Write)?;
        report(200);
        let mut fs = OrbitaDiskFs::mount_for_device(&mut device, area.sectors().into())
            .map_err(|_| Error::Read)?;
        for (i, (name, bytes)) in records.files().into_iter().enumerate() {
            if !fs.write_file(&mut device, name, bytes) {
                return Err(Error::Write);
            }
            report(300 + i as u16 * 100);
        }
    }
    if !disk.flush() {
        return Err(Error::Write);
    }
    let mut device = area.view(disk);
    let fs = OrbitaDiskFs::mount_for_device(&mut device, area.sectors().into())
        .map_err(|_| Error::Verify)?;
    for (i, (name, bytes)) in records.files().into_iter().enumerate() {
        let got = fs
            .read_file_limited(&mut device, name, bytes.len())
            .ok_or(Error::Read)?;
        if got.as_slice() != bytes {
            return Err(Error::Verify);
        }
        report(700 + i as u16 * 100);
    }
    Ok(())
}

/// Consume the consent once. The device cannot be changed by the progress
/// callback. Return false from the callback to cancel before writing begins.
/// After a write failure the target may contain partial data. Do not retry
/// automatically. A fresh installation requires a completely blank disk.
pub fn install(
    disk: &mut impl Device,
    permit: Permit,
    system: &Verified<'_>,
    records: &Records,
    mut progress: impl FnMut(Progress) -> bool,
) -> Result<()> {
    if system.role() != crate::payload::Role::System {
        return Err(Error::Payload);
    }
    let Proposal { target, layout, .. } = permit.0;
    unchanged(disk, target)?;
    let files = [
        fat::File::boot(system.bytes()),
        fat::File::root(*b"ORBITA  NET", if records.ethernet { b"1" } else { b"0" }),
    ];
    let plan = fat::Plan::new(layout.esp(), &files)?;
    let volume = layout.data().ok_or(Error::Capacity)?;
    let mut transfer = Transfer::new()?;
    blank(disk, target, &mut progress)?;
    progress(Progress::at(Phase::System, 0));
    if disk.writable_target() != Some(target) {
        return Err(Error::Changed);
    }
    transfer.files(disk, &plan, |n| {
        progress(Progress::at(Phase::System, n));
    })?;
    progress(Progress::at(Phase::Data, 0));
    unchanged(disk, target)?;
    data(disk, volume, records, |n| {
        progress(Progress::at(Phase::Data, n));
    })?;
    progress(Progress::at(Phase::Publish, 0));
    unchanged(disk, target)?;
    publish(disk, layout)?;
    unchanged(disk, target)?;
    progress(Progress::at(Phase::Done, 1000));
    Ok(())
}
