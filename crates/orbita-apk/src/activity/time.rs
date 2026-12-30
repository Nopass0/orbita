//! Resolve zero-argument Android clock calls only after a verified service
//! trap. The time source belongs to this event's native OS backend.
use super::*;
use crate::dex::Clock;

impl Budget {
    pub(super) fn time(&self, source: Clock, millis: bool, params: &[Value]) -> Result<Value> {
        if !params.is_empty() {
            return Err(Bad);
        }
        #[cfg(any(
            test,
            target_os = "uefi",
            all(target_os = "none", target_arch = "aarch64")
        ))]
        let now = self.executor.as_deref().and_then(|e| e.clock_ns(source));
        #[cfg(not(any(
            test,
            target_os = "uefi",
            all(target_os = "none", target_arch = "aarch64")
        )))]
        let now: Option<u64> = {
            let _ = source;
            None
        };
        let ns = now.ok_or(Error::Framework)?;
        let value = if millis { ns / 1_000_000 } else { ns };
        Ok(Value::Long(i64::try_from(value).map_err(|_| Bad)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Entry, Executor, Slots, Trap};
    use alloc::boxed::Box;
    use core::cell::Cell;

    struct Samples {
        next: Cell<usize>,
        values: Vec<(Clock, u64)>,
    }

    impl Executor for Samples {
        fn enter(&mut self, _: Entry, _: &mut Slots) -> Result<Trap> {
            panic!("host test must not execute guest instructions")
        }

        fn clock_ns(&self, source: Clock) -> Option<u64> {
            let i = self.next.get();
            let &(expected, ns) = self.values.get(i)?;
            assert_eq!(source, expected);
            self.next.set(i + 1);
            Some(ns)
        }
    }

    fn timepiece() -> Activity {
        let apk = include_bytes!("../../tests/timepiece/Timepiece.apk");
        let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
        pkg.installable().unwrap();
        assert!(pkg.info().permissions.is_empty());
        pkg.with_language("en").launch().unwrap()
    }

    #[test]
    fn timepiece_observes_source_units_and_nonmonotone_samples() {
        use Clock::*;
        let mut app = timepiece();
        assert_eq!(app.views()[0].text, "Read system clocks");
        assert_eq!(app.click(0), Err(Error::Framework));
        assert_eq!(app.views()[0].text, "Read system clocks");
        let p = &app.program;
        let target = app.views[0].object;
        for (end, expected) in [
            (5_000_000_003, "Clock check passed"),
            (5_000_000_001, "Clock check failed"),
        ] {
            let mut state = app.state.clone();
            let mut budget = Budget::new(&state).unwrap();
            budget.gesture = true;
            let samples = [
                (Unix, 1_783_023_006_999_333_000),
                (Elapsed, 9_123_000_001),
                (Awake, 5_000_000_000),
                (Awake, 5_000_000_002),
                (Elapsed, 9_123_000_003),
                (Awake, end),
            ];
            budget.executor = Some(Box::new(Samples {
                next: Cell::new(0),
                values: samples.to_vec(),
            }));
            let handler = state.object(target).unwrap().listener.as_ref().unwrap();
            let frame = handler.frame(p, &state, target, &mut budget).unwrap();
            state.run(p, frame, &mut budget).unwrap();
            let (views, _) = state.visible(p).unwrap();
            assert_eq!(views[0].text, expected);
        }
    }

    #[test]
    fn append_long_uses_both_words_of_the_event_clock() {
        use crate::dex::{Method, StringOp};
        let mut app = timepiece();
        let p = &mut app.program;
        let id = p.methods.len();
        // A service-dispatch test frame. Keep the signed Timepiece methods
        // unchanged and never run a foreign APK's code on the host.
        let strings = |op, argc| Op::Invoke {
            target: Call::Strings(op),
            argc,
            args: [0, 2, 3, 0, 0],
        };
        p.methods.push(Some(Method {
            registers: 4,
            params: 0,
            pairs: 0,
            guard: None,
            ops: vec![
                Op::NewBuilder(0),
                strings(StringOp::Empty, 1),
                Op::Invoke {
                    target: Call::Millis(Clock::Elapsed),
                    argc: 0,
                    args: [0; 5],
                },
                Op::WideResult(2),
                strings(StringOp::AppendLong, 3),
                Op::Result(0),
                strings(StringOp::ToString, 1),
                Op::Result(1),
                Op::Return(Some(1)),
            ],
        }));
        let mut b = Budget::new(&app.state).unwrap();
        let frame = || Frame::new(p, id, &[]).unwrap();
        assert_eq!(app.state.run(p, frame(), &mut b), Err(Error::Framework));
        b.executor = Some(Box::new(Samples {
            next: Cell::new(0),
            values: vec![
                (Clock::Elapsed, 4_294_967_297_999_999),
                (Clock::Elapsed, 999_999),
            ],
        }));
        for expected in ["4294967297", "0"] {
            let value = app.state.run(p, frame(), &mut b).unwrap().unwrap();
            assert_eq!(value.text(p, &app.state).unwrap(), expected);
        }
        assert_eq!(app.state.run(p, frame(), &mut b), Err(Error::Framework));
    }

    #[test]
    fn millis_truncate_after_sampling_and_nanos_keep_the_high_word() {
        use Clock::*;
        let app = timepiece();
        let mut budget = Budget::new(&app.state).unwrap();
        let samples = [
            (Unix, 1_783_023_006_999_333_000),
            (Elapsed, 9_123_000_003),
            (Awake, u64::MAX),
        ];
        budget.executor = Some(Box::new(Samples {
            next: Cell::new(0),
            values: samples.to_vec(),
        }));
        assert_eq!(budget.time(Unix, true, &[Value::Int(0)]), Err(Bad));
        assert_eq!(
            budget.time(Unix, true, &[]),
            Ok(Value::Long(1_783_023_006_999))
        );
        assert_eq!(
            budget.time(Elapsed, false, &[]),
            Ok(Value::Long(9_123_000_003))
        );
        assert_eq!(budget.time(Awake, false, &[]), Err(Bad));
        assert_eq!(budget.time(Unix, true, &[]), Err(Error::Framework));
    }
}
