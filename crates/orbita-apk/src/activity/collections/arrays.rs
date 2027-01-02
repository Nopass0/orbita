//! Event-local Java arrays. This path cannot create a document projection,
//! an Android permission request, a private directory or a file handle.
use super::*;

impl Budget {
    pub(in crate::activity) fn string_array(&mut self, values: Vec<Value>) -> Result<Value> {
        if self.arrays.len() >= platform::ARRAY_COUNT || values.len() > ITEMS {
            return Err(Error::Budget);
        }
        for v in &values {
            if !v.matches(Field::String)
                || matches!(v, Value::Input(i) if self.live.get(usize::from(*i)) != Some(&true))
            {
                return Err(Bad);
            }
        }
        self.charge(values.len())?;
        let array = Value::StringArray(self.arrays.len() as u8);
        self.arrays.push(values);
        Ok(array)
    }

    pub(in crate::activity) fn new_string_array(&mut self, count: i32) -> Result<Value> {
        let n = usize::try_from(count).map_err(|_| Bad)?;
        if n > ITEMS {
            return Err(Error::Budget);
        }
        self.string_array(vec![Value::Int(0); n])
    }
}

impl Budget {
    // Preserve the backing array type for a later List.set or ListIterator.set.
    pub(super) fn array_items(&self, array: Value) -> Result<&[Value]> {
        let (Value::StringArray(id) | Value::ResourceArray(id) | Value::Array(id)) = array else {
            return Err(Bad);
        };
        let items = self.arrays.get(usize::from(id)).ok_or(Bad)?;
        if items.len() > ITEMS {
            return Err(Error::Budget);
        }
        Ok(items)
    }
}

impl State {
    pub(super) fn as_list(&mut self, p: &Program, args: &[Value], b: &mut Budget) -> Result<Value> {
        let &[array] = args else { return Err(Bad) };
        // Only plain, event-local arrays may back a mutable view. Resource
        // strings and dynamically allocated Strings are covariant Object[].
        let items = b.array_items(array)?;
        for &v in items {
            self.map_arg(p, b, v)?
        }
        b.charge(items.len())?;
        let view = self.groups.allocate(Kind::FixedList, b)?;
        let Value::Group(_, id) = view else {
            return Err(Bad);
        };
        self.groups.cells[usize::from(id)] = Cell::Fixed(array);
        Ok(view)
    }

    pub(super) fn copy_set(
        &mut self,
        p: &Program,
        id: u8,
        src: Value,
        b: &mut Budget,
    ) -> Result<()> {
        let slot = usize::from(id);
        if !matches!(
            self.groups.cells.get(slot),
            Some(Cell::Vacant(Kind::HashSet))
        ) {
            return Err(Bad);
        }
        let source = self.snapshot(p, src, b)?;
        let mut values = Vec::with_capacity(source.len());
        for item in source {
            if !self.has_item(p, b, &values, item)? {
                values.push(item);
            }
        }
        self.groups.cells[slot] = Cell::Members {
            values,
            files: Vec::new(),
        };
        Ok(())
    }

    pub(super) fn fixed_list(
        &mut self,
        p: &Program,
        id: u8,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Op::*;
        use Value::Int;
        let Some(&Cell::Fixed(array)) = self.groups.cells.get(usize::from(id)) else {
            return Err(Bad);
        };
        let items = b.array_items(array)?;
        let len = items.len();
        let op = match op {
            Collection(SetOp::Add) => Add,
            Collection(SetOp::Contains) => Contains,
            Collection(SetOp::Remove) => Remove,
            Collection(SetOp::Clear) => Clear,
            Collection(SetOp::Size) => Size,
            Collection(SetOp::Empty) => Empty,
            _ => op,
        };
        let result = match (op, args) {
            (Size, []) => Int(len as i32),
            (Empty, []) => Int(i32::from(len == 0)),
            (At, &[i]) | (Set, &[i, _]) => {
                let at = index(i, len)?;
                let old = *items.get(at).ok_or(Bad)?;
                if op == Set {
                    self.map_arg(p, b, args[1])?;
                    b.store(array, at as i32, args[1])?;
                }
                old
            }
            (Find | Last | Contains | Remove, &[needle]) => {
                self.map_arg(p, b, needle)?;
                b.charge(len)?;
                let mut found = None;
                for i in 0..len {
                    let v = b.array_items(array)?[i];
                    if self.group_equals(p, b, v, needle)? {
                        found = Some(i);
                        if op != Last {
                            break;
                        }
                    }
                }
                match op {
                    Remove if found.is_some() => return Err(Error::Framework),
                    Find | Last => Int(found.map_or(-1, |i| i as i32)),
                    _ => Int(i32::from(found.is_some())),
                }
            }
            (Clear, []) if len == 0 => return Ok(None),
            (Clear | RemoveAt | Add | Insert, _) => return Err(Error::Framework),
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests;
