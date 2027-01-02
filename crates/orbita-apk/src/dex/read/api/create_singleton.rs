//! A volatile read, a second read under the same class monitor, and one
//! guarded branch which constructs before publication. No method prefix
//! is accepted without the normal exit and exceptional unlock path.
use super::*;
use crate::dex::ClassId;

const MONITOR: ClassId = ClassId::Defined(23);
const OBJECT: &str = "Ljava/lang/Object;";

pub(crate) struct Link {
    pub constructor: usize,
    pub base: usize,
    pub defaults: BTreeMap<u16, StaticValue>,
    pub stores: Vec<u16>,
    pub handler: usize,
    locals: BTreeSet<String>,
}

impl Link {
    pub(super) fn validate(&self, loader: &SignedClassPath) -> Result<()> {
        if self.stores.is_empty()
            || self.stores.len() > self.defaults.len()
            || self.handler == 0
            || self
                .locals
                .iter()
                .any(|name| loader.external_definition(name))
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(crate) fn token(&self) -> ClassId {
        MONITOR
    }
}

impl Inherited {
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn singleton_sizes(&self) -> [(usize, usize); 2] {
        [5, 6].map(|i| Self::generated(self.methods[i].as_ref().unwrap()))
    }
}

impl Cursor<'_, '_> {
    fn lock(&mut self, token: Operand, enter: bool) -> Result<()> {
        let register = self.take(if enter { 0x1d } else { 0x1e })?;
        self.check(register, token)?;
        self.ops.push(Op::Monitor { enter, register });
        Ok(())
    }
    fn copy_object(&mut self, into: u8, from: Operand) -> Result<Operand> {
        let pair = self.take(0x07)?;
        self.check(pair >> 4, from)?;
        if pair & 15 != into || into == from.reg {
            return Err(Bad);
        }
        self.ops.push(Op::Move(into, from.reg));
        self.write(into)
    }
    fn singleton_getter(
        &mut self,
        owner: u16,
        field: u16,
        method: &DexMethod,
    ) -> Result<(Target, usize)> {
        let first = self.read_known(0x62, field)?;
        let present = self.branch(0x39, first)?;
        let class = self.take(0x1c)?;
        if class == first.reg || self.word()? != owner {
            return Err(Bad);
        }
        self.ops.push(Op::Class(class, MONITOR));
        let token = self.write(class)?;
        self.lock(token, true)?;
        let protected = self.pc;
        let inner = self.read_known(0x62, field)?;
        let loaded = self.copy_object(first.reg, inner)?;
        let available = self.branch(0x39, loaded)?;
        let (new, ty) = self.allocate()?;
        if ty != owner || new.reg == class || new.reg == first.reg {
            return Err(Bad);
        }
        let ctor = self.invoke(0x70, Dispatch::Construct(owner), &[new], "()V")?;
        self.copy_object(first.reg, new)?;
        let src = self.take(0x69)?;
        self.check(src, new)?;
        if self.word()? != field {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Store {
            src,
            field,
            opcode: 0x69,
        }));
        self.target(available)?;
        self.lock(token, false)?;
        let done = self.jump()?;
        let handler = self.mark();
        let error = self.catch()?;
        if error.reg == first.reg {
            return Err(Bad);
        }
        self.lock(token, false)?;
        let end = self.pc;
        let exception = self.take(0x27)?;
        self.check(exception, error)?;
        self.ops
            .push(Op::Startup(StartupOp::Throw(exception, end as u16)));
        self.target(present)?;
        self.target(done)?;
        if self.take(0x11)? != first.reg || self.pc != method.code_units {
            return Err(Bad);
        }
        self.ops.push(Op::Return(Some(first.reg)));

        let end_code = method.code_offset.ok_or(Bad)? + 16 + 2 * self.pc;
        let d = &self.unit.d;
        let table = end_code.next_multiple_of(4);
        if (table != end_code && d.u16(end_code)? != 0)
            || d.word(table)? != protected
            || d.u16(table + 4)? != end - protected
            || d.u16(table + 6)? != 1
            || d.at(table + 8, 3)? != [1, 0, handler.pc as u8]
        {
            return Err(Bad);
        }
        Ok((ctor, handler.op))
    }

    pub(super) fn singleton(
        &self,
        setup: &Setup,
        logging: &logging::Logging,
        getter: Target,
        initialize: Target,
        blocked: &mut Vec<(usize, usize)>,
        bindings: &[Binding],
        work: &mut usize,
        edges: &mut early::Edges,
    ) -> Result<(Link, Method, Method)> {
        let ty = setup.log.owner;
        let owner = self.unit.class(usize::from(ty))?;
        let class = self.classes.get(&ty).ok_or(Bad)?;
        let method = class
            .methods
            .iter()
            .find(|m| m.id == getter.method)
            .ok_or(Bad)?;
        let mut c = self.delegated(owner, method, Form::Guarded, 0, 1, blocked, bindings, work)?;
        let (ctor, handler) = c.singleton_getter(ty, logging.instance, method)?;
        edges.trace(usize::from(method.id), &c.ops, Some(handler))?;
        let fetch = Method {
            registers: c.this.reg,
            params: 0,
            pairs: 0,
            ops: c.ops,
            guard: None,
        };
        let mut defaults = BTreeMap::new();
        let mut locals = BTreeSet::new();
        if class.instance_fields != logging.private.len() {
            return Err(Bad);
        }
        for (&field, &kind) in &logging.private {
            let desc = self.unit.class(usize::from(kind))?;
            let initial = match desc {
                "Z" => StaticValue::Boolean(false),
                FILE | WRITER => StaticValue::Null,
                _ if valid_class(desc)
                    && inheritance::app_namespace(&desc[1..desc.len() - 1], '/') =>
                {
                    locals.insert(desc.into());
                    StaticValue::Null
                }
                _ => return Err(Bad),
            };
            defaults.insert(field, initial);
        }
        let method = class.method("<init>", "()V").ok_or(Bad)?;
        if method.id != ctor.method {
            return Err(Bad);
        }
        let mut c = self.delegated(
            owner,
            method,
            Form::Constructor,
            1,
            1,
            blocked,
            bindings,
            work,
        )?;
        let base = c.platform(OBJECT, "<init>", &[c.this], "()V")?;
        let null = c.zero()?;
        let mut stores = Vec::new();
        while c.code.get(c.pc * 2) == Some(&0x5b) {
            let pair = c.take(0x5b)?;
            let register = pair & 15;
            let actor = pair >> 4;
            c.check(actor, c.this)?;
            c.check(register, null)?;
            let field = c.word()?;
            if defaults.get(&field) != Some(&StaticValue::Null) || stores.contains(&field) {
                return Err(Bad);
            }
            c.ops.push(Op::Field {
                store: true,
                register,
                actor,
                field,
            });
            stores.push(field);
        }
        if stores.is_empty()
            || defaults
                .values()
                .filter(|&&v| v == StaticValue::Null)
                .count()
                != stores.len()
        {
            return Err(Bad);
        }
        let flag = c.read_known(0x63, setup.flag)?;
        let enabled = c.branch(0x39, flag)?;
        c.end_void()?;
        c.target(enabled)?;
        if c.invoke(0x6e, Dispatch::Virtual(ty), &[c.this], "()V")? != initialize {
            return Err(Bad);
        }
        c.end_void()?;
        let build = c.end_delegate(method, 1, edges)?;
        Ok((
            Link {
                constructor: usize::from(ctor.method),
                base: usize::from(base.method),
                defaults,
                stores,
                handler,
                locals,
            },
            fetch,
            build,
        ))
    }
}
