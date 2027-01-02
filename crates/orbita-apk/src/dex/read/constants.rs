//! Checked static initializers for data-only Java utility classes.
//!
//! A normal invoke never reaches `<clinit>`. Before the first static method
//! enters, the caller installs a separate zero-argument frame. The restricted
//! straight-line body cannot reenter user code, touch the system or access
//! any other class's state. Every object field is written once, non-null.
//! That gives the runtime a completion marker without a second state table.
use super::*;

pub(super) const MAX_FIELDS: usize = 32;
pub(super) const MAX_WORDS: usize = 1024;

pub(super) fn kind(ty: &str) -> Option<Constant> {
    match ty {
        regex::PATTERN => Some(Constant::Pattern),
        collections::SET | collections::HASH_SET => Some(Constant::Set),
        _ => None,
    }
}

pub(super) struct Holder {
    pub init: usize,
    pub fields: Vec<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Ty {
    #[default]
    None,
    Int,
    Text,
    Strings,
    List,
    NewSet(u16),
    Set,
    Pattern,
}

impl Holder {
    pub fn new(init: usize) -> Self {
        Self { init, fields: Vec::new() }
    }

    pub fn validate(&self, ops: &[Op], fields: &[Field]) -> Result<u16> {
        use Ty::*;
        let Some((Op::Return(Option::None), body)) = ops.split_last() else {
            return Err(Error::Framework);
        };
        let mut todo = self.fields.clone();
        let mut last = Option::None;
        let mut types = [None; MAX_REGISTERS];
        let mut result = None;
        for (i, &op) in body.iter().enumerate() {
            let previous = core::mem::take(&mut result);
            let get = |r: u8| types.get(usize::from(r)).copied().unwrap_or_default();
            let (dst, ty) = match op {
                Op::Nop => continue,
                Op::Move(dst, src) if get(src) != None => (dst, get(src)),
                Op::Const(dst, _) => (dst, Int),
                Op::Label(dst, _) => (dst, Text),
                Op::Result(dst) if previous != None => (dst, previous),
                Op::NewStringArray(dst, size) if get(size) == Int => (dst, Strings),
                Op::PutObject(src, arr, index)
                    if (get(src), get(arr), get(index)) == (Text, Strings, Int) =>
                {
                    continue;
                }
                Op::NewGroup(dst, GroupKind::HashSet) => {
                    (dst, NewSet(u16::try_from(i).map_err(|_| Error::Limit)?))
                }
                Op::Invoke { target: Call::Regex(RegexOp::Compile), argc: 1, args }
                    if get(args[0]) == Text => {
                        result = Pattern;
                        continue;
                    }
                Op::Invoke { target: Call::Group(GroupOp::AsList), argc: 1, args }
                    if get(args[0]) == Strings => {
                        result = List;
                        continue;
                    }
                Op::Invoke { target: Call::Group(GroupOp::CopySet(GroupKind::HashSet)), argc: 2, args }
                    if get(args[1]) == List && matches!(get(args[0]), NewSet(_)) => {
                        let object = get(args[0]);
                        for slot in &mut types {
                            if *slot == object { *slot = Set; }
                        }
                        continue;
                    }
                Op::Constant { store: true, field, register } => {
                    let Some(index) = todo.iter().position(|&n| n == field) else {
                        return Err(Error::Framework);
                    };
                    match (fields.get(usize::from(field)), get(register)) {
                        (Some(Field::Constant(Constant::Pattern)), Pattern)
                        | (Some(Field::Constant(Constant::Set)), Set) => {}
                        _ => return Err(Error::Framework),
                    }
                    todo.swap_remove(index);
                    last = Some(field);
                    continue;
                }
                _ => return Err(Error::Framework),
            };
            *types.get_mut(usize::from(dst)).ok_or(Bad)? = ty;
        }
        if !todo.is_empty() {
            return Err(Error::Framework);
        }
        last.ok_or(Error::Framework)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PREPARE: [Op; 5] = [
        Op::Label(0, 0),
        Op::Invoke { target: Call::Regex(RegexOp::Compile), argc: 1, args: [0; 5] },
        Op::Result(1),
        Op::Constant { store: true, register: 1, field: 0 },
        Op::Return(None),
    ];

    #[test]
    fn exact_final_stores_are_required_before_the_unique_return() {
        let mut holder = Holder::new(3);
        holder.fields.push(0);
        let fields = [Field::Constant(Constant::Pattern)];
        assert_eq!(holder.validate(&PREPARE, &fields), Ok(0));
        for op in [
            Op::Goto(0),
            Op::Return(None),
            Op::Nop,
            Op::Invoke { target: Call::Local(1), argc: 0, args:[0;5] },
            Op::Constant { store:false, field:0, register:1 },
        ] {
            let mut bad = PREPARE;
            bad[1] = op;
            assert!(holder.validate(&bad, &fields).is_err());
        }
        let mut duplicate = PREPARE.to_vec();
        duplicate.insert(4, PREPARE[3]);
        assert!(holder.validate(&duplicate, &fields).is_err());
        assert!(holder.validate(&PREPARE, &[Field::Constant(Constant::Set)]).is_err());
        holder.fields.push(1);
        assert!(holder.validate(&PREPARE, &fields).is_err());
    }
}
