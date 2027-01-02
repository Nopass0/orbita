//! Private Activity-owned objects initialized during onCreate. The new
//! handle stays in one register until construction and publication. A
//! saved-state branch may choose between two integer sources, but cannot
//! enter, abandon or repeat the region halfway through.
use super::*;

impl Check<'_> {
    pub(super) fn creation_regions(&self, ops: &[Op]) -> Result<Vec<core::ops::Range<usize>>> {
        let mut regions = Vec::new();
        if !self.creation {
            return Ok(regions);
        }
        let mut written = BTreeSet::new();
        let declared = self
            .fields
            .iter()
            .zip(self.field_owners)
            .filter(|(f, owner)| **owner == self.owner && matches!(f, Field::CreatedInstance(_)))
            .count();
        if declared > INSTANCES {
            return Err(Error::Limit);
        }
        for (start, op) in ops.iter().enumerate() {
            let &Op::NewInstance(dst, class) = op else {
                continue;
            };
            let this = self.receiver()?;
            if !self.screen || self.guarded || self.params != 2 || dst == this || declared == 0 {
                return Err(Bad);
            }
            let (end, field) = self.creation_region(ops, start, dst, class, this)?;
            if !written.insert(field) {
                return Err(Bad);
            }
            regions.push(start..end);
        }
        if written.len() != declared {
            return Err(Bad);
        }
        Ok(regions)
    }

    fn creation_region(
        &self,
        ops: &[Op],
        start: usize,
        dst: u8,
        class: u8,
        this: u8,
    ) -> Result<(usize, u16)> {
        let writable = |r: u8| r != this && r != dst;
        let mut pc = start + 1;
        let field = loop {
            if pc - start > 32 {
                return Err(Bad);
            }
            match *ops.get(pc).ok_or(Bad)? {
                Op::Invoke {
                    target: Call::Instance(owner, _, InstanceResult::Init),
                    argc: argc @ 1..=5,
                    args,
                } if owner == class
                    && args[0] == dst
                    && args[1..usize::from(argc)].iter().all(|&r| writable(r)) =>
                {
                    let Some(&Op::Field {
                        store: true,
                        register,
                        actor,
                        field,
                    }) = ops.get(pc + 1)
                    else {
                        return Err(Bad);
                    };
                    if register != dst
                        || actor != this
                        || self.field(field)? != Field::CreatedInstance(class)
                    {
                        return Err(Bad);
                    }
                    break field;
                }
                Op::Const(r, _) | Op::Label(r, _) if writable(r) => {}
                Op::Field {
                    store: false,
                    register,
                    actor,
                    field,
                } if actor == this
                    && writable(register)
                    && self.field(field)? == Field::Preferences => {}
                Op::If {
                    left, right: None, ..
                } if writable(left) => {}
                Op::Goto(_) => {}
                Op::Invoke {
                    target:
                        Call::Preferences(Access::Int)
                        | Call::Navigate(Navigation::Bundle(BundleOp::ReadInt)),
                    argc: 3,
                    args,
                } if args[..3].iter().all(|&arg| writable(arg)) => {
                    pc += 1;
                    if !matches!(ops.get(pc), Some(Op::Result(r)) if writable(*r)) {
                        return Err(Bad);
                    }
                }
                _ => return Err(Bad),
            }
            pc += 1;
        };
        // All edges remain local and forward. An outside branch may not
        // bypass initialization, repeat it or jump directly to publication.
        let end = pc + 2;
        for (index, op) in ops.iter().enumerate() {
            let Some(t) = op.branch_target().map(usize::from) else {
                continue;
            };
            let ok = if index < start {
                t <= start
            } else if index < end {
                t > index && t <= pc
            } else {
                t >= end
            };
            if !ok {
                return Err(Bad);
            }
        }
        Ok((end, field))
    }
}
