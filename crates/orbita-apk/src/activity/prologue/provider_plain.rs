//! Consecutive simple ContentProvider constructors and inherited attachInfo
//! calls. The same signed process and its live Context remain authoritative.
use super::*;

struct Binding {
    uid: u32,
    authority: String,
    exported: bool,
    grants: bool,
}

#[derive(Default)]
pub(super) struct Instance {
    // The base constructor creates only a detached object. Neither
    // permission is exercised by these lifecycle-only bindings.
    detached: bool,
    constructed: bool,
    context: Option<Binding>,
    result: Option<bool>,
    calls: [usize; 2],
    steps: [usize; 2],
}

impl Instance {
    pub(super) fn receiver(index: usize) -> Result<Value> {
        // Handles for this bounded suffix occupy the opposite end of the
        // namespace from the parser, private arrays and account objects.
        (index < 14)
            .then_some(Value::Object(usize::MAX - index))
            .ok_or(Bad)
    }
    pub(super) fn completed(&self) -> bool {
        self.result.is_some()
    }
    pub(super) fn calls(&self) -> usize {
        self.calls.iter().sum()
    }
    pub(super) fn base(&mut self, receiver: Value, expected: Value) -> Result<()> {
        if receiver != expected || self.detached || self.constructed || self.context.is_some() {
            return Err(Bad);
        }
        self.detached = true;
        Ok(())
    }
    pub(super) fn finish(&mut self) -> Result<()> {
        if !self.detached || self.constructed || self.context.is_some() {
            return Err(Bad);
        }
        self.constructed = true;
        Ok(())
    }
    pub(super) fn bind(
        &mut self,
        uid: u32,
        authority: &str,
        exported: bool,
        grants: bool,
    ) -> Result<()> {
        if !self.detached || !self.constructed || self.context.is_some() || authority.is_empty() {
            return Err(Bad);
        }
        self.context = Some(Binding {
            uid,
            authority: authority.into(),
            exported,
            grants,
        });
        self.detached = false;
        Ok(())
    }
    pub(super) fn private_authority(&self, uid: u32) -> Result<&str> {
        let context = self.context.as_ref().ok_or(Bad)?;
        if !self.constructed
            || self.detached
            || context.uid != uid
            || context.exported
            || context.grants
        {
            return Err(Bad);
        }
        Ok(&context.authority)
    }
    pub(super) fn result(&self) -> Result<bool> {
        self.result.ok_or(Bad)
    }
    pub(super) fn created(&mut self, value: Value) -> Result<()> {
        if !self.constructed || self.detached || self.context.is_none() || self.result.is_some() {
            return Err(Bad);
        }
        self.result = Some(match value {
            Value::Int(0) => false,
            Value::Int(1) => true,
            _ => return Err(Bad),
        });
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn plain_providers(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
    ) -> Result<()> {
        if !state.plain.is_empty() || state.completed() != 2 {
            return Err(Bad);
        }
        for (n, _) in start.plain.iter().enumerate() {
            let ordinal = n + 2;
            if state.completed() != ordinal {
                return Err(Bad);
            }
            let receiver = Instance::receiver(n)?;
            let slot = state.calls.len() + n * 2;
            state.plain.push(Instance::default());
            self.provider_frame(state, start, slot, &[receiver])?;
            // No override was declared. Attach the exact authority only
            // after constructor return and before virtual onCreate.
            let context = self.checked_context()?;
            let (_, authority, exported, grants) = context
                .loader
                .providers
                .as_ref()
                .and_then(|p| p.plain_details(ordinal))
                .ok_or(Bad)?;
            let first = state.attachment.as_ref().ok_or(Bad)?;
            if first.uid != context.source.uid || first.authority == authority {
                return Err(Bad);
            }
            state.plain[n].bind(context.source.uid, authority, exported, grants)?;
            self.provider_frame(state, start, slot + 1, &[receiver])?;
            if !state.plain[n].completed() {
                return Err(Bad);
            }
        }
        Ok(())
    }
}

impl State {
    pub(super) fn plain_service(
        &mut self,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &Frame,
        cost: usize,
    ) -> Result<bool> {
        let index = slot.checked_sub(self.calls.len()).ok_or(Bad)?;
        let (n, phase) = (index / 2, index % 2);
        if n >= start.plain.len() || n + 1 != self.plain.len() || frame.result.is_some() {
            return Err(Bad);
        }
        let row = self.plain.get_mut(n).ok_or(Bad)?;
        let done = match (phase, op) {
            (
                0,
                Op::Invoke {
                    target: Call::ProviderInit,
                    argc: 1,
                    args,
                },
            ) if row.calls[0] == 0 => {
                row.base(frame.get(args[0])?, Instance::receiver(n)?)?;
                false
            }
            (0, Op::Return(None)) if row.calls[0] == 1 => {
                row.finish()?;
                true
            }
            (1, Op::Return(Some(src))) if row.calls == [2, 0] => {
                row.created(frame.get(src)?)?;
                true
            }
            _ => return Err(Error::Framework),
        };
        row.calls[phase] += 1;
        row.steps[phase] += cost;
        Ok(done)
    }
    pub(super) fn report_plain(
        &self,
        start: &ProviderStart,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        if self.plain.len() != start.plain.len() {
            return Err(Bad);
        }
        for (row, link) in self.plain.iter().zip(&start.plain) {
            let context = row.context.as_ref().ok_or(Bad)?;
            let result = row.result.ok_or(Bad)?;
            if row.calls != [2, 1]
                || row.detached
                || !row.constructed
                || context.uid != self.attachment.as_ref().ok_or(Bad)?.uid
            {
                return Err(Bad);
            }
            writeln!(out,"APK prologue provider inherited={}/{} init={} calls={} steps={} uid={} authority={} exported={} grantUriPermissions={} onCreate={} calls={} steps={} returned={}",
                link.file,link.ty,link.init,row.calls[0],row.steps[0],context.uid,context.authority.escape_default(),context.exported,context.grants,
                link.create,row.calls[1],row.steps[1],result).map_err(|_|Bad)?;
        }
        self.report_discovery(start, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_suffix_requires_one_base_constructor_and_binding_before_either_return()
     {
        for value in [0, 1] {
            let mut row = Instance::default();
            let receiver = Instance::receiver(0).unwrap();
            let other = Instance::receiver(1).unwrap();
            assert!(Instance::receiver(14).is_err());
            assert!(row.base(other, receiver).is_err());
            assert!(row.finish().is_err());
            row.base(receiver, receiver).unwrap();
            assert!(row.base(receiver, receiver).is_err());
            assert!(row.bind(1000, "app.a", true, false).is_err());
            row.finish().unwrap();
            assert!(row.finish().is_err());
            assert!(row.created(Value::Int(value)).is_err());
            row.bind(1000, "app.a", true, false).unwrap();
            assert!(row.bind(1001, "app.b", false, true).is_err());
            assert!(row.created(Value::Int(2)).is_err());
            assert!(row.created(receiver).is_err());
            row.created(Value::Int(value)).unwrap();
            assert_eq!(row.result, Some(value == 1));
            assert!(row.created(Value::Int(1 - value)).is_err());
            let context = row.context.as_ref().unwrap();
            assert_eq!(
                (
                    context.uid,
                    context.authority.as_str(),
                    context.exported,
                    context.grants
                ),
                (1000, "app.a", true, false)
            );
            assert!(Instance::default().context.is_none());
        }
    }
}
