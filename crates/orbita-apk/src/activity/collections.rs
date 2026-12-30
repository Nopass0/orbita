//! Activity-owned values. Handles cannot store file, camera, UI or network
//! grants. Lists are flat, references are scoped to this Activity, and the
//! Activity serializes events. No threads or host pointers are exposed.
use super::*;
use crate::dex::{CatalogOp, GroupKind as Kind, GroupOp as Op, ScalarKind, ScalarOp, SetOp};

pub(super) const SLOTS: usize = 12;
const ITEMS: usize = 64;

// Keep primitive counters inline. Event snapshots copy their bits with the
// Activity, with no shared pointer or additional allocation per cell.
#[derive(Clone)]
enum Cell {
    Vacant,
    References(Vec<Value>),
    // A list or an AtomicReference handle must never access set members.
    Members {
        values: Vec<Value>,
        files: Vec<files::FileKey>,
    },
    Scalar(ScalarKind, i32),
}

#[derive(Clone, Default)]
pub(super) struct Groups {
    cells: Vec<Cell>,
}

// One Activity runs one event at a time. Its set cannot be shared with
// other Activities or threads. The lock lives on the event's Rust stack,
// so any failure releases it and propagates the original error.
#[derive(Default)]
pub(super) struct Monitor(Option<(usize, u8)>);

impl Monitor {
    pub(super) fn transition(
        &mut self,
        enter: bool,
        method: usize,
        receiver: Value,
        groups: &Groups,
        budget: &Budget,
    ) -> Result<()> {
        let Value::Group(Kind::HashSet, id) = receiver else {
            return Err(Bad);
        };
        if budget.groups.get(usize::from(id)) != Some(&true) {
            return Err(Bad);
        }
        groups.ready(Kind::HashSet, id)?;
        if enter {
            if self.0.is_some() {
                return Err(Bad);
            }
            self.0 = Some((method, id));
        } else {
            if self.0 != Some((method, id)) {
                return Err(Bad);
            }
            self.0 = None;
        }
        Ok(())
    }

    pub(super) fn permits(&self, method: usize, args: &[Value]) -> bool {
        self.0.is_none_or(|(owner, id)| {
            method == owner && args.first() == Some(&Value::Group(Kind::HashSet, id))
        })
    }

    pub(super) fn held(&self) -> bool {
        self.0.is_some()
    }
}

impl Groups {
    // Group handles can survive an event only in typed Activity fields.
    // An event reserves every slot it touches, including temporary copies.
    pub(super) fn mark(&self, fields: &[Value]) -> Result<[bool; SLOTS]> {
        let mut live = [false; SLOTS];
        for &v in fields {
            if let Value::Group(kind, slot) = v {
                self.ready(kind, slot)?;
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
                match slot {
                    Cell::References(values) | Cell::Members { values, .. } if live => Some(values),
                    _ => None,
                }
            })
            .flatten()
            .copied()
    }

    pub(super) fn allocate(&mut self, kind: Kind, budget: &mut Budget) -> Result<Value> {
        let i = budget.groups.iter().position(|v| !v).ok_or(Error::Budget)?;
        budget.groups[i] = true;
        if i == self.cells.len() {
            self.cells.push(Cell::Vacant);
        } else {
            *self.cells.get_mut(i).ok_or(Bad)? = Cell::Vacant;
        }
        Ok(Value::Group(kind, i as u8))
    }

    pub(super) fn ready(&self, kind: Kind, id: u8) -> Result<()> {
        match (kind, self.cells.get(usize::from(id))) {
            (Kind::Scalar(expected), Some(Cell::Scalar(actual, _))) if expected == *actual => {
                Ok(())
            }
            (Kind::List | Kind::Atomic, Some(Cell::References(_))) => Ok(()),
            (Kind::HashSet, Some(Cell::Members { .. })) => Ok(()),
            _ => Err(Bad),
        }
    }

    fn items(&self, id: u8) -> Result<&[Value]> {
        match self.cells.get(usize::from(id)) {
            Some(Cell::References(items)) => Ok(items),
            _ => Err(Bad),
        }
    }

    fn edit(&mut self, id: u8) -> Result<&mut Vec<Value>> {
        match self.cells.get_mut(usize::from(id)) {
            Some(Cell::References(items)) => Ok(items),
            _ => Err(Bad),
        }
    }

    fn init(&mut self, id: u8, items: Vec<Value>) -> Result<()> {
        let cell = self.cells.get_mut(usize::from(id)).ok_or(Bad)?;
        if !matches!(cell, Cell::Vacant) {
            return Err(Bad);
        }
        *cell = Cell::References(items);
        Ok(())
    }

    // Each scalar access runs entirely in one Orbita call. Activity events
    // are serialized and cells never cross Activity boundaries. This permits
    // a strong compare for weakCompareAndSet and an immediate lazySet.
    fn scalar(
        &mut self,
        id: u8,
        kind: ScalarKind,
        op: ScalarOp,
        args: &[Value],
    ) -> Result<Option<Value>> {
        use ScalarOp::*;
        let checked = |v: Value| {
            let n = v.int()?;
            if kind == ScalarKind::Flag && !matches!(n, 0 | 1) {
                return Err(Bad);
            }
            Ok(n)
        };
        let cell = self.cells.get_mut(usize::from(id)).ok_or(Bad)?;
        if op == Init && matches!(cell, Cell::Vacant) {
            let value = match args {
                [] => 0,
                &[v] => checked(v)?,
                _ => return Err(Bad),
            };
            *cell = Cell::Scalar(kind, value);
            return Ok(None);
        }
        let Cell::Scalar(owner, value) = cell else {
            return Err(Bad);
        };
        if *owner != kind {
            return Err(Bad);
        }
        let old = *value;
        let result = match (op, args) {
            (Get, []) => old,
            (Set | GetSet, &[v]) => {
                *value = checked(v)?;
                if op == Set {
                    return Ok(None);
                }
                old
            }
            (CompareSet, &[expected, next]) => {
                let matches = old == checked(expected)?;
                let next = checked(next)?;
                if matches {
                    *value = next;
                }
                i32::from(matches)
            }
            _ if kind == ScalarKind::Number => {
                let delta = match (op, args) {
                    (GetIncrement | IncrementGet, []) => 1,
                    (GetDecrement | DecrementGet, []) => -1,
                    (GetAdd | AddGet, &[v]) => v.int()?,
                    _ => return Err(Bad),
                };
                *value = old.wrapping_add(delta);
                if matches!(op, GetIncrement | GetDecrement | GetAdd) {
                    old
                } else {
                    *value
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(Value::Int(result)))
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
        match (kind, op) {
            (Kind::Scalar(actual), Scalar(expected, call)) if actual == expected => {
                return self.groups.scalar(id, actual, call, tail);
            }
            (Kind::Scalar(_), _) | (_, Scalar(..)) => return Err(Bad),
            (Kind::HashSet, NewSet) if tail.is_empty() => {
                let cell = self.groups.cells.get_mut(usize::from(id)).ok_or(Bad)?;
                if !matches!(cell, Cell::Vacant) {
                    return Err(Bad);
                }
                *cell = Cell::Members {
                    values: Vec::new(),
                    files: Vec::new(),
                };
                return Ok(None);
            }
            (Kind::HashSet, SetInterface(operation) | SetVirtual(operation)) => {
                return self.members(p, id, operation, tail, b);
            }
            (Kind::HashSet, _) | (_, NewSet | SetInterface(_) | SetVirtual(_)) => return Err(Bad),
            (Kind::Atomic, _) => return self.atomic(id, op, tail),
            (Kind::List, _) => {}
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
        let Some(Cell::Members { values, files }) = self.groups.cells.get(slot) else {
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
                let key = item(v)?;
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
        let Some(Cell::Members { values, files }) = self.groups.cells.get_mut(slot) else {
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
                } else {
                    values.swap_remove(i);
                }
                true
            }
            (Clear, _) => {
                budget.charge(len)?;
                values.clear();
                files.clear();
                return Ok(None);
            }
            (Contains, _) => found.is_some(),
            _ => false,
        };
        Ok(Some(Value::Int(i32::from(changed))))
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

    #[test]
    fn signed_ticket_counter_keeps_both_fields_across_pause_resume_and_wrap() {
        let apk =
            crate::Package::inspect(include_bytes!("../../tests/atomic/Tickets.apk").to_vec())
                .unwrap();
        assert_eq!(apk.installable(), Ok(()));
        let mut app = apk.launch().unwrap();
        assert_eq!(app.views()[0].text, "100");
        for i in 1..=205 {
            app.click(2).unwrap();
            assert_eq!(app.views()[2].text, "Resume");
            app.click(1).unwrap();
            assert_eq!(app.views()[0].text, (100 + (i - 1) % 100).to_string());
            app.click(2).unwrap();
            assert_eq!(app.views()[2].text, "Pause");
            app.click(1).unwrap();
            assert_eq!(app.views()[0].text, (100 + i % 100).to_string());
        }
        assert_eq!(app.state.groups.cells.len(), 2);
    }

    #[test]
    fn integer_aliases_observe_original_or_updated_values_and_wrapping_arithmetic() {
        use ScalarKind::Number;
        use ScalarOp::*;
        let mut app = launch();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let counter = s.groups.allocate(Kind::Scalar(Number), &mut b).unwrap();
        let mut call = |op, args: &[Value]| s.group_call(p, Op::Scalar(Number, op), args, &mut b);
        let max = Int(i32::MAX);
        let min = Int(i32::MIN);
        assert!(call(Get, &[counter]).is_err());
        assert_eq!(call(Init, &[counter, max]), Ok(None));
        assert!(call(Init, &[counter]).is_err());
        assert_eq!(call(GetIncrement, &[counter]), Ok(Some(max)));
        assert_eq!(call(Get, &[counter]), Ok(Some(min)));
        assert_eq!(call(GetDecrement, &[counter]), Ok(Some(min)));
        assert_eq!(call(IncrementGet, &[counter]), Ok(Some(min)));
        assert_eq!(call(DecrementGet, &[counter]), Ok(Some(max)));
        assert_eq!(
            call(AddGet, &[counter, Int(2)]),
            Ok(Some(Int(i32::MIN + 1)))
        );
        assert_eq!(
            call(GetAdd, &[counter, Int(-2)]),
            Ok(Some(Int(i32::MIN + 1)))
        );
        assert_eq!(call(CompareSet, &[counter, min, Int(7)]), Ok(Some(Int(0))));
        assert_eq!(call(CompareSet, &[counter, max, Int(7)]), Ok(Some(Int(1))));
        assert_eq!(call(GetSet, &[counter, Int(9)]), Ok(Some(Int(7))));
        assert_eq!(call(Set, &[counter, Int(54)]), Ok(None));
        assert_eq!(call(Get, &[counter]), Ok(Some(Int(54))));
        s.fields.extend([counter, counter]);
        let mut shadow = s.clone();
        let mut copy = Budget::new(&shadow).unwrap();
        assert_eq!(
            shadow.group_call(p, Op::Scalar(Number, IncrementGet), &[counter], &mut copy),
            Ok(Some(Int(55)))
        );
        let mut budget = Budget::new(s).unwrap();
        assert_eq!(
            s.group_call(p, Op::Scalar(Number, Get), &[counter], &mut budget),
            Ok(Some(Int(54)))
        );
    }

    #[test]
    fn flags_reject_type_confusion_uninitialized_roots_and_out_of_range_writes() {
        use ScalarKind::{Flag, Number};
        use ScalarOp::*;
        let mut app = launch();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let flag = s.groups.allocate(Kind::Scalar(Flag), &mut b).unwrap();
        let reference = s.groups.allocate(Kind::Atomic, &mut b).unwrap();
        assert!(s.groups.mark(&[flag]).is_err());
        let mut call = |op, args: &[Value]| s.group_call(p, op, args, &mut b);
        assert!(call(Op::Scalar(Flag, Init), &[flag, Int(2)]).is_err());
        assert!(call(Op::Scalar(Number, Init), &[flag]).is_err());
        assert!(call(Op::Scalar(Flag, Init), &[reference]).is_err());
        assert_eq!(call(Op::Scalar(Flag, Init), &[flag]), Ok(None));
        assert!(call(Op::Scalar(Flag, IncrementGet), &[flag]).is_err());
        assert!(call(Op::Read, &[flag]).is_err());
        assert!(call(Op::Size, &[flag]).is_err());
        for bad in [
            Int(-1),
            Int(2),
            Platform("true"),
            Value::Clipboard,
            Value::Bytes(0),
            flag,
            reference,
        ] {
            assert!(call(Op::Scalar(Flag, Set), &[flag, bad]).is_err());
            assert!(call(Op::Scalar(Flag, CompareSet), &[flag, Int(1), bad]).is_err());
            assert!(call(Op::Scalar(Flag, CompareSet), &[flag, bad, Int(1)]).is_err());
        }
        assert_eq!(
            call(Op::Scalar(Flag, GetSet), &[flag, Int(1)]),
            Ok(Some(Int(0)))
        );
        assert_eq!(call(Op::Scalar(Flag, Get), &[flag]), Ok(Some(Int(1))));
        assert!(!flag.matches(Field::Group(Kind::Scalar(Number))));
        assert!(!flag.matches(Field::Group(Kind::Atomic)));
        assert!(s.groups.mark(&[flag]).is_ok());
        let next = &mut Budget::new(s).unwrap();
        assert!(
            s.group_call(p, Op::Scalar(Flag, Get), &[flag], next)
                .is_err()
        );
    }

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
