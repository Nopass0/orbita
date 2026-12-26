//! Activity-owned values. Handles cannot store file, camera, UI or network
//! grants. Lists are flat, references are scoped to this Activity, and the
//! interpreter serializes events. No threads or host pointers are exposed.
use super::*;
use crate::dex::{CatalogOp, GroupKind as Kind, GroupOp as Op};

pub(super) const SLOTS: usize = 12;
const ITEMS: usize = 64;

#[derive(Clone, Default)]
pub(super) struct Groups {
    cells: Vec<Option<Vec<Value>>>,
}

impl Groups {
    // Group handles can survive an event only in typed Activity fields.
    // An event reserves every slot it touches, including temporary copies.
    pub(super) fn mark(&self, fields: &[Value]) -> Result<[bool; SLOTS]> {
        let mut live = [false; SLOTS];
        for &v in fields {
            if let Value::Group(_, slot) = v {
                self.items(slot)?;
                *live.get_mut(usize::from(slot)).ok_or(Bad)? = true;
            }
        }
        Ok(live)
    }

    pub(super) fn values<'a>(&'a self, fields: &'a [Value]) -> impl Iterator<Item = Value> + 'a {
        self.cells
            .iter()
            .enumerate()
            .filter_map(move |(id, slot)| {
                let live = fields
                    .iter()
                    .any(|v| matches!(v, Value::Group(_, i) if usize::from(*i) == id));
                if live { slot.as_ref() } else { None }
            })
            .flatten()
            .copied()
    }

    pub(super) fn allocate(&mut self, kind: Kind, budget: &mut Budget) -> Result<Value> {
        let i = budget.groups.iter().position(|v| !v).ok_or(Error::Budget)?;
        budget.groups[i] = true;
        if i == self.cells.len() {
            self.cells.push(None);
        } else {
            *self.cells.get_mut(i).ok_or(Bad)? = None;
        }
        Ok(Value::Group(kind, i as u8))
    }

    pub(super) fn items(&self, id: u8) -> Result<&[Value]> {
        self.cells
            .get(usize::from(id))
            .and_then(Option::as_deref)
            .ok_or(Bad)
    }

    fn edit(&mut self, id: u8) -> Result<&mut Vec<Value>> {
        self.cells
            .get_mut(usize::from(id))
            .and_then(Option::as_mut)
            .ok_or(Bad)
    }

    fn init(&mut self, id: u8, items: Vec<Value>) -> Result<()> {
        let cell = self.cells.get_mut(usize::from(id)).ok_or(Bad)?;
        if cell.is_some() {
            return Err(Bad);
        }
        *cell = Some(items);
        Ok(())
    }
}

fn index(v: Value, end: usize) -> Result<usize> {
    let i = usize::try_from(v.int()?).map_err(|_| Bad)?;
    if i > end {
        return Err(Bad);
    }
    Ok(i)
}

fn item(v: Value) -> Result<Value> {
    if v.matches(Field::String) || matches!(v, Value::Integer(_)) {
        Ok(v)
    } else {
        Err(Bad)
    }
}

pub(super) fn list_op(op: CatalogOp) -> Result<Op> {
    match op {
        CatalogOp::At => Ok(Op::At),
        CatalogOp::Size => Ok(Op::Size),
        _ => Err(Bad),
    }
}

impl State {
    fn group_equals(&self, p: &Program, b: &mut Budget, left: Value, right: Value) -> Result<bool> {
        if left == right {
            return Ok(true);
        }
        if [left, right]
            .iter()
            .any(|v| matches!(v, Value::Int(0) | Value::Integer(_)))
        {
            return Ok(false);
        }
        let a = left.string_ref(p, self)?;
        let c = right.string_ref(p, self)?;
        b.charge(a.len() + c.len())?;
        Ok(a == c)
    }

    pub(super) fn group_call(
        &mut self,
        p: &Program,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Op::*;
        use Value::Group;
        let &[Group(kind, id), ref tail @ ..] = args else {
            return Err(Bad);
        };
        // A slot is usable only by the current event, or as a field root.
        if b.groups.get(usize::from(id)) != Some(&true) {
            return Err(Bad);
        }
        if kind == Kind::Atomic {
            return self.atomic(id, op, tail);
        }
        match (op, tail) {
            (New, []) => self.groups.init(id, Vec::new())?,
            (Capacity, &[cap]) => {
                self.groups
                    .init(id, Vec::with_capacity(index(cap, ITEMS)?))?;
            }
            (Copy, &[Group(Kind::List, src)]) => {
                let values = self.groups.items(src)?;
                b.charge(values.len())?;
                self.groups.init(id, values.to_vec())?;
            }
            _ => return self.list(p, id, op, tail, b),
        }
        Ok(None)
    }

    fn list(
        &mut self,
        p: &Program,
        id: u8,
        op: Op,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Op::*;
        use Value::{Group, Int};
        let values = self.groups.items(id)?;
        let len = values.len();
        let result = match (op, args) {
            (Size, []) => Int(len as i32),
            (Empty, []) => Int(i32::from(len == 0)),
            (Clear, []) => {
                self.groups.edit(id)?.clear();
                return Ok(None);
            }
            (Ensure, &[cap]) => {
                let cap = index(cap, ITEMS)?;
                self.groups.edit(id)?.reserve(cap.saturating_sub(len));
                return Ok(None);
            }
            (At | RemoveAt, &[at]) | (Set, &[at, _]) => {
                let i = index(at, len)?;
                let old = *values.get(i).ok_or(Bad)?;
                if op == RemoveAt {
                    b.charge(len - i)?;
                    self.groups.edit(id)?.remove(i);
                } else if op == Set {
                    self.groups.edit(id)?[i] = item(args[1])?;
                }
                old
            }
            (Add, &[v]) | (Insert, &[_, v]) => {
                if len == ITEMS {
                    return Err(Error::Budget);
                }
                let at = if op == Add { len } else { index(args[0], len)? };
                b.charge(len - at + 1)?;
                self.groups.edit(id)?.insert(at, item(v)?);
                if op == Insert {
                    return Ok(None);
                }
                Int(1)
            }
            (AddAll, &[Group(Kind::List, src)]) | (InsertAll, &[_, Group(Kind::List, src)]) => {
                let at = if op == AddAll {
                    len
                } else {
                    index(args[0], len)?
                };
                let other = self.groups.items(src)?;
                if len + other.len() > ITEMS {
                    return Err(Error::Budget);
                }
                b.charge(len - at + other.len())?;
                if other.is_empty() {
                    return Ok(Some(Int(0)));
                }
                let snapshot = other.to_vec();
                self.groups.edit(id)?.splice(at..at, snapshot);
                Int(1)
            }
            (Find | Last | Contains | Remove, &[needle]) => {
                let needle = item(needle)?;
                b.charge(len)?;
                let mut found = None;
                for (i, &v) in values.iter().enumerate() {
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
                    self.groups.edit(id)?.remove(i);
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

    fn atomic(&mut self, id: u8, op: Op, args: &[Value]) -> Result<Option<Value>> {
        use Op::*;
        if op == NewRef {
            let first = match args {
                [] => Value::Int(0),
                &[v] => item(v)?,
                _ => return Err(Bad),
            };
            self.groups.init(id, vec![first])?;
            return Ok(None);
        }
        let [slot] = self.groups.edit(id)?.as_mut_slice() else {
            return Err(Bad);
        };
        let old = *slot;
        match (op, args) {
            (Read, []) => (),
            (Swap | Write, &[next]) => {
                *slot = item(next)?;
                if op == Write {
                    return Ok(None);
                }
            }
            (Compare, &[expect, next]) => {
                // Identity, not String.equals. Only stable reference slots
                // or null participate; do not conflate boxed value copies.
                if !matches!(expect, Value::Int(0) | Value::String(_) | Value::Input(_)) {
                    return Err(Error::Framework);
                }
                let next = item(next)?;
                if expect == old {
                    *slot = next;
                }
                return Ok(Some(Value::Int(i32::from(expect == old))));
            }
            _ => return Err(Bad),
        }
        Ok(Some(old))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Value::{Int, Platform};

    fn launch() -> Activity {
        crate::Package::inspect(include_bytes!("../../tests/queue/Queue.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    #[test]
    fn d8_array_list_and_atomic_survive_events_without_leaking_short_lived_copies() {
        let mut app = launch();
        let titles = ["Север", "Маяк", "Пик"];
        for i in 0..128 {
            assert_eq!(app.views()[0].text, titles[i % 3]);
            assert_eq!(app.views()[1].text, titles[(i + 1) % 3]);
            app.click(2).unwrap();
        }
        assert_eq!(app.state.groups.cells.len(), 3);
    }

    #[test]
    fn bad_ranges_invalid_grants_and_overflow_do_not_mutate_a_list() {
        use Op::*;
        let mut app = launch();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let list = s.groups.allocate(Kind::List, &mut b).unwrap();
        let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
        assert!(call(Size, &[list]).is_err());
        assert!(call(Capacity, &[list, Int(-1)]).is_err());
        assert!(call(Capacity, &[list, Int(i32::MAX)]).is_err());
        assert_eq!(call(New, &[list]), Ok(None));
        assert!(call(New, &[list]).is_err());
        assert!(call(Read, &[list]).is_err());
        for bad in [
            Value::Clipboard,
            Value::Resolver,
            Value::InstalledPackages,
            Value::Bytes(0),
            list,
        ] {
            assert!(call(Add, &[list, bad]).is_err());
        }
        assert!(call(Insert, &[list, Int(1), Int(0)]).is_err());
        assert_eq!(call(Size, &[list]), Ok(Some(Int(0))));
        let text = Platform("entry");
        for _ in 0..ITEMS {
            assert_eq!(call(Add, &[list, text]), Ok(Some(Int(1))));
        }
        assert_eq!(call(Add, &[list, Int(0)]), Err(Error::Budget));
        assert_eq!(call(AddAll, &[list, list]), Err(Error::Budget));
        assert!(call(At, &[list, Int(ITEMS as i32)]).is_err());
        assert!(call(Set, &[list, Int(-1), Int(0)]).is_err());
        assert!(call(RemoveAt, &[list, Int(i32::MAX)]).is_err());
        assert_eq!(call(Last, &[list, text]), Ok(Some(Int(ITEMS as i32 - 1))));
        assert_eq!(call(Remove, &[list, text]), Ok(Some(Int(1))));
        assert_eq!(call(RemoveAt, &[list, Int(0)]), Ok(Some(text)));
        assert_eq!(call(Set, &[list, Int(0), Int(0)]), Ok(Some(text)));
        assert_eq!(call(Find, &[list, Int(0)]), Ok(Some(Int(0))));
    }

    #[test]
    fn reference_compare_checks_identity_and_reachable_strings_survive_capture() {
        use Op::*;
        let mut app = launch();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let slot = s.groups.allocate(Kind::Atomic, &mut b).unwrap();
        let first = s.keep_text("same", &mut b.live).unwrap();
        let second = s.keep_text("same", &mut b.live).unwrap();
        let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
        assert_eq!(call(NewRef, &[slot, first]), Ok(None));
        assert!(call(Size, &[slot]).is_err());
        assert_eq!(call(Compare, &[slot, second, Int(0)]), Ok(Some(Int(0))));
        assert_eq!(call(Read, &[slot]), Ok(Some(first)));
        assert_eq!(call(Compare, &[slot, first, second]), Ok(Some(Int(1))));
        assert_eq!(call(Read, &[slot]), Ok(Some(second)));
        s.fields.push(slot);
        for _ in 0..10 {
            let mut b = Budget::new(s).unwrap();
            s.keep_text("changed", &mut b.live).unwrap();
            s.keep_text("also changed", &mut b.live).unwrap();
            let value = s.group_call(p, Read, &[slot], &mut b).unwrap().unwrap();
            assert_eq!(value.string_ref(p, s).unwrap(), "same");
        }
    }
}
