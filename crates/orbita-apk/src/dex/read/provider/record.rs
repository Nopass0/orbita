//! Two typed roots in a private provider. Neither can be exported, redirected
//! to another owner, or assigned by an application method after initialization.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(in crate::dex::read) struct Fields {
    record: u16,
    class: u8,
    flag: u16,
}

const FLAG: GroupKind = GroupKind::Scalar(ScalarKind::Flag);

fn atomic(op: ScalarOp) -> Call {
    Call::Group(GroupOp::Scalar(ScalarKind::Flag, op))
}

impl Fields {
    pub(in crate::dex::read) fn read(
        unit: &Tables<'_>,
        owner: usize,
        cursor: &mut usize,
        instances: &BTreeMap<&str, u8>,
    ) -> Result<Self> {
        let d = &unit.d;
        let mut record = None;
        let mut flag = None;
        let mut index = 0usize;
        for _ in 0..2 {
            index = index.checked_add(d.leb(cursor)?).ok_or(Bad)?;
            let access = d.leb(cursor)?;
            if !matches!(access, 0x18 | 0x19 | 0x1a) || index >= d.word(80)? {
                return Err(Error::Framework);
            }
            let row = d.word(84)?.checked_add(index * 8).ok_or(Bad)?;
            let id = u16::try_from(index).map_err(|_| Bad)?;
            if d.u16(row)? != owner {
                return Err(Error::Framework);
            }
            let ty = unit.class(d.u16(row + 2)?)?;
            if ty == collections::FLAG {
                flag = Some(id);
            } else {
                record = Some((id, *instances.get(ty).ok_or(Error::Framework)?));
            }
        }
        let (record, class) = record.ok_or(Bad)?;
        Ok(Self {
            record,
            class,
            flag: flag.ok_or(Bad)?,
        })
    }

    pub(in crate::dex::read) fn slots(self) -> [(u16, Field); 2] {
        [
            (self.record, Field::ProviderRecord(self.class)),
            (self.flag, Field::ProviderFlag),
        ]
    }

    pub(in crate::dex::read) fn initialize(self, code: &[u8], ops: &[Op]) -> Result<()> {
        use crate::dex::Clock;
        // Exactly three clock calls, a complete object constructor, publication
        // and a distinct false flag. No branches, handlers, callbacks or stores
        // of partially initialized references. D8 may keep a receiver alias.
        let [
            Op::Invoke {
                target: Call::Millis(Clock::Unix),
                argc: 0,
                ..
            },
            Op::WideResult(a),
            Op::Invoke {
                target: Call::Millis(Clock::Elapsed),
                argc: 0,
                ..
            },
            Op::WideResult(b),
            Op::Invoke {
                target: Call::Millis(Clock::Awake),
                argc: 0,
                ..
            },
            Op::WideResult(c),
            Op::NewInstance(dst, class),
            alias @ ..,
            Op::RecordInit {
                first,
                class: target,
                ..
            },
            Op::ProviderField {
                register,
                field,
                store: true,
            },
            Op::NewGroup(group, FLAG),
            Op::Const(zero, 0),
            Op::Invoke {
                target: init,
                argc: 2,
                args,
            },
            Op::ProviderField {
                register: flag_reg,
                field: flag_id,
                store: true,
            },
            Op::Return(None),
        ] = ops
        else {
            return Err(Error::Framework);
        };
        let copy = match alias {
            [] => code.len() == 56 && dst == first,
            [Op::Move(to, from)] => {
                code.len() == 58 && code[28] == 0x07 && from == dst && to == first
            }
            _ => false,
        };
        if !copy
            || *class != self.class
            || class != target
            || (*a, *b, *c) != (first + 1, first + 3, first + 5)
            || (*a..=*c + 1).contains(dst)
            || field != &self.record
            || (register != dst && register != first)
            || group == zero
            || *init != atomic(ScalarOp::Init)
            || args[..2] != [*group, *zero]
            || flag_reg != group
            || *flag_id != self.flag
        {
            return Err(Bad);
        }
        Ok(())
    }

    pub(super) fn create(self, code: &[u8], ops: &[Op]) -> Result<()> {
        let [
            Op::ProviderField {
                register: flag,
                field: first,
                store: false,
            },
            Op::ProviderField {
                register: obj,
                field,
                store: false,
            },
            Op::Invoke {
                target: Call::Instance(class, _, InstanceResult::Boolean),
                argc: 1,
                args,
            },
            Op::Result(value),
            Op::Invoke {
                target: set,
                argc: 2,
                args: write,
            },
            Op::ProviderField {
                register: loaded,
                field: last,
                store: false,
            },
            Op::Invoke {
                target: get,
                argc: 1,
                args: read,
            },
            Op::Result(result),
            Op::Return(Some(out)),
        ] = ops
        else {
            return Err(Error::Framework);
        };
        if *first != self.flag
            || *last != self.flag
            || *field != self.record
            || *class != self.class
            || *obj != args[0]
            || flag == obj
            || flag == value
            || *set != atomic(ScalarOp::Set)
            || write[..2] != [*flag, *value]
            || *get != atomic(ScalarOp::Get)
            || *loaded != read[0]
            || result != out
            || code.len() != 36
            || code[14] != 0x0a
            || code[32] != 0x0a
            || code[34] != 0x0f
        {
            return Err(Bad);
        }
        Ok(())
    }
}
