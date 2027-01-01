//! A straight constructor can delegate once, initialize its own fields and
//! allocate nested objects. A fresh receiver never escapes as an argument.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Register {
    Empty,
    Fresh(u16),
    Typed(u16),
    Literal(i8),
}

fn parameters(s: &mut Symbols<'_, '_>, id: u16) -> Result<Vec<u16>> {
    let d = s.d;
    let row = s.methods.at(usize::from(id))?;
    let p = s.protos.at(d.u16(row + 2)?)?;
    let at = d.word(p + 8)?;
    let mut types = Vec::new();
    if at != 0 {
        d.data(at, 4)?;
        let count = d.word(at)?;
        if count > 4 {
            return Err(Error::Limit);
        }
        for i in 0..count {
            let ty = d.u16(at + 4 + 2 * i)?;
            let name = s.ty(ty)?;
            if !matches!(name.as_str(), "Z" | "I") && !valid_class(&name) {
                return Err(Bad);
            }
            types.push(ty as u16);
        }
    }
    Ok(types)
}

fn literal(value: i8, target: &str) -> bool {
    target == "I" || target == "Z" && matches!(value, 0 | 1)
}

impl Graph<'_> {
    fn assign(&self, s: &mut Symbols<'_, '_>, reg: Register, ty: u16) -> Result<()> {
        let target = s.ty(usize::from(ty))?;
        let valid = match reg {
            Register::Literal(value) => literal(value, &target),
            Register::Typed(actual) if actual == ty => true,
            Register::Typed(actual) if target == OBJECT => valid_class(&s.ty(actual as usize)?),
            Register::Typed(actual) => self.draft.classes.iter().any(|c| {
                c.ty == actual
                    && (c.class.parent.as_deref() == Some(&target)
                        || c.class.interfaces.contains(&target))
            }),
            _ => false,
        };
        valid.then_some(()).ok_or(Error::Framework)
    }

    fn call(
        &mut self,
        s: &mut Symbols<'_, '_>,
        owner: &Class,
        id: u16,
        super_call: bool,
    ) -> Result<u16> {
        let row = s.methods.at(usize::from(id))?;
        let ty = s.d.u16(row)? as u16;
        let name = s.ty(usize::from(ty))?;
        let caller = &owner.class.descriptor;
        if super_call && name != *caller && owner.class.parent.as_deref() != Some(&name) {
            return Err(Bad);
        }
        if let Some(&platform) = PLATFORM.iter().find(|&&s| s == name) {
            let signature = match (platform, super_call) {
                (OBJECT, true) | (ATOMIC | ARRAY_LIST | MAP | WEAK_MAP, false) => "()V",
                (OBJECT, false) if self.pool => "()V",
                (ATOMIC_INT, false) if self.pool => "(I)V",
                (WEAK, false) => "(Ljava/lang/Object;)V",
                (ENUM, true) => "(Ljava/lang/String;I)V",
                _ => return Err(Error::Framework),
            };
            import(s, id, platform, "<init>", signature)?;
            let imports = &mut self.draft.link.imports;
            if !imports.iter().any(|(m, _, _)| *m == id) {
                imports.push((id, ty, platform));
            }
        } else {
            let class = self.class(s, &name, caller)?;
            if class.ty != ty
                || ty == self.draft.link.owner && ty != owner.ty
                || !super_call && class.class.access & 0x4400 != 0
                || super_call && name != *caller && class.class.access & 0x4010 != 0
            {
                return Err(Bad);
            }
            class.constructor(id, caller)?;
            self.schedule(&class, id)?;
        }
        Ok(ty)
    }

    pub(super) fn construct(
        &mut self,
        s: &mut Symbols<'_, '_>,
        owner: &Class,
        m: &DexMethod,
    ) -> Result<Method> {
        let d = s.d;
        let at = m.code_offset.ok_or(Bad)?;
        let input = parameters(s, m.id)?;
        let params = input.len() + 1;
        let registers = d.u16(at)?;
        let n = m.code_units;
        let outs = d.u16(at + 4)?;
        if !(params..=16).contains(&registers)
            || !(1..=5).contains(&outs)
            || !(4..=96).contains(&n)
            || d.u16(at + 2)? != params
            || d.u16(at + 6)? != 0
            || d.word(at + 12)? != n
        {
            return Err(Bad);
        }
        isolated(&owner.class, m, at + 16 + n * 2)?;
        let this = (registers - params) as u8;
        let mut c = Cursor {
            words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
            pc: 0,
            ops: Vec::new(),
            registers,
            outs,
            this,
        };
        let mut regs = [Register::Empty; 16];
        regs[this as usize] = Register::Fresh(owner.ty);
        for (i, ty) in input.into_iter().enumerate() {
            regs[this as usize + 1 + i] = Register::Typed(ty);
        }
        let mut assigned = Vec::new();
        let mut base = false;
        let mut fresh = None;
        loop {
            let word = c.next()?;
            let opcode = word as u8;
            let pair = (word >> 8) as u8;
            let reg = pair & 15;
            if fresh.is_some()
                && opcode != 0x70
                && !(self.pool && opcode == 0x12 && fresh != Some(reg))
            {
                return Err(Bad);
            }
            match opcode {
                0x12 if reg < this => {
                    let value = pair as i8 >> 4;
                    regs[reg as usize] = Register::Literal(value);
                    c.ops.push(Op::Const(reg, i32::from(value)));
                }
                0x22 if base && pair < this => {
                    let kind = c.next()?;
                    regs[pair as usize] = Register::Fresh(kind);
                    fresh = Some(pair);
                    c.ops
                        .push(Op::Startup(StartupOp::Allocate { dst: pair, kind }));
                }
                0x71 if base && self.pool => {
                    self.thread_pool(s, &mut c, &mut regs, word)?;
                }
                0x70 => {
                    let id = c.next()?;
                    let types = parameters(s, id)?;
                    let count = types.len() + 1;
                    let args = lower::arguments(word, c.next()?, count, outs, registers)?;
                    let receiver = args[0];
                    let on_this = receiver == this;
                    if on_this && (base || fresh.is_some()) || !on_this && fresh != Some(receiver) {
                        return Err(Bad);
                    }
                    let target = self.call(s, owner, id, on_this)?;
                    if !on_this && regs[receiver as usize] != Register::Fresh(target) {
                        return Err(Bad);
                    }
                    for (&arg, ty) in args[1..].iter().zip(types) {
                        self.assign(s, regs[arg as usize], ty)?;
                    }
                    if on_this {
                        base = true;
                        regs[receiver as usize] = Register::Typed(owner.ty);
                    } else {
                        regs[receiver as usize] = Register::Typed(target);
                        fresh = None;
                    }
                    c.ops.push(Op::Invoke {
                        target: Call::Local(id as usize),
                        argc: count as u8,
                        args,
                    });
                }
                0x59 | 0x5b | 0x5c if pair >> 4 == this && usize::from(reg) < registers => {
                    let field = c.next()?;
                    let member = owner.field(field)?;
                    let name = s.ty(member.ty as usize)?;
                    if !matches!(member.access,0..=2|0x10..=0x12|0x1010..=0x1012)
                        || !base && !(member.access == 0x1010 && opcode == 0x5b && reg > this)
                        || assigned.contains(&field)
                        || !match opcode {
                            0x59 => name == "I",
                            0x5c => name == "Z",
                            _ => valid_class(&name),
                        }
                    {
                        return Err(Bad);
                    }
                    self.assign(s, regs[reg as usize], member.ty)?;
                    assigned.push(field);
                    c.ops.push(Op::Field {
                        store: true,
                        register: reg,
                        actor: this,
                        field,
                    });
                }
                0x62 if base && pair < this => {
                    let field = c.next()?;
                    let ty = self.constant(s, &owner.class.descriptor, field)?;
                    regs[pair as usize] = Register::Typed(ty);
                    c.ops.push(Op::Startup(StartupOp::ReadStatic {
                        dst: pair,
                        field,
                        opcode,
                    }));
                }
                0x0e if pair == 0 && base => {
                    c.ops.push(Op::Return(None));
                    return c.finish(params as u8);
                }
                _ => return Err(Bad),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_constructor_boolean_is_not_an_integer_field() {
        for n in -8..=7 {
            assert!(literal(n, "I"));
            assert_eq!(literal(n, "Z"), n == 0 || n == 1);
            assert!(!literal(n, OBJECT));
        }
    }
}

impl Graph<'_> {
    fn thread_pool(
        &mut self,
        s: &mut Symbols<'_, '_>,
        c: &mut Cursor<'_>,
        regs: &mut [Register; 16],
        word: u16,
    ) -> Result<()> {
        let method = c.next()?;
        let args = lower::arguments(word, c.next()?, 2, c.outs, c.registers)?;
        if self.draft.link.pool.is_some()
            || !matches!(regs[args[0] as usize], Register::Literal(1..=7))
        {
            return Err(Bad);
        }
        let Register::Typed(factory) = regs[args[1] as usize] else {
            return Err(Bad);
        };
        let holder = self
            .draft
            .classes
            .iter()
            .find(|c| c.ty == factory)
            .ok_or(Bad)?;
        let class = &holder.class;
        let create = class
            .method("newThread", "(Ljava/lang/Runnable;)Ljava/lang/Thread;")
            .ok_or(Bad)?;
        if class.interfaces.len() != 1
            || class.interfaces[0] != THREAD_FACTORY
            || create.direct
            || !matches!(create.access, 1 | 0x11)
            || create.code_offset.is_none()
        {
            return Err(Error::Framework);
        }
        let (field, label, name) = holder.text.clone().ok_or(Bad)?;
        import(
            s,
            method,
            EXECUTORS,
            "newFixedThreadPool",
            "(ILjava/util/concurrent/ThreadFactory;)Ljava/util/concurrent/ExecutorService;",
        )?;
        let row = s.methods.at(method as usize)?;
        let proto = s.protos.at(s.d.u16(row + 2)?)?;
        let service = u16::try_from(s.d.word(proto + 4)?).map_err(|_| Bad)?;
        self.draft.link.pool = Some(PoolSite {
            method,
            service,
            factory,
            create: create.id,
            field,
            label,
            name,
        });
        self.draft
            .link
            .imports
            .push((method, s.d.u16(row)? as u16, EXECUTORS));
        c.ops.push(Op::Invoke {
            target: Call::Local(method as usize),
            argc: 2,
            args,
        });
        let dst = c.result()?;
        regs[dst as usize] = Register::Typed(service);
        Ok(())
    }
}
