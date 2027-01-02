//! Final, APK-local classes with integer state. A constructor and its
//! ordinary methods use real DEX bodies and the existing call stack.
//! No interfaces, static state, overrides, callbacks or class loading.
mod creation;
mod record;
use super::*;

pub(super) fn layout(statics: usize, fields: usize, direct: usize, virtuals: usize) -> bool {
    statics == 0
        && (1..=INSTANCE_FIELDS).contains(&fields)
        && (1..=4).contains(&direct)
        && (1..=8).contains(&virtuals)
}

pub(super) fn candidate(d: &File<'_>, at: usize, name: &str, parent: &str) -> Result<bool> {
    let mut p = d.word(at + 24)?;
    if parent != "Ljava/lang/Object;"
        || !inheritance::valid_base(name)
        || !matches!(d.word(at + 4)?, 0x10 | 0x11)
        || d.word(at + 12)? != 0
        || d.word(at + 28)? != 0
        || p == 0
    {
        return Ok(false);
    }
    d.data(p, 1)?;
    Ok(layout(
        d.leb(&mut p)?,
        d.leb(&mut p)?,
        d.leb(&mut p)?,
        d.leb(&mut p)?,
    ))
}

pub(super) fn integer(class: u8, slot: usize, access: usize) -> Result<Field> {
    if slot >= INSTANCE_FIELDS || access & !0x17 != 0 || !matches!(access & 7, 0 | 1 | 2 | 4) {
        return Err(Error::Framework);
    }
    Ok(if access == 2 {
        Field::MutableInt(class, slot as u8)
    } else {
        Field::MemberInt(class, slot as u8)
    })
}

pub(super) fn declaration(
    name: &str,
    descriptor: &str,
    direct: bool,
    access: usize,
) -> Result<InstanceResult> {
    if direct {
        if name != "<init>" || !matches!(access, 0x10001 | 0x11001) {
            return Err(Error::Framework);
        }
        if descriptor == "(JJJ)V" && access == 0x10001 {
            return Ok(InstanceResult::RecordInit);
        }
        if matches!(descriptor, "()V" | "(I)V" | "(II)V" | "(III)V" | "(IIII)V") {
            return Ok(InstanceResult::Init);
        }
        // Only a literal null can stand for a marker. It is not an int,
        // and the delegated body may overwrite it but never inspect it.
        let marker = descriptor
            .strip_suffix(")V")
            .and_then(|s| s.strip_prefix("(II").or_else(|| s.strip_prefix('(')))
            .ok_or(Error::Framework)?;
        if marker == "Ljava/lang/Object;" || (access == 0x11001 && inheritance::valid_base(marker))
        {
            return Ok(InstanceResult::Marker);
        }
        return Err(Error::Framework);
    }
    if !callback_name(name) || !matches!(access, 1 | 0x11) {
        return Err(Error::Framework);
    }
    match descriptor {
        "()V" => Ok(InstanceResult::Mutation),
        "()I" | "(I)I" => Ok(InstanceResult::Int),
        "()Z" | "(I)Z" => Ok(InstanceResult::Boolean),
        _ => Err(Error::Framework),
    }
}

pub(super) fn target(
    class: u8,
    slot: usize,
    name: &str,
    p: &Proto,
    access: usize,
) -> Result<Target> {
    let result = declaration(name, &p.descriptor, name == "<init>", access)?;
    Ok(Target {
        call: Call::Instance(class, u16::try_from(slot).map_err(|_| Bad)?, result),
        argc: 1 + p.count,
        is_static: false,
        returns: matches!(result, InstanceResult::Int | InstanceResult::Boolean),
    })
}

fn constructor_args(result: InstanceResult, args: &[u8], ints: u64, null: u64) -> bool {
    let Some((_, params)) = args.split_first() else {
        return false;
    };
    matches!(result, InstanceResult::Init | InstanceResult::Marker)
        && params.iter().all(|r| ints & (1 << r) != 0)
        && (result != InstanceResult::Marker || params.last().is_some_and(|r| null & (1 << r) != 0))
}

// Check all constructors, including ones never reached by the launcher.
// At most four declarations are admitted. A fifth visit implies a cycle.
pub(super) fn chains(calls: impl Iterator<Item = Call>, methods: &[Option<Method>]) -> Result<()> {
    let mut nodes = BTreeMap::new();
    for call in calls {
        let Call::Instance(class, slot, result) = call else {
            return Err(Bad);
        };
        if nodes.insert(slot, (class, result)).is_some() {
            return Err(Bad);
        }
    }
    for (&start, &(owner, kind)) in &nodes {
        if !kind.constructor() {
            continue;
        }
        let mut current = (start, kind);
        for depth in 0..4 {
            let (slot, result) = current;
            if nodes.get(&slot) != Some(&(owner, result)) {
                return Err(Bad);
            }
            let body = methods
                .get(usize::from(slot))
                .and_then(Option::as_ref)
                .ok_or(Bad)?;
            if matches!(
                body.ops.first(),
                Some(Op::Invoke {
                    target: Call::ObjectInit,
                    ..
                })
            ) {
                if !matches!(result, InstanceResult::Init | InstanceResult::RecordInit) {
                    return Err(Bad);
                }
                break;
            }
            let [
                ..,
                Op::Invoke {
                    target: Call::Instance(class, next, kind),
                    ..
                },
                Op::Return(None),
            ] = body.ops.as_slice()
            else {
                return Err(Bad);
            };
            if depth == 3 || *class != owner {
                return Err(Bad);
            }
            current = (*next, *kind);
        }
    }
    // A class can have at most eight queries. Prove their graph acyclic
    // without recursing into untrusted method bodies on the loader stack.
    let mut pending = nodes
        .iter()
        .filter_map(|(&id, &(_, kind))| (!kind.constructor()).then_some(id))
        .collect::<BTreeSet<_>>();
    for _ in 0..8 {
        if pending.is_empty() {
            return Ok(());
        }
        let mut ready = BTreeSet::new();
        for &id in &pending {
            let body = methods
                .get(usize::from(id))
                .and_then(Option::as_ref)
                .ok_or(Bad)?;
            let mut resolved = true;
            for op in &body.ops {
                if let Op::Invoke {
                    target: Call::Instance(class, callee, kind),
                    ..
                } = *op
                {
                    if class != nodes[&id].0
                        || kind.constructor()
                        || nodes.get(&callee) != Some(&(class, kind))
                    {
                        return Err(Bad);
                    }
                    resolved &= !pending.contains(&callee);
                }
            }
            if resolved {
                ready.insert(id);
            }
        }
        if ready.is_empty() {
            return Err(Bad);
        }
        pending.retain(|id| !ready.contains(id));
    }
    if !pending.is_empty() {
        return Err(Bad);
    }
    Ok(())
}

pub(super) struct Check<'a> {
    pub target: Target,
    pub constructor: bool,
    pub creation: bool,
    pub local_parent: bool,
    pub screen: bool,
    pub owner: usize,
    pub fields: &'a [Field],
    pub field_owners: &'a [usize],
    pub registers: usize,
    pub params: usize,
    pub code: &'a [u8],
    pub guarded: bool,
}

impl Check<'_> {
    fn field(&self, id: u16) -> Result<Field> {
        let i = usize::from(id);
        if self.field_owners.get(i) != Some(&self.owner) {
            return Err(Bad);
        }
        self.fields.get(i).copied().ok_or(Bad)
    }

    fn receiver(&self) -> Result<u8> {
        if self.params == 0 || self.registers > MAX_REGISTERS {
            return Err(Bad);
        }
        Ok(self.registers.checked_sub(self.params).ok_or(Bad)? as u8)
    }

    pub fn validate(&self, ops: &[Op]) -> Result<()> {
        if let Call::Instance(class, _, result) = self.target.call {
            if self.guarded || self.target.is_static || self.params != self.target.argc as usize {
                return Err(Bad);
            }
            if result == InstanceResult::RecordInit
                || self
                    .fields
                    .iter()
                    .any(|f| matches!(f, Field::MemberLong(id, _) if *id == class))
            {
                return self.record(class, result, ops);
            }
            // Queries must resolve every field they actually read. Only a
            // constructor has to cover all fields declared by this class.
            if !result.constructor() {
                return self.integers(class, ops, None);
            }
            if !matches!(
                ops.first(),
                Some(Op::Invoke {
                    target: Call::ObjectInit,
                    ..
                })
            ) {
                // No field or external access is permitted in a delegate.
                // Only the terminal body receives the object's field map.
                let [body @ .., Op::Return(None)] = ops else {
                    return Err(Bad);
                };
                return self.integers(class, body, Some(result));
            }
            let n = self
                .fields
                .iter()
                .filter(|f| matches!(f, Field::MemberInt(id, _) | Field::MutableInt(id, _) | Field::MemberInts(id, _) if *id == class))
                .count();
            if !(1..=INSTANCE_FIELDS).contains(&n) {
                return Err(Bad);
            }
            if result != InstanceResult::Init {
                return Err(Bad);
            }
            return self.init(class, n, ops);
        }

        let declared = self
            .fields
            .iter()
            .zip(self.field_owners)
            .filter(|(f, o)| **o == self.owner && matches!(f, Field::Instance(_)))
            .count();
        if self.constructor && declared != 0 {
            if declared > INSTANCES {
                return Err(Error::Limit);
            }
            return self.assign(ops, declared);
        }

        // The handle is consumed immediately. Neither an alternate branch
        // nor a handler can enter the middle of the read/invoke pair.
        let regions = self.creation_regions(ops)?;
        let mut pending = None;
        for (pc, &op) in ops.iter().enumerate() {
            if regions.iter().any(|region| region.contains(&pc)) {
                if pending.is_some() {
                    return Err(Bad);
                }
                continue;
            }
            if let Some((expected, dst)) = pending.take() {
                if !matches!(op, Op::Invoke { target: Call::Instance(class, _, InstanceResult::Int | InstanceResult::Boolean | InstanceResult::Mutation), argc: argc @ 1..=2, args }
                    if class == expected && args[0] == dst && (argc == 1 || args[1] != dst))
                {
                    return Err(Bad);
                }
                continue;
            }
            match op {
                Op::NewInstance(..)
                | Op::RecordInit { .. }
                | Op::NewInts(..)
                | Op::PutInt(..)
                | Op::Invoke {
                    target: Call::Instance(..) | Call::FilledInts,
                    ..
                } => return Err(Bad),
                Op::Field {
                    store,
                    register,
                    actor,
                    field,
                } => {
                    if let Some(kind @ (Field::Instance(class) | Field::CreatedInstance(class))) =
                        self.fields.get(usize::from(field)).copied()
                    {
                        if !self.screen
                            || store
                            || self.guarded
                            || actor != self.receiver()?
                            || self.field(field)? != kind
                        {
                            return Err(Bad);
                        }
                        pending = Some((class, register));
                    }
                }
                _ => {}
            }
        }
        if pending.is_some() {
            return Err(Bad);
        }
        Ok(())
    }

    fn assign(&self, ops: &[Op], count: usize) -> Result<()> {
        let this = self.receiver()?;
        let [
            Op::Invoke {
                target,
                argc: 1,
                args,
            },
            rest @ ..,
            Op::Return(None),
        ] = ops
        else {
            return Err(Bad);
        };
        if self.guarded
            || self.params != 1
            || args[0] != this
            || !matches!(
                (self.local_parent, target),
                (true, Call::Local(_)) | (false, Call::BaseInit)
            )
            || !matches!(self.code.first(), Some(0x70 | 0x76))
        {
            return Err(Bad);
        }
        let mut rest = rest;
        let mut written = BTreeSet::new();
        // D8 can reuse a literal left in a register by an earlier allocation.
        // The destination becomes a reference as soon as new-instance runs.
        let mut ints = 0u64;
        let mut null = 0u64;
        while let [Op::NewInstance(dst, class), tail @ ..] = rest {
            if *dst == this {
                return Err(Bad);
            }
            rest = tail;
            ints &= !(1 << dst);
            null &= !(1 << dst);
            while let [Op::Const(i, value), tail @ ..] = rest {
                if *i == *dst || *i == this {
                    return Err(Bad);
                }
                ints |= 1 << i;
                if *value == 0 {
                    null |= 1 << i;
                } else {
                    null &= !(1 << i);
                }
                rest = tail;
            }
            let [
                Op::Invoke {
                    target: Call::Instance(id, _, result),
                    argc,
                    args,
                },
                Op::Field {
                    store: true,
                    register,
                    actor,
                    field,
                },
                tail @ ..,
            ] = rest
            else {
                return Err(Bad);
            };
            if class != id
                || args[0] != *dst
                || *actor != this
                || register != dst
                || !constructor_args(
                    *result,
                    args.get(..usize::from(*argc)).ok_or(Bad)?,
                    ints,
                    null,
                )
                || self.field(*field)? != Field::Instance(*class)
                || !written.insert(*field)
            {
                return Err(Bad);
            }
            rest = tail;
        }
        if !rest.is_empty() || written.len() != count {
            return Err(Bad);
        }
        Ok(())
    }

    fn init(&self, class: u8, count: usize, ops: &[Op]) -> Result<()> {
        let this = self.receiver()?;
        let [
            Op::Invoke {
                target: Call::ObjectInit,
                argc: 1,
                args,
            },
            stores @ ..,
            Op::Return(None),
        ] = ops
        else {
            return Err(Bad);
        };
        if args[0] != this || !matches!(self.code.first(), Some(0x70 | 0x76)) {
            return Err(Bad);
        }
        let mut ints = ((1u64 << self.registers) - 1) & !((1u64 << (this + 1)) - 1);
        let mut written = 0u8;
        let mut array = None;
        let mut published = false;
        let mut stores = stores.iter().copied();
        while let Some(op) = stores.next() {
            let int = |r: u8| ints & (1 << r) != 0;
            match op {
                Op::Const(r, _) if r != this && array != Some(r) => ints |= 1 << r,
                Op::Invoke {
                    target: Call::Decimal(DecimalCall::MinInt | DecimalCall::MaxInt),
                    argc: 2,
                    args,
                } if int(args[0]) && int(args[1]) => {
                    let Some(Op::Result(dst)) = stores.next() else {
                        return Err(Bad);
                    };
                    if dst == this || array == Some(dst) {
                        return Err(Bad);
                    }
                    ints |= 1 << dst;
                }
                Op::NewInts(dst, count)
                    if array.is_none() && !published && dst != this && int(count) =>
                {
                    ints &= !(1 << dst);
                    array = Some(dst);
                }
                Op::Invoke {
                    target: Call::FilledInts,
                    args,
                    argc,
                } if array.is_none()
                    && !published
                    && args
                        .get(..usize::from(argc))
                        .ok_or(Bad)?
                        .iter()
                        .copied()
                        .all(int) =>
                {
                    let Some(Op::Result(dst)) = stores.next() else {
                        return Err(Bad);
                    };
                    if dst == this {
                        return Err(Bad);
                    }
                    ints &= !(1 << dst);
                    array = Some(dst);
                }
                Op::PutInt(value, dst, index) if array == Some(dst) && int(value) && int(index) => {
                }
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                } if actor == this => {
                    let (id, slot) = match self.field(field)? {
                        Field::MemberInt(id, slot) | Field::MutableInt(id, slot)
                            if int(register) =>
                        {
                            (id, slot)
                        }
                        Field::MemberInts(id, slot) if array == Some(register) => {
                            array = None;
                            published = true;
                            (id, slot)
                        }
                        _ => return Err(Bad),
                    };
                    if class != id || usize::from(slot) >= count || written & (1 << slot) != 0 {
                        return Err(Bad);
                    }
                    written |= 1 << slot;
                }
                _ => return Err(Bad),
            }
        }
        if array.is_some() {
            return Err(Bad);
        }
        if written.count_ones() as usize != count {
            return Err(Bad);
        }
        Ok(())
    }

    // Only int operations and forward edges. Intersect the incoming
    // register types so a value must be defined along every incoming path.
    fn integers(&self, class: u8, ops: &[Op], delegate: Option<InstanceResult>) -> Result<()> {
        let mutation = matches!(
            self.target.call,
            Call::Instance(_, _, InstanceResult::Mutation)
        );
        let maximum = if delegate.is_some() { 5 } else { 2 };
        if self.params > maximum || !(1..=256).contains(&ops.len()) {
            return Err(Bad);
        }
        let this = self.receiver()?;
        let mut incoming = alloc::vec![None; ops.len()];
        let high = self.registers - usize::from(delegate == Some(InstanceResult::Marker));
        let inputs = ((1u64 << high) - 1) & !((1u64 << (this + 1)) - 1);
        incoming[0] = Some((inputs, true, 0u64, 0u64));
        for (pc, &op) in ops.iter().enumerate() {
            let (mut ints, mut receiver, mut null, mut arrays) = incoming[pc].ok_or(Bad)?;
            let int = |r: u8| ints & (1 << r) != 0;
            let mut array_result = false;
            let dest = match op {
                Op::Const(r, _) => Some(r),
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                } if mutation
                    && receiver
                    && actor == this
                    && int(register)
                    && matches!(self.field(field)?, Field::MutableInt(id, _) if id == class) =>
                {
                    None
                }
                Op::Field {
                    store: false,
                    actor,
                    register,
                    field,
                } if delegate.is_none()
                    && receiver
                    && actor == this
                    && matches!(self.field(field)?, Field::MemberInt(id,_) | Field::MutableInt(id,_) if id == class) =>
                {
                    Some(register)
                }
                Op::Field {
                    store: false,
                    actor,
                    register,
                    field,
                } if delegate.is_none()
                    && receiver
                    && actor == this
                    && matches!(self.field(field)?, Field::MemberInts(id,_) if id == class) =>
                {
                    array_result = true;
                    Some(register)
                }
                Op::GetInt(dst, array, index) if arrays & (1 << array) != 0 && int(index) => {
                    Some(dst)
                }
                Op::ArrayLength(dst, array) if arrays & (1 << array) != 0 => Some(dst),
                Op::Invoke {
                    target: Call::Instance(id, _, kind),
                    argc: argc @ 1..=2,
                    args,
                } if delegate.is_none()
                    && receiver
                    && args[0] == this
                    && id == class
                    && matches!(kind, InstanceResult::Int | InstanceResult::Boolean)
                    && (argc == 1 || int(args[1]))
                    && matches!(ops.get(pc + 1), Some(Op::Result(_))) =>
                {
                    None
                }
                Op::Result(dst)
                    if delegate.is_none()
                        && pc != 0
                        && matches!(
                            ops[pc - 1],
                            Op::Invoke {
                                target: Call::Instance(..),
                                ..
                            }
                        ) =>
                {
                    Some(dst)
                }
                Op::Math {
                    operation: 0..=10,
                    dst,
                    left,
                    right,
                } if int(left) && int(right) => Some(dst),
                Op::Literal {
                    operation: 0..=10,
                    dst,
                    left,
                    ..
                } if int(left) => Some(dst),
                Op::Move(dst, src) if int(src) => Some(dst),
                Op::If { left, right, .. } if int(left) && right.is_none_or(int) => None,
                Op::Case { register, .. } if int(register) => None,
                Op::Goto(_) | Op::Nop => None,
                Op::Return(Some(r)) if !mutation && delegate.is_none() && int(r) => continue,
                Op::Return(None) if mutation => continue,
                Op::Invoke {
                    target: Call::Instance(id, _, result),
                    argc,
                    args,
                } if delegate.is_some()
                    && pc + 1 == ops.len()
                    && id == class
                    && receiver
                    && args[0] == this
                    && constructor_args(
                        result,
                        args.get(..usize::from(argc)).ok_or(Bad)?,
                        ints,
                        null,
                    ) =>
                {
                    continue;
                }
                _ => return Err(Bad),
            };
            if let Some(dst) = dest {
                if array_result {
                    arrays |= 1 << dst;
                    ints &= !(1 << dst);
                } else {
                    ints |= 1 << dst;
                    arrays &= !(1 << dst);
                }
                if matches!(op, Op::Const(_, 0)) {
                    null |= 1 << dst;
                } else {
                    null &= !(1 << dst);
                }
                receiver &= dst != this;
            }
            let mut merge = |index: usize| -> Result<()> {
                if index <= pc {
                    return Err(Bad);
                }
                let slot = incoming.get_mut(index).ok_or(Bad)?;
                let old = slot.get_or_insert((ints, receiver, null, arrays));
                old.0 &= ints;
                old.1 &= receiver;
                old.2 &= null;
                old.3 &= arrays;
                Ok(())
            };
            if let Some(t) = op.branch_target() {
                merge(usize::from(t))?;
            }
            if !matches!(op, Op::Goto(_)) {
                merge(pc + 1)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(kind: InstanceResult) -> Check<'static> {
        let init = kind.constructor();
        Check {
            target: Target {
                call: Call::Instance(3, 2, kind),
                argc: if init { 3 } else { 1 },
                is_static: false,
                returns: !init,
            },
            constructor: false,
            creation: false,
            local_parent: false,
            screen: false,
            owner: 0,
            fields: &[Field::MemberInt(3, 0), Field::MemberInt(3, 1)],
            field_owners: &[0, 0],
            registers: 3,
            params: if init { 3 } else { 1 },
            code: &[0x70],
            guarded: false,
        }
    }

    fn field(store: bool, actor: u8, register: u8, field: u16) -> Op {
        Op::Field {
            store,
            actor,
            register,
            field,
        }
    }

    #[test]
    fn private_mutation_cannot_target_foreign_final_or_undefined_values() {
        let mut method = check(InstanceResult::Mutation);
        method.target.returns = false;
        method.fields = &[Field::MutableInt(3, 0), Field::MemberInt(3, 1)];
        let assign = field(true, 2, 0, 0);
        let value = Op::Const(0, 7);
        let done = Op::Return(None);
        method.validate(&[value, assign, done]).unwrap();
        for body in [
            [value, field(true, 2, 0, 1), done],
            [value, field(true, 0, 0, 0), done],
            [value, field(true, 2, 1, 0), done],
            [value, assign, Op::Return(Some(0))],
        ] {
            assert!(method.validate(&body).is_err());
        }
        method.fields = &[Field::MutableInt(4, 0)];
        assert!(method.validate(&[value, assign, done]).is_err());
        let mut read = check(InstanceResult::Int);
        read.fields = &[Field::MutableInt(3, 0)];
        assert!(
            read.validate(&[value, assign, Op::Return(Some(0))])
                .is_err()
        );
    }

    #[test]
    fn private_creation_cannot_be_skipped_repeated_or_redirected() {
        let mut c = check(InstanceResult::Int);
        c.target.call = Call::Local(1);
        c.screen = true;
        c.creation = true;
        c.params = 2;
        c.registers = 5;
        c.fields = &[Field::CreatedInstance(3)];
        c.field_owners = &[0];
        let new = Op::NewInstance(0, 3);
        let value = Op::Const(1, 1);
        let init = Op::Invoke {
            target: Call::Instance(3, 0, InstanceResult::Init),
            argc: 2,
            args: [0, 1, 0, 0, 0],
        };
        let store = field(true, 3, 0, 0);
        let end = Op::Return(None);
        c.validate(&[new, value, init, store, end]).unwrap();
        for body in [
            &[Op::Goto(3), new, value, init, store, end][..],
            &[new, value, init, store, Op::Goto(0), end],
            &[new, value, init, store, new, value, init, store, end],
            &[new, value, init, field(true, 4, 0, 0), end],
            &[new, value, init, field(true, 3, 1, 0), end],
            &[new, Op::Const(0, 1), init, store, end],
        ] {
            assert!(c.validate(body).is_err());
        }
        c.creation = false;
        assert!(c.validate(&[new, value, init, store, end]).is_err());
    }

    #[test]
    fn instance_declarations_do_not_admit_static_state_or_framework_callbacks() {
        assert!(layout(0, 4, 1, 8));
        for (s, i, d, v) in [(1, 1, 1, 1), (0, 5, 1, 1), (0, 1, 5, 1), (0, 1, 1, 9)] {
            assert!(!layout(s, i, d, v));
        }
        for (name, sig, direct, flags) in [
            ("<init>", "(J)V", true, 0x10001),
            ("<init>", "(IILX5/g;)V", true, 0x10001),
            ("<init>", "(IILandroid/os/Bundle;)V", true, 0x11001),
            ("<init>", "(Ljava/lang/String;)V", true, 0x11001),
            ("<init>", "(ILjava/lang/Object;)V", true, 0x10001),
            ("<init>", "(Ljava/lang/Object;I)V", true, 0x10001),
            ("a", "(II)I", false, 1),
            ("<init>", "()V", true, 0x10002),
            ("<init>", "(II)V", false, 0x10001),
            ("a", "()I", false, 9),
            ("a", "(I)V", false, 1),
            ("b", "(Landroid/view/View;)I", false, 1),
            ("<clinit>", "()I", false, 1),
            ("a", "()I", false, 0x101),
        ] {
            assert!(declaration(name, sig, direct, flags).is_err());
        }
        for access in [8, 0x19, 0x41, 0x81, 3] {
            assert!(integer(1, 0, access).is_err());
        }
    }

    #[test]
    fn queries_require_resolved_acyclic_calls_on_the_same_receiver() {
        use InstanceResult::*;
        let call = |class, id, result| Call::Instance(class, id, result);
        let invoke = |target| Op::Invoke {
            target,
            argc: 2,
            args: [1, 2, 0, 0, 0],
        };
        let body = |ops: &[Op]| {
            Some(Method {
                registers: 3,
                params: 2,
                pairs: 0,
                guard: None,
                ops: ops.to_vec(),
            })
        };
        let mut query = check(Boolean);
        query.target.argc = 2;
        query.params = 2;
        let outer = call(3, 2, Boolean);
        let inner = call(3, 1, Int);
        let result = Op::Result(0);
        let end = Op::Return(Some(0));
        let root = [invoke(inner), result, end];
        query.validate(&root).unwrap();
        for ops in [
            [invoke(call(4, 1, Int)), result, end],
            [invoke(call(3, 1, Init)), result, end],
            [invoke(inner), Op::Nop, end],
            [Op::Const(0, 1), result, end],
            [
                Op::Invoke {
                    target: inner,
                    argc: 2,
                    args: [1, 1, 0, 0, 0],
                },
                result,
                end,
            ],
            [
                Op::Invoke {
                    target: inner,
                    argc: 2,
                    args: [2, 2, 0, 0, 0],
                },
                result,
                end,
            ],
            [
                Op::Invoke {
                    target: inner,
                    argc: 2,
                    args: [1, 0, 0, 0, 0],
                },
                result,
                end,
            ],
        ] {
            assert!(query.validate(&ops).is_err());
        }
        let table = || [inner, outer].into_iter();
        chains(table(), &[None, body(&[Op::Const(0, 7), end]), body(&root)]).unwrap();
        for target in [
            inner,
            outer,
            call(3, 9, Int),
            call(3, 2, Int),
            call(4, 2, Boolean),
        ] {
            assert!(
                chains(
                    table(),
                    &[None, body(&[invoke(target), result, end]), body(&root)]
                )
                .is_err()
            );
        }
        assert!(chains(table(), &[None, None, body(&root)]).is_err());
    }

    #[test]
    fn arrays_are_initialized_once_and_are_never_accepted_as_integers() {
        use InstanceResult::*;
        let mut init = check(Init);
        init.fields = &[Field::MemberInts(3, 0)];
        init.field_owners = &[0];
        let parent = Op::Invoke {
            target: Call::ObjectInit,
            argc: 1,
            args: [0; 5],
        };
        let filled = Op::Invoke {
            target: Call::FilledInts,
            argc: 2,
            args: [1, 2, 0, 0, 0],
        };
        let new = Op::NewInts(1, 1);
        let put = Op::PutInt(2, 1, 2);
        let assign = field(true, 0, 1, 0);
        let done = Op::Return(None);
        init.validate(&[parent, filled, Op::Result(1), assign, done])
            .unwrap();
        init.validate(&[parent, new, put, assign, done]).unwrap();
        for ops in [
            [parent, filled, Op::Result(0), assign, done],
            [parent, filled, Op::Nop, assign, done],
            [parent, Op::NewInts(1, 0), put, assign, done],
            [parent, new, Op::PutInt(0, 1, 2), assign, done],
            [parent, new, Op::PutInt(2, 1, 1), assign, done],
            [parent, new, Op::PutInt(2, 2, 2), assign, done],
            [parent, new, Op::Const(1, 1), assign, done],
            [parent, new, assign, put, done],
            [parent, new, new, assign, done],
            [parent, new, put, field(true, 0, 2, 0), done],
            [parent, new, assign, Op::NewInts(2, 2), done],
        ] {
            assert!(init.validate(&ops).is_err());
        }
        let mut query = check(Int);
        query.fields = init.fields;
        query.field_owners = init.field_owners;
        let read = field(false, 2, 0, 0);
        let zero = Op::Const(1, 0);
        let get = Op::GetInt(0, 0, 1);
        let end = Op::Return(Some(0));
        query.validate(&[read, zero, get, end]).unwrap();
        query.validate(&[read, Op::ArrayLength(0, 0), end]).unwrap();
        for ops in [
            [read, zero, Op::Nop, end],
            [read, zero, Op::GetInt(0, 1, 1), end],
            [read, zero, Op::GetInt(0, 0, 0), end],
            [read, zero, Op::PutInt(1, 0, 1), end],
            [read, Op::Move(1, 0), get, end],
            [read, zero, Op::ArrayLength(0, 1), end],
        ] {
            assert!(query.validate(&ops).is_err());
        }
        assert!(
            query
                .validate(&[
                    zero,
                    Op::If {
                        condition: 0,
                        left: 1,
                        right: None,
                        target: 3
                    },
                    read,
                    get,
                    end
                ])
                .is_err()
        );
    }

    #[test]
    fn all_constructor_chains_must_reach_one_terminal_in_the_same_class() {
        use InstanceResult::*;
        let init = |id| Call::Instance(3, id, Init);
        let body = |target| {
            Some(Method {
                registers: 1,
                params: 1,
                pairs: 0,
                guard: None,
                ops: alloc::vec![
                    Op::Invoke {
                        target,
                        argc: 1,
                        args: [0; 5]
                    },
                    Op::Return(None)
                ],
            })
        };
        let root = Call::ObjectInit;
        chains(
            (0..4).map(init),
            &[body(init(1)), body(init(2)), body(init(3)), body(root)],
        )
        .unwrap();
        assert!(
            chains(
                (0..5).map(init),
                &[
                    body(init(1)),
                    body(init(2)),
                    body(init(3)),
                    body(init(4)),
                    body(root)
                ]
            )
            .is_err()
        );
        for target in [
            init(0),
            init(1),
            init(9),
            Call::Instance(4, 0, Init),
            Call::Instance(3, 0, Marker),
            Call::Instance(3, 0, Int),
        ] {
            assert!(chains((0..2).map(init), &[body(init(1)), body(target)]).is_err());
        }
        assert!(chains([init(0), init(0)].into_iter(), &[body(root)]).is_err());
        assert!(chains([init(0)].into_iter(), &[None]).is_err());
        assert!(chains([Call::Instance(3, 0, Marker)].into_iter(), &[body(root)]).is_err());
    }

    #[test]
    fn delegates_accept_only_one_typed_tail_call_and_literal_null_markers() {
        use InstanceResult::*;
        let mut init = check(Marker);
        init.target.argc = 2;
        init.registers = 2;
        init.params = 2;
        let call = |class, result| Op::Invoke {
            target: Call::Instance(class, 3, result),
            argc: 2,
            args: [0, 1, 0, 0, 0],
        };
        let next = call(3, Init);
        let marker = call(3, Marker);
        let zero = Op::Const(1, 0);
        let value = Op::Const(1, 10);
        let end = Op::Return(None);
        init.validate(&[value, next, end]).unwrap();
        init.validate(&[zero, marker, end]).unwrap();
        for ops in [
            [Op::Nop, next, end],
            [Op::Move(1, 1), next, end],
            [Op::Const(0, 10), next, end],
            [field(false, 0, 1, 0), next, end],
            [zero, call(4, Init), end],
            [zero, call(3, Int), end],
            [value, marker, end],
            [zero, Op::Nop, end],
            [next, next, end],
            [value, next, Op::Return(Some(1))],
        ] {
            assert!(init.validate(&ops).is_err());
        }
        let branch = Op::If {
            left: 1,
            right: None,
            target: 3,
            condition: 0,
        };
        init.validate(&[zero, branch, zero, marker, end]).unwrap();
        assert!(init.validate(&[zero, branch, value, marker, end]).is_err());
        assert!(init.validate(&[zero, branch, next, end]).is_err());
        assert!(init.validate(&[zero, next, next, end]).is_err());
        assert!(init.validate(&[zero, next, Op::Nop, end]).is_err());
    }

    #[test]
    fn instance_constructor_requires_the_real_parent_and_one_write_per_integer_field() {
        let init = check(InstanceResult::Init);
        let parent = Op::Invoke {
            target: Call::ObjectInit,
            argc: 1,
            args: [0; 5],
        };
        let x = field(true, 0, 1, 0);
        let y = field(true, 0, 2, 1);
        let end = Op::Return(None);
        init.validate(&[parent, x, y, end]).unwrap();
        for ops in [
            [Op::Nop, x, y, end],
            [parent, x, x, end],
            [parent, x, Op::Nop, end],
            [parent, field(true, 1, 2, 0), y, end],
            [parent, x, field(true, 0, 0, 1), end],
            [parent, x, field(false, 0, 2, 1), end],
            [parent, x, Op::Goto(0), end],
            [parent, x, field(true, 0, 2, 2), end],
        ] {
            assert!(init.validate(&ops).is_err());
        }
    }

    #[test]
    fn instance_query_must_define_an_int_on_every_path_and_never_overwrite_its_receiver_before_use()
    {
        let method = check(InstanceResult::Int);
        let a = field(false, 2, 0, 0);
        let b = field(false, 2, 2, 1);
        let branch = Op::If {
            left: 0,
            right: None,
            target: 3,
            condition: 0,
        };
        let end = Op::Return(Some(0));
        method.validate(&[a, branch, Op::Const(0, 4), end]).unwrap();
        for body in [
            [a, branch, Op::Const(1, 4), Op::Return(Some(1))],
            [a, b, a, end],
            [a, b, Op::Goto(1), end],
            [a, b, field(true, 2, 1, 1), end],
            [a, b, Op::Move(0, 1), end],
            [a, b, Op::Goto(5), end],
        ] {
            assert!(method.validate(&body).is_err());
        }
    }

    #[test]
    fn instance_publication_requires_matching_new_call_and_final_field() {
        let mut init = check(InstanceResult::Init);
        init.target = Target {
            call: Call::Local(0),
            argc: 1,
            is_static: false,
            returns: false,
        };
        init.constructor = true;
        init.screen = true;
        init.fields = &[Field::Instance(3)];
        init.field_owners = &[0];
        init.params = 1;
        let parent = Op::Invoke {
            target: Call::BaseInit,
            argc: 1,
            args: [2, 0, 0, 0, 0],
        };
        let new = Op::NewInstance(0, 3);
        let call = Op::Invoke {
            target: Call::Instance(3, 2, InstanceResult::Init),
            argc: 2,
            args: [0, 1, 0, 0, 0],
        };
        let store = field(true, 2, 0, 0);
        let mut ops = [parent, new, Op::Const(1, 9), call, store, Op::Return(None)];
        init.validate(&ops).unwrap();
        for (i, change) in [
            (1, Op::NewInstance(0, 2)),
            (1, Op::NewInstance(2, 3)),
            (2, Op::Const(0, 8)),
            (2, Op::Nop),
            (3, store),
            (4, call),
            (4, field(true, 2, 1, 0)),
            (
                3,
                Op::Invoke {
                    target: Call::Instance(3, 2, InstanceResult::Int),
                    argc: 1,
                    args: [0; 5],
                },
            ),
        ] {
            let old = core::mem::replace(&mut ops[i], change);
            assert!(init.validate(&ops).is_err());
            ops[i] = old;
        }
        init.constructor = false;
        assert!(init.validate(&ops).is_err());
    }
}
