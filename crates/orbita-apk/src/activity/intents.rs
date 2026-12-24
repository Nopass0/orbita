//! Activity navigation in one verified package. A callback can request a
//! single transition. The caller's screen is replaced only once the entire
//! event and any target initialization have returned a valid visible tree.
use super::*;
use crate::dex::Navigation;
use alloc::collections::BTreeMap;
use preferences::Scalar;

const MAX_DEPTH: usize = 4;
const MAX_INTENTS: usize = 4;
const MAX_EXTRAS: usize = 8;

#[derive(Clone)]
pub(super) struct Intent {
    target: usize,
    extras: BTreeMap<String, Scalar>,
}

impl Intent {
    pub(super) fn new(target: usize) -> Self {
        Self {
            target,
            extras: BTreeMap::new(),
        }
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Start(Intent),
    Finish,
}

impl Activity {
    /// Number of screens, including the visible one. No cross-app stack.
    pub fn depth(&self) -> usize {
        if self.closed {
            0
        } else {
            self.history.len() + 1
        }
    }

    /// Restore the previous Activity and its fields without invoking DEX.
    /// Returns false at the root, where the caller handles app dismissal.
    pub fn back(&mut self) -> Result<bool> {
        if self.dismiss_picker()? {
            return Ok(true);
        }
        if self.history.is_empty() || self.closed {
            return Ok(false);
        }
        self.resume(
            self.state.preferences.clone(),
            self.state.private_clip.clone(),
        )?;
        Ok(true)
    }

    fn resume(&mut self, prefs: Preferences, clip: Option<String>) -> Result<()> {
        let parent = self.history.last().ok_or(Bad)?;
        let (views, title) = parent.visible(&self.program)?;
        let mut state = self.history.pop().ok_or(Bad)?;
        state.preferences = prefs;
        state.private_clip = clip;
        self.state = state;
        self.views = views;
        self.title = title;
        Ok(())
    }

    pub(super) fn publish(&mut self, mut state: State) -> Result<()> {
        match state.pending.take() {
            Some(Action::Finish) if !self.history.is_empty() => {
                return self.resume(state.preferences, state.private_clip);
            }
            Some(Action::Finish) => {
                self.closed = true;
                self.state = state;
                self.views.clear();
                self.title.clear();
                return Ok(());
            }
            Some(Action::Start(intent)) => {
                if self.depth() >= MAX_DEPTH {
                    return Err(Error::Budget);
                }
                // Parent fields are local. Preferences and private clipboard
                // move to the foreground Activity, including the save stamp.
                state.visible(&self.program)?;
                let next = State::begin(
                    &self.program,
                    intent,
                    core::mem::take(&mut state.preferences),
                    state.private_clip.take(),
                )?;
                let (views, title) = next.visible(&self.program)?;
                state.toast = None;
                self.history.push(state);
                self.state = next;
                self.views = views;
                self.title = title;
            }
            None => {
                let (views, title) = state.visible(&self.program)?;
                self.state = state;
                self.views = views;
                self.title = title;
            }
        }
        Ok(())
    }
}

impl Budget {
    pub(super) fn allocate_intent(&mut self) -> Result<Value> {
        let index = self.intents.len();
        if index >= MAX_INTENTS {
            return Err(Error::Budget);
        }
        self.intents.push(None);
        Ok(Value::Intent(index as u8))
    }
}

impl State {
    pub(super) fn begin(
        p: &Program,
        intent: Intent,
        preferences: Preferences,
        private_clip: Option<String>,
    ) -> Result<Self> {
        let screen = *p.screens.get(&intent.target).ok_or(Bad)?;
        let mut state = Self {
            screen,
            intent,
            pending: None,
            fields: vec![Value::Int(0); p.fields.len()],
            preferences,
            stores: Vec::new(),
            objects: Vec::new(),
            inputs: Vec::new(),
            private_clip,
            toast: None,
            content: None,
            title: None,
            initialized: false,
            created: false,
        };
        state.event(p, screen.init, &[Value::This])?;
        state.event(p, screen.create, &[Value::This, Value::Int(0)])?;
        state.select_initial(p)?;
        // onCreate redirects would recursively consume budgets without input.
        if state.pending.is_some() {
            return Err(Bad);
        }
        Ok(state)
    }

    pub(super) fn navigate(
        &mut self,
        p: &Program,
        op: Navigation,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Navigation::*;
        let arg = |i| args.get(i).copied().ok_or(Bad);
        let receiver = arg(0)?;
        let result = match (op, receiver) {
            (Current, Value::This) => Value::CurrentIntent,
            (Init, Value::Intent(i)) if arg(1)? == Value::This => {
                let Value::Class(target) = arg(2)? else {
                    return Err(Bad);
                };
                let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                if slot.is_some() || !p.screens.contains_key(&target) {
                    return Err(Bad);
                }
                *slot = Some(Intent::new(target));
                return Ok(None);
            }
            (Start | Finish, Value::This) if self.created && self.pending.is_none() => {
                self.pending = Some(if op == Start {
                    let Value::Intent(i) = arg(1)? else {
                        return Err(Bad);
                    };
                    let intent = b
                        .intents
                        .get(usize::from(i))
                        .and_then(Option::as_ref)
                        .ok_or(Bad)?;
                    Action::Start(intent.clone())
                } else {
                    Action::Finish
                });
                return Ok(None);
            }
            (PutInt | PutFlag | PutText, Value::Intent(i)) => {
                let key = self.name(p, arg(1)?, b)?;
                let value = match op {
                    PutInt => Scalar::Integer(arg(2)?.int()?),
                    PutFlag if matches!(arg(2)?, Value::Int(0 | 1)) => {
                        Scalar::Flag(arg(2)?.int()? != 0)
                    }
                    PutText if arg(2)? != Value::Int(0) && arg(2)?.matches(Field::String) => {
                        let text = arg(2)?.text(p, self)?;
                        if !preferences::plain(&text) {
                            return Err(Error::Limit);
                        }
                        b.charge(text.len())?;
                        Scalar::Text(text)
                    }
                    _ => return Err(Bad),
                };
                let intent = b
                    .intents
                    .get_mut(usize::from(i))
                    .and_then(Option::as_mut)
                    .ok_or(Bad)?;
                intent.extras.insert(key, value);
                if intent.extras.len() > MAX_EXTRAS {
                    return Err(Error::Budget);
                }
                receiver
            }
            (ReadInt | ReadFlag | ReadText | Contains, _) => {
                let key = self.name(p, arg(1)?, b)?;
                let intent = match receiver {
                    Value::CurrentIntent => &self.intent,
                    Value::Intent(i) => b
                        .intents
                        .get(usize::from(i))
                        .and_then(Option::as_ref)
                        .ok_or(Bad)?,
                    _ => return Err(Bad),
                };
                match (op, intent.extras.get(&key)) {
                    (Contains, value) => Value::Int(i32::from(value.is_some())),
                    (ReadInt, Some(Scalar::Integer(v))) => Value::Int(*v),
                    (ReadFlag, Some(Scalar::Flag(v))) => Value::Int(i32::from(*v)),
                    (ReadText, Some(Scalar::Text(v))) => {
                        let text = v.clone();
                        b.charge(text.len())?;
                        self.keep_text(&text, &mut b.live)?
                    }
                    (ReadText, _) => Value::Int(0),
                    (ReadInt, _) => Value::Int(arg(2)?.int()?),
                    (ReadFlag, _) if matches!(arg(2)?, Value::Int(0 | 1)) => arg(2)?,
                    _ => return Err(Bad),
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;

    const JOT: &[u8] = include_bytes!("../../tests/jot/Jot.apk");

    fn jot() -> Activity {
        let p = Package::inspect(JOT.to_vec()).unwrap();
        assert_eq!(
            p.info().launcher.as_deref(),
            Some("dev.orbita.jot.JotActivity")
        );
        assert_eq!(
            p.info().activities,
            [
                "dev.orbita.jot.JotActivity",
                "dev.orbita.jot.PreviewActivity"
            ]
        );
        assert!(p.uses_preferences());
        p.launch().unwrap()
    }

    #[test]
    fn explicit_android_intent_keeps_entry_and_child_fields_separate_and_shares_one_store() {
        let mut app = jot();
        assert_eq!(app.depth(), 1);
        assert_eq!(app.back(), Ok(false));
        app.replace_text(1, "Марс 🌍").unwrap();
        app.click(2).unwrap();
        assert_eq!(app.depth(), 2);
        assert_eq!(app.title(), "Preview");
        assert_eq!(app.views()[0].text, "Марс 🌍");
        assert_eq!(app.views()[1].text, "Characters · 6");
        assert!(!app.needs_save());
        app.click(2).unwrap();
        assert_eq!(app.depth(), 1);
        assert_eq!(app.title(), "");
        assert_eq!(app.views()[1].text, "Марс 🌍");
        assert!(app.needs_save());
        app.replace_text(1, "new").unwrap();
        app.click(3).unwrap();
        assert_eq!(app.views()[1].text, "Марс 🌍");
    }

    #[test]
    fn back_and_finish_return_to_the_live_editor_without_saving() {
        let mut app = jot();
        app.click(2).unwrap();
        assert_eq!(app.views()[0].text, "Empty note");
        assert_eq!(app.views()[1].text, "Characters · 0");
        app.click(3).unwrap();
        app.replace_text(1, "Draft").unwrap();
        app.click(2).unwrap();
        assert_eq!(app.back(), Ok(true));
        assert_eq!(app.views()[1].text, "Draft");
        assert!(!app.needs_save());
        app.click(3).unwrap();
        assert_eq!(app.views()[1].text, "");
    }

    #[test]
    fn explicit_android_intent_must_name_an_enabled_activity_in_this_manifest() {
        let zip = crate::Archive::open(JOT).unwrap();
        let mut info = crate::Info::inspect(JOT).unwrap();
        info.activities.pop();
        assert_eq!(info.load(&zip).err(), Some(Error::Framework));
        let app = jot();
        let mut s = app.state.clone();
        let mut budget = Budget::new(&s).unwrap();
        let i = budget.allocate_intent().unwrap();
        let args = [i, Value::This, Value::Class(usize::MAX)];
        assert_eq!(
            s.navigate(&app.program, Navigation::Init, &args, &mut budget)
                .err(),
            Some(Bad)
        );
        assert_eq!(
            s.navigate(
                &app.program,
                Navigation::Start,
                &[Value::This, i],
                &mut budget
            )
            .err(),
            Some(Bad)
        );
        assert!(s.pending.is_none());
        for _ in 1..MAX_INTENTS {
            budget.allocate_intent().unwrap();
        }
        assert_eq!(budget.allocate_intent().err(), Some(Error::Budget));
    }

    #[test]
    fn failed_child_initialization_and_repeated_starts_do_not_publish_an_invalid_stack() {
        let mut app = jot();
        let entry = app.program.entry;
        let child = *app.program.screens.keys().find(|id| **id != entry).unwrap();
        let id = app.program.screens[&child].create;
        app.program.methods[id].as_mut().unwrap().ops.clear();
        app.replace_text(1, "still here").unwrap();
        assert!(app.click(2).is_err());
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[1].text, "still here");
        assert!(!app.needs_save());
        let mut state = app.state.clone();
        let mut budget = Budget::new(&state).unwrap();
        let i = budget.allocate_intent().unwrap();
        state
            .navigate(
                &app.program,
                Navigation::Init,
                &[i, Value::This, Value::Class(entry)],
                &mut budget,
            )
            .unwrap();
        let args = [Value::This, i];
        state
            .navigate(&app.program, Navigation::Start, &args, &mut budget)
            .unwrap();
        assert_eq!(
            state
                .navigate(&app.program, Navigation::Start, &args, &mut budget)
                .err(),
            Some(Bad)
        );
        for _ in 1..MAX_DEPTH {
            app.publish(state.clone()).unwrap();
        }
        assert_eq!(app.publish(state), Err(Error::Budget));
        assert_eq!(app.depth(), MAX_DEPTH);
        while app.back().unwrap() {}
        assert_eq!(app.depth(), 1);
    }
}
