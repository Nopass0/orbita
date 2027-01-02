//! Main-thread messages retain the exact checked listener and its captures.
//! The shell dispatches one ready message per turn, after the posting event.
use super::*;
use crate::dex::{Clock, LooperOp};
use listeners::{Bound, MAX_HANDLERS};

// Keep only stable screen handles and the original checked Runnable.
// A listener slot index can be reused on the next turn of the event loop.
#[derive(Clone)]
enum Token {
    Handle(Value),
    Runnable(Arc<Bound>),
}

#[derive(Clone)]
struct Message {
    due: u64,
    handler: u32,
    task: Arc<Bound>,
    token: Option<Token>,
}

impl Message {
    fn matches(&self, filter: Option<&Token>) -> bool {
        match (filter, self.token.as_ref()) {
            (None, _) => true,
            (Some(Token::Runnable(a)), Some(Token::Runnable(b))) => Arc::ptr_eq(a, b),
            (Some(Token::Handle(a)), Some(Token::Handle(b))) => a == b,
            _ => false,
        }
    }
    fn values(&self) -> impl Iterator<Item = Value> + '_ {
        let extra = match &self.token {
            Some(Token::Runnable(task)) => Some(task),
            _ => None,
        };
        self.task
            .values()
            .chain(extra.into_iter().flat_map(|task| task.values()))
    }
}

#[derive(Clone, Default)]
pub(super) struct Queue {
    handlers: u32,
    messages: Vec<Message>,
    // Fields reference verified captures, never transient listener slots.
    fields: Vec<(u16, Arc<Bound>)>,
}

impl Queue {
    pub(super) fn new(handlers: u32) -> Self {
        Self {
            handlers,
            messages: Vec::new(),
            fields: Vec::new(),
        }
    }

    pub(super) fn contains(&self, id: u32) -> bool {
        (1..=self.handlers).contains(&id)
    }

    pub(super) fn allocate(&mut self) -> Result<Value> {
        self.handlers = self.handlers.checked_add(1).ok_or(Error::Budget)?;
        Ok(Value::NewHandler(self.handlers))
    }

    pub(super) fn values(&self) -> impl Iterator<Item = Value> + '_ {
        self.messages
            .iter()
            .flat_map(Message::values)
            .chain(self.fields.iter().flat_map(|(_, task)| task.values()))
    }

    fn post(&mut self, message: Message, front: bool) -> bool {
        if self.messages.len() >= MAX_HANDLERS || self.messages.try_reserve(1).is_err() {
            return false;
        }
        let at = if front {
            0
        } else {
            self.messages.partition_point(|m| m.due <= message.due)
        };
        self.messages.insert(at, message);
        true
    }
}

impl State {
    pub(super) fn save_task(
        &mut self,
        p: &Program,
        b: &Budget,
        field: u16,
        receiver: Value,
    ) -> Result<()> {
        // Dropping a field does not cancel previously posted messages.
        let bound = match receiver {
            Value::Int(0) => None,
            _ => Some(b.task(p, self, receiver)?),
        };
        let saved = &mut self.main_queue.fields;
        if let Some(i) = saved.iter().position(|(id, _)| *id == field) {
            if let Some(task) = bound {
                saved[i].1 = task;
            } else {
                saved.swap_remove(i);
            }
        } else if let Some(task) = bound {
            if saved.len() >= MAX_HANDLERS || saved.try_reserve(1).is_err() {
                return Err(Error::Budget);
            }
            saved.push((field, task));
        }
        Ok(())
    }

    pub(super) fn load_task(&self, p: &Program, b: &mut Budget, field: u16) -> Result<Value> {
        match self.main_queue.fields.iter().find(|(id, _)| *id == field) {
            Some((_, task)) => b.task_receiver(p, self, task),
            None => Ok(Value::Int(0)),
        }
    }

    fn message_token(&self, p: &Program, budget: &Budget, value: Value) -> Result<Option<Token>> {
        let token = match value {
            Value::Int(0) => return Ok(None),
            Value::Listener(_) => Token::Runnable(budget.task(p, self, value)?),
            Value::Object(id) => {
                self.object(id)?;
                Token::Handle(value)
            }
            Value::Handler(id) if self.main_queue.contains(id) => Token::Handle(value),
            Value::This if self.attached => Token::Handle(value),
            Value::MainLooper | Value::Application => Token::Handle(value),
            _ => return Err(Bad),
        };
        Ok(Some(token))
    }

    pub(super) fn looper_call(
        &mut self,
        p: &Program,
        op: LooperOp,
        params: &[Value],
        budget: &Budget,
        frame: &mut Frame,
    ) -> Result<Option<Value>> {
        use LooperOp::*;
        let value = match (op, params) {
            (Main | Current, []) => Value::MainLooper,
            (Context, [Value::This]) if self.attached => Value::MainLooper,
            (Context, [Value::Application | Value::BaseContext]) => Value::MainLooper,
            (Construct, [Value::NewHandler(id)])
            | (OnLooper, [Value::NewHandler(id), Value::MainLooper])
                if self.main_queue.contains(*id) =>
            {
                let mut replaced = false;
                for slot in &mut frame.regs {
                    if *slot == Some(Value::NewHandler(*id)) {
                        *slot = Some(Value::Handler(*id));
                        replaced = true;
                    }
                }
                if !replaced {
                    return Err(Bad);
                }
                return Ok(None);
            }
            (Get, [Value::Handler(id)]) if self.main_queue.contains(*id) => Value::MainLooper,
            (Clear, [Value::Handler(id), key]) if self.main_queue.contains(*id) => {
                let key = self.message_token(p, budget, *key)?;
                self.main_queue
                    .messages
                    .retain(|m| m.handler != *id || !m.matches(key.as_ref()));
                return Ok(None);
            }
            (
                Post | Front | Delayed | AtTime | DelayedToken | AtTimeToken | Remove | RemoveToken
                | Has,
                [Value::Handler(id), callback, tail @ ..],
            ) if self.main_queue.contains(*id) => {
                let task = budget.task(p, self, *callback)?;
                let (token, tail) = if op.with_token() {
                    let (key, remaining) = tail.split_first().ok_or(Bad)?;
                    (self.message_token(p, budget, *key)?, remaining)
                } else {
                    (None, tail)
                };
                let same = |m: &Message| {
                    m.handler == *id && Arc::ptr_eq(&m.task, &task) && m.matches(token.as_ref())
                };
                if op.pairs() == 0 && !tail.is_empty() {
                    return Err(Bad);
                }
                if matches!(op, Remove | RemoveToken) {
                    self.main_queue.messages.retain(|m| !same(m));
                    return Ok(None);
                }
                if op == Has {
                    return Ok(Some(Value::Int(i32::from(
                        self.main_queue.messages.iter().any(same),
                    ))));
                }
                let when = if op.pairs() != 0 {
                    wide::value(tail)?.max(0) as u64
                } else {
                    0
                };
                let absolute = matches!(op, AtTime | AtTimeToken | Front);
                let due = if absolute {
                    when
                } else {
                    let Value::Long(now) = budget.time(Clock::Awake, true, &[])? else {
                        return Err(Bad);
                    };
                    u64::try_from(now)
                        .map_err(|_| Bad)?
                        .checked_add(when)
                        .filter(|&ms| ms <= i64::MAX as u64)
                        .ok_or(Error::Limit)?
                };
                Value::Int(i32::from(self.main_queue.post(
                    Message {
                        handler: *id,
                        task,
                        due,
                        token,
                    },
                    absolute && due == 0,
                )))
            }
            _ => return Err(Bad),
        };
        Ok(Some(value))
    }
}

impl Activity {
    /// Earliest pending Handler deadline, in Android uptime milliseconds.
    /// The shell checks foreground ownership before delivering a message.
    pub fn main_deadline_ms(&self) -> Option<u64> {
        if self.closed
            || self.state.pending.is_some()
            || self.state.camera.pending.is_some()
            || self.state.media.is_some()
        {
            return None;
        }
        self.state.main_queue.messages.first().map(|m| m.due)
    }

    /// Run at most one posted Runnable using the shell's monotonic uptime.
    /// A failed callback is consumed. Its state changes are rolled back.
    pub fn dispatch_main(&mut self, uptime_ms: u64) -> Result<bool> {
        if self.main_deadline_ms().is_none_or(|due| due > uptime_ms) {
            return Ok(false);
        }
        // Capture roots before dequeue so input slots used by this task stay
        // live for the entire event, even when there are no other references.
        let budget = Budget::new(&self.state)?;
        self.dispatch_ready(budget)
    }

    fn dispatch_ready(&mut self, mut budget: Budget) -> Result<bool> {
        let message = self.state.main_queue.messages.remove(0);
        let mut state = self.state.clone();
        let frame = message
            .task
            .task_frame(&self.program, &state, &mut budget)?;
        let reply = state.run(&self.program, frame, &mut budget)?;
        if reply.is_some()
            || state.pending.is_some()
            || state.camera.pending.is_some()
            || state.media.is_some()
        {
            return Err(Bad);
        }
        self.publish(state)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Entry, Executor, Slots, Trap};
    use alloc::boxed::Box;

    const APK: &[u8] = include_bytes!("../../tests/mainqueue/MainQueue.apk");
    const NOW: u64 = (1u64 << 32) + 17;

    struct Awake;
    impl Executor for Awake {
        fn enter(&mut self, _: Entry, _: &mut Slots) -> Result<Trap> {
            panic!("the host does not enter guest code")
        }
        fn clock_ns(&self, source: Clock) -> Option<u64> {
            assert_eq!(source, Clock::Awake);
            Some(NOW * 1_000_000 + 999_999)
        }
    }

    fn activity() -> Activity {
        let pkg = crate::Package::inspect(APK.to_vec()).unwrap();
        pkg.installable().unwrap();
        assert!(pkg.info().permissions.is_empty());
        let app = pkg.launch().unwrap();
        assert_eq!(app.views()[0].text, "Test main queue");
        app
    }

    fn tap(app: &mut Activity) {
        tap_view(app, 0);
    }

    fn tap_view(app: &mut Activity, index: usize) {
        let target = app.views[index].object;
        let mut state = app.state.clone();
        let mut b = Budget::new(&state).unwrap();
        b.gesture = true;
        b.executor = Some(Box::new(Awake));
        let listener = state.object(target).unwrap().listener.as_ref().unwrap();
        let frame = listener
            .frame(&app.program, &state, target, &mut b)
            .unwrap();
        assert_eq!(state.run(&app.program, frame, &mut b).unwrap(), None);
        app.publish(state).unwrap();
    }

    #[test]
    fn close_root_releases_posted_work_even_when_on_pause_times_out() {
        for timeout in [false, true] {
            let package =
                crate::Package::inspect(include_bytes!("../../tests/sunset/Sunset.apk").to_vec())
                    .unwrap();
            let mut app = package.launch().unwrap();
            tap_view(&mut app, 1);
            let task = Arc::downgrade(&app.state.main_queue.messages[0].task);
            assert_eq!(app.main_deadline_ms(), Some(NOW));
            if timeout {
                let method = app.state.screen.phases[crate::dex::Phase::Pause as usize].unwrap();
                app.program.methods[method].as_mut().unwrap().ops[0] = Op::Goto(0);
            }
            let expected = if timeout { Err(Error::Budget) } else { Ok(()) };
            assert_eq!(app.close_root(), expected);
            assert!(task.upgrade().is_none());
        }
    }

    #[test]
    fn signed_sunset_preserves_runnable_identity_across_turns_and_scopes_the_dimmer() {
        let package =
            crate::Package::inspect(include_bytes!("../../tests/sunset/Sunset.apk").to_vec())
                .unwrap();
        package.installable().unwrap();
        let mut app = package.launch().unwrap();
        assert_eq!(app.content_background(), Some(0xff16243d));
        assert_eq!(app.views()[0].text, "Ready");
        assert_eq!(app.views()[1].text, "START");
        assert_eq!(app.window_brightness(), None);
        let [(_, tick)] = &app.state.main_queue.fields[..] else {
            panic!()
        };
        let original = Arc::clone(tick);
        let deliver = |app: &mut Activity| {
            let [next] = &app.state.main_queue.messages[..] else {
                panic!()
            };
            assert!(Arc::ptr_eq(&next.task, &original));
            let mut budget = Budget::new(&app.state).unwrap();
            budget.executor = Some(Box::new(Awake));
            assert!(app.dispatch_ready(budget).unwrap());
        };
        for _ in 0..2 {
            tap_view(&mut app, 1);
            assert_eq!(app.main_deadline_ms(), Some(NOW));
            assert_eq!(app.views()[1].text, "Cancel");
            deliver(&mut app);
            assert_eq!(app.views()[0].text, "Evening");
            assert_eq!(app.window_brightness(), Some(0.5));
            assert_eq!(app.main_deadline_ms(), Some(NOW + 1600));
            assert!(!app.dispatch_main(NOW + 1599).unwrap());
            tap_view(&mut app, 1);
            assert_eq!(app.views()[0].text, "Ready");
            assert_eq!(app.window_brightness(), None);
            assert_eq!(app.main_deadline_ms(), None);
        }
        tap_view(&mut app, 1);
        deliver(&mut app);
        deliver(&mut app);
        assert_eq!(app.views()[0].text, "Night");
        assert_eq!(app.window_brightness(), Some(0.25));
        deliver(&mut app);
        assert_eq!(app.views()[1].text, "START");
        assert_eq!(app.main_deadline_ms(), None);
        assert_eq!(app.window_brightness(), None);

        tap_view(&mut app, 1);
        deliver(&mut app);
        assert!(app.pause().unwrap());
        assert_eq!(app.window_brightness(), None);
        assert_eq!(app.main_deadline_ms(), None);
        assert!(app.resume_foreground().unwrap());
        assert_eq!(app.views()[1].text, "START");
        assert_eq!(app.window_brightness(), None);
    }

    #[test]
    fn task_fields_reject_unbound_slots_and_other_activity_owners() {
        let launch = || {
            crate::Package::inspect(include_bytes!("../../tests/sunset/Sunset.apk").to_vec())
                .unwrap()
                .launch()
                .unwrap()
        };
        let mut app = launch();
        let other = launch();
        let program = &app.program;
        let state = &mut app.state;
        let field = state.main_queue.fields[0].0;
        let mut b = Budget::new(state).unwrap();
        let receiver = state.load_task(program, &mut b, field).unwrap();
        for _ in 0..128 {
            assert_eq!(state.load_task(program, &mut b, field).unwrap(), receiver);
        }
        assert_eq!(b.handlers.len(), 1);
        let unbound = b.listener_slot(0, None).unwrap();
        for wrong in [unbound, Value::Object(0), Value::This, Value::Int(1)] {
            assert!(state.save_task(program, &b, field, wrong).is_err());
        }
        assert_eq!(state.load_task(program, &mut b, field).unwrap(), receiver);
        assert!(b.task(program, &other.state, receiver).is_err());
        state.save_task(program, &b, field, Value::Int(0)).unwrap();
        assert_eq!(
            state.load_task(program, &mut b, field).unwrap(),
            Value::Int(0)
        );
        for i in 0..MAX_HANDLERS {
            state.save_task(program, &b, i as u16, receiver).unwrap();
        }
        assert_eq!(
            state.save_task(program, &b, MAX_HANDLERS as u16, receiver),
            Err(Error::Budget)
        );
    }

    #[test]
    fn main_queue_static_task_is_shared_across_callbacks_and_isolated_on_reopen() {
        const SHARED: &[u8] = include_bytes!("../../tests/sharedqueue/SharedQueue.apk");
        let launch = || {
            let pkg = crate::Package::inspect(SHARED.to_vec()).unwrap();
            pkg.installable().unwrap();
            assert_eq!(pkg.info().dex_files, 2);
            assert!(pkg.info().permissions.is_empty());
            let app = pkg.launch().unwrap();
            assert_eq!(app.views()[0].text, "Test main queue");
            assert!(app.state.shared_tasks.is_empty());
            assert_eq!(app.state.numbers.last_handler(), 1);
            app
        };
        let mut app = launch();
        // This first event fails after the initial sget. Do not publish
        // the new object or its post if a later service fails.
        assert_eq!(app.click(0), Err(Error::Framework));
        assert!(app.state.shared_tasks.is_empty());
        assert_eq!(app.main_deadline_ms(), None);
        let mut saved = None;
        for _ in 0..2 {
            tap(&mut app);
            let [task] = app.state.shared_tasks.as_slice() else {
                panic!()
            };
            if let Some(previous) = &saved {
                assert!(Arc::ptr_eq(previous, task));
            }
            saved = Some(Arc::clone(task));
            // The direct call removed the first tagged task. The posted
            // one now has to remove the second in a new event budget.
            let [flush, first, poison, finish] = app.state.main_queue.messages.as_slice() else {
                panic!()
            };
            assert!(Arc::ptr_eq(&flush.task, task));
            assert_eq!(
                [flush.due, first.due, poison.due, finish.due],
                [0, 0, NOW, NOW + 1000]
            );
            assert!(matches!(&poison.token,Some(Token::Runnable(tag)) if Arc::ptr_eq(tag,task)));
            assert_eq!(app.dispatch_main(NOW), Ok(true));
            assert_eq!(app.state.main_queue.messages.len(), 2);
            assert_eq!(app.views()[0].text, "Queued");
            assert_eq!(app.dispatch_main(NOW), Ok(true));
            assert_eq!(app.views()[0].text, "First callback");
            assert_eq!(app.dispatch_main(NOW + 999), Ok(false));
            assert_eq!(app.dispatch_main(NOW + 1000), Ok(true));
            assert_eq!(app.views()[0].text, "Queue passed");
            assert_eq!(app.main_deadline_ms(), None);
        }
        let mut reopened = launch();
        tap(&mut reopened);
        let old = saved.unwrap();
        assert!(!Arc::ptr_eq(&old, &reopened.state.shared_tasks[0]));
        let mut b = Budget::new(&reopened.state).unwrap();
        assert!(
            old.task_frame(&reopened.program, &reopened.state, &mut b)
                .is_err()
        );
    }

    #[test]
    fn main_queue_dispatches_after_post_in_deadline_order_on_real_dex() {
        let mut app = activity();
        assert_eq!(app.main_deadline_ms(), None);
        // The ordinary host dispatcher has no native clock. No partial post.
        assert_eq!(app.click(0), Err(Error::Framework));
        assert_eq!(app.main_deadline_ms(), None);
        for _ in 0..2 {
            tap(&mut app);
            assert_eq!(app.views()[0].text, "Queued");
            assert_eq!(app.main_deadline_ms(), Some(NOW));
            assert_eq!(app.state.main_queue.messages.len(), 2);
            assert_eq!(app.dispatch_main(NOW - 1), Ok(false));
            assert_eq!(app.dispatch_main(NOW), Ok(true));
            assert_eq!(app.views()[0].text, "First callback");
            assert_eq!(app.main_deadline_ms(), Some(NOW + 1000));
            assert_eq!(app.dispatch_main(NOW + 999), Ok(false));
            assert_eq!(app.dispatch_main(NOW + 1000), Ok(true));
            assert_eq!(app.views()[0].text, "Queue passed");
            assert_eq!(app.main_deadline_ms(), None);
            assert_eq!(app.dispatch_main(u64::MAX), Ok(false));
        }
    }

    #[test]
    fn main_queue_identity_deadlines_capacity_and_cancellation() {
        use LooperOp::*;
        let mut app = activity();
        tap(&mut app);
        let first = app.state.main_queue.messages[0].clone();
        let second = app.state.main_queue.messages[1].clone();
        assert_eq!(first.handler, second.handler);
        let mut b = Budget::new(&app.state).unwrap();
        b.executor = Some(Box::new(Awake));
        let mut frame = first
            .task
            .task_frame(&app.program, &app.state, &mut b)
            .unwrap();
        second
            .task
            .task_frame(&app.program, &app.state, &mut b)
            .unwrap();
        let handler = Value::Handler(first.handler);
        let a = Value::Listener(0);
        let z = Value::Listener(1);
        let yes = Ok(Some(Value::Int(1)));
        let no = Ok(Some(Value::Int(0)));
        let mut call = |op, args: &[Value]| {
            app.state
                .looper_call(&app.program, op, args, &b, &mut frame)
        };
        assert_eq!(call(Post, &[handler, Value::This]), Err(Bad));
        assert_eq!(call(Post, &[Value::Handler(0), a]), Err(Bad));
        assert_eq!(call(Has, &[handler, a]), yes);
        assert_eq!(call(Has, &[handler, z]), yes);
        assert_eq!(call(Remove, &[handler, a]), Ok(None));
        assert_eq!(call(Has, &[handler, a]), no);
        assert_eq!(call(Has, &[handler, z]), yes);
        let [l, h] = wide::words(i64::MAX);
        assert_eq!(call(Delayed, &[handler, a, l, h]), Err(Error::Limit));
        assert_eq!(call(Delayed, &[handler, a, h, l]), Err(Bad));
        let [l, h] = wide::words(-5);
        assert_eq!(call(Delayed, &[handler, a, l, h]), yes);
        let [l, h] = wide::words(NOW as i64);
        assert_eq!(call(AtTime, &[handler, z, l, h]), yes);
        let [l, h] = wide::words(0);
        assert_eq!(call(AtTime, &[handler, z, l, h]), yes);
        // Front-of-queue zero, negative delay clamped to now, stable FIFO
        // between equal deadlines, and the original delayed callback.
        let queue = &app.state.main_queue.messages;
        assert_eq!(
            queue.iter().map(|m| m.due).collect::<Vec<_>>(),
            [0, NOW, NOW, NOW + 1000]
        );
        assert!(Arc::ptr_eq(&queue[0].task, &second.task));
        assert!(Arc::ptr_eq(&queue[1].task, &first.task));
        assert!(Arc::ptr_eq(&queue[2].task, &second.task));
        let mut call = |op, task| {
            app.state
                .looper_call(&app.program, op, &[handler, task], &b, &mut frame)
        };
        for _ in 4..MAX_HANDLERS {
            assert_eq!(call(Post, a), yes);
        }
        assert_eq!(call(Post, z), no);
        assert_eq!(call(Remove, a), Ok(None));
        assert_eq!(call(Has, a), no);
        assert_eq!(call(Has, z), yes);
        assert_eq!(app.state.main_queue.messages.len(), 3);
    }

    #[test]
    fn main_queue_tokens_track_object_identity_across_events_and_targets() {
        use LooperOp::*;
        let mut app = activity();
        tap(&mut app);
        let first = app.state.main_queue.messages[0].clone();
        let second = app.state.main_queue.messages[1].clone();
        let h = Value::Handler(first.handler);
        let other = Value::Handler(2);
        let view = Value::Object(app.views[0].object);
        let make = |state: &State, task: &Message, b: &mut Budget| {
            task.task.task_frame(&app.program, state, b).unwrap()
        };
        let mut b = Budget::new(&app.state).unwrap();
        b.executor = Some(Box::new(Awake));
        let mut frame = make(&app.state, &first, &mut b);
        make(&app.state, &second, &mut b);
        let a = Value::Listener(0);
        let z = Value::Listener(1);
        let [l, r] = wide::words(137);
        let mut call = |op, params: &[Value]| {
            app.state
                .looper_call(&app.program, op, params, &b, &mut frame)
        };
        let yes = Ok(Some(Value::Int(1)));
        assert_eq!(call(DelayedToken, &[h, z, a, l, r]), yes);
        assert_eq!(call(DelayedToken, &[h, a, a, l, r]), yes);
        assert_eq!(call(DelayedToken, &[other, z, a, l, r]), yes);
        for bad in [
            Value::Int(1),
            Value::NewHandler(1),
            Value::Handler(0),
            Value::Listener(23),
            Value::Object(usize::MAX),
        ] {
            assert_eq!(call(AtTimeToken, &[h, z, bad, l, r]), Err(Bad));
            assert_eq!(call(Clear, &[h, bad]), Err(Bad));
        }
        assert_eq!(call(DelayedToken, &[h, a, l, r]), Err(Bad));
        assert_eq!(call(DelayedToken, &[h, a, view, r, l]), Err(Bad));
        let [l, r] = wide::words((NOW + 555) as i64);
        assert_eq!(call(AtTimeToken, &[h, z, view, l, r]), yes);
        assert_eq!(app.state.main_queue.messages.len(), 6);
        assert_eq!(app.state.main_queue.messages[1].due, NOW + 137);
        assert_eq!(app.state.main_queue.messages[4].due, NOW + 555);
        assert_eq!(app.state.main_queue.values().count(), 18);
        // Recreate the original objects in the opposite order. Slot zero
        // now names a different Runnable with the same DEX constructor.
        let mut b2 = Budget::new(&app.state).unwrap();
        let mut next = make(&app.state, &second, &mut b2);
        make(&app.state, &first, &mut b2);
        let mut cancel = |op, params: &[Value]| {
            assert_eq!(
                app.state
                    .looper_call(&app.program, op, params, &b2, &mut next),
                Ok(None)
            );
            app.state.main_queue.messages.len()
        };
        assert_eq!(cancel(Clear, &[h, a]), 6);
        assert_eq!(cancel(RemoveToken, &[h, a, z]), 5);
        assert_eq!(cancel(Clear, &[h, z]), 4);
        assert_eq!(cancel(Clear, &[h, Value::This]), 4);
        assert_eq!(cancel(Clear, &[h, view]), 3);
        assert_eq!(cancel(Clear, &[h, Value::Int(0)]), 1);
        assert_eq!(cancel(Clear, &[other, z]), 0);
        assert_eq!(app.main_deadline_ms(), None);
    }

    #[test]
    fn main_queue_direct_calls_use_the_same_receiver_and_front_posts_are_lifo() {
        let mut app = activity();
        tap(&mut app);
        let first = app.state.main_queue.messages[0].clone();
        let second = app.state.main_queue.messages[1].clone();
        let mut b = Budget::new(&app.state).unwrap();
        let mut frame = first
            .task
            .task_frame(&app.program, &app.state, &mut b)
            .unwrap();
        second
            .task
            .task_frame(&app.program, &app.state, &mut b)
            .unwrap();
        let a = Value::Listener(0);
        let z = Value::Listener(1);
        let direct = b.direct_task(&app.program, &app.state, &[a]).unwrap();
        assert_eq!(direct.method, frame.method);
        assert_eq!(direct.regs, frame.regs);
        assert_eq!(b.handlers.len(), 2);
        assert!(
            b.direct_task(&app.program, &app.state, &[Value::This])
                .is_err()
        );
        assert!(b.direct_task(&app.program, &app.state, &[a, z]).is_err());
        let other = activity();
        assert!(b.direct_task(&other.program, &other.state, &[a]).is_err());
        for task in [a, z] {
            let args = [Value::Handler(first.handler), task];
            assert_eq!(
                app.state
                    .looper_call(&app.program, LooperOp::Front, &args, &b, &mut frame),
                Ok(Some(Value::Int(1)))
            );
        }
        let messages = &app.state.main_queue.messages;
        assert_eq!(
            messages.iter().map(|m| m.due).collect::<Vec<_>>(),
            [0, 0, NOW, NOW + 1000]
        );
        assert!(Arc::ptr_eq(&messages[0].task, &second.task));
        assert!(Arc::ptr_eq(&messages[1].task, &first.task));
        assert_eq!(app.views()[0].text, "Queued");
    }

    #[test]
    fn main_queue_initializes_only_matching_handler_aliases_once() {
        use LooperOp::*;
        let mut app = activity();
        tap(&mut app);
        let mut b = Budget::new(&app.state).unwrap();
        let mut frame = app.state.main_queue.messages[0]
            .task
            .task_frame(&app.program, &app.state, &mut b)
            .unwrap();
        let raw = app.state.main_queue.allocate().unwrap();
        let other = app.state.main_queue.allocate().unwrap();
        let Value::NewHandler(id) = raw else { panic!() };
        frame.regs[0] = Some(raw);
        frame.regs[1] = Some(other);
        frame.regs[2] = Some(raw);
        let mut call = |op, args: &[Value]| {
            app.state
                .looper_call(&app.program, op, args, &b, &mut frame)
        };
        assert_eq!(call(Get, &[raw]), Err(Bad));
        assert_eq!(call(OnLooper, &[raw, Value::This]), Err(Bad));
        assert_eq!(call(OnLooper, &[raw, Value::MainLooper]), Ok(None));
        assert_eq!(call(OnLooper, &[raw, Value::MainLooper]), Err(Bad));
        let ready = Value::Handler(id);
        assert_eq!(call(Construct, &[ready]), Err(Bad));
        assert_eq!(call(Get, &[ready]), Ok(Some(Value::MainLooper)));
        assert_eq!(&frame.regs[..3], &[Some(ready), Some(other), Some(ready)]);
    }

    #[test]
    fn main_queue_rejects_a_different_screen_and_drops_failed_work() {
        let mut original = activity();
        let mut other = activity();
        tap(&mut original);
        let request = original.state.main_queue.messages[0].clone();
        other.state.main_queue.messages.push(request);
        assert_eq!(other.dispatch_main(NOW), Err(Bad));
        assert_eq!(other.main_deadline_ms(), None);
        assert_eq!(other.views()[0].text, "Test main queue");
        assert_eq!(original.dispatch_main(NOW), Ok(true));
        assert_eq!(original.views()[0].text, "First callback");
    }
}
