//! All tasks start and remain without Linux capabilities. capget, prctl
//! and proc status must agree, including after a user namespace change.
use super::Result;

const LAST_CAP: u64 = 40; // CAP_CHECKPOINT_RESTORE
const CAPBSET_READ: u32 = 23;
const CAPBSET_DROP: u32 = 24;
const AMBIENT: u32 = 47;
const IS_SET: u64 = 1;
const RAISE: u64 = 2;
const LOWER: u64 = 3;
const CLEAR_ALL: u64 = 4;

pub(in crate::runtime) struct Sets {
    pub(in crate::runtime) effective: u64,
    pub(in crate::runtime) permitted: u64,
    pub(in crate::runtime) inheritable: u64,
    pub(in crate::runtime) bounding: u64,
    pub(in crate::runtime) ambient: u64,
}

pub(in crate::runtime) const EMPTY: Sets = Sets {
    effective: 0,
    permitted: 0,
    inheritable: 0,
    bounding: 0,
    ambient: 0,
};

impl Sets {
    // Version 1 uses just the first three u32s. Versions 2 and 3 append
    // the high halves in the same order, rather than packing three u64s.
    pub(super) fn record(&self) -> [u8; 24] {
        let mut data = [0; 24];
        for (i, set) in [self.effective, self.permitted, self.inheritable]
            .iter()
            .enumerate()
        {
            let value = set.to_le_bytes();
            let start = i * 4;
            data[start..start + 4].copy_from_slice(&value[..4]);
            data[start + 12..start + 16].copy_from_slice(&value[4..]);
        }
        data
    }
}

pub(in crate::runtime) fn prctl(
    option: u32,
    action: u64,
    bit: u64,
    arg4: u64,
    arg5: u64,
) -> Result<u64> {
    match option {
        CAPBSET_READ if action <= LAST_CAP => Ok((EMPTY.bounding >> action) & 1),
        // Linux checks CAP_SETPCAP first, even if the bit is already clear.
        CAPBSET_DROP => Err(1),
        AMBIENT if arg4 == 0 && arg5 == 0 => match action {
            CLEAR_ALL if bit == 0 => Ok(0),
            IS_SET if bit <= LAST_CAP => Ok((EMPTY.ambient >> bit) & 1),
            // Neither the permitted nor inheritable set can grant a bit.
            RAISE if bit <= LAST_CAP => Err(1),
            // Removing a bit from an empty set is idempotent.
            LOWER if bit <= LAST_CAP => Ok(0),
            _ => Err(22),
        },
        _ => Err(22),
    }
}

#[cfg(test)]
mod tests;
