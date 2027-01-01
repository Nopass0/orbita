//! Initialize a configuration using the signed base constructor, checker
//! class initializer and the concrete declaration of an inherited setter.
use super::*;

const MESSAGE: Value = Value::Object(usize::MAX - 730);

#[derive(Default)]
pub(super) struct Outcome {
    checker: Option<Value>,
    paint: Option<Value>,
    message: Option<String>,
    guarded: Option<Value>,
    pub(super) reference: Option<Value>,
    strategy: Option<Value>,
    pub(super) built: Option<Value>,
    pub(super) requested: Option<u16>,
}

impl Deferred {
    pub(in super::super) fn configured(
        &self,
        current: usize,
        id: u16,
        context: u16,
    ) -> Result<u16> {
        let owner = self.config.ok_or(Bad)?;
        let loader = self.loader.ok_or(Bad)?;
        if self.index != Some(current)
            || self.returned != Some(loader)
            || self.heap.value(loader, context)? != Value::Application
            || self.glyph.guarded != Some(loader)
            || self.glyph.reference != Some(owner)
            || self.glyph.built != Some(owner)
            || self.glyph.requested != Some(id)
        {
            return Err(Bad);
        }
        Ok(id)
    }
}

impl Event<'_> {
    pub(in super::super) fn glyph_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let current = r.probe.current(r.bundle.selected.ok_or(Bad)?);
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let g = b.setup.as_ref().ok_or(Bad)?;
        let d = &mut r.probe.deferred;
        let config = d.config.ok_or(Bad)?;
        let loader = d.loader.ok_or(Bad)?;
        let h = &mut d.heap;
        let result = &mut d.glyph;
        if d.index != Some(current)
            || d.super_call != Some(b.parent)
            || d.returned != Some(loader)
            || result.built.is_some()
        {
            return Err(Bad);
        }
        let n = slot.checked_sub(g.slot).ok_or(Bad)?;
        match (n, op) {
            (
                0 | 2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(link.object_init) => {
                let (method, ty, actor) = if n == 0 {
                    (b.parent, b.config, config)
                } else {
                    (g.check_init, g.checker, result.checker.ok_or(Bad)?)
                };
                if frame.get(args[0])? != actor || h.current(method)? != Some(actor) {
                    return Err(Bad);
                }
                h.platform(ty, "Ljava/lang/Object;", &[actor])?;
            }
            (
                0,
                Op::Field {
                    store: true,
                    actor,
                    field,
                    register,
                },
            ) if frame.get(actor)? == config => {
                let value = frame.get(register)?;
                if !((field == g.color && matches!(value, Value::Int(_)))
                    || (field == g.strategy && value == Value::Int(0))
                    || (field == g.checker_field && result.checker == Some(value))
                    || (field == g.loader_field
                        && result.guarded == Some(value)
                        && value == loader))
                {
                    return Err(Bad);
                }
                h.put(config, field, value)?;
            }
            (0, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == g.checker && result.checker.is_none() =>
            {
                h.enter(g.clinit, None)?;
                self.provider_frame(state, start, link.slot + g.slot + 1, &[])?;
                let d = &mut state.discovery.as_mut().ok_or(Bad)?.probe.deferred;
                d.heap.empty_local(g.clinit, g.local_field)?;
                let value = d.heap.allocate(kind)?;
                d.glyph.checker = Some(value);
                frame.put(dst, value);
            }
            (1, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == g.local && h.current(g.clinit)?.is_none() =>
            {
                frame.put(dst, h.allocate(kind)?);
            }
            (
                1,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(g.local_init) => {
                h.platform(g.local, "Ljava/lang/ThreadLocal;", &[frame.get(args[0])?])?;
            }
            (
                1,
                Op::Startup(StartupOp::Store {
                    src,
                    field,
                    opcode: 0x69,
                }),
            ) if field == g.local_field => {
                h.publish(field, frame.get(src)?)?;
            }
            (1, Op::Return(None)) => {
                h.finish(g.clinit)?;
                h.empty_local(g.clinit, g.local_field)?;
                return Ok(true);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(g.check_init) && result.checker == Some(frame.get(args[0])?) => {
                let actor = result.checker.ok_or(Bad)?;
                h.enter(g.check_init, Some(actor))?;
                self.provider_frame(state, start, link.slot + g.slot + 2, &[actor])?;
            }
            (2, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == g.paint && result.paint.is_none() =>
            {
                let value = h.allocate(kind)?;
                result.paint = Some(value);
                frame.put(dst, value);
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(g.paint_init) && result.paint == Some(frame.get(args[0])?) => {
                h.platform(g.paint, "Landroid/text/TextPaint;", &[frame.get(args[0])?])?;
            }
            (
                2,
                Op::Field {
                    store: true,
                    actor,
                    field,
                    register,
                },
            ) if field == g.paint_field
                && result.checker == Some(frame.get(actor)?)
                && result.paint == Some(frame.get(register)?) =>
            {
                h.put(frame.get(actor)?, field, frame.get(register)?)?;
            }
            (
                2,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(g.set_size)
                && result.paint == Some(frame.get(args[0])?)
                && frame.get(args[1])? == Value::Int(g.size_bits as i32) =>
            {
                h.set_paint_size(frame.get(args[0])?, frame.get(args[1])?)?;
            }
            (2, Op::Return(None)) => {
                let object = h.value(result.checker.ok_or(Bad)?, g.paint_field)?;
                if result.paint != Some(object) || h.paint_size(object)? != g.size_bits {
                    return Err(Bad);
                }
                h.finish(g.check_init)?;
                return Ok(true);
            }
            (0, Op::Label(dst, 0)) if result.message.is_none() => {
                result.message = Some(g.message.clone());
                frame.put(dst, MESSAGE);
            }
            (
                0,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(g.guard)
                && frame.get(args[0])? == loader
                && frame.get(args[1])? == MESSAGE
                && result.message.as_ref() == Some(&g.message) =>
            {
                self.provider_frame(state, start, link.slot + g.slot + 3, &[loader, MESSAGE])?;
            }
            (3, Op::Return(Some(src))) if result.guarded.is_none() && frame.get(src)? == loader => {
                result.guarded = Some(loader);
                return Ok(true);
            }
            (0, Op::Return(None)) => {
                if h.value(config, g.loader_field)? != loader
                    || h.value(config, g.strategy)? != Value::Int(0)
                    || Some(h.value(config, g.checker_field)?) != result.checker
                {
                    return Err(Bad);
                }
                h.finish(b.parent)?;
                return Ok(true);
            }
            (
                4,
                Op::Field {
                    store: true,
                    actor,
                    register,
                    field,
                },
            ) if frame.get(actor)? == config
                && field == g.strategy
                && frame.get(register)? == Value::Int(1)
                && h.current(b.constructor)? == Some(config)
                && result.strategy.is_none() =>
            {
                let mode = frame.get(register)?;
                h.replace(config, field, Value::Int(0), mode)?;
                result.strategy = Some(mode);
            }
            (4, Op::Return(Some(src)))
                if result.strategy == Some(h.value(config, g.strategy)?)
                    && result.reference.is_none()
                    && frame.get(src)? == config =>
            {
                result.reference = Some(config);
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_glyph(
        &self,
        link: &Discovery,
        current: usize,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let b = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .and_then(|b| b.initialize.as_ref())
            .and_then(|i| i.bridges.as_ref())
            .and_then(|v| v.get(current))
            .and_then(|v| v.deferred.as_ref())
            .ok_or(Bad)?;
        let g = b.setup.as_ref().ok_or(Bad)?;
        let d = &self.probe.deferred;
        d.configured(current, g.initialize, b.context)?;
        let h = &d.heap;
        let config = d.config.ok_or(Bad)?;
        let checker = h.value(config, g.checker_field)?;
        let paint = h.value(checker, g.paint_field)?;
        let bits = h.paint_size(paint)?;
        let Value::Int(mode) = h.value(config, g.strategy)? else {
            return Err(Bad);
        };
        h.empty_local(g.clinit, g.local_field)?;
        let calls = self.calls.get(g.slot..g.slot + 5).ok_or(Bad)?;
        let steps = self.steps.get(g.slot..g.slot + 5).ok_or(Bad)?;
        if calls.contains(&0)
            || steps.contains(&0)
            || Some(checker) != d.glyph.checker
            || Some(paint) != d.glyph.paint
            || bits != g.size_bits
            || Some(h.value(config, g.loader_field)?) != d.loader
            || Some(Value::Int(mode)) != d.glyph.strategy
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider configuration_base={}/{} calls={} steps={} checker={} field={} loader_field={}",link.file,b.parent,calls[0],steps[0],g.checker,g.checker_field,g.loader_field).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider glyph_clinit={}/{} calls={} steps={} thread_local={} constructor={} calls={} steps={} paint={} size_bits={:#010x}",
            link.file,g.clinit,calls[1],steps[1],g.local_field,g.check_init,calls[2],steps[2],g.paint_field,bits).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider require={}/{} calls={} steps={} reference={} setter={} calls={} steps={} strategy={} value={}",
            link.file,g.guard,calls[3],steps[3],g.setter_ref,g.setter,calls[4],steps[4],g.strategy,mode).map_err(|_|Bad)?;
        if b.factory.is_some() {
            return self.report_factory(link, current, out);
        }
        writeln!(
            out,
            "APK prologue provider waiting={}/{} {}->{}{}",
            link.file,
            g.initialize,
            g.owner.escape_default(),
            g.name.escape_default(),
            g.signature.escape_default()
        )
        .map_err(|_| Bad)
    }
}
