//! Load a capture-free Runnable once per owning screen. The pending store
//! stays inside the current event. Publish the original object only after
//! the final return from the verified class initializer.
use super::*;

pub(in crate::activity) struct Starting {
    method: usize,
    init: usize,
    caller: usize,
    ip: usize,
    receiver: Option<Value>,
}

impl State {
    pub(in crate::activity) fn static_task(
        &self,
        p: &Program,
        frame: &mut Frame,
        budget: &mut Budget,
    ) -> Result<Option<Frame>> {
        let (store, register, init) = site(p, frame)?;
        let spec = p.listeners.get(&init).ok_or(Bad)?;
        let method = spec.class_init.ok_or(Bad)?;
        if !self.attached
            || !self.created
            || spec.kind != ListenerKind::Runnable
            || !spec.captures.is_empty()
        {
            return Err(Bad);
        }
        if store {
            let start = budget.starting_task.as_mut().ok_or(Bad)?;
            if start.init != init
                || start.method != method
                || method != frame.method
                || start.receiver.is_some()
                || frame.ip != 3
            {
                return Err(Bad);
            }
            start.receiver = Some(frame.get(register)?);
            return Ok(None);
        }
        if budget.starting_task.is_some() {
            return Err(Bad);
        }
        if let Some(task) = self.shared_tasks.iter().find(|t| t.init == init) {
            task.runnable(p, self)?;
            // Within one event, a repeated read must compare equal even
            // when the receiver was supplied by the queue's dispatcher.
            let slot = if let Some(index) = budget.handlers.iter().position(|h| {
                h.bound
                    .as_ref()
                    .is_some_and(|bound| Arc::ptr_eq(bound, task))
            }) {
                Value::Listener(u8::try_from(index).map_err(|_| Bad)?)
            } else {
                budget.listener_slot(init, Some(Arc::clone(task)))?
            };
            frame.put(register, slot);
            return Ok(None);
        }
        if self.shared_tasks.len() >= MAX_HANDLERS {
            return Err(Error::Budget);
        }
        let next = Frame::new(p, method, &[])?;
        budget.starting_task = Some(Starting {
            method,
            init,
            caller: frame.method,
            ip: frame.ip,
            receiver: None,
        });
        Ok(Some(next))
    }

    pub(in crate::activity) fn finish_task(
        &mut self,
        p: &Program,
        stack: &mut Vec<Frame>,
        budget: &mut Budget,
    ) -> Result<()> {
        let start = budget.starting_task.take().ok_or(Bad)?;
        let done = stack.pop().ok_or(Bad)?;
        let caller = stack.last_mut().ok_or(Bad)?;
        let (store, register, init) = site(p, caller)?;
        if done.method != start.method
            || done.ip != 4
            || done.member.is_some()
            || done.component.is_some()
            || caller.ip != start.ip
            || caller.method != start.caller
            || store
            || init != start.init
        {
            return Err(Bad);
        }
        let value = start.receiver.ok_or(Bad)?;
        let task = budget.task(p, self, value)?;
        if task.init != start.init || !task.values.is_empty() || task.page.is_some() {
            return Err(Bad);
        }
        self.shared_tasks
            .try_reserve(1)
            .map_err(|_| Error::Budget)?;
        self.shared_tasks.push(task);
        caller.put(register, value);
        Ok(())
    }
}

fn site(p: &Program, frame: &Frame) -> Result<(bool, u8, usize)> {
    let Some(&Op::StaticTask {
        store,
        register,
        init,
    }) = p
        .methods
        .get(frame.method)
        .and_then(Option::as_ref)
        .and_then(|m| m.ops.get(frame.ip.checked_sub(1)?))
    else {
        return Err(Bad);
    };
    Ok((store, register, init))
}
