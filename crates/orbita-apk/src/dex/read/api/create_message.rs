//! Verify both branches of a guarded String log call and the initializer
//! it delegates to. Publication waits for every secondary declaration.
use super::*;

#[path = "create_log_init.rs"]
mod configure;
#[path = "create_singleton.rs"]
mod singleton;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Static,
    Guarded,
    Constructor,
    Initialize,
}

type Definition = (u16, u16, u16);
struct Import {
    source: Target,
    owner: String,
    name: String,
    descriptor: String,
}
impl Import {
    fn resolve(&self, loader: &SignedClassPath) -> Result<Definition> {
        loader.secondary_call(
            &self.owner,
            self.source.owner,
            self.source.method,
            &self.name,
            &self.descriptor,
        )
    }
}

pub(crate) struct Delivery {
    pub ensure: usize,
    pub getter: usize,
    pub initialize: usize,
    pub platform: usize,
    pub writer: u16,
    pub singleton: singleton::Link,
    pub configure: configure::Link,
    pub activation: Option<activation::Plan>,
    pub queue: u16,
    pub units: [usize; 2],
    pub bound: Option<[Definition; 2]>,
    imports: [Import; 2],
    staged: Vec<Option<Method>>,
    edges: early::Edges,
    // Each dispatcher has an independent set of validated continuations.
    // A parser method cannot borrow a printer transition at the same PC.
    pattern_edges: early::Edges,
    parser_edges: early::Edges,
    write_edges: early::Edges,
}
impl Delivery {
    pub(crate) fn allows(
        &self,
        id: usize,
        entry: usize,
        site: usize,
        cost: usize,
        writes: u64,
    ) -> bool {
        if self.bound.is_none() {
            return false;
        }
        if let Some(plan) = &self.activation {
            if plan.write().is_some_and(|w| w.keys().contains(&id)) || plan.equality() == Some(id) {
                return self.write_edges.allows(id, entry, site, cost, writes);
            }
            if plan
                .parsing()
                .is_some_and(|p| p.keys().any(|key| key == id))
            {
                return self.parser_edges.allows(id, entry, site, cost, writes);
            }
            if plan
                .pattern()
                .is_some_and(|p| p.keys().any(|key| key == id))
            {
                return self.pattern_edges.allows(id, entry, site, cost, writes);
            }
        }
        self.edges.allows(id, entry, site, cost, writes)
    }
    fn resolve(&self, loader: &SignedClassPath) -> Result<[Definition; 2]> {
        if !loader.external_definition(PLATFORM_LOG) || !loader.external_definition(WRITER) {
            return Err(Error::Framework);
        }
        self.singleton.validate(loader)?;
        Ok([
            self.imports[0].resolve(loader)?,
            self.imports[1].resolve(loader)?,
        ])
    }
}

impl Inherited {
    pub(in crate::dex::read::api::directory::bootstrap) fn bind_delivery(
        &mut self,
        loader: &SignedClassPath,
    ) -> Result<()> {
        let delivery = &mut self.delivery;
        if self.methods.len() != 3 || delivery.staged.len() != 5 || delivery.bound.is_some() {
            return Err(Bad);
        }
        if let Ok(definitions) = delivery.resolve(loader)
            && let Ok(targets) = delivery.configure.resolve(loader)
        {
            delivery.configure.bound = Some(targets);
            delivery.bound = Some(definitions);
            self.methods.append(&mut delivery.staged);
            if let Ok(chain) = loader.activate_format(targets[0]) {
                chain.append(&mut self.methods, &mut delivery.edges)?;
                chain.append_pattern(
                    &mut self.methods,
                    &mut delivery.pattern_edges,
                    &mut delivery.parser_edges,
                )?;
                chain.append_insert(&mut self.methods, &mut delivery.edges)?;
                chain.append_write(&mut self.methods, &mut delivery.write_edges)?;
                delivery.activation = Some(chain);
            }
        }
        Ok(())
    }
    pub(super) fn validate_delivery(&self, loader: &SignedClassPath) -> Result<()> {
        let d = &self.delivery;
        if let Some(chain) = &d.activation {
            chain.validate(loader, d.configure.bound.ok_or(Bad)?[0])?;
        }
        match d.bound {
            Some(pair)
                if d.staged.is_empty()
                    && self.methods.len()
                        == 8 + d.activation.as_ref().map_or(0, |plan| plan.keys().count())
                    && d.configure.bound == Some(d.configure.resolve(loader)?)
                    && d.resolve(loader)? == pair
                    && d.writer != d.queue
                    && d.ensure != d.getter
                    && d.initialize != d.ensure
                    && d.platform != d.initialize
                    && !d.units.contains(&0)
                    && self.methods[3..]
                        .iter()
                        .all(|body| body.as_ref().is_some_and(|m| !m.ops.is_empty())) =>
            {
                Ok(())
            }
            None if self.methods.len() == 3
                && d.staged.len() == 5
                && d.configure.bound.is_none() =>
            {
                Ok(())
            }
            _ => Err(Bad),
        }
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn verify_cross_references(&self, loader: &SignedClassPath) {
        for import in self
            .delivery
            .imports
            .iter()
            .chain(&self.delivery.configure.imports)
        {
            assert!(import.resolve(loader).is_ok());
            let (ty, id) = (import.source.owner, import.source.method);
            assert!(
                loader
                    .secondary_call(&import.owner, ty, id ^ 1, &import.name, &import.descriptor)
                    .is_err()
            );
            assert!(
                loader
                    .secondary_call(&import.owner, ty ^ 1, id, &import.name, &import.descriptor)
                    .is_err()
            );
            assert!(
                loader
                    .secondary_call(
                        self.logging_owner().unwrap(),
                        ty,
                        id,
                        &import.name,
                        &import.descriptor
                    )
                    .is_err()
            );
            assert!(
                loader
                    .secondary_call(&import.owner, ty, id, "run", &import.descriptor)
                    .is_err()
            );
            assert!(
                loader
                    .secondary_call(&import.owner, ty, id, &import.name, "()V")
                    .is_err()
            );
        }
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn formatter_sizes(&self) -> [(usize, usize); 60] {
        core::array::from_fn(|i| Self::generated(self.methods[18 + i].as_ref().unwrap()))
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn cache_constructor_sizes(&self) -> [(usize, usize); 2] {
        [16, 17].map(|i| Self::generated(self.methods[i].as_ref().unwrap()))
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn map_constructor_sizes(&self) -> [(usize, usize); 2] {
        [14, 15].map(|i| Self::generated(self.methods[i].as_ref().unwrap()))
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn accessor_sizes(&self) -> [(usize, usize); 3] {
        [11, 12, 13].map(|i| Self::generated(self.methods[i].as_ref().unwrap()))
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn map_size(&self) -> (usize, usize) {
        Self::generated(self.methods[10].as_ref().unwrap())
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn activation_sizes(&self) -> [(usize, usize); 2] {
        [8, 9].map(|i| Self::generated(self.methods[i].as_ref().unwrap()))
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn delivery_sizes(&self) -> [(usize, usize); 2] {
        [3, 4].map(|i| Self::generated(self.methods[i].as_ref().unwrap()))
    }
}

impl<'a, 'b> Cursor<'a, 'b> {
    fn delegated<'c>(
        &self,
        owner: &'a str,
        method: &DexMethod,
        form: Form,
        params: usize,
        outs: usize,
        blocked: &mut Vec<(usize, usize)>,
        bindings: &[Binding],
        work: &'c mut usize,
    ) -> Result<Cursor<'a, 'c>> {
        let d = &self.unit.d;
        let at = method.code_offset.ok_or(Bad)?;
        let regs = d.u16(at)?;
        let units = method.code_units;
        if !(1..=16).contains(&regs)
            || regs <= params
            || d.u16(at + 2)? != params
            || d.u16(at + 4)? != outs
            || d.word(at + 12)? != units
            || match form {
                Form::Initialize => {
                    d.u16(at + 6)? != 2
                        || !(1..=256).contains(&units)
                        || method.direct
                        || !matches!(method.access, 1 | 0x11)
                }
                _ => {
                    d.u16(at + 6)? != usize::from(form == Form::Guarded)
                        || !(1..=64).contains(&units)
                        || !method.direct
                        || method.access
                            != if form == Form::Constructor {
                                0x10001
                            } else {
                                9
                            }
                }
            }
        {
            return Err(Bad);
        }
        // A guarded form must have a single canonical catch-all. Its
        // extent and each boundary are checked again against the decoder.
        let end = at
            + 16
            + if form == Form::Guarded {
                units.next_multiple_of(2) * 2 + 11
            } else {
                units * 2
            };
        if blocked.iter().any(|&(lo, hi)| at < hi && lo < end)
            || bindings
                .iter()
                .any(|b| b.id == usize::from(method.id) || at < b.end && b.offset < end)
        {
            return Err(Bad);
        }
        blocked.push((at, end));
        let mut values = [None; 16];
        values[regs - params..regs].fill(Some(0));
        Ok(Cursor {
            index: self.index,
            unit: self.unit,
            symbols: Symbols::checked(d, work)?,
            fields: Table::read(d, 80, 8)?,
            callback: owner,
            code: d.at(at + 16, units * 2)?,
            this: Operand {
                reg: (regs - params) as u8,
                generation: 0,
            },
            regs: values,
            pc: 0,
            ops: Vec::new(),
            names: Bindings::default(),
            classes: BTreeMap::new(),
        })
    }
    fn end_delegate(
        self,
        method: &DexMethod,
        params: u8,
        edges: &mut early::Edges,
    ) -> Result<Method> {
        if self.pc != method.code_units {
            return Err(Bad);
        }
        edges.trace(usize::from(method.id), &self.ops, None)?;
        Ok(Method {
            registers: self.this.reg + params,
            params,
            pairs: 0,
            ops: self.ops,
            guard: None,
        })
    }
    fn private_reference(
        &mut self,
        logging: &logging::Logging,
        instance: Operand,
    ) -> Result<(Operand, u16, u16)> {
        let pair = self.take(0x54)?;
        let receiver = pair >> 4;
        let dst = pair & 15;
        self.check(receiver, instance)?;
        let field = self.word()?;
        let kind = *logging.private.get(&field).ok_or(Bad)?;
        self.ops.push(Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }));
        Ok((self.write(dst)?, field, kind))
    }
    fn import(&mut self, source: Target) -> Result<Import> {
        let owner = self.unit.class(usize::from(source.owner))?;
        let (name, proto) = self
            .symbols
            .signature(self.symbols.methods.at(usize::from(source.method))?)?;
        Ok(Import {
            source,
            owner: owner.into(),
            name,
            descriptor: proto.descriptor,
        })
    }
    fn end_void(&mut self) -> Result<()> {
        if self.word()? != 0x000e {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok(())
    }
    pub(super) fn delivery(
        &self,
        setup: &Setup,
        logging: &logging::Logging,
        blocked: &[(usize, usize)],
        bindings: &[Binding],
    ) -> Result<Delivery> {
        let mut work = SYMBOL_BYTES;
        let mut forbidden = blocked.to_vec();
        let log = &setup.log;
        let owner = self.unit.class(usize::from(log.owner))?;
        let class = self.classes.get(&log.owner).ok_or(Bad)?;
        let method = class
            .method(&logging.member, "(Ljava/lang/String;)V")
            .ok_or(Bad)?;
        let mut edges = early::Edges::default();
        let mut c = self.delegated(
            owner,
            method,
            Form::Static,
            1,
            2,
            &mut forbidden,
            bindings,
            &mut work,
        )?;
        let flag = c.read_known(0x63, setup.flag)?;
        let enabled = c.branch(0x39, flag)?;
        c.end_void()?;
        c.target(enabled)?;
        let ensure = c.invoke(0x71, Dispatch::Static, &[], "()V")?;
        if ensure.owner != log.owner {
            return Err(Bad);
        }
        let tag = c.text()?;
        let platform = c.platform(
            PLATFORM_LOG,
            "d",
            &[tag, c.this],
            "(Ljava/lang/String;Ljava/lang/String;)I",
        )?;
        let signature = alloc::format!("(){owner}");
        let getter = c.invoke(0x71, Dispatch::Static, &[], &signature)?;
        if getter.owner != log.owner {
            return Err(Bad);
        }
        let instance = c.result(0x0c)?;
        let (stream, writer, kind) = c.private_reference(logging, instance)?;
        if self.unit.class(usize::from(kind))? != WRITER {
            return Err(Bad);
        }
        let disabled = c.branch(0x38, stream)?;
        if c.invoke(0x71, Dispatch::Static, &[], &signature)? != getter {
            return Err(Bad);
        }
        let instance = c.result(0x0c)?;
        let (receiver, queue, ty) = c.private_reference(logging, instance)?;
        let (task, kind) = c.allocate()?;
        if kind == ty || writer == queue {
            return Err(Bad);
        }
        let build = c.invoke(
            0x70,
            Dispatch::ExternalTask(kind),
            &[task, c.this],
            "(Ljava/lang/String;)V",
        )?;
        let post = c.invoke(
            0x6e,
            Dispatch::ExternalPost(ty),
            &[receiver, task],
            "(Ljava/lang/Runnable;)Z",
        )?;
        let imports = [c.import(build)?, c.import(post)?];
        c.target(disabled)?;
        c.end_void()?;
        let emit = c.end_delegate(method, 1, &mut edges)?;
        let init = class
            .methods
            .iter()
            .find(|m| m.id == ensure.method)
            .ok_or(Bad)?;
        let mut c = self.delegated(
            owner,
            init,
            Form::Static,
            0,
            1,
            &mut forbidden,
            bindings,
            &mut work,
        )?;
        if c.invoke(0x71, Dispatch::Static, &[], &signature)? != getter {
            return Err(Bad);
        }
        let instance = c.result(0x0c)?;
        let initialize = c.invoke(0x6e, Dispatch::Virtual(log.owner), &[instance], "()V")?;
        c.end_void()?;
        let prepare = c.end_delegate(init, 0, &mut edges)?;
        let (singleton, fetch, construct) = self.singleton(
            setup,
            logging,
            getter,
            initialize,
            &mut forbidden,
            bindings,
            &mut work,
            &mut edges,
        )?;
        let (configure, write_log) = self.configure(
            setup,
            logging,
            initialize,
            writer,
            queue,
            &mut forbidden,
            bindings,
            &mut work,
            &mut edges,
        )?;
        Ok(Delivery {
            activation: None,
            configure,
            singleton,
            ensure: usize::from(ensure.method),
            getter: usize::from(getter.method),
            initialize: usize::from(initialize.method),
            platform: usize::from(platform.method),
            writer,
            queue,
            units: [method.code_units, init.code_units],
            bound: None,
            imports,
            staged: vec![
                Some(emit),
                Some(prepare),
                Some(fetch),
                Some(construct),
                Some(write_log),
            ],
            edges,
            pattern_edges: early::Edges::default(),
            parser_edges: early::Edges::default(),
            write_edges: early::Edges::default(),
        })
    }
}
