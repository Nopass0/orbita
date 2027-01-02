//! Live collection views and event-local iterators. No borrowed reference or
//! iterator crosses a DEX service call. An entry is a checked map slot, index
//! and revision, so external edits cannot silently retarget a pending write.
use super::*;
use crate::dex::{EntryOp, IterOp, IterSource, MapOp};

const MAX_CURSORS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::activity) enum MapView {
    Keys,
    Values,
    Entries,
}

#[derive(Clone, Copy)]
struct Cursor {
    owner: Value,
    slot: u8,
    revision: u16,
    next: u8,
    last: Option<u8>,
    bidirectional: bool,
}

#[derive(Default)]
pub(in crate::activity) struct Iteration {
    revisions: [u16; SLOTS],
    cursors: Vec<Cursor>,
}

impl Iteration {
    pub(super) fn changed(&mut self, id: u8) {
        // One revision per structural operation on an already checked slot.
        // Event-local revisions cannot wrap within the instruction budget.
        const {
            assert!(STEPS < u16::MAX as usize);
        }
        self.revisions[usize::from(id)] += 1;
    }

    fn revision(&self, id: u8) -> Result<u16> {
        self.revisions.get(usize::from(id)).copied().ok_or(Bad)
    }
}

pub(super) fn source(subject: Value, owner: IterSource) -> Result<u8> {
    use IterSource::*;
    use Value::{Group, MapView as View};
    match (subject, owner) {
        (Group(Kind::List, id), ArrayList | List | Collection | Iterable)
        | (Group(Kind::FixedList, id), List | Collection | Iterable)
        | (Group(Kind::HashSet, id), HashSet | Set | Collection | Iterable)
        | (View(_, id), Collection | Iterable)
        | (View(MapView::Keys | MapView::Entries, id), Set) => Ok(id),
        _ => Err(Bad),
    }
}

impl Groups {
    fn cursor_len(&self, cursor: Cursor, b: &Budget) -> Result<usize> {
        let id = cursor.slot;
        if b.groups.get(usize::from(id)) != Some(&true)
            || b.iteration.revision(id)? != cursor.revision
        {
            return Err(Bad);
        }
        match (cursor.owner, self.cells.get(usize::from(id))) {
            (Value::Group(Kind::List, _), Some(Cell::References(Kind::List, items))) => {
                Ok(items.len())
            }
            (Value::Group(Kind::HashSet, _), Some(Cell::Members { values, files })) => {
                // File comparisons in Set retain private names only. They can
                // never be converted into a file handle via iteration.
                if !files.is_empty() {
                    return Err(Error::Framework);
                }
                Ok(values.len())
            }
            (Value::Group(Kind::FixedList, _), Some(Cell::Fixed(array))) => {
                Ok(b.array_items(*array)?.len())
            }
            (Value::MapView(..), Some(Cell::Map(_, entries))) => Ok(entries.len()),
            _ => Err(Bad),
        }
    }

    fn begin(
        &self,
        owner: IterSource,
        indexed: Option<bool>,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        let (subject, start) = match (indexed, args) {
            (Some(true), &[v, at]) => (v, at),
            (Some(false) | None, &[v]) => (v, Value::Int(0)),
            _ => return Err(Bad),
        };
        if indexed.is_some() && !matches!(owner, IterSource::List | IterSource::ArrayList) {
            return Err(Bad);
        }
        let id = source(subject, owner)?;
        let mut new = Cursor {
            owner: subject,
            slot: id,
            revision: b.iteration.revision(id)?,
            next: 0,
            last: None,
            bidirectional: indexed.is_some(),
        };
        new.next = index(start, self.cursor_len(new, b)?)? as u8;
        let index = b.iteration.cursors.len();
        if index >= MAX_CURSORS {
            return Err(Error::Budget);
        }
        b.iteration.cursors.push(new);
        Ok(Some(Value::Iterator(index as u8)))
    }

    fn advance(
        &mut self,
        op: IterOp,
        list: bool,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        let &[Value::Iterator(handle), ref tail @ ..] = args else {
            return Err(Bad);
        };
        let pos = usize::from(handle);
        let mut cursor = *b.iteration.cursors.get(pos).ok_or(Bad)?;
        // A ListIterator is also an Iterator. The reverse is not valid.
        if (list && !cursor.bidirectional)
            || (!list && !matches!(op, IterOp::HasNext | IterOp::Next | IterOp::Remove))
        {
            return Err(Bad);
        }
        let len = self.cursor_len(cursor, b)?;
        let id = cursor.slot;
        let next = usize::from(cursor.next);
        let cell = self.cells.get_mut(usize::from(id)).ok_or(Bad)?;
        let result = match (op, tail) {
            (IterOp::HasNext, []) => Some(Value::Int(i32::from(next < len))),
            (IterOp::HasPrevious, []) => Some(Value::Int(i32::from(next > 0))),
            (IterOp::NextIndex, []) => Some(Value::Int(next as i32)),
            (IterOp::PreviousIndex, []) => Some(Value::Int(next as i32 - 1)),
            (IterOp::Next | IterOp::Previous, []) => {
                let at = if op == IterOp::Next {
                    next
                } else {
                    next.checked_sub(1).ok_or(Bad)?
                };
                if at >= len {
                    return Err(Bad);
                }
                let item = match (cursor.owner, cell) {
                    (_, Cell::Fixed(array)) => b.array_items(*array)?[at],
                    (Value::MapView(view, _), Cell::Map(_, entries)) => match view {
                        MapView::Keys => entries[at][0],
                        MapView::Values => entries[at][1],
                        MapView::Entries => Value::MapEntry(id, at as u8, cursor.revision),
                    },
                    (_, Cell::References(Kind::List, values) | Cell::Members { values, .. }) => {
                        values[at]
                    }
                    _ => return Err(Bad),
                };
                cursor.last = Some(at as u8);
                cursor.next = (at + usize::from(op == IterOp::Next)) as u8;
                Some(item)
            }
            (IterOp::Remove, []) => {
                let at = usize::from(cursor.last.take().ok_or(Bad)?);
                if at >= len {
                    return Err(Bad);
                }
                b.charge(len - at)?;
                match cell {
                    Cell::Fixed(_) => return Err(Error::Framework),
                    Cell::Map(_, entries) => {
                        entries.remove(at);
                    }
                    Cell::References(Kind::List, values) | Cell::Members { values, .. } => {
                        values.remove(at);
                    }
                    _ => return Err(Bad),
                }
                if at < next {
                    cursor.next -= 1;
                }
                b.iteration.changed(id);
                cursor.revision = b.iteration.revision(id)?;
                None
            }
            (IterOp::Set | IterOp::Add, &[v]) => {
                if let Cell::Fixed(array) = cell {
                    if op == IterOp::Add {
                        return Err(Error::Framework);
                    }
                    b.store(*array, i32::from(cursor.last.ok_or(Bad)?), v)?;
                    return Ok(None);
                }
                let Cell::References(Kind::List, values) = cell else {
                    return Err(Bad);
                };
                if op == IterOp::Set {
                    let at = usize::from(cursor.last.ok_or(Bad)?);
                    *values.get_mut(at).ok_or(Bad)? = item(v)?;
                } else {
                    if len == ITEMS {
                        return Err(Error::Budget);
                    }
                    b.charge(len - next + 1)?;
                    values.insert(next, item(v)?);
                    cursor.next += 1;
                    cursor.last = None;
                    b.iteration.changed(id);
                    cursor.revision = b.iteration.revision(id)?;
                }
                None
            }
            _ => return Err(Bad),
        };
        b.iteration.cursors[pos] = cursor;
        Ok(result)
    }

    fn pair(&self, entry: Value, b: &Budget) -> Result<[Value; 2]> {
        let Value::MapEntry(id, index, revision) = entry else {
            return Err(Bad);
        };
        if b.iteration.revision(id)? != revision {
            return Err(Bad);
        }
        self.map(id, b)?.get(usize::from(index)).copied().ok_or(Bad)
    }
}

impl State {
    pub(super) fn iteration_call(
        &mut self,
        p: &Program,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        match op {
            Op::Begin(owner) => self.groups.begin(owner, None, args, b),
            Op::ListBegin(owner, indexed) => self.groups.begin(owner, Some(indexed), args, b),
            Op::Iterator(action) | Op::ListIterator(action) => {
                if let [_, v] = args {
                    self.map_arg(p, b, *v)?;
                }
                self.groups
                    .advance(action, matches!(op, Op::ListIterator(_)), args, b)
            }
            Op::Entry(action) => self.entry_call(p, action, args, b),
            _ => Err(Bad),
        }
    }

    fn entry_call(
        &mut self,
        p: &Program,
        op: EntryOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        let &[entry @ Value::MapEntry(id, at, _), ref tail @ ..] = args else {
            return Err(Bad);
        };
        let [key, old] = self.groups.pair(entry, b)?;
        let result = match (op, tail) {
            (EntryOp::Key, []) => key,
            (EntryOp::Value, []) => old,
            (EntryOp::SetValue, &[value]) => {
                self.map_arg(p, b, value)?;
                self.groups.edit_map(id)?[usize::from(at)][1] = value;
                old
            }
            (EntryOp::HashCode, []) => {
                Value::Int(self.item_hash(p, b, key)? ^ self.item_hash(p, b, old)?)
            }
            (EntryOp::Equals, &[other @ Value::MapEntry(..)]) => {
                let [k, v] = self.groups.pair(other, b)?;
                Value::Int(i32::from(
                    self.group_equals(p, b, key, k)? && self.group_equals(p, b, old, v)?,
                ))
            }
            (EntryOp::Equals, [_]) => Value::Int(0),
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }

    pub(super) fn map_view(
        &mut self,
        p: &Program,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        let &[Value::MapView(view, id), ref tail @ ..] = args else {
            return Err(Bad);
        };
        let action = match op {
            Op::Collection(op) => op,
            Op::SetInterface(op) if view != MapView::Values => op,
            _ => return Err(Bad),
        };
        let entries = self.groups.map(id, b)?;
        match (action, tail) {
            (SetOp::Clear, []) => self.map_call(p, id, MapOp::Clear, &[], b),
            (SetOp::Size, []) => Ok(Some(Value::Int(entries.len() as i32))),
            (SetOp::Empty, []) => Ok(Some(Value::Int(i32::from(entries.is_empty())))),
            (SetOp::Contains | SetOp::Remove, &[needle]) => {
                let at = match view {
                    MapView::Keys => {
                        self.map_arg(p, b, needle)?;
                        let (index, found) = self.map_index(p, b, id, entries, needle)?;
                        found.then_some(index)
                    }
                    MapView::Entries if matches!(needle, Value::MapEntry(..)) => {
                        let [k, v] = self.groups.pair(needle, b)?;
                        let (index, found) = self.map_index(p, b, id, entries, k)?;
                        (found && self.group_equals(p, b, entries[index][1], v)?).then_some(index)
                    }
                    MapView::Entries => None,
                    MapView::Values => {
                        self.map_arg(p, b, needle)?;
                        b.charge(entries.len())?;
                        let mut found = None;
                        for (index, &[_, value]) in entries.iter().enumerate() {
                            if self.group_equals(p, b, value, needle)? {
                                found = Some(index);
                                break;
                            }
                        }
                        found
                    }
                };
                if action == SetOp::Remove
                    && let Some(index) = at
                {
                    b.charge(entries.len() - index)?;
                    self.groups.edit_map(id)?.remove(index);
                    b.iteration.changed(id);
                }
                Ok(Some(Value::Int(i32::from(at.is_some()))))
            }
            (SetOp::Add, [_]) => Err(Error::Framework),
            _ => Err(Bad),
        }
    }
}

#[cfg(test)]
mod tests;
