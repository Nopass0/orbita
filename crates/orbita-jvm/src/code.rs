//! Decode JVM instructions into a closed set of local operations. Branches
//! can only target instruction boundaries, never operands or another method.
use super::{
    Error, Result,
    class::{BUILDER, Body, Class, Constant, Reader, Signature, Symbols, Type},
};
use Error::Class as Bad;
use alloc::vec::Vec;

#[derive(Clone, Copy)]
pub(super) enum Call<'a> {
    Local(usize),
    Print(Option<Type>, bool),
    ParseInt,
    IntegerString,
    Length,
    CharAt,
    Equals,
    Abs,
    Min,
    Max,
    InitBuilder,
    Append(Type),
    FinishBuilder,
    Concat(&'a str, Signature),
}

#[derive(Clone, Copy)]
pub(super) enum Op<'a> {
    Nop,
    Null,
    Int(i32),
    Text(u16, &'a str),
    Load(usize, bool),
    Store(usize, bool),
    Increment(usize, i32),
    NewInts,
    ArrayLength,
    Element(bool),
    PutInt,
    Pop,
    Dup,
    Dup2,
    Swap,
    Math(u8),
    Negate,
    Narrow(u8),
    Jump(u8, usize),
    Switch(usize),
    Stream,
    Builder,
    Invoke(Call<'a>),
    Return(u8),
}

fn method<'a>(class: &Class<'a>, symbols: &Symbols<'a>, op: u8, index: u16) -> Result<Call<'a>> {
    use Call::*;
    let (owner, name, desc) = class.pool.member(index, 10)?;
    if op == 0xb8 && !owner.starts_with("java/") {
        return Ok(Local(symbols.resolve(class.name, owner, name, desc)?));
    }
    Ok(match (op, owner, name, desc) {
        (0xb6, "java/io/PrintStream", "println", "()V") => Print(None, true),
        (0xb6, "java/io/PrintStream", "println" | "print", "(I)V") => {
            Print(Some(Type::Int), name == "println")
        }
        (0xb6, "java/io/PrintStream", "println" | "print", "(Ljava/lang/String;)V") => {
            Print(Some(Type::Str), name == "println")
        }
        (0xb8, "java/lang/Integer", "parseInt", "(Ljava/lang/String;)I") => ParseInt,
        (0xb8, "java/lang/Integer", "toString", "(I)Ljava/lang/String;")
        | (0xb8, "java/lang/String", "valueOf", "(I)Ljava/lang/String;") => IntegerString,
        (0xb6, "java/lang/String", "length", "()I") => Length,
        (0xb6, "java/lang/String", "charAt", "(I)C") => CharAt,
        (0xb6, "java/lang/String", "equals", "(Ljava/lang/Object;)Z") => Equals,
        (0xb8, "java/lang/Math", "abs", "(I)I") => Abs,
        (0xb8, "java/lang/Math", "min", "(II)I") => Min,
        (0xb8, "java/lang/Math", "max", "(II)I") => Max,
        (0xb7, BUILDER, "<init>", "()V") => InitBuilder,
        (0xb6, BUILDER, "append", "(I)Ljava/lang/StringBuilder;") => Append(Type::Int),
        (0xb6, BUILDER, "append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;") => {
            Append(Type::Str)
        }
        (0xb6, BUILDER, "toString", "()Ljava/lang/String;") => FinishBuilder,
        _ => return Err(Error::Unsupported),
    })
}

fn concat<'a>(class: &Class<'a>, index: u16) -> Result<Call<'a>> {
    let Constant::Dynamic(bootstrap, member) = class.pool.item(index)? else {
        return Err(Bad);
    };
    let (name, desc) = class.pool.name(member)?;
    if name != "makeConcatWithConstants" {
        return Err(Error::Unsupported);
    }
    let recipe = *class.recipes.get(usize::from(bootstrap)).ok_or(Bad)?;
    let signature = Signature::parse(desc)?;
    if signature.returns != Type::Str
        || recipe.bytes().filter(|&b| b == 1).count() != signature.count
        || signature.args[..signature.count]
            .iter()
            .any(|ty| !matches!(ty, Type::Int | Type::Str))
    {
        return Err(Error::Unsupported);
    }
    Ok(Call::Concat(recipe, signature))
}

pub(super) struct BranchTable {
    fallback: usize,
    entries: Vec<(i32, usize)>,
}

impl BranchTable {
    fn read(r: &mut Reader, at: usize, dense: bool) -> Result<Self> {
        // The first 32-bit field is aligned relative to the start of Code.
        if r.take(3 - at % 4)?.iter().any(|&b| b != 0) {
            return Err(Bad);
        }
        let target = |v: u32| at.checked_add_signed(v as i32 as isize).ok_or(Bad);
        let fallback = target(r.word()?)?;
        let (first, count) = if dense {
            let low = r.word()? as i32;
            let high = r.word()? as i32;
            if high < low {
                return Err(Bad);
            }
            (low, i64::from(high) - i64::from(low) + 1)
        } else {
            (0, i64::from(r.word()? as i32))
        };
        if !(0..=256).contains(&count) {
            return Err(Error::Limit);
        }
        let mut entries = Vec::with_capacity(count as usize);
        for i in 0..count as i32 {
            let key = if dense {
                first.checked_add(i).ok_or(Bad)?
            } else {
                r.word()? as i32
            };
            if entries.last().is_some_and(|&(prev, _)| prev >= key) {
                return Err(Bad);
            }
            entries.push((key, target(r.word()?)?))
        }
        Ok(Self { fallback, entries })
    }

    fn link(&mut self, positions: &[usize]) -> Result<()> {
        let resolve = |target: &mut usize| -> Result<()> {
            *target = positions.binary_search(target).map_err(|_| Bad)?;
            Ok(())
        };
        resolve(&mut self.fallback)?;
        for (_, to) in &mut self.entries {
            resolve(to)?
        }
        Ok(())
    }

    pub fn target(&self, key: i32) -> usize {
        self.entries
            .binary_search_by_key(&key, |p| p.0)
            .map_or(self.fallback, |i| self.entries[i].1)
    }
}

pub(super) fn decode<'a>(
    class: &Class<'a>,
    body: &Body<'a>,
    symbols: &Symbols<'a>,
) -> Result<(Vec<Op<'a>>, Vec<BranchTable>)> {
    use Op::*;
    let local = |index: u8| -> Result<usize> {
        let index = usize::from(index);
        if index < body.locals {
            Ok(index)
        } else {
            Err(Bad)
        }
    };
    let mut r = Reader(body.bytes);
    let mut tables = Vec::new();
    let mut positions = Vec::new();
    let mut ops = Vec::new();
    while !r.0.is_empty() {
        let start = body.bytes.len() - r.0.len();
        positions.push(start);
        let code = r.byte()?;
        let op = match code {
            0x00 => Nop,
            0x01 => Null,
            0x02..=0x08 => Int(i32::from(code) - 3),
            0x10 => Int(i32::from(r.byte()? as i8)),
            0x11 => Int(i32::from(r.short()? as i16)),
            0x12 | 0x13 => {
                let index = if code == 0x12 {
                    u16::from(r.byte()?)
                } else {
                    r.short()?
                };
                match class.pool.item(index)? {
                    Constant::Number(n) => Int(n),
                    Constant::Text(s) => Text(index, class.pool.utf(s)?),
                    _ => return Err(Error::Unsupported),
                }
            }
            0x15 | 0x19 => Load(local(r.byte()?)?, code == 0x15),
            0x1a..=0x1d => Load(local(code - 0x1a)?, true),
            0x2a..=0x2d => Load(local(code - 0x2a)?, false),
            0x2e | 0x32 => Element(code == 0x2e),
            0x36 | 0x3a => Store(local(r.byte()?)?, code == 0x36),
            0x3b..=0x3e => Store(local(code - 0x3b)?, true),
            0x4b..=0x4e => Store(local(code - 0x4b)?, false),
            0x4f => PutInt,
            0x57 => Pop,
            0x59 => Dup,
            0x5c => Dup2,
            0x5f => Swap,
            0x60 | 0x64 | 0x68 | 0x6c | 0x70 | 0x78 | 0x7a | 0x7c | 0x7e | 0x80 | 0x82 => {
                Math(code)
            }
            0x74 => Negate,
            0x84 => Increment(local(r.byte()?)?, i32::from(r.byte()? as i8)),
            0x91..=0x93 => Narrow(code),
            0x99..=0xa7 | 0xc6 | 0xc7 => {
                let delta = r.short()? as i16;
                let to = start.checked_add_signed(isize::from(delta)).ok_or(Bad)?;
                Jump(code, to)
            }
            0xaa | 0xab => {
                let id = tables.len();
                tables.push(BranchTable::read(&mut r, start, code == 0xaa)?);
                Switch(id)
            }
            0xac | 0xb0 | 0xb1 => {
                let expected = match body.signature.returns {
                    Type::Int => 0xac,
                    Type::Void => 0xb1,
                    _ => 0xb0,
                };
                if code != expected {
                    return Err(Bad);
                }
                Return(code)
            }
            0xb2 => {
                if class.pool.member(r.short()?, 9)?
                    != ("java/lang/System", "out", "Ljava/io/PrintStream;")
                {
                    return Err(Error::Unsupported);
                }
                Stream
            }
            0xb6..=0xb8 => Invoke(method(class, symbols, code, r.short()?)?),
            0xba => {
                let index = r.short()?;
                if r.short()? != 0 {
                    return Err(Bad);
                }
                Invoke(concat(class, index)?)
            }
            0xbb if class.pool.class(r.short()?)? == BUILDER => Builder,
            0xbc if r.byte()? == 10 => NewInts,
            0xbe => ArrayLength,
            _ => return Err(Error::Unsupported),
        };
        ops.push(op);
    }
    for op in &mut ops {
        if let Jump(_, target) = op {
            *target = positions.binary_search(target).map_err(|_| Bad)?;
        }
    }
    for table in &mut tables {
        table.link(&positions)?
    }
    Ok((ops, tables))
}

#[cfg(test)]
mod tests {
    use super::super::class::{MAX_ARGS, Pool, Type};
    use super::*;
    use alloc::vec;

    #[test]
    fn dense_and_sparse_switch_targets_are_checked_from_opcode_start() {
        for dense in [true, false] {
            let mut data = vec![0, 0];
            let words: &[i32] = if dense {
                &[31, -2, -1, 37, 39]
            } else {
                &[31, 2, -2, 37, 100, 39]
            };
            for word in words {
                data.extend_from_slice(&word.to_be_bytes())
            }
            let mut table = BranchTable::read(&mut Reader(&data), 1, dense).unwrap();
            assert!(table.link(&[0, 1, 31, 38, 40]).is_err());
            table.link(&[0, 1, 32, 38, 40]).unwrap();
            assert_eq!(table.target(0), 2);
            assert_eq!(table.target(-2), 3);
            assert_eq!(table.target(if dense { -1 } else { 100 }), 4);
            assert!(BranchTable::read(&mut Reader(&data[..data.len() - 1]), 1, dense).is_err());
            data[0] = 1;
            assert!(BranchTable::read(&mut Reader(&data), 1, dense).is_err());
        }
    }

    #[test]
    fn branches_cannot_land_on_operands_or_past_the_bytecode() {
        let class = Class {
            pool: Pool::empty(),
            name: "Test",
            public: true,
            methods: vec![],
            recipes: vec![],
        };
        fn body(bytes: &[u8]) -> Body<'_> {
            Body {
                bytes,
                name: "test",
                access: 9,
                descriptor: "()V",
                stack: 1,
                locals: 0,
                signature: Signature {
                    args: [Type::Void; MAX_ARGS],
                    count: 0,
                    returns: Type::Void,
                },
            }
        }
        assert!(decode(&class, &body(&[0xa7, 0, 3, 0xb1]), &Symbols::default()).is_ok());
        for code in [
            [0xa7, 0, 1, 0xb1],
            [0xa7, 0, 4, 0xb1],
            [0xa7, 255, 255, 0xb1],
            [0x15, 0, 0, 0xb1],
        ] {
            assert!(matches!(
                decode(&class, &body(&code), &Symbols::default()),
                Err(Bad)
            ))
        }
    }
}
