//! A listener owns only the approved final fields of its DEX constructor.
//! There is no global object table. A widget retains its callback; removing
//! it drops the capture, and the next event receives fresh temporary slots.
use super::*;
use crate::dex::ListenerKind;

#[cfg(test)]
mod direct;
mod shared;
pub(super) use shared::Starting;

pub(super) const MAX_HANDLERS: usize = 32;

#[derive(Clone)]
pub(super) enum Click {
    Activity(usize),
    Bound(Arc<Bound>),
}

pub(super) struct Bound {
    kind: ListenerKind,
    page: Option<usize>,
    owner: alloc::sync::Weak<()>,
    init: usize,
    values: Vec<(u16, Value)>,
}

pub(super) struct Pending {
    init: usize,
    bound: Option<Arc<Bound>>,
}

impl Bound {
    pub(super) fn values(&self) -> impl Iterator<Item = Value> + '_ {
        self.values.iter().map(|&(_, value)| value)
    }

    fn runnable(&self, p: &Program, state: &State) -> Result<usize> {
        self.current(state)?;
        let spec = p.listeners.get(&self.init).ok_or(Bad)?;
        if self.kind != ListenerKind::Runnable || spec.kind != self.kind || self.page.is_some() {
            return Err(Bad);
        }
        Ok(spec.click)
    }

    pub(super) fn selection(
        self: &Arc<Self>,
        p: &Program,
        state: &State,
        budget: &mut Budget,
    ) -> Result<(usize, Value)> {
        self.current(state)?;
        let spec = p.listeners.get(&self.init).ok_or(Bad)?;
        if self.kind != ListenerKind::Selection || spec.kind != self.kind || self.page.is_some() {
            return Err(Bad);
        }
        let receiver = budget.listener_slot(self.init, Some(Arc::clone(self)))?;
        Ok((spec.click, receiver))
    }

    pub(super) fn task_frame(
        self: &Arc<Self>,
        p: &Program,
        state: &State,
        b: &mut Budget,
    ) -> Result<Frame> {
        let method = self.runnable(p, state)?;
        let receiver = b.listener_slot(self.init, Some(Arc::clone(self)))?;
        Frame::new(p, method, &[receiver])
    }

    fn current(&self, state: &State) -> Result<()> {
        if self
            .owner
            .upgrade()
            .zip(state.listener_owner.as_ref())
            .is_some_and(|(original, current)| Arc::ptr_eq(&original, current))
        {
            Ok(())
        } else {
            Err(Bad)
        }
    }
}

impl Click {
    pub(super) fn values(&self) -> impl Iterator<Item = Value> + '_ {
        let fields = match self {
            Self::Bound(handler) => handler.values.as_slice(),
            Self::Activity(_) => &[],
        };
        fields.iter().map(|&(_, value)| value)
    }

    pub(super) fn frame(
        &self,
        p: &Program,
        state: &State,
        target: usize,
        b: &mut Budget,
    ) -> Result<Frame> {
        let mut argument = Value::Object(target);
        let (method, receiver) = match self {
            Self::Activity(id) => (*id, Value::This),
            Self::Bound(handler) => {
                handler.current(state)?;
                let spec = p.listeners.get(&handler.init).ok_or(Bad)?;
                if let Some(root) = handler.page {
                    if !b.has_foreground_gesture()
                        || !state.fragments.current_button(root)
                        || state.display_root()? != root
                    {
                        return Err(Bad);
                    }
                    match spec.kind {
                        ListenerKind::Document
                            if state
                                .object(target)?
                                .frame
                                .is_some_and(|(owner, _)| owner == root) =>
                        {
                            ()
                        }
                        ListenerKind::Preference => {
                            let row = state.preference_row(root, target)?;
                            let Some(Self::Bound(current)) = &state.object(target)?.listener else {
                                return Err(Bad);
                            };
                            if !Arc::ptr_eq(handler, current) {
                                return Err(Bad);
                            }
                            argument = Value::Preference(row);
                        }
                        _ => return Err(Bad),
                    }
                } else if spec.kind != ListenerKind::Activity {
                    return Err(Bad);
                } else if let Some(body) = spec.direct {
                    let &[(field, Value::This)] = handler.values.as_slice() else {
                        return Err(Bad);
                    };
                    if handler.kind != ListenerKind::Activity
                        || spec.captures.as_slice() != [(field, 1)]
                    {
                        return Err(Bad);
                    }
                    state.object(target)?;
                    return Frame::new(p, body, &[Value::This, argument]);
                }
                (
                    spec.click,
                    b.listener_slot(handler.init, Some(Arc::clone(handler)))?,
                )
            }
        };
        Frame::new(p, method, &[receiver, argument])
    }
}

impl Budget {
    pub(super) fn listener_slot(
        &mut self,
        init: usize,
        bound: Option<Arc<Bound>>,
    ) -> Result<Value> {
        if self.handlers.len() >= MAX_HANDLERS {
            return Err(Error::Budget);
        }
        let index = self.handlers.len();
        self.handlers.push(Pending { init, bound });
        Ok(Value::Listener(index as u8))
    }

    pub(super) fn bind_listener(
        &mut self,
        p: &Program,
        state: &State,
        init: usize,
        args: &[Value],
    ) -> Result<()> {
        let Some(Value::Listener(i)) = args.first() else {
            return Err(Bad);
        };
        let slot = self.handlers.get_mut(usize::from(*i)).ok_or(Bad)?;
        if slot.init != init || slot.bound.is_some() {
            return Err(Bad);
        }
        let spec = p.listeners.get(&init).ok_or(Bad)?;
        if spec.captures.len() + 1 != args.len() {
            return Err(Bad);
        }
        let page = if !spec.kind.screen() {
            if !state.attached
                || !state.created
                || self.transfer.is_some()
                || self.selected
                || self.watching
                || !matches!(args, [Value::Listener(_), Value::Fragment])
            {
                return Err(Bad);
            }
            let root = if spec.kind == ListenerKind::Preference {
                state.fragments.preference_root()?
            } else {
                state.fragments.binding_root()?
            };
            if !state.object(root)?.detached {
                return Err(Bad);
            }
            Some(root)
        } else {
            None
        };
        let mut values = Vec::with_capacity(spec.captures.len());
        for &(field, arg) in &spec.captures {
            let kind = *p.fields.get(usize::from(field)).ok_or(Bad)?;
            let value = *args.get(usize::from(arg)).ok_or(Bad)?;
            match (kind, value) {
                (Field::ListenerOwner, Value::Fragment) if !spec.kind.screen() => {}
                (Field::ListenerOwner, Value::This) if spec.kind.screen() => {}
                (Field::Int, Value::Int(_)) | (Field::View, Value::Int(0)) => {}
                (Field::View, Value::Object(id)) => {
                    state.object(id)?;
                }
                (Field::String, _) if value.matches(Field::String) => {}
                _ => return Err(Bad),
            }
            values.push((field, value));
        }
        let owner = Arc::downgrade(state.listener_owner.as_ref().ok_or(Bad)?);
        slot.bound = Some(Arc::new(Bound {
            kind: spec.kind,
            page,
            owner,
            init,
            values,
        }));
        Ok(())
    }

    // Only the callback that received this tap has a bound handler
    // in its event budget. A new listener object or a different window
    // can never substitute its method ID for that live instance.
    pub(super) fn fragment_click(
        &self,
        p: &Program,
        state: &State,
        method: usize,
        kind: ListenerKind,
    ) -> bool {
        self.has_foreground_gesture()
            && self.handlers.iter().any(|slot| {
                let Some(bound) = slot.bound.as_ref() else {
                    return false;
                };
                bound.page.is_some_and(|root| {
                    state.fragments.current_button(root) && state.display_root() == Ok(root)
                }) && bound.current(state).is_ok()
                    && p.listeners
                        .get(&bound.init)
                        .is_some_and(|s| s.kind == kind && s.click == method)
            })
    }

    pub(super) fn preference_handler(
        &self,
        p: &Program,
        state: &State,
        root: usize,
        index: u8,
    ) -> Result<Click> {
        let handler = self.bound(index)?;
        handler.current(state)?;
        if handler.page != Some(root)
            || p.listeners.get(&handler.init).ok_or(Bad)?.kind != ListenerKind::Preference
        {
            return Err(Bad);
        }
        Ok(Click::Bound(Arc::clone(handler)))
    }

    // An explicit invoke-interface runs synchronously with the caller's
    // budget. Keep the same receiver slot, including its identity when the
    // task posts or cancels itself during run().
    pub(super) fn direct_task(&self, p: &Program, state: &State, args: &[Value]) -> Result<Frame> {
        let [Value::Listener(id)] = args else {
            return Err(Bad);
        };
        let method = self.bound(*id)?.runnable(p, state)?;
        Frame::new(p, method, args)
    }

    /// Keep reference identity for repeated reads and for a Runnable
    /// reading itself from its owner's field during run().
    pub(super) fn task_receiver(
        &mut self,
        p: &Program,
        state: &State,
        task: &Arc<Bound>,
    ) -> Result<Value> {
        task.runnable(p, state)?;
        if let Some(index) = self.handlers.iter().position(|slot| {
            slot.bound.as_ref().is_some_and(|bound| Arc::ptr_eq(bound, task))
        }) {
            return Ok(Value::Listener(index as u8));
        }
        self.listener_slot(task.init, Some(Arc::clone(task)))
    }

    pub(super) fn task(&self, p: &Program, state: &State, receiver: Value) -> Result<Arc<Bound>> {
        let Value::Listener(id) = receiver else {
            return Err(Bad);
        };
        let task = self.bound(id)?;
        task.runnable(p, state)?;
        Ok(Arc::clone(task))
    }

    fn bound(&self, index: u8) -> Result<&Arc<Bound>> {
        self.handlers
            .get(usize::from(index))
            .and_then(|s| s.bound.as_ref())
            .ok_or(Bad)
    }

    pub(super) fn captured(&self, actor: Value, init: usize, field: u16) -> Result<Value> {
        let Value::Listener(i) = actor else {
            return Err(Bad);
        };
        let handler = self.bound(i)?;
        if handler.init != init {
            return Err(Bad);
        }
        handler
            .values
            .iter()
            .find(|(id, _)| *id == field)
            .map(|(_, value)| *value)
            .ok_or(Bad)
    }
}

impl State {
    pub(super) fn set_selection_listener(&mut self, args: &[Value], b: &Budget) -> Result<()> {
        let [Value::Object(id), listener] = args else {
            return Err(Bad);
        };
        if self.object(*id)?.kind != Node::Spinner {
            return Err(Bad);
        }
        let (active, handler) = match *listener {
            Value::This if self.screen.selected.is_some() => (true, None),
            Value::Int(0) => (false, None),
            Value::Listener(slot) => {
                let callback = b.bound(slot)?;
                callback.current(self)?;
                if callback.kind != ListenerKind::Selection || callback.page.is_some() {
                    return Err(Bad);
                }
                (true, Some(Arc::clone(callback)))
            }
            _ => return Err(Bad),
        };
        let spinner = self.objects.get_mut(*id).ok_or(Bad)?;
        spinner.item_listener = active;
        spinner.selection = handler;
        Ok(())
    }

    pub(super) fn set_click(&mut self, args: &[Value], b: &Budget) -> Result<()> {
        let [Value::Object(i), handler] = args else {
            return Err(Bad);
        };
        let kind = self.object(*i)?.kind;
        if !matches!(kind, Node::Text | Node::Button) && !kind.checkable() {
            return Err(Bad);
        }
        self.objects[*i].listener = match *handler {
            Value::This => Some(Click::Activity(self.screen.click.ok_or(Bad)?)),
            Value::Listener(id) => {
                let callback = b.bound(id)?;
                callback.current(self)?;
                if matches!(callback.kind, ListenerKind::Runnable | ListenerKind::Selection) {
                    return Err(Bad);
                }
                if let Some(root) = callback.page
                    && (self.fragments.binding_root()? != root
                        || !matches!(kind, Node::Button | Node::Text)
                        || self
                            .object(*i)?
                            .frame
                            .is_none_or(|(owner, _)| owner != root))
                {
                    return Err(Bad);
                }
                Some(Click::Bound(Arc::clone(callback)))
            }
            Value::Int(0) => None,
            _ => return Err(Bad),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIN: &[u8] = include_bytes!("../../tests/pin/Pin.apk");
    fn start() -> Activity {
        crate::Package::inspect(PIN.to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    fn listener(app: &Activity, index: usize) -> &Arc<Bound> {
        let view = &app.views[index];
        let Click::Bound(closure) = app.state.objects[view.object].listener.as_ref().unwrap()
        else {
            panic!()
        };
        closure
    }

    #[test]
    fn anonymous_click_captures_a_string_and_a_widget_then_detaches_or_replaces_it() {
        let mut app = start();
        assert_eq!(app.views[0].text, "Pin a line");
        assert!(!app.views[3].interactive);
        app.replace_text(1, "Первый 🍂").unwrap();
        app.click(2).unwrap();
        let first = Arc::downgrade(listener(&app, 3));
        assert!(app.views[3].interactive);
        for value in 0..150 {
            app.replace_text(1, &value.to_string()).unwrap();
        }
        app.click(3).unwrap();
        assert_eq!(app.views[0].text, "Первый 🍂");
        app.click(2).unwrap();
        assert!(first.upgrade().is_none());
        let replacement = Arc::downgrade(listener(&app, 3));
        app.click(3).unwrap();
        assert_eq!(app.views[0].text, "149");
        app.click(4).unwrap();
        assert_eq!(app.views[0].text, "Pin a line");
        assert!(!app.views[3].interactive);
        assert!(replacement.upgrade().is_none());
        assert_eq!(app.click(3), Err(Bad));
    }

    #[test]
    fn a_callback_can_never_be_invoked_as_another_activity_and_child_is_released() {
        let mut app = start();
        app.click(2).unwrap();
        let parent = Arc::clone(listener(&app, 3));
        let other = start();
        assert_eq!(parent.current(&other.state), Err(Bad));
        app.click(5).unwrap();
        assert_eq!(app.depth(), 2);
        let child = Arc::downgrade(listener(&app, 1));
        assert_eq!(parent.current(&app.state), Err(Bad));
        let saved = Click::Bound(Arc::clone(&parent));
        let mut b = Budget::new(&app.state).unwrap();
        assert!(
            saved
                .frame(&app.program, &app.state, app.views[1].object, &mut b)
                .is_err()
        );
        assert!(b.handlers.is_empty());
        app.click(1).unwrap();
        assert_eq!(app.depth(), 1);
        assert!(child.upgrade().is_none());
        assert_eq!(parent.current(&app.state), Ok(()));
        app.click(3).unwrap();
        assert_eq!(app.views[0].text, "North");
        drop(app);
        assert!(parent.owner.upgrade().is_none());
    }

    #[test]
    fn temporary_listener_slots_are_bounded_and_cannot_receive_pending_grants() {
        let mut app = start();
        let mut b = Budget::new(&app.state).unwrap();
        let capture = listener(&app, 2);
        let constructor = capture.init;
        let slot = b.listener_slot(constructor, None).unwrap();
        let button = Value::Object(app.views[2].object);
        assert_eq!(app.state.set_click(&[button, slot], &b), Err(Bad));
        let spec = &app.program.listeners[&constructor];
        let mut args = vec![Value::Int(0); spec.captures.len() + 1];
        args[0] = slot;
        for &(field, argument) in &spec.captures {
            args[usize::from(argument)] =
                if app.program.fields[usize::from(field)] == Field::ListenerOwner {
                    Value::This
                } else {
                    button
                };
        }
        for forged in [
            Value::Listener(0),
            Value::ArchiveUri,
            Value::Selection,
            Value::Object(usize::MAX),
        ] {
            let mut malformed = args.clone();
            malformed[1] = forged;
            assert_eq!(
                b.bind_listener(&app.program, &app.state, constructor, &malformed),
                Err(Bad)
            );
        }
        b.bind_listener(&app.program, &app.state, constructor, &args)
            .unwrap();
        assert_eq!(
            b.bind_listener(&app.program, &app.state, constructor, &args),
            Err(Bad)
        );
        for _ in 1..MAX_HANDLERS {
            b.listener_slot(constructor, None).unwrap();
        }
        assert_eq!(b.listener_slot(constructor, None), Err(Error::Budget));
    }
}
