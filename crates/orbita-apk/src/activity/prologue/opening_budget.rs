//! The provider phase already charged its work to this native event.
//! Allow one verified Application.onCreate after the final callback.
//! Existing unspent capacity counts against its limit. Each additional
//! grant comes from a linked method's operation count on both targets.
use super::*;

#[derive(Default)]
pub(in crate::activity::prologue) struct ApplicationBudget {
    prior: Option<usize>,
    formatter: Option<usize>,
}

impl ApplicationBudget {
    pub(super) fn begin(
        &mut self,
        phase: &Phase,
        declared: usize,
        completed: usize,
        capacity: usize,
        fuel: usize,
    ) -> Result<()> {
        if self.prior.is_some()
            || self.formatter.is_some()
            || *phase != Phase::ProvidersChecked
            || declared == 0
            || completed != declared
            || capacity > STEPS
            || fuel >= capacity
        {
            return Err(Bad);
        }
        self.prior = Some(capacity.checked_sub(fuel).ok_or(Bad)?);
        Ok(())
    }

    pub(in crate::activity::prologue) fn usage(
        &self,
        capacity: usize,
        fuel: usize,
    ) -> Result<(usize, usize)> {
        let prior = self.prior.ok_or(Bad)?;
        let allowance = capacity.checked_sub(prior).ok_or(Bad)?;
        let active = allowance
            .checked_sub(self.formatter.unwrap_or_default())
            .ok_or(Bad)?;
        if !(1..=STEPS).contains(&prior)
            || self.formatter.is_some_and(|v| !(1..=STEPS).contains(&v))
            || active > STEPS
            || fuel > active
        {
            return Err(Bad);
        }
        Ok((prior, allowance.checked_sub(fuel).ok_or(Bad)?))
    }

    // One verified continuation at a fully returned factory. No grant,
    // no reset and no carryover of unused fuel above the per-entry cap.
    pub(super) fn after_formatter(&mut self, capacity: usize, fuel: usize) -> Result<()> {
        let (_, spent) = self.usage(capacity, fuel)?;
        if self.formatter.is_some() || spent == 0 {
            return Err(Bad);
        }
        self.formatter = Some(spent);
        Ok(())
    }

    pub(in crate::activity::prologue) fn formatter(&self) -> Option<usize> {
        self.formatter
    }

    fn grant(&self, capacity: &mut usize, fuel: &mut usize, ops: usize) -> Result<()> {
        if ops == 0 {
            return Err(Bad);
        }
        let (prior, spent) = self.usage(*capacity, *fuel)?;
        let prior_work = self.formatter.unwrap_or_default();
        if spent.checked_sub(prior_work).ok_or(Bad)? == STEPS {
            return Err(Error::Budget);
        }
        let limit = prior
            .checked_add(prior_work)
            .and_then(|v| v.checked_add(STEPS))
            .ok_or(Bad)?;
        let next = capacity.checked_add(ops).ok_or(Bad)?.min(limit);
        let extra = next.checked_sub(*capacity).ok_or(Bad)?;
        let remaining = fuel.checked_add(extra).ok_or(Bad)?;
        if remaining > STEPS || remaining == 0 {
            return Err(Bad);
        }
        *capacity = next;
        *fuel = remaining;
        Ok(())
    }

    pub(super) fn reserve(
        &self,
        capacity: &mut usize,
        fuel: &mut usize,
        method: &crate::dex::Method,
    ) -> Result<()> {
        self.grant(capacity, fuel, method.ops.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_returned_formatter_allows_exactly_one_bounded_continuation() {
        let mut stage = ApplicationBudget::default();
        assert!(stage.after_formatter(120, 8).is_err());
        stage.begin(&Phase::ProvidersChecked, 1, 1, 120, 8).unwrap();
        assert!(stage.after_formatter(120, 8).is_err());
        let (mut capacity, mut fuel) = (120, 3);
        stage.after_formatter(capacity, fuel).unwrap();
        assert_eq!(stage.formatter(), Some(5));
        assert!(stage.after_formatter(capacity, fuel).is_err());
        assert!(stage.usage(capacity, fuel + 1).is_err());
        stage.grant(&mut capacity, &mut fuel, STEPS).unwrap();
        assert_eq!((capacity, fuel), (117 + STEPS, STEPS));
        assert_eq!(stage.usage(capacity, fuel), Ok((112, 5)));
        assert_eq!(stage.usage(capacity, 0), Ok((112, 5 + STEPS)));
        assert!(stage.after_formatter(capacity, 0).is_err());
        assert!(stage.usage(capacity + 1, 1).is_err());
        fuel = 0;
        assert_eq!(stage.grant(&mut capacity, &mut fuel, 1), Err(Error::Budget));
    }

    #[test]
    fn application_budget_requires_all_provider_returns_and_one_transition() {
        let mut stage = ApplicationBudget::default();
        for (phase, declared, returned) in [
            (Phase::Attached, 1, 1),
            (Phase::Creating, 1, 1),
            (Phase::SuperCreated, 1, 1),
            (Phase::ProvidersChecked, 0, 0),
            (Phase::ProvidersChecked, 3, 2),
            (Phase::ProvidersChecked, 3, 4),
        ] {
            assert_eq!(stage.begin(&phase, declared, returned, 256, 12), Err(Bad));
            assert_eq!(stage.prior, None);
        }
        stage
            .begin(&Phase::ProvidersChecked, 3, 3, 256, 12)
            .unwrap();
        assert_eq!(stage.usage(256, 12), Ok((244, 0)));
        assert_eq!(
            stage.begin(&Phase::ProvidersChecked, 3, 3, 256, 1),
            Err(Bad)
        );
        assert_eq!(stage.usage(256, 1), Ok((244, 11)));
    }

    #[test]
    fn nested_methods_share_one_allowance_even_with_unspent_provider_capacity() {
        let mut stage = ApplicationBudget::default();
        const STEP: usize = 17;
        let (mut capacity, mut fuel) = (STEPS, 91);
        stage
            .begin(&Phase::ProvidersChecked, 1, 1, capacity, fuel)
            .unwrap();
        stage.grant(&mut capacity, &mut fuel, STEPS).unwrap();
        assert_eq!((capacity, fuel), (2 * STEPS - 91, STEPS));
        fuel -= STEP;
        stage.grant(&mut capacity, &mut fuel, STEP).unwrap();
        assert_eq!(fuel, STEPS - STEP);
        assert_eq!(stage.usage(capacity, fuel), Ok((STEPS - 91, STEP)));
        fuel = 0;
        assert_eq!(
            stage.grant(&mut capacity, &mut fuel, STEP),
            Err(Error::Budget)
        );
        assert_eq!((capacity, fuel), (2 * STEPS - 91, 0));
        assert_eq!(stage.usage(capacity, fuel), Ok((STEPS - 91, STEPS)));
    }

    #[test]
    fn stage_can_follow_a_fully_charged_provider_phase_but_cannot_restart() {
        let mut stage = ApplicationBudget::default();
        let (mut capacity, mut fuel) = (STEPS, 0);
        stage
            .begin(&Phase::ProvidersChecked, 2, 2, capacity, fuel)
            .unwrap();
        for done in 0..STEPS {
            stage.grant(&mut capacity, &mut fuel, 1).unwrap();
            assert_eq!((capacity, fuel), (STEPS + done + 1, 1));
            fuel -= 1;
            assert_eq!(stage.usage(capacity, fuel), Ok((STEPS, done + 1)));
        }
        assert_eq!(
            stage.begin(&Phase::ProvidersChecked, 2, 2, STEPS, 0),
            Err(Bad)
        );
        assert_eq!(stage.grant(&mut capacity, &mut fuel, 1), Err(Error::Budget));
    }

    #[test]
    fn invalid_counters_and_overflow_leave_the_grant_unchanged() {
        let mut stage = ApplicationBudget::default();
        for (capacity, fuel) in [(0, 0), (1, 2), (10, 10), (STEPS + 1, 0), (usize::MAX, 1)] {
            assert_eq!(
                stage.begin(&Phase::ProvidersChecked, 1, 1, capacity, fuel),
                Err(Bad)
            );
        }
        let (mut capacity, mut fuel) = (16, 0);
        assert_eq!(stage.grant(&mut capacity, &mut fuel, 1), Err(Bad));
        stage
            .begin(&Phase::ProvidersChecked, 1, 1, capacity, fuel)
            .unwrap();
        for (cap, left, n) in [
            (16, 0, usize::MAX),
            (16, 0, 0),
            (15, 0, 1),
            (16, 1, 1),
            (STEPS + 17, 1, 2),
            (usize::MAX, usize::MAX, 1),
        ] {
            let (mut capacity, mut fuel) = (cap, left);
            assert_eq!(stage.grant(&mut capacity, &mut fuel, n), Err(Bad));
            assert_eq!((capacity, fuel), (cap, left));
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn signed_operation_count_is_independent_of_the_two_assembler_layouts() {
        let method = crate::dex::Method {
            registers: 1,
            params: 0,
            pairs: 0,
            guard: None,
            ops: vec![Op::Const(0, 7), Op::Return(Some(0))],
        };
        let mut stage = ApplicationBudget::default();
        let (mut capacity, mut fuel) = (STEPS, 0);
        stage
            .begin(&Phase::ProvidersChecked, 2, 2, capacity, fuel)
            .unwrap();
        stage.reserve(&mut capacity, &mut fuel, &method).unwrap();
        let (x64, arm64) = crate::native::static_scalar_sizes(method);
        assert_ne!(x64, arm64);
        assert_eq!(fuel, 2);
        assert_eq!(stage.usage(capacity, 0), Ok((STEPS, 2)));
    }
}
