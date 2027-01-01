//! Each initializer owns two enum value clones and two mutable int arrays.
//! A synthetic field is readable within its own initializer only after the
//! signed sput-object. Other methods require successful class initialization.
use super::*;

#[derive(Default)]
pub(super) struct Array {
    pub values: Vec<Value>,
    pub entries: Vec<i32>,
    published: bool,
}

impl Array {
    pub(super) fn allocate(&mut self, length: Value) -> Result<()> {
        if !self.entries.is_empty()
            || self.values.is_empty()
            || self.values.len() > 7
            || length != Value::Int(self.values.len() as i32)
        {
            return Err(Bad);
        }
        self.entries.resize(self.values.len(), 0);
        Ok(())
    }

    pub(super) fn put(&mut self, index: Value, key: Value) -> Result<()> {
        let (Value::Int(i), Value::Int(value)) = (index, key) else {
            return Err(Bad);
        };
        if !self.published
            || value <= 0
            || value as usize > self.entries.len()
            || self.entries.contains(&value)
        {
            return Err(Bad);
        }
        let slot = self
            .entries
            .get_mut(usize::try_from(i).map_err(|_| Bad)?)
            .ok_or(Bad)?;
        if *slot != 0 {
            return Err(Bad);
        }
        *slot = value;
        Ok(())
    }

    pub(super) fn publish(&mut self) -> Result<()> {
        if self.entries.is_empty() || self.published {
            return Err(Bad);
        }
        self.published = true;
        Ok(())
    }
    pub(super) fn published(&self) -> bool {
        self.published
    }
    pub(super) fn complete(&self) -> bool {
        self.published
            && !self.values.is_empty()
            && self.entries.len() == self.values.len()
            && !self.entries.contains(&0)
    }
}

impl Probe {
    pub(super) fn switch_op(&mut self, op: Op, frame: &mut Frame) -> Result<bool> {
        let state = &mut self.selection;
        match op {
            Op::ArrayLength(dst, src) => {
                let i = state.clone_id(frame.get(src)?)?;
                frame.put(dst, Value::Int(state.arrays[i].values.len() as i32));
            }
            Op::NewIntArray(dst, src) => {
                let i = state
                    .arrays
                    .iter()
                    .position(|a| a.entries.is_empty())
                    .ok_or(Bad)?;
                state.arrays[i].allocate(frame.get(src)?)?;
                frame.put(dst, target::MAPS[i]);
            }
            Op::PutArrayInt(src, array, index) => {
                let i = state.map_id(frame.get(array)?)?;
                state.arrays[i].put(frame.get(index)?, frame.get(src)?)?;
            }
            Op::Return(None) if state.arrays.iter().all(Array::complete) && !state.ready => {
                state.ready = true;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }

    pub(super) fn publish_map(&mut self, index: usize, object: Value) -> Result<()> {
        let table = self.selection.arrays.get_mut(index).ok_or(Bad)?;
        if target::MAPS[index] != object {
            return Err(Bad);
        }
        table.publish()
    }

    pub(super) fn read_map(&self, index: usize) -> Result<Value> {
        let table = self.selection.arrays.get(index).ok_or(Bad)?;
        table.published.then_some(target::MAPS[index]).ok_or(Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_switch_arrays_require_live_clones_and_distinct_slots() {
        let mut p = Probe::default();
        assert!(p.read_map(0).is_err());
        assert!(p.publish_map(0, target::MAPS[0]).is_err());
        let t = &mut p.selection.arrays[0];
        assert!(t.allocate(Value::Int(2)).is_err());
        t.values = vec![Value::Object(1), Value::Object(2)];
        assert!(t.allocate(Value::Int(1)).is_err());
        t.allocate(Value::Int(2)).unwrap();
        assert!(t.allocate(Value::Int(2)).is_err());
        assert!(t.put(Value::Int(0), Value::Int(1)).is_err());
        assert!(p.publish_map(0, target::MAPS[1]).is_err());
        p.publish_map(0, target::MAPS[0]).unwrap();
        assert!(p.publish_map(0, target::MAPS[0]).is_err());
        let t = &mut p.selection.arrays[0];
        t.put(Value::Int(0), Value::Int(2)).unwrap();
        assert!(!t.complete());
        for (i, key) in [(0, 1), (1, 2), (1, 0), (1, 3), (-1, 1), (2, 1)] {
            assert!(t.put(Value::Int(i), Value::Int(key)).is_err());
        }
        t.put(Value::Int(1), Value::Int(1)).unwrap();
        assert!(t.complete());
        assert_eq!(t.entries, [2, 1]);
    }
}
