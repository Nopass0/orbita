//! The static Set and the monitor belong to this event. A File is a key
//! by its issued package path, never by a register number or handle slot.
use super::*;

impl Runtime {
    pub(super) fn static_set(&self, early: &Early, field: u16) -> Result<Value> {
        let index = early
            .fields
            .iter()
            .position(|slot| slot.id == field)
            .ok_or(Bad)?;
        let Some(&Cell::Set(Some(id))) = self.fields.get(index) else {
            return Err(Bad);
        };
        if !matches!(self.objects.get(usize::from(id)), Some(Object::Set(_))) {
            return Err(Bad);
        }
        Ok(Value::Instance(id))
    }

    pub(super) fn transition(
        &mut self,
        owner: usize,
        enter: bool,
        field: Value,
        receiver: Value,
    ) -> Result<()> {
        let Value::Instance(id) = receiver else {
            return Err(Bad);
        };
        if field != receiver || !matches!(self.objects.get(usize::from(id)), Some(Object::Set(_))) {
            return Err(Bad);
        }
        let key = (owner, id);
        self.monitor = match (enter, self.monitor) {
            (true, None) => Some(key),
            (false, Some(held)) if held == key => None,
            _ => return Err(Bad),
        };
        Ok(())
    }

    pub(super) fn file_set(
        &mut self,
        owner: usize,
        action: SetOp,
        receiver: Value,
        key: Value,
    ) -> Result<Value> {
        let (Value::Instance(set), Value::Instance(file)) = (receiver, key) else {
            return Err(Bad);
        };
        if self.monitor != Some((owner, set)) {
            return Err(Bad);
        }
        let path = match self.objects.get(usize::from(file)) {
            Some(Object::Path(Member::SourceDir)) => self.paths[0],
            Some(Object::Path(Member::DataDir)) => self.paths[1],
            _ => return Err(Bad),
        };
        // Both names originate in installed(), are immutable for the
        // event and cannot retain a capability beyond this computation.
        let Some(Value::NewString(index)) = path else {
            return Err(Bad);
        };
        let name = self.strings.get(usize::from(index)).ok_or(Bad)?;
        let Some(Object::Set(keys)) = self.objects.get_mut(usize::from(set)) else {
            return Err(Bad);
        };
        let answer = match action {
            SetOp::Contains => keys.contains(name),
            SetOp::Add => keys.insert(name.clone()),
            _ => return Err(Error::Framework),
        };
        Ok(Value::Int(i32::from(answer)))
    }
}
