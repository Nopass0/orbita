//! Win64 timestamps use the same open description as ReadFile. Never
//! reopen a name after a move, replacement or unlink.
use super::*;
use crate::platform::clock::FILETIME_EPOCH;

const NOT_SUPPORTED: u32 = 50;
const IO_ERROR: u32 = 1117;

pub(super) fn ticks(ns: i64) -> u64 {
    // Round negative Unix fractions down, so -1 ns maps to the tick
    // preceding January 1970.
    (FILETIME_EPOCH as i64 + ns.div_euclid(100)) as u64
}

pub(super) fn values(meta: &InodeMetadata) -> [u64; 3] {
    // The volume has no separate birth timestamp.
    [
        0,
        meta.times.accessed_ns.map_or(0, ticks),
        meta.times.modified_ns.map_or(0, ticks),
    ]
}

fn value(mem: &Memory, ptr: u64) -> Result<Option<u64>> {
    if ptr == 0 {
        return Ok(None);
    }
    match mem.number(ptr, 8).map_err(|_| ADDRESS)? {
        0 => Ok(None),
        // Suppressing automatic updates until close is a distinct operation.
        u64::MAX => Err(NOT_SUPPORTED),
        ticks => Ok(Some(ticks)),
    }
}

fn nanos(ticks: Option<u64>) -> Result<Option<i64>> {
    ticks
        .map(|n| {
            let ns = (i128::from(n) - i128::from(FILETIME_EPOCH)) * 100;
            i64::try_from(ns).map_err(|_| INVALID)
        })
        .transpose()
}

impl File {
    pub(super) fn read_basic(&self, home: &DesktopFiles<'_>) -> Result<InodeMetadata> {
        if !self.read_attributes {
            return Err(DENIED);
        }
        self.description
            .check_access(home, AccessRequest::READ)
            .map_err(winerror)?;
        self.description.stat(home).map_err(winerror)
    }

    pub(super) fn get_times(
        &self,
        mem: &mut Memory,
        home: &DesktopFiles<'_>,
        outputs: [u64; 3],
    ) -> Result<()> {
        let meta = self.read_basic(home)?;
        // The process is stopped. Before publishing any field, check all
        // destinations by writing back their current bits. A single output
        // already has the host's all-or-nothing 8-byte write guarantee.
        if outputs.iter().filter(|&&ptr| ptr != 0).count() > 1 {
            for ptr in outputs.into_iter().filter(|&ptr| ptr != 0) {
                let previous = mem.number(ptr, 8).map_err(|_| ADDRESS)?;
                store(mem, ptr, &previous.to_le_bytes())?;
            }
        }
        for (ptr, ticks) in outputs.into_iter().zip(values(&meta)) {
            if ptr != 0 {
                store(mem, ptr, &ticks.to_le_bytes())?;
            }
        }
        Ok(())
    }

    pub(super) fn set_times(
        &self,
        mem: &Memory,
        home: &mut DesktopFiles<'_>,
        [birth, access, write]: [u64; 3],
    ) -> Result<()> {
        if !self.write_attributes {
            return Err(DENIED);
        }
        self.description
            .check_access(home, AccessRequest::WRITE)
            .map_err(winerror)?;
        if value(mem, birth)?.is_some() {
            return Err(NOT_SUPPORTED);
        }
        // Read and validate the whole request before changing the inode.
        let chosen = [nanos(value(mem, access)?)?, nanos(value(mem, write)?)?];
        if chosen == [None; 2] {
            return Ok(());
        }
        let now = mem
            .clock_source()
            .map_err(|_| IO_ERROR)?
            .unix_nanos()
            .and_then(|n| i64::try_from(n).ok())
            .ok_or(IO_ERROR)?;
        self.description
            .set_times(home, now, Some(chosen))
            .map_err(winerror)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_signed_filetime_conversion() {
        assert_eq!(nanos(None), Ok(None));
        assert_eq!(nanos(Some(FILETIME_EPOCH)), Ok(Some(0)));
        assert_eq!(nanos(Some(FILETIME_EPOCH - 1)), Ok(Some(-100)));
        let limit = (i64::MAX / 100) as u64;
        for tick in [FILETIME_EPOCH - limit, FILETIME_EPOCH + limit] {
            assert_eq!(
                nanos(Some(tick)).unwrap().unwrap().unsigned_abs(),
                limit * 100
            );
        }
        for tick in [
            1,
            FILETIME_EPOCH - limit - 1,
            FILETIME_EPOCH + limit + 1,
            u64::MAX,
        ] {
            assert_eq!(nanos(Some(tick)), Err(INVALID));
        }
    }
}
