//! Linux FIONREAD / SIOCINQ. The argument points to a four-byte int.
//! Reading the count never consumes the associated file or event.
use super::{Machine, Result};

impl Machine<'_> {
    pub(super) fn fionread(&mut self, fd: i32, at: u64) -> Result<u64> {
        let d = self.fd(fd)?;
        if d.status() & 0x20_0000 != 0 {
            return Err(9);
        }
        let value = if let Some(result) = self.events.unread(fd, self.family.root_owner().is_some())
        {
            result? as i32
        } else {
            if d.directory.is_some()
                || d.proc_data.is_some()
                || d.audio.is_some()
                || d.console()
                || matches!(
                    d.path.as_str(),
                    "/dev/zero" | "/dev/null" | "/dev/random" | "/dev/urandom"
                )
            {
                return Err(25);
            }
            // Linux narrows i_size - f_pos to a signed int. A seek past
            // EOF can thus return a negative count with a successful ioctl.
            self.descriptor_len(fd)?.wrapping_sub(d.offset.get()) as i32
        };
        self.vm.write(at, &value.to_le_bytes())?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
