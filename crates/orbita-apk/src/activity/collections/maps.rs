//! A bounded, per-Activity Map. HashMap uses binary search. LinkedHashMap
//! preserves insertion order, including replacements and removal followed by insertion.
//! No app-defined comparator, hash function, pointer or grant is accepted.
use super::*;
use crate::dex::MapOp;
use core::cmp::Ordering;

type Entry = [Value; 2];
const NULL: Value = Value::Int(0);

impl Groups {
    pub(super) fn map_kind(&self, id: u8) -> Result<Kind> {
        match self.cells.get(usize::from(id)) {
            Some(Cell::Vacant(k) | Cell::Map(k, _))
                if matches!(k, Kind::HashMap | Kind::LinkedHashMap) =>
            {
                Ok(*k)
            }
            _ => Err(Bad),
        }
    }
    fn init_map(&mut self, id: u8, entries: Vec<Entry>) -> Result<()> {
        let cell = self.cells.get_mut(usize::from(id)).ok_or(Bad)?;
        let Cell::Vacant(kind @ (Kind::HashMap | Kind::LinkedHashMap)) = *cell else {
            return Err(Bad);
        };
        *cell = Cell::Map(kind, entries);
        Ok(())
    }

    // Source maps to copy or compare must be live, not just the receiver.
    pub(super) fn map(&self, id: u8, b: &Budget) -> Result<&[Entry]> {
        if b.groups.get(usize::from(id)) != Some(&true) {
            return Err(Bad);
        }
        match self.cells.get(usize::from(id)) {
            Some(Cell::Map(_, entries)) => Ok(entries),
            _ => Err(Bad),
        }
    }

    pub(super) fn edit_map(&mut self, id: u8) -> Result<&mut Vec<Entry>> {
        match self.cells.get_mut(usize::from(id)) {
            Some(Cell::Map(_, entries)) => Ok(entries),
            _ => Err(Bad),
        }
    }
}

fn flag(result: bool) -> Value {
    Value::Int(i32::from(result))
}

impl State {
    // Validate even when the key is absent or the mutation would be a no-op.
    // An invalid key must not enter an empty table without a comparison.
    pub(super) fn map_arg(&self, p: &Program, b: &Budget, value: Value) -> Result<()> {
        if let Value::Input(id) = value
            && b.live.get(usize::from(id)) != Some(&true)
        {
            return Err(Bad);
        }
        if !matches!(item(value)?, NULL | Value::Integer(_)) {
            value.string_ref(p, self)?;
        }
        Ok(())
    }

    // The order only groups equal keys. In particular, the boxed integer 7,
    // the String "7", the empty String and null are all distinct keys.
    fn map_order(
        &self,
        p: &Program,
        b: &mut Budget,
        left: Value,
        right: Value,
    ) -> Result<Ordering> {
        b.charge(1)?;
        Ok(match (left, right) {
            _ if left == right => Ordering::Equal,
            (NULL, _) => Ordering::Less,
            (_, NULL) => Ordering::Greater,
            (Value::Integer(a), Value::Integer(c)) => a.cmp(&c),
            (Value::Integer(_), _) => Ordering::Less,
            (_, Value::Integer(_)) => Ordering::Greater,
            _ => {
                let a = left.string_ref(p, self)?;
                let c = right.string_ref(p, self)?;
                b.charge(a.len() + c.len())?;
                a.cmp(&c)
            }
        })
    }

    pub(super) fn map_index(
        &self,
        p: &Program,
        b: &mut Budget,
        id: u8,
        entries: &[Entry],
        key: Value,
    ) -> Result<(usize, bool)> {
        if self.groups.map_kind(id)? == Kind::LinkedHashMap {
            for (i, pair) in entries.iter().enumerate() {
                if self.map_order(p, b, pair[0], key)? == Ordering::Equal {
                    return Ok((i, true));
                }
            }
            return Ok((entries.len(), false));
        }
        let (mut low, mut high) = (0, entries.len());
        while low < high {
            let mid = low + (high - low) / 2;
            match self.map_order(p, b, entries[mid][0], key)? {
                Ordering::Less => low = mid + 1,
                Ordering::Equal => return Ok((mid, true)),
                Ordering::Greater => high = mid,
            }
        }
        Ok((low, false))
    }

    // Java String.hashCode uses UTF-16 units and wrapping 32-bit arithmetic.
    pub(super) fn item_hash(&self, p: &Program, b: &mut Budget, value: Value) -> Result<i32> {
        match value {
            NULL => Ok(0),
            Value::Integer(n) => Ok(n),
            _ => {
                let text = value.string_ref(p, self)?;
                b.charge(text.len())?;
                Ok(text
                    .encode_utf16()
                    .fold(0i32, |a, u| a.wrapping_mul(31).wrapping_add(i32::from(u))))
            }
        }
    }

    pub(super) fn map_call(
        &mut self,
        p: &Program,
        id: u8,
        op: MapOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use MapOp::*;
        use Value::Group;
        match (op, args) {
            (New, []) => self.groups.init_map(id, Vec::new())?,
            (Capacity, &[cap]) => {
                let n = index(cap, ITEMS)?;
                b.charge(n)?;
                self.groups.init_map(id, Vec::with_capacity(n))?;
            }
            (Copy, &[Group(kind @ (Kind::HashMap | Kind::LinkedHashMap), src)]) => {
                if self.groups.map_kind(src)? != kind {
                    return Err(Bad);
                }
                let other = self.groups.map(src, b)?;
                b.charge(other.len())?;
                let copied =
                    if kind == Kind::LinkedHashMap && self.groups.map_kind(id)? == Kind::HashMap {
                        let mut sorted = Vec::with_capacity(other.len());
                        for pair in other {
                            let (at, _) = self.map_index(p, b, id, &sorted, pair[0])?;
                            b.charge(sorted.len() - at)?;
                            sorted.insert(at, *pair);
                        }
                        sorted
                    } else {
                        other.to_vec()
                    };
                self.groups.init_map(id, copied)?;
            }
            _ => return self.ready_map_call(p, id, op, args, b),
        }
        Ok(None)
    }

    fn ready_map_call(
        &mut self,
        p: &Program,
        id: u8,
        op: MapOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use MapOp::*;
        use Value::{Group, Int};
        let entries = self.groups.map(id, b)?;
        let len = entries.len();
        let result = match (op, args) {
            (Size, []) => Int(len as i32),
            (Empty, []) => flag(len == 0),
            (Keys, []) => Value::MapView(MapView::Keys, id),
            (Values, []) => Value::MapView(MapView::Values, id),
            (Entries, []) => Value::MapView(MapView::Entries, id),
            (Clear, []) => {
                b.charge(len)?;
                self.groups.edit_map(id)?.clear();
                b.iteration.changed(id);
                return Ok(None);
            }
            (Clone, []) => {
                b.charge(len)?;
                let copy = entries.to_vec();
                let handle = self.groups.allocate(self.groups.map_kind(id)?, b)?;
                let Group(_, slot) = handle else {
                    return Err(Bad);
                };
                self.groups.init_map(slot, copy)?;
                handle
            }
            (PutAll, &[Group(kind @ (Kind::HashMap | Kind::LinkedHashMap), src)]) => {
                if self.groups.map_kind(src)? != kind {
                    return Err(Bad);
                }
                let source = self.groups.map(src, b)?;
                if src == id || source.is_empty() {
                    return Ok(None);
                }
                // Stage independently so a limit hit halfway through cannot
                // leak partial updates or overwrite the original key object.
                b.charge(len + source.len())?;
                let mut out = entries.to_vec();
                for &[key, value] in source {
                    let (at, found) = self.map_index(p, b, id, &out, key)?;
                    if found {
                        out[at][1] = value;
                    } else {
                        if out.len() >= ITEMS {
                            return Err(Error::Budget);
                        }
                        b.charge(out.len() - at)?;
                        out.insert(at, [key, value]);
                    }
                }
                if out.len() != len {
                    b.iteration.changed(id);
                }
                *self.groups.edit_map(id)? = out;
                return Ok(None);
            }
            (Equals, &[Group(kind @ (Kind::HashMap | Kind::LinkedHashMap), other)]) => {
                if self.groups.map_kind(other)? != kind {
                    return Err(Bad);
                }
                let rhs = self.groups.map(other, b)?;
                if other == id || rhs.len() != len {
                    return Ok(Some(flag(other == id)));
                }
                b.charge(len)?;
                let same_order =
                    kind == Kind::HashMap && self.groups.map_kind(id)? == Kind::HashMap;
                for (i, &[key, value]) in entries.iter().enumerate() {
                    let (index, found) = if same_order {
                        (i, self.group_equals(p, b, key, rhs[i][0])?)
                    } else {
                        self.map_index(p, b, other, rhs, key)?
                    };
                    if !found || !self.group_equals(p, b, value, rhs[index][1])? {
                        return Ok(Some(flag(false)));
                    }
                }
                flag(true)
            }
            (Equals, &[_]) => flag(false),
            (HashCode, []) => {
                b.charge(len)?;
                let mut hash = 0i32;
                for &[k, v] in entries {
                    hash = hash.wrapping_add(self.item_hash(p, b, k)? ^ self.item_hash(p, b, v)?);
                }
                Int(hash)
            }
            (ContainsValue, &[needle]) => {
                self.map_arg(p, b, needle)?;
                b.charge(len)?;
                for &[_, value] in entries {
                    if self.group_equals(p, b, value, needle)? {
                        return Ok(Some(flag(true)));
                    }
                }
                flag(false)
            }
            (Get | ContainsKey | Remove, &[_])
            | (GetOrDefault | Put | PutIfAbsent | RemoveIf | Replace, &[_, _])
            | (ReplaceIf, &[_, _, _]) => {
                for &arg in args {
                    self.map_arg(p, b, arg)?;
                }
                let key = args[0];
                let (at, found) = self.map_index(p, b, id, entries, key)?;
                let old = if found { entries[at][1] } else { NULL };
                match op {
                    ContainsKey => flag(found),
                    Get => old,
                    GetOrDefault => {
                        if found {
                            old
                        } else {
                            args[1]
                        }
                    }
                    Remove | RemoveIf => {
                        let remove =
                            found && (op == Remove || self.group_equals(p, b, old, args[1])?);
                        if remove {
                            b.charge(len - at)?;
                            self.groups.edit_map(id)?.remove(at);
                            b.iteration.changed(id);
                        }
                        if op == Remove { old } else { flag(remove) }
                    }
                    Put | PutIfAbsent | Replace | ReplaceIf => {
                        let update = match op {
                            Put => true,
                            PutIfAbsent => old == NULL,
                            Replace => found,
                            ReplaceIf => found && self.group_equals(p, b, old, args[1])?,
                            _ => return Err(Bad),
                        };
                        if update {
                            let next = *args.last().ok_or(Bad)?;
                            if found {
                                b.charge(1)?;
                                self.groups.edit_map(id)?[at][1] = next;
                            } else {
                                if len >= ITEMS {
                                    return Err(Error::Budget);
                                }
                                b.charge(len - at + 1)?;
                                self.groups.edit_map(id)?.insert(at, [key, next]);
                                b.iteration.changed(id);
                            }
                        }
                        if op == ReplaceIf { flag(update) } else { old }
                    }
                    _ => return Err(Bad),
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests;
