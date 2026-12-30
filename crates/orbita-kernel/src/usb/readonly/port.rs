//! Use the port samples already taken inside Device::bulk_stage. Retain
//! the post-copy read for every input. Never carry a sample across stages.
use super::{Device, Host, Result};

// Preserve the original comparison. Its switch alone never affects
// the paired production profile, staged CSW or multi-buffer reads.
pub(super) const ACTIVE_PATH: bool = !cfg!(any(
    feature = "desktop-usb-pair",
    feature = "desktop-r128",
    feature = "desktop-usb-csw",
    feature = "desktop-csw-profile",
));

#[cfg(feature = "desktop-usb-pair-port")]
mod reads;
#[cfg(feature = "desktop-usb-pair-port")]
pub(super) use reads::Reads;

pub(super) enum Stage<'a> {
    Command(&'a [u8]),
    Input(&'a mut [u8]),
}

pub(super) fn issue(
    device: &mut Device,
    host: &mut Host,
    stage: Stage<'_>,
    work: Option<&mut dyn FnMut()>,
) -> Result<usize> {
    complete(&mut (device, host), stage, work)
}

// One implementation for hardware. No arbitrary USB control, endpoint
// switch or stage-spanning callback can be substituted for Device::bulk.
trait Port {
    fn guarded(&mut self, stage: Stage<'_>, work: Option<&mut dyn FnMut()>) -> Result<usize>;
    fn failed(&self) -> bool;
    fn attached(&self) -> bool;
}

impl Port for (&mut Device, &mut Host) {
    fn guarded(&mut self, stage: Stage<'_>, work: Option<&mut dyn FnMut()>) -> Result<usize> {
        // Before submitting, check_storage samples PORTSC (including
        // sticky CSC), host state, and both pipes. bulk_stage checks
        // PORTSC again on completion, before reactivating the pipe.
        match stage {
            Stage::Command(cbw) => self.0.bulk(self.1, Some(cbw), None, None),
            Stage::Input(dst) => self.0.bulk(self.1, None, Some(dst), work),
        }
    }

    fn failed(&self) -> bool {
        self.1.failed
    }

    fn attached(&self) -> bool {
        self.0.attached(self.1)
    }
}

fn complete(
    bus: &mut impl Port,
    stage: Stage<'_>,
    work: Option<&mut dyn FnMut()>,
) -> Result<usize> {
    let copies = matches!(stage, Stage::Input(_));
    let count = bus.guarded(stage, work)?;
    // No code after the command's completion check touches DMA, invokes
    // callbacks or changes the route. For data and status the CPU has
    // just copied out of DMA. Sample PORTSC again even for short input.
    if bus.failed() || copies && !bus.attached() {
        return Err("USB storage changed during transfer");
    }
    // Disk checks the exact count, tag, residue and CSW before admission.
    Ok(count)
}

#[cfg(test)]
mod tests;
