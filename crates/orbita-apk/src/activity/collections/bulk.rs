//! Bulk operations stage changes on a bounded snapshot. The source and
//! destination can alias each other, including views of the same map.
use super::*;
use crate::dex::{BulkOp, IterSource};

fn is_set(v: Value) -> bool {
    matches!(
        v,
        Value::Group(Kind::HashSet | Kind::LinkedHashSet, _)
            | Value::MapView(MapView::Keys | MapView::Entries, _)
    )
}

impl State {
    // These are the only references that may be copied into another
    // collection or array. Map.Entry and File cannot cross this boundary.
    pub(super) fn snapshot(&self, p: &Program, v: Value, b: &mut Budget) -> Result<Vec<Value>> {
        let slot = iteration::source(v, IterSource::Collection)?;
        if b.groups.get(usize::from(slot)) != Some(&true) {
            return Err(Bad);
        }
        let data = match (v, self.groups.cells.get(usize::from(slot))) {
            (Value::Group(Kind::List | Kind::FixedList | Kind::SubList, _), _) => {
                let w = self.groups.window(v, b)?;
                b.charge(w.len())?;
                self.groups.list_items(w, b)?.to_vec()
            }
            (
                Value::Group(kind, _),
                Some(Cell::Members {
                    owner,
                    values,
                    files,
                }),
            ) if *owner == kind => {
                if !files.is_empty() {
                    return Err(Error::Framework);
                }
                b.charge(values.len())?;
                values.clone()
            }
            (Value::MapView(view, _), Some(Cell::Map(_, entries))) => {
                let n = match view {
                    MapView::Keys => 0,
                    MapView::Values => 1,
                    MapView::Entries => return Err(Error::Framework),
                };
                b.charge(entries.len())?;
                entries.iter().map(|pair| pair[n]).collect()
            }
            _ => return Err(Bad),
        };
        for &item in &data {
            self.map_arg(p, b, item)?;
        }
        Ok(data)
    }

    pub(super) fn has_item(
        &self,
        p: &Program,
        b: &mut Budget,
        items: &[Value],
        needle: Value,
    ) -> Result<bool> {
        for &it in items {
            b.charge(1)?;
            if self.group_equals(p, b, it, needle)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn same_collection(
        &self,
        p: &Program,
        b: &mut Budget,
        lhs: Value,
        items: &[Value],
        rhs: Value,
    ) -> Result<bool> {
        if lhs == rhs {
            return Ok(true);
        }
        let set = is_set(lhs);
        if set {
            if !is_set(rhs) {
                return Ok(false);
            }
        } else if !matches!(
            (lhs, rhs),
            (
                Value::Group(Kind::List | Kind::FixedList | Kind::SubList, _),
                Value::Group(Kind::List | Kind::FixedList | Kind::SubList, _)
            )
        ) {
            // The values view inherits identity equality.
            return Ok(false);
        }
        let other = self.snapshot(p, rhs, b)?;
        if items.len() != other.len() {
            return Ok(false);
        }
        for (i, &it) in items.iter().enumerate() {
            let same = if set {
                self.has_item(p, b, &other, it)?
            } else {
                self.group_equals(p, b, it, other[i])?
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn bulk_call(
        &mut self,
        p: &Program,
        kind: IterSource,
        op: BulkOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use BulkOp::*;
        use Value::{Group, Int};
        let &[dst, ref tail @ ..] = args else {
            return Err(Bad);
        };
        let id = iteration::source(dst, kind)?;
        let slot = usize::from(id);
        if b.groups.get(slot) != Some(&true) {
            return Err(Bad);
        }
        if op == Trim {
            if !matches!((kind, tail), (IterSource::ArrayList, [])) {
                return Err(Bad);
            }
            self.groups.edit(id)?.shrink_to_fit();
            b.iteration.changed(id);
            return Ok(None);
        }
        let mut values = self.snapshot(p, dst, b)?;
        let len = values.len();
        let flag = |yes: bool| Int(i32::from(yes));
        let result = match (op, tail) {
            (Array, []) => b.copy_items(values, None)?,
            (ArrayInto, &[dest @ (Value::Array(_) | Value::StringArray(_))]) => {
                b.copy_items(values, Some(dest))?
            }
            (Equals, &[v]) => flag(self.same_collection(p, b, dst, &values, v)?),
            (HashCode, []) => {
                if matches!(dst, Value::MapView(MapView::Values, _)) {
                    return Err(Error::Framework);
                }
                let set = is_set(dst);
                let mut hash = i32::from(!set);
                for it in values {
                    if !set {
                        hash = hash.wrapping_mul(31);
                    }
                    hash = hash.wrapping_add(self.item_hash(p, b, it)?);
                }
                Int(hash)
            }
            (Contains, &[src]) => {
                for item in self.snapshot(p, src, b)? {
                    if !self.has_item(p, b, &values, item)? {
                        return Ok(Some(Int(0)));
                    }
                }
                Int(1)
            }
            (Add, &[_]) | (Insert, &[_, _]) => {
                let at = if op == Insert {
                    index(tail[0], len)?
                } else {
                    len
                };
                let other = self.snapshot(p, *tail.last().ok_or(Bad)?, b)?;
                match dst {
                    Group(Kind::List | Kind::FixedList | Kind::SubList, _) => {
                        let w = self.groups.window(dst, b)?;
                        self.groups.splice(w, at..at, &other, b)?;
                        return Ok(Some(flag(!other.is_empty())));
                    }
                    Group(Kind::HashSet | Kind::LinkedHashSet, _) if op == Add => {
                        for item in other {
                            if !self.has_item(p, b, &values, item)? {
                                if values.len() >= ITEMS {
                                    return Err(Error::Budget);
                                }
                                values.push(item);
                            }
                        }
                        if len == values.len() {
                            return Ok(Some(Int(0)));
                        }
                        let Some(Cell::Members {
                            values: current, ..
                        }) = self.groups.cells.get_mut(slot)
                        else {
                            return Err(Bad);
                        };
                        *current = values;
                    }
                    _ => return Err(Error::Framework),
                }
                b.iteration.changed(id);
                Int(1)
            }
            (Remove | Retain, &[src]) => {
                let other = self.snapshot(p, src, b)?;
                let mut mask = 0u64;
                for (i, item) in values.into_iter().enumerate() {
                    if self.has_item(p, b, &other, item)? == (op == Remove) {
                        mask |= 1u64 << i;
                    }
                }
                if mask == 0 {
                    return Ok(Some(Int(0)));
                }
                if matches!(dst, Group(Kind::List | Kind::FixedList | Kind::SubList, _)) {
                    let w = self.groups.window(dst, b)?;
                    self.groups.remove_mask(w, mask, b)?;
                    return Ok(Some(Int(1)));
                }
                b.charge(len)?;
                let mut keep = || {
                    let remove = mask & 1 != 0;
                    mask >>= 1;
                    !remove
                };
                match self.groups.cells.get_mut(slot) {
                    Some(Cell::Members { values, .. }) => values.retain(|_| keep()),
                    Some(Cell::Map(_, entries)) => entries.retain(|_| keep()),
                    _ => return Err(Bad),
                }
                b.iteration.changed(id);
                Int(1)
            }
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

impl Budget {
    // A destination larger than the collection receives a null terminator.
    // Projected document columns and resource arrays have distinct types.
    fn copy_items(&mut self, values: Vec<Value>, target: Option<Value>) -> Result<Value> {
        if let Some(array @ (Value::Array(id) | Value::StringArray(id))) = target {
            let strings = matches!(array, Value::StringArray(_));
            if strings && values.iter().any(|v| !v.matches(Field::String)) {
                return Err(Bad);
            }
            let dest = self.arrays.get_mut(usize::from(id)).ok_or(Bad)?;
            let n = values.len();
            if dest.len() >= n {
                dest[..n].copy_from_slice(&values);
                if let Some(end) = dest.get_mut(n) {
                    *end = Value::Int(0);
                }
                return Ok(array);
            }
            if strings {
                return self.string_array(values);
            }
        }
        if self.arrays.len() >= platform::ARRAY_COUNT {
            return Err(Error::Budget);
        }
        let out = Value::Array(self.arrays.len() as u8);
        self.arrays.push(values);
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
