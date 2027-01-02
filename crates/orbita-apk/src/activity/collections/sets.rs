//! Set membership and insertion order. LinkedHashSet uses the same bounded
//! storage as HashSet and keeps the surviving keys in their original order.
use super::*;

impl State {
    pub(super) fn set_call(
        &mut self,
        p: &Program,
        receiver: Value,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Op::*;
        let Value::Group(owner, id) = receiver else {
            return Err(Bad);
        };
        let slot = usize::from(id);
        match self.groups.cells.get(slot) {
            Some(Cell::Members { owner: actual, .. }) if *actual == owner => {
                let method = match op {
                    SetInterface(method) | SetVirtual(method) | Collection(method) => method,
                    LinkedSet(method) if owner == Kind::LinkedHashSet => method,
                    _ => return Err(Bad),
                };
                return self.members(p, id, method, args, b);
            }
            Some(Cell::Vacant(expected)) if *expected == owner => {}
            _ => return Err(Bad),
        }
        let values = match (op, args) {
            (NewSet, []) if owner == Kind::HashSet => Vec::new(),
            (NewLinkedSet, []) if owner == Kind::LinkedHashSet => Vec::new(),
            (SizedSet(expected), &[capacity]) if expected == owner => {
                let n = index(capacity, ITEMS)?;
                b.charge(n)?;
                Vec::with_capacity(n)
            }
            (CopySet(expected), &[src]) if expected == owner => {
                let source = self.snapshot(p, src, b)?;
                let mut unique = Vec::with_capacity(source.len());
                for value in source {
                    if !self.has_item(p, b, &unique, value)? {
                        unique.push(value);
                    }
                }
                unique
            }
            _ => return Err(Bad),
        };
        self.groups.cells[slot] = Cell::Members {
            owner,
            values,
            files: Vec::new(),
        };
        Ok(None)
    }

    // Both vectors share one size limit. A File and its display string
    // are different keys. Neither application hashCode nor equals runs.
    fn members(
        &mut self,
        p: &Program,
        id: u8,
        op: SetOp,
        args: &[Value],
        budget: &mut Budget,
    ) -> Result<Option<Value>> {
        use SetOp::*;
        let slot = usize::from(id);
        let Some(Cell::Members { values, files, .. }) = self.groups.cells.get(slot) else {
            return Err(Bad);
        };
        let len = values.len() + files.len();
        let mut file = None;
        let found = match (op, args) {
            (Size, []) => return Ok(Some(Value::Int(len as i32))),
            (Empty, []) => return Ok(Some(Value::Int(i32::from(len == 0)))),
            (Clear, []) => None,
            (Contains | Add | Remove, &[key @ (Value::Private(_) | Value::ListedFile(..))]) => {
                file = Some(key);
                budget.charge(len)?;
                budget.file_member(files, key)?
            }
            (Contains | Add | Remove, &[v]) => {
                self.map_arg(p, budget, v)?;
                let key = v;
                budget.charge(len)?;
                let mut index = None;
                for (i, &old) in values.iter().enumerate() {
                    if self.group_equals(p, budget, old, key)? {
                        index = Some(i);
                        break;
                    }
                }
                index
            }
            _ => return Err(Bad),
        };
        let Some(Cell::Members {
            owner,
            values,
            files,
        }) = self.groups.cells.get_mut(slot)
        else {
            return Err(Bad);
        };
        let changed = match (op, found) {
            (Add, None) => {
                if len >= ITEMS {
                    return Err(Error::Budget);
                }
                budget.charge(1)?;
                if let Some(key) = file {
                    files.push(budget.files.retain_name(key)?);
                } else {
                    values.push(args[0]);
                }
                true
            }
            (Remove, Some(i)) => {
                if file.is_some() {
                    files.swap_remove(i);
                } else if *owner == Kind::LinkedHashSet {
                    budget.charge(values.len() - i)?;
                    values.remove(i);
                } else {
                    values.swap_remove(i);
                }
                true
            }
            (Clear, _) => {
                budget.charge(len)?;
                values.clear();
                files.clear();
                budget.iteration.changed(id);
                return Ok(None);
            }
            (Contains, _) => found.is_some(),
            _ => false,
        };
        if changed && matches!(op, Add | Remove) {
            budget.iteration.changed(id);
        }
        Ok(Some(Value::Int(i32::from(changed))))
    }
}

#[cfg(test)]
mod tests;
