//! Metadata belongs to a single immutable copy and never names a host file.
use super::{BAD_HANDLE, Console, Error, Memory, Reply, Result, search};

const INVALID_PARAMETER: u32 = 87;
const VOLUME_NAME_NONE: u32 = 4;
const FILE_NAME_OPENED: u32 = 8;

impl Console {
    pub(in crate::platform) fn document_info(
        &mut self,
        mem: &mut Memory,
        handle: u64,
        out: u64,
    ) -> Result<Reply> {
        if !self.document.live(handle) {
            return self.failure(BAD_HANDLE);
        }
        if out == 0 {
            return self.failure(INVALID_PARAMETER);
        }
        let source = self.document.source.as_ref().ok_or(Error::Service)?;
        let attrs = search::metadata(source);
        // BY_HANDLE_FILE_INFORMATION is 13 DWORDs in either ABI. There is
        // one volume, one snapshot and one link in this invocation. Their
        // local IDs stay fixed even when the private handle is reopened.
        let mut info = [0; 52];
        info[..28].copy_from_slice(&attrs[..28]);
        info[28..32].copy_from_slice(&1u32.to_le_bytes());
        info[32..40].copy_from_slice(&attrs[28..]);
        info[40..44].copy_from_slice(&1u32.to_le_bytes());
        info[48..52].copy_from_slice(&1u32.to_le_bytes());
        mem.write(out, &info)?;
        Ok(Reply::Value(1))
    }

    pub(in crate::platform) fn final_path(
        &mut self,
        mem: &mut Memory,
        [handle, out, capacity, flags]: [u64; 4],
        wide: bool,
    ) -> Result<Reply> {
        if !self.document.live(handle) {
            return self.failure(BAD_HANDLE);
        }
        let flags = flags as u32;
        let capacity = capacity as u32 as usize;
        if flags & !(VOLUME_NAME_NONE | FILE_NAME_OPENED) != 0 || (out == 0 && capacity != 0) {
            return self.failure(INVALID_PARAMETER);
        }
        // No short names, alternate streams or links can distinguish the
        // opened name from the normalized one. GUID and NT forms need a
        // real volume and are deliberately unsupported.
        self.document.check_name()?;
        let source = self.document.source.as_ref().ok_or(Error::Service)?;
        let prefix = if flags & VOLUME_NAME_NONE == 0 {
            r"\\?\C:\"
        } else {
            r"\"
        };
        // Task::with_input accepts at most 128 UTF-8 bytes. The UTF-16
        // representation cannot take more code units than that.
        let mut bytes = [0; (7 + 128 + 1) * 2];
        if source.name.len() > 128 {
            return Err(Error::Limit);
        }
        let (len, width) = if wide {
            let mut units = 0;
            for code in prefix.encode_utf16().chain(source.name.encode_utf16()) {
                bytes[units * 2..units * 2 + 2].copy_from_slice(&code.to_le_bytes());
                units += 1;
            }
            (units, 2)
        } else {
            let len = prefix.len() + source.name.len();
            bytes[..prefix.len()].copy_from_slice(prefix.as_bytes());
            bytes[prefix.len()..len].copy_from_slice(source.name.as_bytes());
            (len, 1)
        };
        // Successful counts exclude NUL. A size probe includes it and
        // does not touch the caller's buffer, even at a guard page.
        if capacity <= len {
            return Ok(Reply::Value((len + 1) as u64));
        }
        mem.write(out, &bytes[..(len + 1) * width])?;
        Ok(Reply::Value(len as u64))
    }
}
