//! Native payload shared by the map's instance fields and indexed reference
//! slots. Word zero records the slot count. Java longs are byte displacements
//! within a payload, never raw pointers. No service accepts a host address.
use super::*;
use alloc::boxed::Box;
use core::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct Payload(Box<[AtomicU64]>);
const BASE: usize = core::mem::size_of::<AtomicU64>();
const SCALE: usize = core::mem::size_of::<AtomicU64>();

impl Payload {
    pub(crate) fn new(count: usize) -> Result<Self> {
        if !(1..=64).contains(&count) {
            return Err(Bad);
        }
        let mut values = Vec::with_capacity(1 + count);
        values.push(AtomicU64::new(count as u64));
        values.resize_with(1 + count, || AtomicU64::new(0));
        Ok(Self(values.into_boxed_slice()))
    }
    pub(crate) fn count(&self) -> Result<usize> {
        let count =
            usize::try_from(self.0.first().ok_or(Bad)?.load(Ordering::Acquire)).map_err(|_| Bad)?;
        if count.checked_add(1) != Some(self.0.len()) {
            return Err(Bad);
        }
        Ok(count)
    }
    pub(crate) fn offset(index: usize, count: usize) -> Result<i64> {
        if index >= count || count > 64 {
            return Err(Bad);
        }
        i64::try_from(BASE + index * SCALE).map_err(|_| Bad)
    }
    fn slot(&self, offset: i64) -> Result<&AtomicU64> {
        let within = usize::try_from(offset)
            .map_err(|_| Bad)?
            .checked_sub(BASE)
            .ok_or(Bad)?;
        if within % SCALE != 0 || within / SCALE >= self.count()? {
            return Err(Bad);
        }
        self.0.get(1 + within / SCALE).ok_or(Bad)
    }
    pub(crate) fn word(&self, index: usize) -> Result<u64> {
        let offset = Self::offset(index, self.count()?)?;
        Ok(self.slot(offset)?.load(Ordering::Acquire))
    }
    // An offset supplied by the DEX is a byte displacement in this
    // payload. Resolve it again from the independently verified field or
    // array index. Even a valid adjacent displacement is not sufficient.
    pub(crate) fn load_at(&self, index: usize, offset: i64) -> Result<u64> {
        if offset != Self::offset(index, self.count()?)? {
            return Err(Bad);
        }
        Ok(self.slot(offset)?.load(Ordering::Acquire))
    }
    pub(crate) fn compare_at(
        &self,
        index: usize,
        offset: i64,
        before: u64,
        after: u64,
    ) -> Result<bool> {
        if offset != Self::offset(index, self.count()?)? {
            return Err(Bad);
        }
        Ok(self
            .slot(offset)?
            .compare_exchange(before, after, Ordering::AcqRel, Ordering::Acquire)
            .is_ok())
    }
    pub(crate) fn replace_word(&self, index: usize, before: u64, after: u64) -> Result<()> {
        let offset = Self::offset(index, self.count()?)?;
        if !self.compare_at(index, offset, before, after)? {
            return Err(Bad);
        }
        Ok(())
    }
    pub(crate) fn initialize_int(&self, offset: i64, value: i32) -> Result<()> {
        self.slot(offset)?
            .compare_exchange(
                0,
                u64::from(value as u32),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| Bad)?;
        Ok(())
    }
    pub(crate) fn only_int(&self, offset: i64, value: i32) -> Result<bool> {
        let count = self.count()?;
        let _ = self.slot(offset)?;
        for index in 0..count {
            let current = Self::offset(index, count)?;
            let expected = if current == offset {
                u64::from(value as u32)
            } else {
                0
            };
            if self.slot(current)?.load(Ordering::Acquire) != expected {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub(crate) fn empty(&self) -> Result<bool> {
        for index in 0..self.count()? {
            let offset = Self::offset(index, self.count()?)?;
            if self.slot(offset)?.load(Ordering::Acquire) != 0 {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct Observed {
    fields: Vec<u16>,
    offsets: Vec<(u16, i64)>,
    base: Option<i32>,
    scale: Option<i32>,
    leading: Option<i32>,
}
impl State {
    pub(super) fn reflect(&mut self, body: &Inherited, frame: &mut Frame, op: Op) -> Result<()> {
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let link = map.init.as_ref().ok_or(Bad)?;
        let plan = link.accessor.as_ref().ok_or(Bad)?;
        let layout = &link.layout;
        let accessor = self.access.as_ref().ok_or(Bad)?.validate(body)?;
        if self.fields.get(&link.local_access) != Some(&Cell::Reference(accessor)) {
            return Err(Bad);
        }
        let run = &mut self.layout;
        match op {
            Op::Class(dst, ty)
                if ty == link.owner_kind() || ty == layout.counter() || ty == layout.nodes() =>
            {
                frame.put(dst, Value::Class(ty))
            }
            Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 2,
            } if id == plan.declared => {
                let (Value::Class(owner), Value::String(name)) =
                    (frame.get(args[0])?, frame.get(args[1])?)
                else {
                    return Err(Bad);
                };
                let index = layout
                    .targets
                    .iter()
                    .position(|t| t.owner == owner && t.name == name && t.declared == id)
                    .ok_or(Bad)?;
                let target = &layout.targets[index];
                if run.fields.contains(&target.id) {
                    return Err(Bad);
                }
                run.fields.push(target.id);
                frame.result = Some(Value::AtomicMember(u8::try_from(index).map_err(|_| Bad)?))
            }
            Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 2,
            } if frame.get(args[0])? == accessor => {
                frame.result = Some(match frame.get(args[1])? {
                    Value::AtomicMember(i) => {
                        let field = layout.targets.get(usize::from(i)).ok_or(Bad)?;
                        if field.offset != id
                            || run.fields.last() != Some(&field.id)
                            || run.offsets.len() + 1 != run.fields.len()
                        {
                            return Err(Bad);
                        }
                        let offset = Payload::offset(field.index, layout.count(field.owner)?)?;
                        run.offsets.push((field.destination, offset));
                        Value::Long(offset)
                    }
                    Value::Class(ty)
                        if ty == layout.nodes() && id == layout.base && run.base.is_none() =>
                    {
                        let base = i32::try_from(BASE).map_err(|_| Bad)?;
                        run.base = Some(base);
                        Value::Int(base)
                    }
                    Value::Class(ty)
                        if ty == layout.nodes() && id == layout.scale && run.scale.is_none() =>
                    {
                        let scale = i32::try_from(SCALE).map_err(|_| Bad)?;
                        run.scale = Some(scale);
                        Value::Int(scale)
                    }
                    _ => return Err(Bad),
                })
            }
            Op::Invoke {
                target: Call::Local(id),
                args,
                argc: 1,
            } if id == layout.leading && run.leading.is_none() => {
                let Value::Int(input) = frame.get(args[0])? else {
                    return Err(Bad);
                };
                if Some(input) != run.scale {
                    return Err(Bad);
                }
                let value = input.leading_zeros() as i32;
                run.leading = Some(value);
                frame.result = Some(Value::Int(value))
            }
            Op::WideResult(dst) => {
                let Some(Value::Long(number)) = frame.result.take() else {
                    return Err(Bad);
                };
                frame.put_long(dst, number)?
            }
            Op::Startup(StartupOp::Store {
                opcode: 0x68,
                src,
                field,
            }) => {
                let value = frame.long(src)?;
                if (field == layout.base_field && Some(value) != run.base.map(i64::from))
                    || (field != layout.base_field && run.offsets.last() != Some(&(field, value)))
                {
                    return Err(Bad);
                }
                self.write(field, Cell::Initial(StaticValue::Long(value)))?
            }
            Op::Return(None) => {
                self.returned = Some(map.definition.2);
                self.validate_layout(body)?
            }
            _ => return Err(Bad),
        }
        Ok(())
    }
    pub(super) fn validate_layout(&self, body: &Inherited) -> Result<()> {
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let layout = &map.init.as_ref().ok_or(Bad)?.layout;
        let run = &self.layout;
        if self.returned != Some(map.definition.2)
            || run.fields.len() != layout.targets.len()
            || run.offsets.len() != run.fields.len()
            || run.base != Some(BASE as i32)
            || run.scale != Some(SCALE as i32)
            || run.leading != Some((SCALE as i32).leading_zeros() as i32)
            || self.fields.get(&layout.base_field)
                != Some(&Cell::Initial(StaticValue::Long(BASE as i64)))
            || self.fields.get(&layout.shift_field)
                != Some(&Cell::Initial(StaticValue::Int(
                    SCALE.trailing_zeros() as i32
                )))
        {
            return Err(Bad);
        }
        for (i, t) in layout.targets.iter().enumerate() {
            let offset = Payload::offset(t.index, layout.count(t.owner)?)?;
            if run.fields[i] != t.id
                || run.offsets[i] != (t.destination, offset)
                || self.fields.get(&t.destination)
                    != Some(&Cell::Initial(StaticValue::Long(offset)))
            {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report_layout(
        &self,
        body: &Inherited,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        self.validate_layout(body)?;
        let map = &body.delivery.activation.as_ref().ok_or(Bad)?.map;
        let layout = &map.init.as_ref().ok_or(Bad)?.layout;
        let Some(Cell::Initial(StaticValue::Int(shift))) = self.fields.get(&layout.shift_field)
        else {
            return Err(Bad);
        };
        let run = &self.layout;
        let offsets = run.offsets.as_slice();
        if offsets.len() != 5 {
            return Err(Bad);
        }
        writeln!(out,"APK prologue map_layout returned={}/{} fields={:?} offsets={},{},{},{},{} base={} scale={} leading={} shift={}",
            map.definition.0,self.returned.ok_or(Bad)?,run.fields,offsets[0].1,offsets[1].1,offsets[2].1,offsets[3].1,offsets[4].1,
            run.base.ok_or(Bad)?,run.scale.ok_or(Bad)?,run.leading.ok_or(Bad)?,shift).map_err(|_|Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_table_load_observes_the_selected_instance_and_slot() {
        let a = Payload::new(10).unwrap();
        let b = Payload::new(10).unwrap();
        a.initialize_int(Payload::offset(6, 10).unwrap(), 16)
            .unwrap();
        assert_eq!(a.word(7), Ok(0));
        assert_eq!(a.word(6), Ok(16));
        a.slot(Payload::offset(7, 10).unwrap())
            .unwrap()
            .store(u64::MAX, Ordering::Release);
        assert_eq!(a.word(7), Ok(u64::MAX));
        assert_eq!(b.word(7), Ok(0));
        assert!(a.word(10).is_err());
        assert!(a.word(usize::MAX).is_err());
    }
    #[test]
    fn atomic_slot_is_bound_to_both_instance_and_field() {
        let a = Payload::new(4).unwrap();
        let b = Payload::new(4).unwrap();
        assert!(a.compare_at(1, 16, 0, 99).unwrap());
        assert_eq!(a.load_at(1, 16), Ok(99));
        assert!(!a.compare_at(1, 16, 0, 77).unwrap());
        assert!(a.replace_word(1, 77, 0).is_err());
        for (index, offset) in [
            (0, 16),
            (2, 16),
            (1, 15),
            (1, 17),
            (1, -1),
            (4, 40),
            (usize::MAX, i64::MAX),
        ] {
            assert!(a.compare_at(index, offset, 99, 77).is_err());
            assert!(a.load_at(index, offset).is_err());
        }
        assert_eq!(a.word(1), Ok(99));
        assert!(b.empty().unwrap());
        a.replace_word(1, 99, u64::MAX).unwrap();
        assert_eq!(a.load_at(1, 16), Ok(u64::MAX));
    }
    #[test]
    fn offsets_resolve_only_complete_current_payload_slots() {
        let a = Payload::new(10).unwrap();
        let b = Payload::new(1).unwrap();
        assert!(a.empty().unwrap());
        let last = Payload::offset(9, 10).unwrap();
        a.slot(last).unwrap().store(73, Ordering::Release);
        assert_eq!(a.0[10].load(Ordering::Acquire), 73);
        assert!(!a.empty().unwrap());
        assert!(b.empty().unwrap());
        assert!(a.only_int(last, 73).unwrap());
        assert!(a.initialize_int(last, 92).is_err());
        assert!(b.initialize_int(last, 92).is_err());
        let first = Payload::offset(0, 1).unwrap();
        b.initialize_int(first, -1).unwrap();
        assert!(b.only_int(first, -1).unwrap());
        assert!(a.only_int(last, 73).unwrap());
        assert!(b.slot(last).is_err());
        for bad in [-1, 0, 1, last - 1, last + 1, last + SCALE as i64, i64::MAX] {
            assert!(a.slot(bad).is_err());
        }
        assert!(Payload::new(0).is_err());
        assert!(Payload::new(65).is_err());
        assert!(Payload::offset(10, 10).is_err());
    }
}
