//! Complete instance initialization, including both typed catch handlers
//! and both output writers. Resolving an imported method never opens a file.
use super::*;

const LOCALE: &str = "Ljava/util/Locale;";
const OUTPUT: &str = "Ljava/io/OutputStream;";
const FILE_OUTPUT: &str = "Ljava/io/FileOutputStream;";

pub(crate) struct Link {
    pub flag: u16,
    pub locale: u16,
    pub pattern: u16,
    pub date_field: u16,
    pub file_pattern: u16,
    pub file_field: u16,
    pub clock: usize,
    pub format: usize,
    pub factory: usize,
    pub bound: Option<[Definition; 3]>,
    pub(super) imports: [Import; 3],
    names: Bindings,
    regions: [Region; 2],
}

impl Link {
    pub(super) fn resolve(&self, loader: &SignedClassPath) -> Result<[Definition; 3]> {
        if [SYSTEM, LOCALE, OUTPUT, FILE_OUTPUT]
            .iter()
            .any(|name| !loader.external_definition(name))
            || self
                .regions
                .iter()
                .any(|r| r.kind != Some(EXCEPTION) || r.limit <= r.first || r.handler < r.limit)
        {
            return Err(Bad);
        }
        for (&ty, owner) in &self.names.owners {
            loader.primary_class(owner, usize::from(ty))?;
        }
        let [factory, format, queue] = &self.imports;
        let targets = [
            factory.resolve(loader)?,
            format.resolve(loader)?,
            queue.resolve(loader)?,
        ];
        if (targets[0].0, targets[0].1) != (targets[1].0, targets[1].1)
            || targets[0].2 == targets[1].2
        {
            return Err(Bad);
        }
        Ok(targets)
    }
    pub(crate) fn label(&self, key: u16) -> Result<&str> {
        self.names.literals.get(&key).map(String::as_str).ok_or(Bad)
    }
}
impl Inherited {
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn configuration_size(&self) -> (usize, usize) {
        Self::generated(self.methods[7].as_ref().unwrap())
    }
}

impl Cursor<'_, '_> {
    fn put_private(
        &mut self,
        logging: &logging::Logging,
        source: Operand,
        expected: &str,
    ) -> Result<u16> {
        let pair = self.take(if expected == "Z" { 0x5c } else { 0x5b })?;
        let register = pair & 15;
        let actor = pair >> 4;
        self.check(register, source)?;
        self.check(actor, self.this)?;
        let field = self.word()?;
        let ty = *logging.private.get(&field).ok_or(Bad)?;
        if self.unit.class(usize::from(ty))? != expected {
            return Err(Bad);
        }
        self.ops.push(Op::Field {
            register,
            actor,
            field,
            store: true,
        });
        Ok(field)
    }
    fn get_private(&mut self, logging: &logging::Logging, expected: u16) -> Result<Operand> {
        let (value, field, _) = self.private_reference(logging, self.this)?;
        if field != expected {
            return Err(Bad);
        }
        Ok(value)
    }
    fn ready(&mut self, logging: &logging::Logging) -> Result<(Operand, u16)> {
        let pair = self.take(0x55)?;
        let dst = pair & 15;
        let receiver = pair >> 4;
        self.check(receiver, self.this)?;
        let field = self.word()?;
        let ty = *logging.private.get(&field).ok_or(Bad)?;
        if self.unit.class(usize::from(ty))? != "Z" {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }));
        Ok((self.write(dst)?, field))
    }
    fn formatter(
        &mut self,
        logging: &logging::Logging,
    ) -> Result<(Operand, u16, u16, u16, Target)> {
        let (locale, field) = self.read(0x62)?;
        self.imported_field(field, LOCALE, "US", LOCALE)?;
        let pattern = self.text()?;
        let Some(Op::Label(_, key)) = self.ops.last().copied() else {
            return Err(Bad);
        };
        let method = File(self.code).u16(self.pc * 2 + 2)?;
        let ty = self.unit.d.u16(self.symbols.methods.at(method)?)?;
        let owner = self.unit.class(ty)?;
        let factory = self.invoke(
            0x71,
            Dispatch::ExternalFactory(ty as u16),
            &[pattern, locale],
            &alloc::format!("(Ljava/lang/String;Ljava/util/Locale;){owner}"),
        )?;
        let value = self.result(0x0c)?;
        let member = self.put_private(logging, value, owner)?;
        Ok((value, field, key, member, factory))
    }
    fn append_string(&mut self, builder: Operand, value: Operand) -> Result<()> {
        self.platform(
            BUILDER,
            "append",
            &[builder, value],
            "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
        )?;
        Ok(())
    }
    fn build_text(&mut self, values: &[Operand], suffix: bool) -> Result<Operand> {
        let builder = self.new_platform(BUILDER)?;
        self.platform(BUILDER, "<init>", &[builder], "()V")?;
        for value in values {
            self.append_string(builder, *value)?;
        }
        if suffix {
            let literal = self.text()?;
            self.append_string(builder, literal)?;
        }
        self.platform(BUILDER, "toString", &[builder], "()Ljava/lang/String;")?;
        self.result(0x0c)
    }
    fn log_file(&mut self, logging: &logging::Logging, dir: Operand, date: Operand) -> Result<u16> {
        let file = self.new_platform(FILE)?;
        let name = self.build_text(&[date], true)?;
        self.platform(
            FILE,
            "<init>",
            &[file, dir, name],
            "(Ljava/io/File;Ljava/lang/String;)V",
        )?;
        self.put_private(logging, file, FILE)
    }
    fn log_writer(
        &mut self,
        logging: &logging::Logging,
        member: u16,
        values: &[Operand],
    ) -> Result<u16> {
        let file = self.new_platform(FILE_OUTPUT)?;
        let input = self.get_private(logging, member)?;
        self.platform(FILE_OUTPUT, "<init>", &[file, input], "(Ljava/io/File;)V")?;
        let output = self.new_platform(WRITER)?;
        self.platform(
            WRITER,
            "<init>",
            &[output, file],
            "(Ljava/io/OutputStream;)V",
        )?;
        let stream = self.put_private(logging, output, WRITER)?;
        let line = self.build_text(values, false)?;
        self.platform(WRITER, "write", &[output, line], "(Ljava/lang/String;)V")?;
        let writer = self.get_private(logging, stream)?;
        self.platform(WRITER, "flush", &[writer], "()V")?;
        Ok(stream)
    }
    fn recover(&mut self) -> Result<(Point, Point)> {
        let limit = self.mark();
        let success = self.jump()?;
        let handler = self.mark();
        let error = self.catch()?;
        self.platform(EXCEPTION, "printStackTrace", &[error], "()V")?;
        self.target(success)?;
        Ok((limit, handler))
    }
    pub(super) fn configure(
        &self,
        setup: &Setup,
        logging: &logging::Logging,
        initialize: Target,
        writer: u16,
        queue: u16,
        blocked: &mut Vec<(usize, usize)>,
        bindings: &[Binding],
        work: &mut usize,
        edges: &mut early::Edges,
    ) -> Result<(Link, Method)> {
        let owner = self.unit.class(usize::from(setup.log.owner))?;
        let class = self.classes.get(&setup.log.owner).ok_or(Bad)?;
        let method = class
            .methods
            .iter()
            .find(|m| m.id == initialize.method)
            .ok_or(Bad)?;
        let at = method.code_offset.ok_or(Bad)?;
        let mut c = self.delegated(
            owner,
            method,
            Form::Initialize,
            1,
            3,
            blocked,
            bindings,
            work,
        )?;
        let ending = c.text()?;
        let heading = c.text()?;
        let (ready, flag) = c.ready(logging)?;
        let unset = c.branch(0x38, ready)?;
        c.end_void()?;
        c.target(unset)?;
        let (_, locale, pattern, precise, factory) = c.formatter(logging)?;
        let (formatter, second, file_pattern, short, other) = c.formatter(logging)?;
        if factory != other || locale != second || precise == short {
            return Err(Bad);
        }
        let clock = c.platform(SYSTEM, "currentTimeMillis", &[], "()J")?;
        let dst = c.take(0x0b)?;
        c.ops.push(Op::WideResult(dst));
        let low = c.write(dst)?;
        let high = c.pair(low)?;
        let format = c.invoke(
            0x6e,
            Dispatch::ExternalFormat(factory.owner),
            &[formatter, low, high],
            "(J)Ljava/lang/String;",
        )?;
        let date = c.result(0x0c)?;

        let files = c.mark();
        c.invoke(0x71, Dispatch::Static, &[], "()Ljava/io/File;")?;
        let dir = c.result(0x0c)?;
        let exists = c.branch(0x39, dir)?;
        c.end_void()?;
        c.target(exists)?;
        let first = c.log_file(logging, dir, date)?;
        let second = c.log_file(logging, dir, date)?;
        if first == second {
            return Err(Bad);
        }
        let (end_files, files_handler) = c.recover()?;

        let writers = c.mark();
        let (task, ty) = c.allocate()?;
        let label = c.text()?;
        let build = c.invoke(
            0x70,
            Dispatch::ExternalTask(ty),
            &[task, label],
            "(Ljava/lang/String;)V",
        )?;
        if c.put_private(logging, task, self.unit.class(usize::from(ty))?)? != queue {
            return Err(Bad);
        }
        let file = c.get_private(logging, first)?;
        c.platform(FILE, "createNewFile", &[file], "()Z")?;
        let line = [heading, date, ending];
        if c.log_writer(logging, first, &line)? != writer
            || c.log_writer(logging, second, &line)? == writer
        {
            return Err(Bad);
        }
        let (end_writers, writers_handler) = c.recover()?;
        let literal = c.take(0x12)?;
        if literal >> 4 != 1 {
            return Err(Bad);
        }
        c.ops.push(Op::Const(literal & 15, 1));
        let value = c.write(literal & 15)?;
        if c.put_private(logging, value, "Z")? != flag {
            return Err(Bad);
        }
        c.end_void()?;
        if c.pc != method.code_units {
            return Err(Bad);
        }
        let (end, regions) = c.regions(
            at + 16 + 2 * c.pc,
            [
                (files, end_files, files_handler),
                (writers, end_writers, writers_handler),
            ],
            [Some(EXCEPTION); 2],
        )?;
        // The two encoded handlers extend the last code range.
        let (current, prior) = blocked.split_last_mut().ok_or(Bad)?;
        if current.0 != at
            || prior.iter().any(|&(lo, hi)| at < hi && lo < end)
            || bindings.iter().any(|b| at < b.end && b.offset < end)
            || class.methods.iter().any(|m| {
                m.id != method.id
                    && m.code_offset
                        .is_some_and(|p| p < end && at < p + 16 + 2 * m.code_units)
            })
        {
            return Err(Bad);
        }
        current.1 = end;
        let imports = [c.import(factory)?, c.import(format)?, c.import(build)?];
        edges.trace_handlers(usize::from(method.id), &c.ops, &regions.map(|r| r.handler))?;
        let code = Method {
            registers: c.this.reg + 1,
            params: 1,
            pairs: 0,
            ops: c.ops,
            guard: None,
        };
        Ok((
            Link {
                flag,
                locale,
                pattern,
                date_field: precise,
                file_pattern,
                file_field: short,
                clock: usize::from(clock.method),
                format: usize::from(format.method),
                factory: usize::from(factory.method),
                bound: None,
                imports,
                names: c.names,
                regions,
            },
            code,
        ))
    }
}
