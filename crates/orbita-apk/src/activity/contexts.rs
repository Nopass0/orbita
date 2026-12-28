//! A static Context is either null or the current Application. One bit per
//! linked field is sufficient. There is no object address, global registry,
//! persistent storage or reference to another Activity. Event rollback
//! discards the candidate state together with these bits.
use super::{Bad, Result, Value};
use crate::dex::MAX_FIELDS;

#[derive(Clone, Copy, Default)]
pub(super) struct Slots([u64; MAX_FIELDS.div_ceil(64)]);

impl Slots {
    pub fn store(&mut self, field: u16, value: Value) -> Result<()> {
        let word = self.0.get_mut(usize::from(field) / 64).ok_or(Bad)?;
        let mask = 1u64 << (field % 64);
        match value {
            Value::Application => *word |= mask,
            Value::Int(0) => *word &= !mask,
            _ => return Err(Bad),
        }
        Ok(())
    }

    pub fn load(&self, field: u16) -> Result<Value> {
        let word = self.0.get(usize::from(field) / 64).ok_or(Bad)?;
        Ok(if word & (1u64 << (field % 64)) != 0 {
            Value::Application
        } else {
            Value::Int(0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    use crate::activity::{
        Budget, Frame, STEPS, State,
        intents::{Action, Intent},
    };
    use crate::dex::{Field, Op};

    #[test]
    fn context_bits_do_not_alias_or_accept_a_foreign_handle() {
        assert_eq!(core::mem::size_of::<Slots>(), MAX_FIELDS.div_ceil(8));
        let mut slots = Slots::default();
        for i in 0..MAX_FIELDS as u16 {
            assert_eq!(slots.load(i), Ok(Value::Int(0)));
            slots.store(i, Value::Application).unwrap();
        }
        for i in (0..MAX_FIELDS as u16).step_by(2) {
            slots.store(i, Value::Int(0)).unwrap();
        }
        for i in 0..MAX_FIELDS as u16 {
            assert_eq!(
                slots.load(i),
                Ok(if i % 2 == 0 {
                    Value::Int(0)
                } else {
                    Value::Application
                })
            );
        }
        for invalid in [
            Value::This,
            Value::BaseContext,
            Value::Int(1),
            Value::Object(0),
        ] {
            assert_eq!(slots.store(1, invalid), Err(Bad));
            assert_eq!(slots.load(1), Ok(Value::Application));
        }
        for invalid in [MAX_FIELDS as u16, u16::MAX] {
            assert_eq!(slots.load(invalid), Err(Bad));
            assert_eq!(slots.store(invalid, Value::Application), Err(Bad));
        }
    }

    #[test]
    fn static_context_guard_charges_the_actual_path_and_discards_a_failed_event() {
        let bytes = include_bytes!("../../tests/sessionowner/SessionOwner.apk");
        let mut app = Package::inspect(bytes.to_vec()).unwrap().launch().unwrap();
        let p = &app.program;
        let field = p
            .fields
            .iter()
            .position(|&f| f == Field::AppContext)
            .unwrap() as u16;
        let id = p
            .methods
            .iter()
            .position(|m| {
                m.as_ref().is_some_and(|m| {
                    matches!(
                        m.ops.as_slice(),
                        [Op::StaticContext { store: false, .. }, Op::If { .. }, ..]
                    )
                })
            })
            .unwrap();
        let invoke = |state: &mut State, arg| -> Result<usize> {
            let mut budget = Budget::new(state)?;
            state.run(p, Frame::new(p, id, &[arg])?, &mut budget)?;
            Ok(STEPS - budget.steps)
        };
        let mut candidate = app.state.clone();
        assert_eq!(invoke(&mut candidate, Value::Application), Ok(3));
        candidate.contexts.store(field, Value::Int(0)).unwrap();
        assert_eq!(invoke(&mut candidate, Value::Int(0)), Ok(4));
        for bad in [
            Value::This,
            Value::BaseContext,
            Value::Int(1),
            Value::Object(0),
        ] {
            assert_eq!(invoke(&mut candidate, bad), Err(Bad));
            assert_eq!(candidate.contexts.load(field), Ok(Value::Int(0)));
        }
        assert_eq!(invoke(&mut candidate, Value::Application), Ok(5));
        assert_eq!(candidate.contexts.load(field), Ok(Value::Application));
        candidate.contexts.store(field, Value::Int(0)).unwrap();
        candidate.pending = Some(Action::Start(Intent::new(usize::MAX)));
        assert_eq!(app.publish(candidate), Err(Bad));
        assert_eq!(app.state.contexts.load(field), Ok(Value::Application));
        assert_eq!(app.depth(), 1);
    }
}
