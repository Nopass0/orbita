//! Bulk operations stage changes on a bounded snapshot. The source and
//! destination can alias each other, including views of the same map.
use super::*;
use crate::dex::{BulkOp, IterSource};

fn is_set(v: Value) -> bool {
    matches!(
        v,
        Value::Group(Kind::HashSet, _) | Value::MapView(MapView::Keys | MapView::Entries, _)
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
            (Value::Group(Kind::List, _), Some(Cell::References(Kind::List, items))) => {
                b.charge(items.len())?;
                items.clone()
            }
            (Value::Group(Kind::FixedList, _), Some(Cell::Fixed(array))) => {
                let values = b.array_items(*array)?.to_vec();
                b.charge(values.len())?;
                values
            }
            (Value::Group(Kind::HashSet, _), Some(Cell::Members { values, files })) => {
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
                Value::Group(Kind::List | Kind::FixedList, _),
                Value::Group(Kind::List | Kind::FixedList, _)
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
            (ArrayInto, &[Value::Array(dest)]) => b.copy_items(values, Some(dest))?,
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
                    Group(Kind::List, _) => {
                        if len + other.len() > ITEMS {
                            return Err(Error::Budget);
                        }
                        if other.is_empty() {
                            return Ok(Some(Int(0)));
                        }
                        b.charge(len - at + other.len())?;
                        self.groups.edit(id)?.splice(at..at, other);
                    }
                    Group(Kind::FixedList, _) if other.is_empty() => return Ok(Some(Int(0))),
                    Group(Kind::HashSet, _) if op == Add => {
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
                b.charge(len)?;
                let mut keep = || {
                    let remove = mask & 1 != 0;
                    mask >>= 1;
                    !remove
                };
                match self.groups.cells.get_mut(slot) {
                    Some(Cell::Members { values, .. } | Cell::References(Kind::List, values)) => {
                        values.retain(|_| keep())
                    }
                    Some(Cell::Map(_, entries)) => entries.retain(|_| keep()),
                    Some(Cell::Fixed(_)) => return Err(Error::Framework),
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
    fn copy_items(&mut self, values: Vec<Value>, target: Option<u8>) -> Result<Value> {
        if let Some(id) = target {
            let dest = self.arrays.get_mut(usize::from(id)).ok_or(Bad)?;
            let n = values.len();
            if dest.len() >= n {
                dest[..n].copy_from_slice(&values);
                if let Some(end) = dest.get_mut(n) {
                    *end = Value::Int(0);
                }
                return Ok(Value::Array(id));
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
