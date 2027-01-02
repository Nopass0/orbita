//! Verify the whole method, including the optional logging branches,
//! version-name fallback and checked exception path after native setup.
use super::*;
use Dispatch::*;
type RegionSites = (Point, Point, Point);

impl Cursor<'_, '_> {
    fn context(&mut self) -> Result<(Operand, u16)> {
        let target = self.invoke(
            0x6e,
            Inherited("getApplicationContext"),
            &[self.this],
            "()Landroid/content/Context;",
        )?;
        Ok((self.result(0x0c)?, target.method))
    }
    fn clock(&mut self) -> Result<(Operand, Operand)> {
        self.platform(CLOCK, "elapsedRealtime", &[], "()J")?;
        let dst = self.take(0x0b)?;
        self.ops.push(Op::WideResult(dst));
        let low = self.write(dst)?;
        Ok((low, self.pair(low)?))
    }
    fn package(&mut self, context: u16, zero: Operand) -> Result<Operand> {
        let first = self.read_known(0x62, context)?;
        self.platform(
            CONTEXT,
            "getPackageManager",
            &[first],
            "()Landroid/content/pm/PackageManager;",
        )?;
        let manager = self.result(0x0c)?;
        let second = self.read_known(0x62, context)?;
        self.platform(CONTEXT, "getPackageName", &[second], "()Ljava/lang/String;")?;
        let name = self.result(0x0c)?;
        self.platform(
            MANAGER,
            "getPackageInfo",
            &[manager, name, zero],
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
        )?;
        self.result(0x0c)
    }
    fn append(&mut self, builder: Operand, text: Operand) -> Result<()> {
        self.platform(
            BUILDER,
            "append",
            &[builder, text],
            "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
        )?;
        Ok(())
    }
    fn builder(&mut self) -> Result<Operand> {
        let builder = self.new_platform(BUILDER)?;
        self.platform(BUILDER, "<init>", &[builder], "()V")?;
        let text = self.text()?;
        self.append(builder, text)?;
        Ok(builder)
    }
    fn finish_text(&mut self, builder: Operand) -> Result<Operand> {
        self.platform(BUILDER, "toString", &[builder], "()Ljava/lang/String;")?;
        self.result(0x0c)
    }
    fn log(&mut self, builder: Operand) -> Result<Target> {
        let text = self.finish_text(builder)?;
        self.invoke(0x71, Static, &[text], "(Ljava/lang/String;)V")
    }
    fn exception(&mut self) -> Result<Target> {
        let error = self.catch()?;
        self.invoke(0x71, Static, &[error], "(Ljava/lang/Throwable;)V")
    }
    fn task(&mut self) -> Result<()> {
        let (object, field) = self.read(0x62)?;
        let row = self.fields.at(usize::from(field))?;
        let kind = self.unit.d.u16(row)?;
        let task = self.unit.class(kind)?;
        self.field(field, task, task, 0x1019)?;
        let class = self.class(kind as u16)?;
        if class.access != 0x1011
            || !class.interfaces.iter().any(|i| i == RUNNABLE)
            || class.parent.as_deref() != Some("Ljava/lang/Object;")
        {
            return Err(Bad);
        }
        self.invoke(0x71, Static, &[object], "(Ljava/lang/Runnable;)V")?;
        let first = self.invoke(0x71, Static, &[], "()V")?;
        let second = self.invoke(0x71, Static, &[], "()V")?;
        if first == second {
            return Err(Bad);
        }
        Ok(())
    }
    fn configuration(&mut self, version: Operand) -> Result<()> {
        let id = self.unit.d.u16(
            self.symbols
                .methods
                .at(File(self.code).u16(self.pc * 2 + 2)?)?
                + 2,
        )?;
        let desc = self
            .symbols
            .ty(self.unit.d.word(self.symbols.protos.at(id)? + 4)?)?;
        if !valid_class(&desc) {
            return Err(Bad);
        }
        let prototype = format!("(){desc}");
        let singleton = self.invoke(0x71, Static, &[], &prototype)?;
        let service = self.result(0x0c)?;
        let builder = self.builder()?;
        self.append(builder, version)?;
        let text = self.finish_text(builder)?;
        let owner = self
            .unit
            .types
            .iter()
            .position(|&slot| self.unit.strings[slot] == desc)
            .ok_or(Bad)?;
        let kind = Interface(u16::try_from(owner).map_err(|_| Bad)?);
        self.invoke(0x72, kind, &[service, text], "(Ljava/lang/String;)V")?;
        if self.invoke(0x71, Static, &[], &prototype)? != singleton {
            return Err(Bad);
        }
        let service = self.result(0x0c)?;
        let file = self.new_platform(FILE)?;
        self.invoke(
            0x6e,
            Inherited("getCacheDir"),
            &[self.this],
            "()Ljava/io/File;",
        )?;
        let parent = self.result(0x0c)?;
        let child = self.text()?;
        self.platform(
            FILE,
            "<init>",
            &[file, parent, child],
            "(Ljava/io/File;Ljava/lang/String;)V",
        )?;
        self.invoke(0x72, kind, &[service, file], "(Ljava/io/File;)V")?;
        if self.word()? != 0xe {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok(())
    }
    fn failure(&mut self, loader: Target) -> Result<()> {
        self.catch()?;
        let failure = self.new_platform(FAILURE)?;
        let builder = self.builder()?;
        let (abi, field) = self.read(0x62)?;
        self.imported_field(field, BUILD, "CPU_ABI", STRING)?;
        self.append(builder, abi)?;
        let text = self.text()?;
        self.append(builder, text)?;
        let path = self.invoke(0x71, Static, &[], "()Ljava/lang/String;")?;
        if path.owner != loader.owner {
            return Err(Bad);
        }
        let path = self.result(0x0c)?;
        self.append(builder, path)?;
        let message = self.finish_text(builder)?;
        self.platform(
            FAILURE,
            "<init>",
            &[failure, message],
            "(Ljava/lang/String;)V",
        )?;
        let at = self.pc;
        let src = self.take(0x27)?;
        self.check(src, failure)?;
        self.ops.push(Op::Startup(StartupOp::Throw(src, at as u16)));
        Ok(())
    }

    pub(super) fn callback(&mut self) -> Result<([RegionSites; 4], Target, Target, Setup)> {
        let receiver = self.store(self.this, 0x69, self.callback, 9)?;
        let first = self.mark();
        let (read, getter) = self.context()?;
        let context = self.store(read, 0x69, CONTEXT, 0x49)?;
        let limit = self.mark();
        let ok = self.jump()?;
        let problem = self.mark();
        self.catch()?;
        self.target(ok)?;
        let parent = self
            .platform(APPLICATION, "onCreate", &[self.this], "()V")?
            .method;
        let owner = (first, limit, problem);
        let access = self.mark();
        let (enabled, flag) = self.read(0x63)?;
        let declaring = self.unit.d.u16(self.fields.at(usize::from(flag))?)?;
        self.field(flag, self.unit.class(declaring)?, "Z", 9)?;
        let init = self
            .class(declaring as u16)?
            .method("<clinit>", "()V")
            .ok_or(Bad)?;
        if init.access != 0x10008
            || !init.direct
            || init.code_offset.is_none()
            || init.code_units == 0
        {
            return Err(Bad);
        }
        let initializer = init.id;
        let zero = self.zero()?;
        let skip = self.branch(0x38, enabled)?;
        let intro = self.mark();
        let builder = self.builder()?;
        let first_clock = self.mark();
        let (clock, high) = self.clock()?;
        let start = self.store(clock, 0x68, "J", 9)?;
        let append_time = self.platform(
            BUILDER,
            "append",
            &[builder, clock, high],
            "(J)Ljava/lang/StringBuilder;",
        )?;
        let logger = self.log(builder)?;
        let init = self
            .class(logger.owner)?
            .method("<clinit>", "()V")
            .ok_or(Bad)?;
        if !init.direct
            || init.access != 0x10008
            || init.code_offset.is_none()
            || init.code_units == 0
        {
            return Err(Bad);
        }
        let log_initializer = init.id;
        // Keep the exact allocate, constructor, label, append and clock
        // imports checked above. The platform overloads are not interchangeable.
        let [
            Op::Startup(StartupOp::Allocate { kind, .. }),
            Op::Invoke {
                target: Call::Local(ctor),
                ..
            },
            Op::Label(_, literal),
            Op::Invoke {
                target: Call::Local(append),
                ..
            },
            Op::Invoke {
                target: Call::Local(timer),
                ..
            },
            Op::WideResult(_),
            Op::Startup(StartupOp::Store { opcode: 0x68, .. }),
            Op::Invoke { argc: 3, .. },
            Op::Invoke {
                target: Call::Local(finish),
                argc: 1,
                ..
            },
            Op::Result(_),
            Op::Invoke { argc: 1, .. },
        ] = self.ops.get(intro.op..).ok_or(Bad)?
        else {
            return Err(Bad);
        };
        let setup = Setup {
            log: InitialLog {
                start,
                append_time: usize::from(append_time.method),
                finish: *finish,
                owner: logger.owner,
                level: usize::from(logger.method),
                initializer: log_initializer,
                call_site: self.ops.len().checked_sub(1).ok_or(Bad)?,
                call_unit: self.pc.checked_sub(3).ok_or(Bad)?,
                builder: *kind,
                constructor: *ctor,
                literal: *literal,
                append: *append,
                clock: *timer,
                site: first_clock.op,
                unit: first_clock.pc,
            },
            receiver,
            context,
            getter,
            parent,
            flag,
            owner: declaring as u16,
            initializer,
            site: access.op,
            unit: access.pc,
        };

        let first = self.mark();
        let builder = self.builder()?;
        let info = self.package(context, zero)?;
        let version = self.member(0x52, info, "versionCode", "I")?;
        self.platform(
            BUILDER,
            "append",
            &[builder, version],
            "(I)Ljava/lang/StringBuilder;",
        )?;
        if self.log(builder)? != logger {
            return Err(Bad);
        }
        let limit = self.mark();
        let ok = self.jump()?;
        let problem = self.mark();
        let error = self.exception()?;
        if error.owner != logger.owner {
            return Err(Bad);
        }
        self.target(skip)?;
        self.target(ok)?;
        let version_code = (first, limit, problem);
        let current = self.read_known(0x62, context)?;
        let attached = self.branch(0x39, current)?;
        let (fallback, second) = self.context()?;
        if second != getter {
            return Err(Bad);
        }
        if self.store(fallback, 0x69, CONTEXT, 0x49)? != context {
            return Err(Bad);
        }
        self.target(attached)?;
        let current = self.read_known(0x62, context)?;
        let loader = self.invoke(0x71, Static, &[current], "(Landroid/content/Context;)V")?;
        let native_call = self.mark();
        let native = self.invoke(0x71, Native, &[zero], "(Z)V")?;
        let after_native = self.mark();
        if self.word()? != 0 {
            return Err(Bad);
        }
        self.ops.push(Op::Nop);
        let (detector, ty) = self.allocate()?;
        self.invoke(
            0x70,
            Construct(ty),
            &[detector, self.this, self.this],
            &format!("({}Landroid/app/Application;)V", self.callback),
        )?;
        let enabled = self.read_known(0x63, flag)?;
        let skip = self.branch(0x38, enabled)?;
        let builder = self.builder()?;
        let (now, now_high) = self.clock()?;
        let then = self.read_known(0x61, start)?;
        let then_high = self.pair(then)?;
        let pair = self.take(0xbc)?;
        self.check(pair & 15, now)?;
        self.check(now.reg + 1, now_high)?;
        self.check(pair >> 4, then)?;
        self.check(then.reg + 1, then_high)?;
        self.ops.push(Op::Long(
            Long::Math(1, now.reg, now.reg, then.reg).checked(self.this.reg + 1)?,
        ));
        let low = self.write(now.reg)?;
        let high = self.pair(low)?;
        self.platform(
            BUILDER,
            "append",
            &[builder, low, high],
            "(J)Ljava/lang/StringBuilder;",
        )?;
        if self.log(builder)? != logger {
            return Err(Bad);
        }
        self.target(skip)?;
        let handler = self.new_platform(HANDLER)?;
        let current = self.read_known(0x62, context)?;
        self.platform(
            CONTEXT,
            "getMainLooper",
            &[current],
            "()Landroid/os/Looper;",
        )?;
        let main = self.result(0x0c)?;
        self.platform(
            HANDLER,
            "<init>",
            &[handler, main],
            "(Landroid/os/Looper;)V",
        )?;
        self.store(handler, 0x69, HANDLER, 0x49)?;
        self.task()?;
        let fallback = self.text()?;
        let first = self.mark();
        let info = self.package(context, zero)?;
        let version = self.member(0x54, info, "versionName", STRING)?;
        let limit = self.mark();
        self.check(fallback.reg, fallback)?;
        let copy = self.take(7)?;
        if copy & 15 != fallback.reg {
            return Err(Bad);
        }
        self.check(copy >> 4, version)?;
        self.ops.push(Op::Move(fallback.reg, version.reg));
        let merged = self.write(fallback.reg)?;
        let ok = self.jump()?;
        let problem = self.mark();
        if self.exception()? != error {
            return Err(Bad);
        }
        self.target(ok)?;
        let version_name = (first, limit, problem);
        self.configuration(merged)?;
        let failed = self.mark();
        self.failure(loader)?;
        Ok((
            [
                owner,
                version_code,
                (native_call, after_native, failed),
                version_name,
            ],
            loader,
            native,
            setup,
        ))
    }
}
