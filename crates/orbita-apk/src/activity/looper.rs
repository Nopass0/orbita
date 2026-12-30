//! Main-thread messages retain the exact checked listener and its captures.
//! The shell dispatches one ready message per turn, after the posting event.
use super::*;
use crate::dex::{Clock, LooperOp};
use listeners::{Bound, MAX_HANDLERS};

#[derive(Clone)]
struct Message {
    due: u64,
    handler: u32,
    task: Arc<Bound>,
}

#[derive(Clone, Default)]
pub(super) struct Queue {
    handlers: u32,
    messages: Vec<Message>,
}

impl Queue {
    pub(super) fn new(handlers: u32) -> Self {
        Self {
            handlers,
            messages: Vec::new(),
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
        self.messages.iter().flat_map(|m| m.task.values())
    }

    fn post(&mut self, handler: u32, task: Arc<Bound>, due: u64, front: bool) -> bool {
        if self.messages.len() >= MAX_HANDLERS || self.messages.try_reserve(1).is_err() {
            return false;
        }
        let at = if front {
            0
        } else {
            self.messages.partition_point(|m| m.due <= due)
        };
        self.messages.insert(at, Message { due, handler, task });
        true
    }
}

impl State {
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
            (
                Post | Front | Delayed | AtTime | Remove | Has,
                [Value::Handler(id), callback, tail @ ..],
            ) if self.main_queue.contains(*id) => {
                let task = budget.task(p, self, *callback)?;
                let same = |m: &Message| m.handler == *id && Arc::ptr_eq(&m.task, &task);
                if !op.timed() && !tail.is_empty() {
                    return Err(Bad);
                }
                if op == Remove {
                    self.main_queue.messages.retain(|m| !same(m));
                    return Ok(None);
                }
                if op == Has {
                    return Ok(Some(Value::Int(i32::from(
                        self.main_queue.messages.iter().any(same),
                    ))));
                }
                let when = if op.timed() {
                    wide::value(tail)?.max(0) as u64
                } else {
                    0
                };
                let due = if matches!(op, AtTime | Front) {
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
                    *id,
                    task,
                    due,
                    matches!(op, AtTime | Front) && due == 0,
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
        let mut budget = Budget::new(&self.state)?;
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
        let target = app.views[0].object;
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
