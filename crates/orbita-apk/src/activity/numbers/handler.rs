//! A static Handler slot holds only the identity of a checked constructor
//! in this process. No callback, raw pointer or queue is published.
use super::*;

impl Values {
    pub(in crate::activity) fn begin_handlers(&mut self, p: &Program) -> Result<()> {
        let cells = self.startup_owner(p)?;
        if cells.next_handler_store.is_some()
            || p.application.as_ref().ok_or(Bad)?.handler_stores.is_empty()
        {
            return Err(Bad);
        }
        cells.next_handler_store = Some(0);
        Ok(())
    }

    pub(in crate::activity) fn last_handler(&self) -> u32 {
        self.0.as_ref().map_or(0, |c| c.last_handler)
    }

    pub(in crate::activity) fn handler(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        field: u16,
        register: u8,
        store: bool,
        queue: &looper::Queue,
    ) -> Result<()> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let slot = usize::from(field);
        if !matches!(p.fields.get(slot), Some(Field::ApplicationHandler(_))) {
            return Err(Bad);
        }
        let site = p
            .methods
            .get(frame.method)
            .and_then(Option::as_ref)
            .and_then(|m| m.ops.get(frame.ip.checked_sub(1)?))
            .ok_or(Bad)?;
        if !matches!(*site, Op::StaticHandler {field:f, register:r, store:s}
            if f == field && r == register && s == store)
        {
            return Err(Bad);
        }
        if store {
            let cells = self.startup_owner(p)?;
            let next = cells.next_handler_store.ok_or(Bad)?;
            let Value::Handler(id) = frame.get(register)? else {
                return Err(Bad);
            };
            if frame.member.is_some()
                || frame.component.is_some()
                || app.handler_stores.get(next) != Some(&(frame.method, frame.ip))
                || !queue.contains(id)
            {
                return Err(Bad);
            }
            *cells.values.get_mut(slot).ok_or(Bad)? = i64::from(id);
            cells.next_handler_store = Some(next + 1);
            cells.last_handler = cells.last_handler.max(id);
        } else {
            let cells = self.0.as_ref().ok_or(Bad)?;
            if !cells.published
                || !Arc::ptr_eq(&cells.owner, app.number_owner.as_ref().ok_or(Bad)?)
                || cells.next_handler_store.unwrap_or(0) != app.handler_stores.len()
            {
                return Err(Bad);
            }
            let id = u32::try_from(*cells.values.get(slot).ok_or(Bad)?).map_err(|_| Bad)?;
            frame.put(
                register,
                match id {
                    0 => Value::Int(0),
                    _ if id <= cells.last_handler && queue.contains(id) => Value::Handler(id),
                    _ => return Err(Bad),
                },
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::{LooperOp, Method};

    // Extend the Journal host test's service sites in memory, without
    // changing its signed APK, executing generated code or reusing a task
    // from another package. This tests the dispatcher independently of D8.
    fn application() -> (Activity, usize, usize, u16) {
        let apk = include_bytes!("../../../tests/application/Application.apk");
        let mut app = crate::Package::inspect(apk.to_vec())
            .unwrap()
            .launch()
            .unwrap();
        let p = &mut app.program;
        let owner = p.application.as_mut().unwrap();
        let create = owner.create.unwrap();
        let method = p.methods[create].as_mut().unwrap();
        assert!(matches!(
            method.ops[0],
            Op::Invoke {
                target: Call::AppCreate,
                ..
            }
        ));
        assert!(method.registers >= 5);
        let field = p.fields.len() as u16;
        p.fields.push(Field::ApplicationHandler(true));
        app.state.fields.push(Value::Int(0));
        method.ops.splice(
            1..1,
            [
                Op::NewHandler(2),
                Op::Invoke {
                    target: Call::Looper(LooperOp::Context),
                    argc: 1,
                    args: [method.registers - 1, 0, 0, 0, 0],
                },
                Op::Result(3),
                Op::Invoke {
                    target: Call::Looper(LooperOp::OnLooper),
                    argc: 2,
                    args: [2, 3, 0, 0, 0],
                },
                Op::StaticHandler {
                    field,
                    register: 2,
                    store: true,
                },
            ],
        );
        owner.handler_stores.push((create, 6));
        owner.number_owner = Some(Arc::new(()));
        owner.steps += 5;
        let read = p.methods.len();
        p.methods.push(Some(Method {
            pairs: 0,
            guard: None,
            registers: 1,
            params: 0,
            ops: vec![
                Op::StaticHandler {
                    field,
                    register: 0,
                    store: false,
                },
                Op::Return(Some(0)),
            ],
        }));
        app.state.numbers = Values::new(p, None).unwrap();
        (app, create, read, field)
    }

    #[test]
    fn static_handler_reaches_child_and_parent_only_after_publication() {
        let (mut app, create, read, _) = application();
        let p = &app.program;
        let mut budget = Budget::new(&app.state).unwrap();
        let frame = Frame::new(p, create, &[Value::Application]).unwrap();
        assert_eq!(app.state.run(p, frame, &mut budget), Ok(None));
        drop(budget);
        assert!(Values::new(p, Some(&app.state.numbers)).is_err());
        let frame = Frame::new(p, read, &[]).unwrap();
        let mut budget = Budget::new(&app.state).unwrap();
        assert_eq!(app.state.run(p, frame, &mut budget), Err(Bad));
        drop(budget);
        app.state.numbers.publish(p).unwrap();
        for (step, depth) in [1, 2, 1].into_iter().enumerate() {
            assert_eq!(app.depth(), depth);
            let mut budget = Budget::new(&app.state).unwrap();
            let frame = Frame::new(&app.program, read, &[]).unwrap();
            assert_eq!(
                app.state.run(&app.program, frame, &mut budget),
                Ok(Some(Value::Handler(1)))
            );
            drop(budget);
            assert_eq!(app.state.numbers.last_handler(), 1);
            assert_ne!(
                app.state.main_queue.allocate().unwrap(),
                Value::NewHandler(1)
            );
            if step == 0 {
                app.click(3).unwrap();
            }
            if step == 1 {
                assert!(app.back().unwrap());
            }
        }
    }

    #[test]
    fn static_handler_rejects_replay_wrong_site_forged_and_uninitialized_handles() {
        let (mut app, create, read, field) = application();
        let (other, _, _, _) = application();
        let p = &app.program;
        let mut frame = Frame::new(p, create, &[Value::Application]).unwrap();
        frame.ip = 6;
        let mut cells = Values::new(p, None).unwrap();
        let queue = &mut app.state.main_queue;
        let raw = queue.allocate().unwrap();
        frame.put(2, Value::Handler(1));
        assert!(cells.handler(p, &mut frame, field, 2, true, queue).is_err());
        assert!(cells.publish(p).is_err());
        cells.begin_handlers(p).unwrap();
        assert!(cells.begin_handlers(p).is_err());
        for invalid in [
            raw,
            Value::Handler(2),
            Value::Int(1),
            Value::Application,
            Value::MainLooper,
        ] {
            frame.put(2, invalid);
            assert!(cells.handler(p, &mut frame, field, 2, true, queue).is_err());
        }
        frame.put(2, Value::Handler(1));
        frame.ip = 5;
        assert!(cells.handler(p, &mut frame, field, 2, true, queue).is_err());
        frame.ip = 6;
        assert!(cells.handler(p, &mut frame, field, 1, true, queue).is_err());
        assert!(
            cells
                .handler(&other.program, &mut frame, field, 2, true, queue)
                .is_err()
        );
        cells.handler(p, &mut frame, field, 2, true, queue).unwrap();
        assert!(cells.handler(p, &mut frame, field, 2, true, queue).is_err());
        cells.publish(p).unwrap();
        assert!(cells.handler(p, &mut frame, field, 2, true, queue).is_err());
        let mut frame = Frame::new(p, read, &[]).unwrap();
        frame.ip = 1;
        assert!(
            cells
                .handler(&other.program, &mut frame, field, 0, false, queue)
                .is_err()
        );
        assert!(
            cells
                .handler(p, &mut frame, field, 0, false, &looper::Queue::default())
                .is_err()
        );
        cells
            .handler(p, &mut frame, field, 0, false, queue)
            .unwrap();
        assert_eq!(frame.get(0), Ok(Value::Handler(1)));
    }
}
