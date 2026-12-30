//! Timings belong to one Application launch. Running a clock service and
//! storing both words are separate native traps. Bind the store to the
//! exact sample taken by that invocation, even for non-monotonic clocks.
use super::*;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Phase {
    #[default]
    Inactive,
    Waiting(usize),
    Sampled(usize, i64),
}

impl Values {
    pub(in crate::activity) fn begin_clocks(&mut self, p: &Program) -> Result<()> {
        let cells = self.startup_owner(p)?;
        if cells.clock != Phase::Inactive {
            return Err(Bad);
        }
        cells.clock = Phase::Waiting(0);
        Ok(())
    }

    pub(in crate::activity) fn sample_clock(
        &mut self,
        p: &Program,
        f: &Frame,
        sample: Value,
    ) -> Result<()> {
        if self.0.as_ref().is_none_or(|c| c.clock == Phase::Inactive) {
            return Ok(());
        }
        let app = p.application.as_ref().ok_or(Bad)?;
        let cells = self.startup_owner(p)?;
        let (Phase::Waiting(next), Value::Long(n)) = (cells.clock, sample) else {
            return Err(Bad);
        };
        if f.member.is_some()
            || f.component.is_some()
            || app.clock_stores.get(next) != Some(&(f.method, f.ip.checked_add(2).ok_or(Bad)?))
        {
            return Err(Bad);
        }
        cells.clock = Phase::Sampled(next, n);
        Ok(())
    }

    pub(super) fn write_clock(
        &mut self,
        p: &Program,
        f: &Frame,
        slot: usize,
        reg: u8,
    ) -> Result<()> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let cells = self.startup_owner(p)?;
        let Phase::Sampled(next, n) = cells.clock else {
            return Err(Bad);
        };
        if f.member.is_some()
            || f.component.is_some()
            || app.clock_stores.get(next) != Some(&(f.method, f.ip))
            || f.long(reg)? != n
        {
            return Err(Bad);
        }
        *cells.values.get_mut(slot).ok_or(Bad)? = n;
        cells.clock = Phase::Waiting(next + 1);
        Ok(())
    }
}
