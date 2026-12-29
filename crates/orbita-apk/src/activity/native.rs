//! Translate the frame into scalars without ever exposing activity memory
//! to the program. Equal object handles must compare equal after a move.
use super::{Bad, Frame, MAX_REGISTERS, Result, Value};
use crate::native::{Executor, Image, Slots};

const EMPTY: u64 = u64::MAX;
const OBJECT: u64 = 1 << 32;
// The upper 32 bits are -2/-3. Neither an opaque object handle nor an
// uninitialized slot can masquerade as either word of a Java long.
const LOW: u64 = 0xffff_fffe << 32;
const HIGH: u64 = 0xffff_fffd << 32;

impl Frame {
    fn slots(&self, count: usize) -> Slots {
        let mut slots = [EMPTY; MAX_REGISTERS];
        for (i, &v) in self.regs[..count].iter().enumerate() {
            slots[i] = match v {
                None => EMPTY,
                Some(Value::Int(n)) => u64::from(n as u32),
                Some(Value::Low(n)) => LOW | u64::from(n),
                Some(Value::High(n)) => HIGH | u64::from(n),
                Some(Value::Long(_)) => EMPTY, // Pending results aren't registers.
                Some(_) => OBJECT + self.regs[..i].iter().position(|&w| w == v).unwrap_or(i) as u64,
            };
        }
        slots
    }

    fn restore(&mut self, slots: &Slots, count: usize) -> Result<()> {
        let mut next = [None; MAX_REGISTERS];
        for (i, &word) in slots.iter().enumerate() {
            if word == EMPTY {
                continue;
            }
            if i >= count {
                return Err(Bad);
            }
            next[i] = Some(if word < OBJECT {
                Value::Int(word as i32)
            } else if word >> 32 == LOW >> 32 {
                Value::Low(word as u32)
            } else if word >> 32 == HIGH >> 32 {
                Value::High(word as u32)
            } else {
                let index = usize::try_from(word - OBJECT).map_err(|_| Bad)?;
                match self.regs[..count].get(index).copied().flatten() {
                    Some(Value::Int(_) | Value::Low(_) | Value::High(_) | Value::Long(_))
                    | None => return Err(Bad),
                    Some(v) => v,
                }
            });
        }
        self.regs = next;
        Ok(())
    }

    pub(super) fn service(
        &mut self,
        image: &Image,
        executor: &mut dyn Executor,
        count: u8,
        steps: &mut usize,
    ) -> Result<()> {
        let count = usize::from(count);
        if count > MAX_REGISTERS {
            return Err(Bad);
        }
        let mut slots = self.slots(count);
        let before = *steps;
        let site = image.run(executor, self.method, self.ip, &mut slots, steps)?;
        self.restore(&slots, count)?;
        self.ip = site;
        // A pending invoke result is valid only at the immediately following
        // operation. A branch to a later move-result cannot resurrect it.
        if before - *steps > 1 {
            self.result = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dex::{Method, Op},
        native::{Entry, Trap},
    };
    use alloc::vec;

    fn frame() -> Frame {
        let mut regs = [None; MAX_REGISTERS];
        regs[0] = Some(Value::Object(7));
        regs[1] = Some(Value::Int(-1));
        regs[2] = Some(Value::Object(7));
        regs[3] = Some(Value::Object(9));
        Frame {
            method: 0,
            regs,
            ip: 0,
            result: Some(Value::Int(17)),
            component: None,
            broadcasting: None,
            member: None,
            caught_exception: false,
        }
    }

    #[test]
    fn register_bank_hides_handles_and_preserves_aliases_across_overwrites() {
        let mut f = frame();
        let mut slots = f.slots(4);
        assert_eq!(
            &slots[..5],
            &[OBJECT, u32::MAX.into(), OBJECT, OBJECT + 3, EMPTY]
        );
        slots[0] = 100;
        slots[1] = slots[2];
        slots[2] = slots[3];
        slots[3] = slots[1];
        f.restore(&slots, 4).unwrap();
        assert_eq!(f.regs[0], Some(Value::Int(100)));
        assert_eq!(f.regs[1], Some(Value::Object(7)));
        assert_eq!(f.regs[2], Some(Value::Object(9)));
        assert_eq!(f.regs[3], f.regs[1]);
    }

    #[test]
    fn wide_tags_round_trip_but_never_resolve_as_object_aliases() {
        let mut f = frame();
        f.put_long(1, -1).unwrap();
        let slots = f.slots(4);
        assert_eq!(slots[1], LOW | u32::MAX as u64);
        assert_eq!(slots[2], HIGH | u32::MAX as u64);
        f.restore(&slots, 4).unwrap();
        assert_eq!(f.long(1), Ok(-1));
        let original = f.regs;
        for offset in [1, 2] {
            let mut bad = slots;
            bad[3] = OBJECT + offset;
            assert_eq!(f.restore(&bad, 4), Err(Bad));
            assert_eq!(f.regs, original);
        }
        let mut bad = slots;
        bad.swap(1, 2);
        f.restore(&bad, 4).unwrap();
        assert_eq!(f.long(1), Err(Bad));
        assert_eq!(f.get(1), Err(Bad));
        assert_eq!(f.get(2), Err(Bad));
    }

    #[test]
    fn untrusted_or_out_of_range_tags_cannot_mutate_the_frame() {
        let mut f = frame();
        let old = f.regs;
        for (i, tag) in [(0, OBJECT + 1), (2, OBJECT + 4), (3, EMPTY - 1), (4, 7)] {
            let mut slots = f.slots(4);
            slots[i] = tag;
            assert_eq!(f.restore(&slots, 4), Err(Bad));
            assert_eq!(f.regs, old);
        }
    }

    #[test]
    fn host_unary_method_checks_its_argument_and_charges_each_operation() {
        use crate::{Error, Package, activity::Budget, dex::Unary};
        let mut app = Package::inspect(include_bytes!("../../tests/counter/Counter.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap();
        let id = app.program.methods.len();
        for (operation, input, expected) in [
            (Unary::NotInt, 42, -43),
            (Unary::NegFloat, 0x7f81_2345, 0xff81_2345u32 as i32),
            (Unary::IntToChar, -1, 65535),
            (Unary::IntToShort, 0x1234_8000, -32768),
        ] {
            app.program.methods.push(Some(Method {
                pairs: 0,
                guard: None,
                registers: 2,
                params: 1,
                ops: vec![Op::Unary(operation, 0, 1), Op::Return(Some(0))],
            }));
            let mut run = |arg, steps| {
                let mut budget = Budget::new(&app.state).unwrap();
                budget.steps = steps;
                let f = Frame::new(&app.program, id, &[arg]).unwrap();
                app.state.run(&app.program, f, &mut budget)
            };
            assert_eq!(run(Value::Int(input), 2), Ok(Some(Value::Int(expected))));
            assert_eq!(run(Value::Int(input), 1), Err(Error::Budget));
            assert_eq!(run(Value::This, 2), Err(Bad));
            app.program.methods.pop();
        }
    }

    #[test]
    fn a_move_result_cannot_survive_intervening_native_code() {
        struct Stop(Trap);
        impl Executor for Stop {
            fn enter(&mut self, _: Entry, _: &mut Slots) -> Result<Trap> {
                Ok(self.0)
            }
        }
        let img = Image::compile(&[Some(Method {
            pairs: 0,
            guard: None,
            registers: 4,
            params: 0,
            ops: vec![Op::Nop, Op::Result(2)],
        })])
        .unwrap();
        for ip in [0, 1] {
            let mut f = frame();
            f.ip = ip;
            let mut stop = Stop(Trap {
                next: (img.code().len() - 7) as u64,
                service: 2,
                steps: 40 + ip as u64,
            });
            let mut fuel = 42;
            f.service(&img, &mut stop, 4, &mut fuel).unwrap();
            assert_eq!(f.ip, 1);
            assert_eq!(f.result, (ip == 1).then_some(Value::Int(17)));
        }
    }
}
