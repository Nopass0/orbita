//! A whole private v5 command reservation. Limit faults to exact virtual
//! subranges from the parsed plan, including non-identity file offsets.
use super::{EINVAL, ENOMEM, MAP_BASE, Mapping, Member, Memory, PAGE, Rc, Result, extent};
use crate::memory::FileSnapshot;
use core::ops::Range;

impl Memory {
    pub(crate) fn reserve_command(
        &mut self,
        base: u64,
        file: Rc<Member>,
        ranges: impl ExactSizeIterator<Item = (Range<u64>, u32)> + Clone,
    ) -> Result<()> {
        if self.parked != 0 || self.has_primary() || base < MAP_BASE || ranges.len() == 0 {
            return Err(EINVAL);
        }
        let limit = extent(base, file.len as u64)?;
        let region = self.areas.get(self.first(base)).ok_or(ENOMEM)?;
        if region.lo > base
            || region.hi < limit
            || region.backed
            || region.prot != 0
            || region.noexec
            || region.anonymous
            || region.immutable
            || region.file != FileSnapshot::None
            || region.shared.is_some()
        {
            return Err(EINVAL);
        }
        let mut last = 0;
        for (r, rights) in ranges.clone() {
            if !matches!(rights, 1 | 5)
                || r.is_empty()
                || r.start < last
                || r.end > file.len as u64
                || !(r.start | r.end).is_multiple_of(PAGE)
            {
                return Err(EINVAL);
            }
            last = r.end;
        }
        self.areas
            .try_reserve(ranges.len().checked_mul(2).ok_or(ENOMEM)?)
            .map_err(|_| ENOMEM)?;
        for (r, rights) in ranges {
            let i = self.split(base + r.start);
            self.split(base + r.end);
            self.areas[i].immutable = true;
            self.areas[i].prot = rights;
        }
        self.primary = Some(Mapping {
            file,
            base,
            end: base + last,
            #[cfg(feature = "source-reuse")]
            selection: None,
            #[cfg(feature = "source-reuse-stats")]
            publication: None,
        });
        Ok(())
    }

    pub(crate) fn populate_command_header(&mut self, at: u64) -> Result<()> {
        if self.pending_at(at) {
            self.resolve_primary(at, 4)?;
        }
        Ok(())
    }
}
