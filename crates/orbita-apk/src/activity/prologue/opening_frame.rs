//! Resume a checked startup frame using the same sealed native image,
//! execution budget, and revocable APK context as its caller.
use super::*;

pub(super) struct Active<'a> {
    pub(super) frame: Frame,
    body: &'a Inherited,
    id: usize,
    slot: usize,
    prior: Vec<Option<Value>>,
}

impl Event<'_> {
    pub(super) fn enter_linked<'a>(
        &mut self,
        body: &'a Inherited,
        app: usize,
        id: usize,
        args: &[Value],
    ) -> Result<Active<'a>> {
        let d = &body.delivery;
        if d.bound.is_none() || self.phase != Phase::SuperCreated || self.opening.is_some() {
            return Err(Bad);
        }
        self.checked_context()?;
        let slot = [
            body.setup.log.level,
            d.ensure,
            d.getter,
            d.singleton.constructor,
            d.initialize,
        ]
        .iter()
        .copied()
        .chain(
            d.activation
                .iter()
                .flat_map(|a| a.entries.iter().map(|e| e.key())),
        )
        .chain(
            d.activation
                .iter()
                .filter(|a| a.map.init.is_some())
                .map(|a| a.map.key()),
        )
        .position(|m| m == id)
        .ok_or(Bad)?
            + 3;
        let method = body.methods.get(slot).and_then(Option::as_ref).ok_or(Bad)?;
        let mut frame = Frame::from_methods(&body.methods, slot, args)?;
        frame.method = app.checked_add(slot).ok_or(Bad)?;
        let prior = vec![None; usize::from(method.registers)];
        let grant = method
            .ops
            .len()
            .min(STEPS.checked_sub(self.capacity).ok_or(Bad)?);
        self.capacity += grant;
        self.fuel += grant;
        Ok(Active {
            frame,
            body,
            id,
            slot,
            prior,
        })
    }
}

impl Active<'_> {
    pub(super) fn step(&mut self, event: &mut Event<'_>) -> Result<(Op, usize)> {
        if event.fuel == 0 {
            return Err(Error::Budget);
        }
        let method = self
            .body
            .methods
            .get(self.slot)
            .and_then(Option::as_ref)
            .ok_or(Bad)?;
        let frame = &mut self.frame;
        let before = event.fuel;
        let from = frame.ip;
        let count = self.prior.len();
        self.prior.copy_from_slice(&frame.regs[..count]);
        frame.service(
            event.image,
            event.executor,
            method.registers,
            &mut event.fuel,
        )?;
        event.checked_context()?;
        let writes = changed_registers(&self.prior, &frame.regs[..count]);
        let cost = before.checked_sub(event.fuel).ok_or(Bad)?;
        if frame.result.is_some()
            != matches!(
                method.ops.get(frame.ip),
                Some(Op::Result(_) | Op::WideResult(_))
            )
            || !self
                .body
                .delivery
                .allows(self.id, from, frame.ip, cost, writes)
        {
            return Err(Bad);
        }
        let op = *method.ops.get(frame.ip).ok_or(Bad)?;
        frame.ip += 1;
        Ok((op, cost))
    }
}
