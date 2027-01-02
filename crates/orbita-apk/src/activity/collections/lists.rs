//! List windows share their root's storage. The parent chain is acyclic:
//! each subList is allocated after its parent, and no slot can be reused
//! during one event. Views cannot be serialized into fields or other lists.
use super::*;
use crate::dex::IterSource;
use core::ops::Range;

#[derive(Clone, Copy)]
pub(super) struct Window {
    root: u8,
    start: u8,
    len: u8,
    revision: u16,
    through: Option<u8>,
}

impl Window {
    pub(super) fn len(self) -> usize {
        usize::from(self.len)
    }
    fn range(self) -> Range<usize> {
        let start = usize::from(self.start);
        start..start + self.len()
    }
}

impl Groups {
    pub(super) fn window(&self, subject: Value, b: &Budget) -> Result<Window> {
        let Value::Group(kind, id) = subject else {
            return Err(Bad);
        };
        let slot = usize::from(id);
        if b.groups.get(slot) != Some(&true) {
            return Err(Bad);
        }
        let len = match (kind, self.cells.get(slot)) {
            (Kind::List, Some(Cell::References(Kind::List, items))) => items.len(),
            (Kind::FixedList, Some(Cell::Fixed(array))) => b.array_items(*array)?.len(),
            (Kind::SubList, Some(Cell::Window(parent))) => {
                if b.groups.get(usize::from(parent.root)) != Some(&true)
                    || b.iteration.revision(parent.root)? != parent.revision
                {
                    return Err(Bad);
                }
                return Ok(Window {
                    through: Some(id),
                    ..*parent
                });
            }
            _ => return Err(Bad),
        };
        Ok(Window {
            root: id,
            start: 0,
            len: len as u8,
            revision: b.iteration.revision(id)?,
            through: None,
        })
    }

    pub(super) fn list_items<'a>(&'a self, w: Window, b: &'a Budget) -> Result<&'a [Value]> {
        let all = match self.cells.get(usize::from(w.root)) {
            Some(Cell::Fixed(array)) => b.array_items(*array)?,
            _ => self.items(w.root)?,
        };
        all.get(w.range()).ok_or(Bad)
    }

    pub(super) fn sub_list(
        &mut self,
        owner: IterSource,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Value> {
        let &[subject, from, to] = args else {
            return Err(Bad);
        };
        iteration::source(subject, owner)?;
        let mut w = self.window(subject, b)?;
        let from = index(from, w.len())?;
        let to = index(to, w.len())?;
        w.len = to.checked_sub(from).ok_or(Bad)? as u8;
        w.start += from as u8;
        let view = self.allocate(Kind::SubList, b)?;
        let Value::Group(_, id) = view else {
            return Err(Bad);
        };
        self.cells[usize::from(id)] = Cell::Window(w);
        Ok(view)
    }

    pub(super) fn overwrite(
        &mut self,
        w: Window,
        at: usize,
        v: Value,
        b: &mut Budget,
    ) -> Result<()> {
        if at >= w.len() {
            return Err(Bad);
        }
        let absolute = w.range().start + at;
        match self.cells.get_mut(usize::from(w.root)) {
            Some(Cell::Fixed(array)) => b.store(*array, absolute as i32, v),
            Some(Cell::References(Kind::List, items)) => {
                *items.get_mut(absolute).ok_or(Bad)? = item(v)?;
                Ok(())
            }
            _ => Err(Bad),
        }
    }

    fn editable(&mut self, w: Window) -> Result<&mut Vec<Value>> {
        match self.cells.get_mut(usize::from(w.root)) {
            Some(Cell::References(Kind::List, items)) => Ok(items),
            Some(Cell::Fixed(_)) => Err(Error::Framework),
            _ => Err(Bad),
        }
    }

    // Every structural edit invalidates other iterators and sibling views.
    // Only views through which the edit was made see their size adjusted.
    fn resize(&mut self, w: Window, delta: isize, b: &mut Budget) -> Result<()> {
        b.iteration.changed(w.root);
        let revision = b.iteration.revision(w.root)?;
        let mut through = w.through;
        while let Some(slot) = through {
            let Some(Cell::Window(parent)) = self.cells.get_mut(usize::from(slot)) else {
                return Err(Bad);
            };
            parent.len = u8::try_from(parent.len().checked_add_signed(delta).ok_or(Bad)?)
                .map_err(|_| Bad)?;
            parent.revision = revision;
            b.iteration.changed(slot);
            through = parent.through;
        }
        Ok(())
    }

    pub(super) fn splice(
        &mut self,
        w: Window,
        range: Range<usize>,
        values: &[Value],
        b: &mut Budget,
    ) -> Result<()> {
        if range.start > range.end || range.end > w.len() {
            return Err(Bad);
        }
        if range.is_empty() && values.is_empty() {
            return Ok(());
        }
        let root = self.editable(w)?;
        if root.len() - range.len() + values.len() > ITEMS {
            return Err(Error::Budget);
        }
        let start = w.range().start + range.start;
        let end = w.range().start + range.end;
        b.charge(root.len() - start + values.len())?;
        root.splice(start..end, values.iter().copied());
        self.resize(w, values.len() as isize - range.len() as isize, b)
    }

    pub(super) fn remove_mask(&mut self, w: Window, mask: u64, b: &mut Budget) -> Result<()> {
        let root = self.editable(w)?;
        let mut bits = mask.checked_shl(u32::from(w.start)).ok_or(Bad)?;
        b.charge(root.len())?;
        root.retain(|_| {
            let keep = bits & 1 == 0;
            bits >>= 1;
            keep
        });
        self.resize(w, -(mask.count_ones() as isize), b)
    }
}

impl State {
    pub(super) fn list(
        &mut self,
        p: &Program,
        subject: Value,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use ListOp::*;
        use Value::Int;
        let w = self.groups.window(subject, b)?;
        let len = w.len();
        let op = match op {
            Op::Collection(SetOp::Add) => Add,
            Op::Collection(SetOp::Contains) => Contains,
            Op::Collection(SetOp::Remove) => Remove,
            Op::Collection(SetOp::Clear) => Clear,
            Op::Collection(SetOp::Size) => Size,
            Op::Collection(SetOp::Empty) => Empty,
            Op::ListVirtual(action) if matches!(subject, Value::Group(Kind::List, _)) => action,
            Op::ListInterface(action) if action != Ensure => action,
            _ => return Err(Bad),
        };
        let result = match (op, args) {
            (Size, []) => Int(len as i32),
            (Empty, []) => Int(i32::from(len == 0)),
            (Clear, []) => {
                self.groups.splice(w, 0..len, &[], b)?;
                return Ok(None);
            }
            (Ensure, &[cap]) => {
                let cap = index(cap, ITEMS)?;
                self.groups.edit(w.root)?.reserve(cap.saturating_sub(len));
                return Ok(None);
            }
            (At | RemoveAt, &[at]) | (Set, &[at, _]) => {
                let i = index(at, len)?;
                let old = *self.groups.list_items(w, b)?.get(i).ok_or(Bad)?;
                if op == RemoveAt {
                    self.groups.splice(w, i..i + 1, &[], b)?;
                } else if op == Set {
                    self.map_arg(p, b, args[1])?;
                    self.groups.overwrite(w, i, args[1], b)?;
                }
                old
            }
            (Add, &[v]) | (Insert, &[_, v]) => {
                self.map_arg(p, b, v)?;
                let at = if op == Add { len } else { index(args[0], len)? };
                self.groups.splice(w, at..at, &[v], b)?;
                if op == Insert {
                    return Ok(None);
                }
                Int(1)
            }
            (Find | Last | Contains | Remove, &[needle]) => {
                self.map_arg(p, b, needle)?;
                b.charge(len)?;
                let mut found = None;
                for i in 0..len {
                    let v = self.groups.list_items(w, b)?[i];
                    if self.group_equals(p, b, v, needle)? {
                        found = Some(i);
                        if op != Last {
                            break;
                        }
                    }
                }
                if op == Remove
                    && let Some(i) = found
                {
                    self.groups.splice(w, i..i + 1, &[], b)?;
                }
                if matches!(op, Find | Last) {
                    Int(found.map_or(-1, |n| n as i32))
                } else {
                    Int(i32::from(found.is_some()))
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests;
