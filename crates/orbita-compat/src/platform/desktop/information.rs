//! Fixed-size FILE_INFO_BY_HANDLE_CLASS results for a live desktop file.
use super::*;

const BASIC: u32 = 0;
const STANDARD: u32 = 1;
const BAD_LENGTH: u32 = 24;
const OVERFLOW: u32 = 534;

impl File {
    pub(super) fn information_ex(
        &self,
        mem: &mut Memory,
        home: &DesktopFiles<'_>,
        class: u32,
        at: u64,
        capacity: u32,
    ) -> Result<()> {
        // The two structures have four and two bytes of trailing padding.
        // Stage the complete response before a single checked copyout.
        match class {
            BASIC if capacity < 40 => Err(BAD_LENGTH),
            STANDARD if capacity < 24 => Err(BAD_LENGTH),
            BASIC => {
                let meta = self.read_basic(home)?;
                let mut data = [0; 40];
                for (field, value) in data.chunks_exact_mut(8).zip(times::values(&meta)) {
                    field.copy_from_slice(&value.to_le_bytes());
                }
                // A volume record with no dates contains no change instant.
                // With stored dates, zero Unix nanoseconds is a real instant.
                if meta.times != Default::default() {
                    data[24..32]
                        .copy_from_slice(&times::ticks(meta.times.changed_ns).to_le_bytes());
                }
                data[32..36].copy_from_slice(&attributes(&meta).to_le_bytes());
                store(mem, at, &data)
            }
            STANDARD => {
                // Same permission and lifetime as GetFileSizeEx. Include
                // any space explicitly reserved beyond the end of file.
                let meta = self.description.stat(home).map_err(winerror)?;
                let allocated = meta
                    .blocks
                    .checked_mul(home.block_size().as_u64())
                    .ok_or(OVERFLOW)?;
                if allocated > i64::MAX as u64 || meta.size_bytes > i64::MAX as u64 {
                    return Err(OVERFLOW);
                }
                let deleted = self.description.is_deleted();
                let mut data = [0; 24];
                data[..8].copy_from_slice(&allocated.to_le_bytes());
                data[8..16].copy_from_slice(&meta.size_bytes.to_le_bytes());
                data[16..20].copy_from_slice(&u32::from(!deleted).to_le_bytes());
                data[20] = u8::from(deleted);
                data[21] = u8::from(meta.is_directory());
                store(mem, at, &data)
            }
            _ => Err(INVALID),
        }
    }
}
