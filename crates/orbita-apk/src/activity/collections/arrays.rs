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
}

#[cfg(test)]
mod tests;
