//! Activity navigation in one verified package. A callback can request a
//! single transition. The caller's screen is replaced only once the entire
//! event and any target initialization have returned a valid visible tree.
use super::*;
use crate::dex::Navigation;
use alloc::collections::BTreeMap;
use preferences::Scalar;

mod browser;
pub use browser::{BrowserReply, BrowserRoute};
mod bundle;
mod chooser;
mod external;
pub(super) use external::WebScope;
#[cfg(all(test, feature = "storage"))]
mod apkpaths_tests;
#[cfg(test)]
mod class_links_tests;
#[cfg(test)]
mod defaults_tests;
#[cfg(test)]
mod detached_tests;
#[cfg(test)]
mod fragment_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod logbook_tests;
#[cfg(test)]
mod members_tests;
#[cfg(test)]
mod notebook_tests;
#[cfg(test)]
mod notesize_tests;
#[cfg(test)]
mod opentext_tests;
#[cfg(test)]
mod palette_tests;
#[cfg(test)]
mod shade_tests;
mod share;
#[cfg(test)]
mod tune_tests;
#[cfg(test)]
mod version_tests;
#[cfg(test)]
mod window_tests;
pub use share::ShareText;
mod uri;

const MAX_DEPTH: usize = 4;
const MAX_INTENTS: usize = 4;
const MAX_EXTRAS: usize = 8;

// Outer Option records absent extras. A present key can also hold null.
pub(super) type Values = BTreeMap<String, Option<Scalar>>;

#[derive(Clone)]
pub(super) struct Intent {
    pub(super) target: usize,
    pub(super) incoming_text: bool,
    pub(super) main: bool,
    link: Option<Arc<str>>,
    extras: Option<Values>,
}

impl Intent {
    // Notification taps may only navigate to a verified, explicit local
    // class. No extras, launch data or implicit redirects are accepted.
    pub(super) fn plain_target(&self) -> Option<usize> {
        (!self.main && !self.incoming_text && self.link.is_none() && self.extras.is_none())
            .then_some(self.target)
    }

    pub(super) fn new(target: usize) -> Self {
        Self {
            target,
            incoming_text: false,
            main: false,
            link: None,
            extras: None,
        }
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Start(Intent),
    View(Arc<str>),
    ShareText(ShareText),
    Download(Download),
    ReviewArchive,
    Files { finished: bool },
    Finish,
}

// A mutable Android intent exists only inside the current callback.
// startActivity freezes its values, not an index into this table.
pub(super) enum Draft {
    InstallStatus(bool),
    Local(Intent),
    Files(documents::Files),
    Capture,
    Archive {
        bound: bool,
    },
    Media(Option<&'static str>),
    // No directory, persistent permission or implicit chooser wrapping.
    TextDocument {
        mime: Option<&'static str>,
        openable: bool,
    },
    Send(share::Outgoing),
    // Android wraps the source Intent. Resolve it again at startActivity.
    Chooser(chooser::Chooser),
    Web {
        view: bool,
        data: Option<Arc<str>>,
        scope: WebScope,
    },
}

impl Draft {
    fn freeze(&self) -> Result<Action> {
        match self {
            Self::Send(request) => Ok(Action::ShareText(request.payload()?.clone())),
            Self::Archive { bound: true } => Ok(Action::ReviewArchive),
            Self::Files(request) if request.resolved() => Ok(Action::Files { finished: false }),
            Self::Local(target) => Ok(Action::Start(target.clone())),
            Self::Web {
                view: true,
                data: Some(url),
                ..
            } => Ok(Action::View(Arc::clone(url))),
            _ => Err(Bad),
        }
    }
}

impl Intent {
    fn shared(p: &Program, text: &str) -> Result<Self> {
        if text.trim().is_empty() || !preferences::plain(text) {
            return Err(Error::State);
        }
        let mut intent = Intent::new(p.entry);
        intent.incoming_text = true;
        intent.extras = Some(BTreeMap::from([(
            String::from(share::EXTRA_TEXT),
            Some(Scalar::Text(String::from(text))),
        )]));
        Ok(intent)
    }
}

impl Activity {
    pub(crate) fn receive_text(p: Program, text: &str) -> Result<Self> {
        let intent = Intent::shared(&p, text)?;
        Self::open(p, Preferences::default(), intent)
    }

    pub(crate) fn send_text(p: &Program, text: &str) -> Result<crate::TextReply> {
        let intent = Intent::shared(p, text)?;
        let state = State::begin(p, intent, Preferences::default(), None, None)?;
        // Headless handlers must complete synchronously without redirecting
        // to another application, opening a UI or mutating persistent state.
        if !matches!(state.pending, Some(Action::Finish)) || state.content.is_some() {
            return Err(Error::Framework);
        }
        if let Some(value) = &state.private_clip
            && !preferences::plain(value)
        {
            return Err(Error::State);
        }
        Ok(crate::TextReply {
            message: state.toast,
            text: state.private_clip,
        })
    }

    /// Number of screens, including the visible one. No cross-app stack.
    pub fn depth(&self) -> usize {
        if self.closed {
            0
        } else {
            self.history.len() + 1
        }
    }

    /// Finish the child, restore the parent and deliver its restart callbacks.
    /// Returns false at the root, where the caller handles app dismissal.
    pub fn back(&mut self) -> Result<bool> {
        if self.dismiss_picker()? {
            return Ok(true);
        }
        if self.history.is_empty() || self.closed {
            return Ok(false);
        }
        let mut child = self.state.clone();
        child.background(&self.program, true)?;
        self.resume(child.preferences, child.private_clip, child.contexts, child.numbers)?;
        Ok(true)
    }

    fn resume(
        &mut self,
        prefs: Preferences,
        clip: Option<String>,
        contexts: contexts::Slots,
        numbers: numbers::Values,
    ) -> Result<()> {
        // Publish the stack pop only if the parent callbacks and view tree
        // succeed. A failed restart must leave the child and history intact.
        let mut state = self.history.last().ok_or(Bad)?.clone();
        state.revoke_archive();
        state.preferences = prefs;
        state.private_clip = clip;
        state.contexts = contexts;
        state.numbers = numbers;
        state.foreground(&self.program, true)?;
        let (views, title) = state.visible(&self.program)?;
        self.history.pop();
        self.state = state;
        self.views = views;
        self.title = title;
        Ok(())
    }

    pub(super) fn publish(&mut self, mut state: State) -> Result<()> {
        if state.pending.is_some() {
            if state.camera.pending.is_some() || state.notices.prompt.is_some() || state.media.is_some() {
                return Err(Bad);
            }
            state.background(&self.program, matches!(state.pending, Some(Action::Finish)))?;
            state.revoke_archive();
            state.camera = Default::default();
            state.notices.leave();
            state.media_view = None;
        }
        match state.pending.take() {
            // Only foreground taps may consume external requests. Never queue a redirect
            // from another event for a later, unrelated user gesture.
            Some(
                Action::ReviewArchive
                | Action::View(_)
                | Action::ShareText(_)
                | Action::Download(_)
                | Action::Files { .. },
            ) => {
                return Err(Bad);
            }
            Some(Action::Finish) if !self.history.is_empty() => {
                return self.resume(
                    state.preferences,
                    state.private_clip,
                    state.contexts,
                    state.numbers,
                );
            }
            Some(Action::Finish) => {
                self.closed = true;
                self.state = state;
                self.views.clear();
                self.title.clear();
                return Ok(());
            }
            Some(Action::Start(intent)) => {
                // A suspended listener would miss writes by the next
                // Activity. Require an explicit unregister before nesting.
                if state.preference_listeners.contains(&true) {
                    return Err(Error::Framework);
                }
                if self.depth() >= MAX_DEPTH {
                    return Err(Error::Budget);
                }
                // Parent fields are local. Preferences and private clipboard
                // move to the foreground Activity, including the save stamp.
                // Only the foreground copy of the context slots is live.
                state.visible(&self.program)?;
                let next = State::begin(
                    &self.program,
                    intent,
                    core::mem::take(&mut state.preferences),
                    state.private_clip.take(),
                    Some((state.contexts, state.numbers.clone())),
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
    // A short Application bootstrap shares one protected execution root
    // and one decreasing step count. Other resources and opaque handles
    // are local to each callback, including its editors and string slots.
    pub(super) fn next_application_phase(self, state: &State, steps: usize) -> Result<Self> {
        if steps > STEPS {
            // Preserve the per-callback limits of longer programs. Release
            // the old address space before the next phase can acquire one.
            drop(self);
            return Self::new(state);
        }
        Ok(Self {
            steps: self.steps,
            #[cfg(any(
                test,
                target_os = "uefi",
                all(target_os = "none", target_arch = "aarch64")
            ))]
            executor: self.executor,
            #[cfg(test)]
            reservation: self.reservation,
            ..Self::new(state)?
        })
    }

    // A callback handling a grant, watcher or configuration change cannot
    // reuse a tap to open another external dialog.
    pub(super) fn has_foreground_gesture(&self) -> bool {
        self.gesture
            && self.transfer.is_none()
            && !self.selected
            && !self.watching
            && self.configuration.is_none()
            && self.phase.is_none()
            && self.recreating.is_none()
    }

    pub(super) fn allocate_intent(&mut self) -> Result<Value> {
        let index = self.intents.len();
        if index >= MAX_INTENTS {
            return Err(Error::Budget);
        }
        self.intents.push(None);
        Ok(Value::Intent(index as u8))
    }

    pub(super) fn uri(&self, value: Value) -> Result<Arc<str>> {
        let Value::Uri(at) = value else {
            return Err(Bad);
        };
        self.uris.get(usize::from(at)).cloned().ok_or(Bad)
    }
}

impl State {
    fn initial_state(
        p: &Program,
        intent: Intent,
        preferences: Preferences,
        private_clip: Option<String>,
        running: Option<(contexts::Slots, numbers::Values)>,
    ) -> Result<Self> {
        let screen = *p.screens.get(&intent.target).ok_or(Bad)?;
        Ok(Self {
            fragments: Default::default(),
            clocks: Default::default(),
            groups: Default::default(),
            regex: Default::default(),
            custom_view: None,
            graphics: Default::default(),
            provider: p.provider.as_ref().map(|provider| {
                if running.is_some() {
                    factory::ProviderPhase::Ready
                } else if provider.clinit.is_some() {
                    factory::ProviderPhase::Initializing
                } else {
                    factory::ProviderPhase::Pending
                }
            }),
            factory: p.factory.as_ref().map(|_| {
                if running.is_none() {
                    factory::Phase::Cold
                } else {
                    factory::Phase::Ready
                }
            }),
            instances: Vec::new(),
            vectors: vectors::Store::default(),
            listener_owner: (!p.listeners.is_empty()).then(|| Arc::new(())),
            shared_tasks: Vec::new(),
            // A child can use a published Application Handler. Its messages
            // still belong to this screen and are never copied from a parent.
            main_queue: looper::Queue::new(
                running
                    .as_ref()
                    .map_or(0, |(_, fields)| fields.last_handler()),
            ),
            web: Default::default(),
            camera: Default::default(),
            notices: Default::default(),
            sensors: sensors::Session::new(p.sensor_source.filter(|_| {
                running.is_none() && !intent.incoming_text && intent.target == p.entry
            })),
            vibration: None,
            effect_serial: 0,
            media: None,
            media_view: None,
            keys: Default::default(),
            configured: p.viewport,
            screen,
            intent,
            pending: None,
            tickets: Default::default(),
            fields: vec![Value::Int(0); p.fields.len()],
            contexts: running
                .as_ref()
                .map(|(slots, _)| *slots)
                .unwrap_or_default(),
            numbers: numbers::Values::new(p, running.as_ref().map(|(_, values)| values))?,
            preferences,
            stores: Vec::new(),
            preference_listeners: Default::default(),
            objects: Vec::new(),
            inputs: Vec::new(),
            private_clip,
            toast: None,
            toast_count: 0,
            content: None,
            title: None,
            no_title: false,
            theme: p.resources.initial_theme(screen.manifest_slot),
            initialized: false,
            // A nested Activity shares its existing bound Application.
            // Without an override the platform binds the base context.
            application_creating: false,
            application_bound: running.is_some()
                || p.application
                    .as_ref()
                    .is_none_or(|app| app.attach.is_none()),
            attached: false,
            created: false,
            resumed: false,
            keep_screen_on: false,
            brightness: Default::default(),
        })
    }

    pub(super) fn begin(
        p: &Program,
        intent: Intent,
        preferences: Preferences,
        private_clip: Option<String>,
        running: Option<(contexts::Slots, numbers::Values)>,
    ) -> Result<Self> {
        Self::begin_with_state(p, intent, preferences, private_clip, running, None)
    }

    pub(super) fn begin_with_state(
        p: &Program,
        intent: Intent,
        preferences: Preferences,
        private_clip: Option<String>,
        running: Option<(contexts::Slots, numbers::Values)>,
        saved: Option<(Values, Option<u32>)>,
    ) -> Result<Self> {
        let fresh_process = running.is_none();
        if fresh_process && saved.is_some() {
            return Err(Bad);
        }
        let mut state = Self::initial_state(p, intent, preferences, private_clip, running)?;
        let screen = state.screen;
        // Nested intents share the running Application. Only a fresh
        // package entry may run bootstrap code, including a cold relaunch.
        if fresh_process && (p.factory.is_some() || p.application.is_some() || p.provider.is_some())
        {
            let mut budget = Budget::new(&state)?;
            if let Some(factory) = &p.factory {
                let frame = Frame::new(p, factory.init, &[Value::Factory])?;
                if state.run(p, frame, &mut budget)?.is_some()
                    || state.factory != Some(factory::Phase::Ready)
                {
                    return Err(Bad);
                }
                budget = budget.next_application_phase(
                    &state,
                    p.application.as_ref().map_or(0, |app| app.steps),
                )?;
            }
            state.instantiate(p, crate::dex::Component::Application, &mut budget)?;
            let steps = p.application.as_ref().map_or(0, |app| app.steps);
            if let Some(id) = p.application.as_ref().and_then(|app| app.attach) {
                budget = budget.next_application_phase(&state, steps)?;
                let frame = Frame::new(p, id, &[Value::Application, Value::BaseContext])?;
                state.run(p, frame, &mut budget)?;
                if !state.application_bound {
                    return Err(Bad);
                }
            }
            if p.provider.is_some() {
                budget = state.start_provider(p, budget, steps)?;
            }
            if let Some(id) = p.application.as_ref().and_then(|app| app.create) {
                budget = budget.next_application_phase(&state, steps)?;
                let frame = Frame::new(p, id, &[Value::Application])?;
                state.run(p, frame, &mut budget)?;
            }
            state.application_creating = false;
            state.numbers.publish(p)?;
        }
        {
            let mut budget = Budget::new(&state)?;
            budget.recreating = saved.as_ref().map(|_| saved::Step::Constructor);
            state.instantiate(p, crate::dex::Component::Activity, &mut budget)?;
        }
        // Android attaches the Application after construction and before
        // entering onCreate, even if onCreate has not called super yet.
        if !state.initialized {
            return Err(Bad);
        }
        state.attached = true;
        let fresh = fresh_process && state.toast.is_none() && state.pending.is_none();
        if let Some((values, orientation)) = saved {
            // The task, not the application Bundle, owns the runtime orientation.
            // Reapply it before onCreate without mutating the manifest template.
            state.screen.orientation = orientation;
            state.restore_window(p, values)?;
            return Ok(state);
        }
        state.event(p, screen.create, &[Value::This, Value::Int(0)])?;
        state.select_initial(p)?;
        // onCreate redirects would recursively consume budgets without input.
        match state.pending {
            None => state.foreground(p, false)?,
            Some(Action::Finish) if state.intent.incoming_text => {}
            // A plain MAIN launch may show one message and finish during
            // onCreate. No visible tree, request or persistent change can
            // escape on this path. The shell drops the Activity immediately.
            Some(Action::Finish) if fresh && state.finished_message(p) => {}
            // A headless launcher may finish with a request to ask the
            // user to open Files. No other action or data can follow it.
            Some(Action::Files { finished: true })
                if state.intent.target == p.entry
                    && !state.intent.incoming_text
                    && state.intent.link.is_none()
                    && state.created
                    && state.content.is_none()
                    && state.camera.pending.is_none()
                    && state.media.is_none()
                    && state.private_clip.is_none()
                    && state.toast.is_none() => {}
            _ => return Err(Bad),
        }
        Ok(state)
    }

    fn finished_message(&self, p: &Program) -> bool {
        self.created
            && self.intent.target == p.entry
            && self.intent.main
            && !self.intent.incoming_text
            && self.intent.link.is_none()
            && self.intent.extras.is_none()
            && self.toast_count == 1
            && self.toast.is_some()
            && self.content.is_none()
            && self.camera.pending.is_none()
            && self.media.is_none()
            && self.web.node.is_none()
            && self.private_clip.is_none()
            && !self.preferences.dirty
            && self.preferences.cache.is_empty()
    }

    pub(super) fn start_intent(&mut self, p: &Program, id: u8, b: &mut Budget) -> Result<()> {
        if !self.created
            || self.pending.is_some()
            || self.camera.pending.is_some()
            || self.media.is_some()
        {
            return Err(Bad);
        }
        let intent = b.launch_target(id)?;
        if matches!(intent, Draft::Archive { .. }) {
            self.check_review(p, b)?;
        }
        let action = intent.freeze()?;
        if matches!(action, Action::ShareText(_)) {
            self.authorize_share(b)?;
        } else if matches!(action, Action::View(_)) {
            if !b.has_foreground_gesture() {
                return Err(Bad);
            }
            b.gesture = false;
        }
        self.pending = Some(action);
        Ok(())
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
            (Bundle(action), _) => return self.bundle_call(p, action, args, b),
            (CreateChooser, Value::Intent(i)) => self.create_chooser(p, b, i, arg(1)?)?,
            (SetType | SetClassName | SetData | PutText | PutSequence, Value::Intent(i))
                if matches!(b.intents.get(usize::from(i)), Some(Some(Draft::Send(_)))) =>
            {
                self.edit_send(p, b, i, op, args)?;
                receiver
            }
            (SetAction, Value::Intent(i)) if arg(1)?.string_ref(p, self)? == share::SEND => {
                let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                if !matches!(
                    slot,
                    Some(Draft::Web {
                        view: false,
                        data: None,
                        scope: WebScope::Plain
                    })
                ) {
                    return Err(Bad);
                }
                *slot = Some(Draft::Send(Default::default()));
                receiver
            }
            (AddFlags, Value::Intent(i))
                if matches!(
                    b.intents.get(usize::from(i)),
                    Some(Some(Draft::Archive { bound: true }))
                ) =>
            {
                self.check_review(p, b)?;
                // FLAG_GRANT_READ_URI_PERMISSION. No write or persistent grants.
                if arg(1)? != Value::Int(1) {
                    return Err(Bad);
                }
                receiver
            }
            (SetData | SetDataType, Value::Intent(i)) if arg(1)? == Value::ArchiveUri => {
                self.check_review(p, b)?;
                if op == SetDataType && arg(2)?.string_ref(p, self)? != APK_MIME {
                    return Err(Bad);
                }
                let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                if !matches!(
                    slot,
                    Some(
                        Draft::Archive { bound: false }
                            | Draft::Web {
                                view: true,
                                data: None,
                                scope: WebScope::Plain
                            }
                    )
                ) {
                    return Err(Bad);
                }
                *slot = Some(Draft::Archive { bound: true });
                receiver
            }
            (Copy, _) => {
                b.copy_intent(args)?;
                return Ok(None);
            }
            (SetPackage, Value::Intent(i))
                if matches!(
                    b.intents.get(usize::from(i)),
                    Some(Some(Draft::InstallStatus(false)))
                ) =>
            {
                if arg(1)?.string_ref(p, self)? != p.package_name.as_str()
                    || !b.install.may_address()
                {
                    return Err(Bad);
                }
                b.intents[usize::from(i)] = Some(Draft::InstallStatus(true));
                receiver
            }
            (BuildRoot | BuildDocument | Resolve | LaunchIntent | SetPackage | AddFlags, _)
            | (UriText, Value::Document(_)) => return self.document_call(p, op, args, b),
            (SetDataType, _) if matches!(args.get(1), Some(Value::Document(_))) => {
                return self.document_call(p, op, args, b);
            }
            (PutFlag, Value::Intent(i))
                if matches!(b.intents.get(usize::from(i)), Some(Some(Draft::Media(_)))) =>
            {
                // These are chooser preferences. A provider may return a single
                // Uri even when the caller permits more. Neither hint adds
                // directories, persistent rights or an extra result.
                let [_, key, Value::Int(0 | 1)] = args else {
                    return Err(Bad);
                };
                let key = key.string_ref(p, self)?;
                b.charge(key.len())?;
                if !matches!(
                    key.as_ref(),
                    "android.intent.extra.ALLOW_MULTIPLE" | "android.content.extra.SHOW_ADVANCED"
                ) {
                    return Err(Bad);
                }
                receiver
            }
            (PutFlag, Value::Intent(i))
                if matches!(b.intents.get(usize::from(i)), Some(Some(Draft::Files(_)))) =>
            {
                return self.document_call(p, op, args, b);
            }
            (ParseUri, value) if value.matches(Field::String) && value != Value::Int(0) => {
                if b.uris.len() >= MAX_INTENTS {
                    return Err(Error::Budget);
                }
                let raw = value.string_ref(p, self)?;
                if raw.len() > uri::LIMIT {
                    return Err(Error::Limit);
                }
                b.charge(raw.len())?;
                let at = b.uris.len();
                b.uris.push(Arc::from(raw.as_ref()));
                Value::Uri(at as u8)
            }
            (ReadData, Value::Selection) if b.archive.is_some() => Value::ArchiveUri,
            (ReadData, Value::Selection) if b.transfer.is_some() => {
                Value::Transfer(drops::Ref::Uri)
            }
            (ReadType, Value::Selection) => Value::Platform(b.transfer.as_ref().ok_or(Bad)?.mime),
            (SetType | AddCategory, Value::Intent(i)) => {
                let [_, value] = args else { return Err(Bad) };
                let value = value.string_ref(p, self)?;
                b.charge(value.len())?;
                match (op, b.intents.get_mut(usize::from(i)).ok_or(Bad)?) {
                    (SetType, Some(Draft::Media(mime))) => {
                        *mime = Some(content::requested(&value)?)
                    }
                    (AddCategory, Some(Draft::Media(_))) if value == content::OPENABLE => {}
                    (AddCategory, Some(Draft::TextDocument { openable, .. }))
                        if value == content::OPENABLE =>
                    {
                        *openable = true
                    }
                    (SetType, Some(Draft::TextDocument { mime, .. })) => {
                        let kind = content::requested(&value)?;
                        if !kind.starts_with("text/") {
                            return Err(Error::Framework);
                        }
                        *mime = Some(kind);
                    }
                    (AddCategory, Some(Draft::Web { scope, data, .. }))
                        if value == external::BROWSABLE =>
                    {
                        *scope = scope.link_only(data.as_deref())?;
                    }
                    _ => return Err(Bad),
                }
                receiver
            }
            (StartForResult, Value::This) => {
                self.start_for_result(p, b, arg(1)?, arg(2)?)?;
                return Ok(None);
            }
            (InitView | InitAction | InitEmpty, Value::Intent(i)) => {
                if op == InitAction
                    && p.install_declared
                    && b.has_foreground_gesture()
                    && b.install.may_address()
                    && arg(1)?.string_ref(p, self)?
                        .strip_prefix(p.package_name.as_str())
                        .and_then(|x| x.strip_prefix('.'))
                        .is_some_and(|x| {
                            !x.is_empty() && x.len() <= 128
                                && x.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
                        })
                {
                    let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                    if slot.is_some() {
                        return Err(Bad);
                    }
                    *slot = Some(Draft::InstallStatus(false));
                    return Ok(None);
                }
                if op == InitAction && arg(1)?.string_ref(p, self)? == share::SEND {
                    let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                    if slot.is_some() {
                        return Err(Bad);
                    }
                    *slot = Some(Draft::Send(Default::default()));
                    return Ok(None);
                }
                if op == InitAction && arg(1)?.string_ref(p, self)? == documents::BROWSE {
                    let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                    if slot.is_some() {
                        return Err(Bad);
                    }
                    *slot = Some(Draft::Files(documents::Files::browse()));
                    return Ok(None);
                }
                if op == InitAction
                    && let Some(draft) = match arg(1)?.string_ref(p, self)?.as_ref() {
                        content::ACTION => Some(Draft::Media(None)),
                        content::OPEN_DOCUMENT => Some(Draft::TextDocument {
                            mime: None,
                            openable: false,
                        }),
                        _ => None,
                    }
                {
                    let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                    if slot.is_some() {
                        return Err(Bad);
                    }
                    *slot = Some(draft);
                    return Ok(None);
                }
                if op == InitAction
                    && arg(1)?.string_ref(p, self)? == "android.media.action.IMAGE_CAPTURE"
                {
                    let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                    if slot.is_some() {
                        return Err(Bad);
                    }
                    *slot = Some(Draft::Capture);
                    return Ok(None);
                }
                let view = op != InitEmpty;
                if view {
                    let action = arg(1)?.string_ref(p, self)?;
                    let bound = op == InitView && arg(2)? == Value::ArchiveUri;
                    if action == "android.intent.action.INSTALL_PACKAGE"
                        || (action == "android.intent.action.VIEW" && bound)
                    {
                        self.check_review(p, b)?;
                        let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                        if slot.is_some() || (op == InitView && !bound) {
                            return Err(Bad);
                        }
                        *slot = Some(Draft::Archive { bound });
                        return Ok(None);
                    }
                }
                if view && arg(1)?.string_ref(p, self)? != "android.intent.action.VIEW" {
                    return Err(Bad);
                }
                let data = if op == InitView {
                    Some(b.uri(arg(2)?)?)
                } else {
                    None
                };
                let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                *slot = Some(Draft::Web {
                    view,
                    data,
                    scope: WebScope::Plain,
                });
                return Ok(None);
            }
            (SetAction | SetData | SetDataType, Value::Intent(i)) => {
                let uri = if op == SetAction {
                    if arg(1)?.string_ref(p, self)? != "android.intent.action.VIEW" {
                        return Err(Bad);
                    }
                    None
                } else {
                    // This is a navigation hint, never authority to install.
                    if op == SetDataType
                        && arg(2)?.string_ref(p, self)? != "application/vnd.android.package-archive"
                    {
                        return Err(Bad);
                    }
                    Some(b.uri(arg(1)?)?)
                };
                let Some(Draft::Web { view, data, scope }) =
                    b.intents.get_mut(usize::from(i)).ok_or(Bad)?
                else {
                    return Err(Bad);
                };
                if let Some(url) = uri {
                    *scope = scope.with_data(&url, op == SetDataType)?;
                    *data = Some(url);
                } else {
                    *view = true;
                }
                receiver
            }
            (Current, Value::This) => Value::CurrentIntent,
            (ReadAction, Value::BatterySnapshot(_)) => Value::Platform(power::ACTION),
            (ReadInt | ReadFlag | ReadText | Contains, Value::BatterySnapshot(snapshot)) => {
                let key = self.name(p, arg(1)?, b)?;
                power::extra(snapshot, op, &key, args.get(2).copied())?
            }
            (ReadAction, Value::CurrentIntent) if self.intent.link.is_some() => {
                Value::Platform("android.intent.action.VIEW")
            }
            (ReadAction, Value::CurrentIntent) if self.intent.main => {
                Value::Platform("android.intent.action.MAIN")
            }
            (ReadAction | ReadType, Value::CurrentIntent) if self.intent.incoming_text => {
                let value = if op == ReadAction {
                    share::SEND
                } else {
                    share::PLAIN
                };
                b.charge(value.len())?;
                self.keep_text(value, &mut b.live)?
            }
            (ReadData, Value::CurrentIntent) => {
                if let Some(raw) = &self.intent.link {
                    let at = b.uris.len();
                    if at >= MAX_INTENTS {
                        return Err(Error::Budget);
                    }
                    b.charge(raw.len())?;
                    b.uris.push(Arc::clone(raw));
                    Value::Uri(at as u8)
                } else {
                    Value::Int(0)
                }
            }
            (ReadUri(part), Value::Uri(_)) => {
                let raw = b.uri(receiver)?;
                b.charge(raw.len())?;
                let key = if part == crate::dex::UriPart::Parameter {
                    let key = arg(1)?.string_ref(p, self)?;
                    b.charge(key.len())?;
                    Some(uri::encode(key.as_ref())?)
                } else {
                    None
                };
                if let Some(value) = uri::read(&raw, part, key.as_deref())? {
                    b.charge(value.len())?;
                    self.keep_text(&value, &mut b.live)?
                } else {
                    Value::Int(0)
                }
            }
            (EncodeUri | DecodeUri, Value::Int(0)) => Value::Int(0),
            (EncodeUri | DecodeUri, value) if value.matches(Field::String) => {
                let raw = value.string_ref(p, self)?;
                b.charge(raw.len())?;
                let result = if op == EncodeUri {
                    uri::encode(raw.as_ref())?
                } else {
                    uri::decode(raw.as_ref(), false)?
                };
                b.charge(result.len())?;
                self.keep_text(&result, &mut b.live)?
            }
            (UriText, Value::Uri(_)) => {
                let value = b.uri(receiver)?;
                b.charge(value.len())?;
                self.keep_text(&value, &mut b.live)?
            }
            (Init, Value::Intent(i)) if matches!(arg(1)?, Value::This | Value::Application) => {
                let Value::Class(ClassId::Activity(target)) = arg(2)? else {
                    return Err(Bad);
                };
                let slot = b.intents.get_mut(usize::from(i)).ok_or(Bad)?;
                if slot.is_some() || !p.screens.contains_key(&target) {
                    return Err(Bad);
                }
                *slot = Some(Draft::Local(Intent::new(target)));
                return Ok(None);
            }
            (Finish, Value::This)
                if matches!(self.pending, Some(Action::Files { finished: false })) =>
            {
                self.pending = Some(Action::Files { finished: true });
                return Ok(None);
            }
            (Start, Value::This) => {
                let Value::Intent(id) = arg(1)? else {
                    return Err(Bad);
                };
                self.start_intent(p, id, b)?;
                return Ok(None);
            }
            (Finish, Value::This)
                if self.created
                    && self.pending.is_none()
                    && self.camera.pending.is_none()
                    && self.media.is_none() =>
            {
                self.pending = Some(Action::Finish);
                return Ok(None);
            }
            (PutInt | PutFlag | PutText | PutSequence, Value::Intent(i)) => {
                let key = self.name(p, arg(1)?, b)?;
                let value = match op {
                    PutInt => Some(Scalar::Integer(arg(2)?.int()?)),
                    PutFlag if matches!(arg(2)?, Value::Int(0 | 1)) => {
                        Some(Scalar::Flag(arg(2)?.int()? != 0))
                    }
                    PutText | PutSequence if arg(2)? == Value::Int(0) => None,
                    PutText | PutSequence if arg(2)?.matches(Field::String) => {
                        let text = arg(2)?.text(p, self)?;
                        if !preferences::plain(&text) {
                            return Err(Error::Limit);
                        }
                        b.charge(text.len())?;
                        Some(Scalar::Text(text))
                    }
                    _ => return Err(Bad),
                };
                let values = b.local_intent(i)?.extras.get_or_insert_with(Values::new);
                bundle::insert(values, key, value)?;
                receiver
            }
            (ReadInt | ReadFlag | ReadText | Contains, _) => {
                let key = self.name(p, arg(1)?, b)?;
                let intent = self.intent_for(receiver, b)?;
                let extra = intent.extras.as_ref().and_then(|v| v.get(&key));
                match (op, extra.and_then(Option::as_ref)) {
                    (Contains, _) => Value::Int(i32::from(extra.is_some())),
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
mod epoch_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;

    const JOT: &[u8] = include_bytes!("../../tests/jot/Jot.apk");

    #[test]
    fn bootslots_screen_preserves_owner_and_context_before_the_real_super() {
        use crate::dex::{Call, SlotType};
        let pkg = Package::inspect(include_bytes!("../../tests/bootslots/BootSlots.apk").to_vec())
            .unwrap();
        pkg.installable().unwrap();
        let p = pkg.program.as_ref().unwrap();
        let app = p.application.as_ref().unwrap();
        let create = app.create.unwrap();
        let field = |kind| {
            p.fields
                .iter()
                .position(|f| *f == Field::ApplicationSlot(kind))
                .unwrap() as u16
        };
        let instance = field(SlotType::Instance);
        let context = field(SlotType::Context);
        let helper = p
            .fields
            .iter()
            .position(|f| *f == Field::AppContext)
            .unwrap() as u16;
        let fresh = || {
            State::initial_state(p, Intent::new(p.entry), Default::default(), None, None).unwrap()
        };
        let mut state = fresh();
        let mut frame = Frame::new(p, create, &[Value::Application]).unwrap();
        assert!(
            state
                .static_context(p, &mut frame, instance, 1, true)
                .is_err()
        );
        frame.ip = 2;
        assert!(
            state
                .static_context(p, &mut frame, instance, 0, false)
                .is_err()
        );
        frame.ip = 1;
        for invalid in [
            Value::This,
            Value::Int(0),
            Value::BaseContext,
            Value::Int(1),
        ] {
            frame.put(1, invalid);
            assert!(
                state
                    .static_context(p, &mut frame, instance, 1, true)
                    .is_err()
            );
        }
        assert_eq!(state.contexts.load(instance), Ok(Value::Int(0)));
        frame.put(1, Value::Application);
        assert!(
            state
                .static_context(p, &mut frame, context, 1, true)
                .is_err()
        );
        state
            .static_context(p, &mut frame, instance, 1, true)
            .unwrap();
        frame.ip = 2;
        state
            .static_context(p, &mut frame, instance, 0, false)
            .unwrap();
        let actor = frame.get(0).unwrap();
        assert_eq!(actor, Value::Application);
        let mut budget = Budget::new(&state).unwrap();
        let value = state
            .platform(p, Call::ApplicationContext, &[actor], &mut budget)
            .unwrap()
            .unwrap();
        frame.put(0, value);
        frame.ip = 5;
        state
            .static_context(p, &mut frame, context, 0, true)
            .unwrap();
        frame.ip = 8;
        frame.put(0, Value::Int(0));
        state
            .static_context(p, &mut frame, context, 0, false)
            .unwrap();
        assert_eq!(frame.get(0), Ok(Value::Application));
        assert_eq!(state.contexts.load(helper), Ok(Value::Int(0)));
        assert_eq!(fresh().contexts.load(instance), Ok(Value::Int(0)));
        assert_eq!(fresh().contexts.load(context), Ok(Value::Int(0)));
        assert_eq!(app.super_ip(Call::AppCreate), 9);
        for ip in [1, 5, 8, 10] {
            assert!(
                state
                    .application_super(p, Call::AppCreate, create, ip, &[actor])
                    .is_err()
            );
        }
        assert!(
            state
                .application_super(p, Call::AppCreate, create, 9, &[Value::This])
                .is_err()
        );
        state
            .application_super(p, Call::AppCreate, create, 9, &[actor])
            .unwrap();
        state.attached = true;
        assert!(
            state
                .static_context(p, &mut frame, context, 0, false)
                .is_err()
        );
    }

    #[test]
    fn relocated_listener_binds_only_its_live_activity_without_running_apk() {
        let pkg =
            Package::inspect(include_bytes!("../../tests/capture/Capture.apk").to_vec()).unwrap();
        pkg.installable().unwrap();
        let p = pkg.program.as_ref().unwrap();
        let create = || {
            let mut s =
                State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None)
                    .unwrap();
            s.framework(p, Call::BaseInit, &[Value::This], &mut 0)
                .unwrap();
            s.attached = true;
            s.framework(p, Call::BaseCreate, &[Value::This, Value::Int(0)], &mut 0)
                .unwrap();
            s.objects.push(Object::new(Node::Button));
            s.framework(
                p,
                Call::Construct(Node::Button),
                &[Value::Object(0), Value::This],
                &mut 0,
            )
            .unwrap();
            s
        };
        let mut state = create();
        let mut b = Budget::new(&state).unwrap();
        let (&id, def) = p.listeners.iter().next().unwrap();
        let slot = b.listener_slot(id, None).unwrap();
        let click = [Value::Object(0), slot];
        assert!(state.set_click(&click, &b).is_err());
        for wrong in [Value::Object(0), Value::Application, Value::Int(0)] {
            assert!(b.bind_listener(p, &state, id, &[slot, wrong]).is_err());
        }
        b.bind_listener(p, &state, id, &[slot, Value::This])
            .unwrap();
        assert!(matches!(
            b.captured(slot, id, def.captures[0].0),
            Ok(Value::This)
        ));
        assert!(
            b.bind_listener(p, &state, id, &[slot, Value::This])
                .is_err()
        );
        state.set_click(&click, &b).unwrap();
        let mut other = create();
        assert!(other.set_click(&click, &b).is_err());
        drop(state);
        assert!(other.set_click(&click, &b).is_err());
    }

    #[test]
    fn signed_loader_bootstrap_requires_super_before_the_first_activity_without_running_apk() {
        use Call::{AppAttach, ClassName, GetClassLoader, LoadClass};
        use Value::{Application, BaseContext, PackageLoader, This};
        let package = |bytes: &[u8]| {
            let p = Package::inspect(bytes.to_vec()).unwrap();
            p.installable().unwrap();
            p
        };
        let initial = |p: &Program| {
            State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None)
                .unwrap()
        };
        let launch = package(include_bytes!("../../tests/launchcount/LaunchCount.apk"));
        let p = launch.program.as_ref().unwrap();
        let mut state = initial(p);
        let mut b = Budget::new(&state).unwrap();
        for caller in [Application, BaseContext, This] {
            assert!(
                state
                    .platform(p, GetClassLoader, &[caller], &mut b)
                    .is_err()
            );
        }
        let method = p.application.as_ref().unwrap().attach.unwrap();
        let args = [Application, BaseContext];
        assert!(
            state
                .application_super(p, AppAttach, method, 2, &args)
                .is_err()
        );
        assert!(
            state
                .application_super(p, AppAttach, method, 1, &[Application, This])
                .is_err()
        );
        assert!(!state.application_bound);
        state
            .application_super(p, AppAttach, method, 1, &args)
            .unwrap();
        assert!(
            state
                .application_super(p, AppAttach, method, 1, &args)
                .is_err()
        );
        for caller in [Application, BaseContext] {
            assert_eq!(
                state.platform(p, GetClassLoader, &[caller], &mut b),
                Ok(Some(PackageLoader))
            );
        }
        assert!(state.platform(p, GetClassLoader, &[This], &mut b).is_err());
        assert!(!state.attached);

        let lookup = package(include_bytes!("../../tests/classpath/ClassPath.apk"));
        let p = lookup.program.as_ref().unwrap();
        let mut state = initial(p);
        let mut b = Budget::new(&state).unwrap();
        let loader = state
            .platform(p, GetClassLoader, &[Application], &mut b)
            .unwrap()
            .unwrap();
        let name = "dev.orbita.classpath.Helper";
        let key = Value::String(p.strings.iter().position(|s| s == name).unwrap() as u16);
        let class = state
            .platform(p, LoadClass, &[loader, key], &mut b)
            .unwrap()
            .unwrap();
        let result = state
            .platform(p, ClassName, &[class], &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(result.string_ref(p, &state).unwrap(), name);
        for bad in [
            [Application, key],
            [This, key],
            [loader, Value::Int(0)],
            [loader, Value::Platform("android.app.Application")],
        ] {
            assert!(state.platform(p, LoadClass, &bad, &mut b).is_err());
        }
        assert!(!state.attached);
    }

    #[test]
    fn inherited_application_reuses_one_executor_without_extending_its_step_budget() {
        use core::sync::atomic::Ordering;
        let apk = include_bytes!("../../tests/launchbase/LaunchBase.apk");
        for (estimated, starts) in [(84, 3), (STEPS, 3), (STEPS + 1, 5)] {
            let mut package = Package::inspect(apk.to_vec()).unwrap();
            package.installable().unwrap();
            let p = package.program.as_mut().unwrap();
            let app = p.application.as_mut().unwrap();
            assert_eq!(app.steps, 84);
            // Simulate conservative bounds without changing the signed
            // fixture, the method image or the actual execution limit.
            app.steps = estimated;
            let mut activity = package.launch().unwrap();
            let image = |a: &Activity| {
                a.program
                    .image
                    .as_ref()
                    .unwrap()
                    .starts
                    .load(Ordering::Relaxed)
            };
            assert_eq!(image(&activity), starts);
            assert_eq!(activity.views()[1].text, "0");
            activity.click(2).unwrap();
            assert_eq!(image(&activity), starts + 1);
            assert_eq!(activity.views()[1].text, "1");
            // A fresh phase keeps only the executor and remaining fuel.
            let mut b = Budget::new(&activity.state).unwrap();
            b.steps = 7;
            b.gesture = true;
            b.strings = 3;
            let b = b
                .next_application_phase(&activity.state, estimated)
                .unwrap();
            assert_eq!(b.steps, if estimated > STEPS { STEPS } else { 7 });
            assert!(!b.gesture);
            assert_eq!(b.strings, 0);
        }
    }

    #[test]
    fn dex_view_requests_are_consumed_once_by_an_opted_in_tap() {
        let bytes = include_bytes!("../../tests/links/Links.apk");
        let package = Package::inspect(bytes.to_vec()).unwrap();
        assert!(package.info().permissions.is_empty());
        let mut app = package.launch().unwrap();
        let url = "http://10.0.2.2:52720/packages/Transit.apk?lang=ru";
        app.replace_text(1, url).unwrap();
        assert_eq!(app.click(2), Err(Bad));
        assert!(app.state.pending.is_none());
        assert_eq!(app.click_for_link(2).unwrap().as_deref(), Some(url));
        assert!(app.state.pending.is_none());
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[1].text, url);
        assert_eq!(
            app.click_for_link(3).unwrap().as_deref(),
            Some(concat!(
                "https://github.com/Appliberated/HelloWorldSelfAware/releases/download/",
                "v1.1.0/HelloWorldSelfAware-1.1.0-android.apk"
            ))
        );
        // An ordinary explicit start is still local and preserves history.
        let mut jot = jot();
        assert_eq!(jot.click_for_link(2), Ok(None));
        assert_eq!(jot.depth(), 2);
    }

    #[test]
    fn view_has_no_uri_grant_or_unchecked_intent_dispatch() {
        let mut app = jot();
        let mut s = app.state.clone();
        let mut b = Budget::new(&s).unwrap();
        let intent = b.allocate_intent().unwrap();
        let view = Value::Platform("android.intent.action.VIEW");
        let uri = s
            .navigate(
                &app.program,
                Navigation::ParseUri,
                &[Value::Platform("https://example.org/")],
                &mut b,
            )
            .unwrap()
            .unwrap();
        for args in [
            [intent, view, Value::Int(0)],
            [intent, view, Value::Uri(99)],
            [intent, view, Value::Platform("https://example.org/")],
            [intent, Value::Platform("android.intent.action.SEND"), uri],
        ] {
            assert_eq!(
                s.navigate(&app.program, Navigation::InitView, &args, &mut b),
                Err(Bad)
            );
        }
        let args = [intent, view, uri];
        assert_eq!(
            s.navigate(&app.program, Navigation::InitView, &args, &mut b),
            Ok(None)
        );
        assert_eq!(
            s.navigate(&app.program, Navigation::InitView, &args, &mut b),
            Err(Bad)
        );
        assert_eq!(
            s.navigate(
                &app.program,
                Navigation::PutInt,
                &[intent, Value::Platform("x"), Value::Int(2)],
                &mut b
            ),
            Err(Bad)
        );
        let start = [Value::This, intent];
        assert_eq!(
            s.navigate(&app.program, Navigation::Start, &start, &mut b),
            Err(Bad)
        );
        assert!(s.pending.is_none());
        b.gesture = true;
        assert_eq!(
            s.navigate(&app.program, Navigation::Start, &start, &mut b),
            Ok(None)
        );
        assert_eq!(
            s.navigate(&app.program, Navigation::Start, &start, &mut b),
            Err(Bad)
        );
        assert_eq!(app.publish(s), Err(Bad));
        assert!(app.state.pending.is_none());
        assert_eq!(app.depth(), 1);
    }

    #[test]
    fn intent_setters_freeze_the_url_at_start_and_cannot_request_installation() {
        use Navigation::*;
        let app = jot();
        let mut s = app.state.clone();
        let mut b = Budget::new(&s).unwrap();
        b.gesture = true;
        let first = b.allocate_intent().unwrap();
        let second = b.allocate_intent().unwrap();
        let view = Value::Platform("android.intent.action.VIEW");
        let install = Value::Platform("android.intent.action.INSTALL_PACKAGE");
        let apk = Value::Platform("application/vnd.android.package-archive");
        let a = Value::Platform("https://example.org/a.apk");
        let z = Value::Platform("https://example.org/z.apk");
        let mut apply = |op, args: &[Value]| s.navigate(&app.program, op, args, &mut b);
        let a = apply(ParseUri, &[a]).unwrap().unwrap();
        let z = apply(ParseUri, &[z]).unwrap().unwrap();
        assert_eq!(apply(SetAction, &[first, view]), Err(Bad));
        assert_eq!(apply(InitEmpty, &[first]), Ok(None));
        assert_eq!(apply(InitAction, &[first, view]), Err(Bad));
        assert_eq!(apply(InitAction, &[second, install]), Err(Bad));
        assert_eq!(apply(InitAction, &[second, view]), Ok(None));
        assert_eq!(apply(Start, &[Value::This, second]), Err(Bad));
        assert!(matches!(apply(SetData, &[second, a]), Ok(Some(v)) if v == second));
        assert_eq!(apply(SetData, &[first, Value::Uri(42)]), Err(Bad));
        assert_eq!(
            apply(SetDataType, &[first, a, Value::Platform("text/html")]),
            Err(Bad)
        );
        assert!(matches!(apply(SetDataType, &[first, a, apk]), Ok(Some(v)) if v == first));
        assert_eq!(apply(Start, &[Value::This, first]), Err(Bad));
        assert_eq!(apply(SetAction, &[first, install]), Err(Bad));
        assert!(matches!(apply(SetAction, &[first, view]), Ok(Some(v)) if v == first));
        assert_eq!(apply(Start, &[Value::This, first]), Ok(None));
        assert!(matches!(apply(SetData, &[first, z]), Ok(Some(v)) if v == first));
        assert_eq!(apply(Start, &[Value::This, second]), Err(Bad));
        assert!(
            matches!(s.pending, Some(Action::View(ref url)) if &**url == "https://example.org/a.apk")
        );
    }

    #[test]
    fn uri_count_and_bytes_are_bounded_within_the_current_callback() {
        let app = jot();
        let mut state = app.state.clone();
        let mut b = Budget::new(&state).unwrap();
        let get = |s: &mut State, value, b: &mut Budget| {
            s.navigate(&app.program, Navigation::ParseUri, &[value], b)
        };
        assert_eq!(get(&mut state, Value::Int(0), &mut b), Err(Bad));
        state.inputs.push(Arc::from("x".repeat(2049)));
        assert_eq!(get(&mut state, Value::Input(0), &mut b), Err(Error::Limit));
        for i in 0..MAX_INTENTS {
            assert_eq!(
                get(&mut state, Value::Platform("https://example.org"), &mut b),
                Ok(Some(Value::Uri(i as u8)))
            );
        }
        assert_eq!(get(&mut state, Value::Empty, &mut b), Err(Error::Budget));
    }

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

    fn with_completion(shows: usize) -> Program {
        // Test-only host frame. No external APK is run by the host.
        let mut p = Package::inspect(JOT.to_vec()).unwrap().program.unwrap();
        let id = p.methods.len();
        let mut ops = vec![
            Op::Invoke {
                target: Call::BaseCreate,
                argc: 2,
                args: [3, 4, 0, 0, 0],
            },
            Op::Invoke {
                target: Call::ApplicationContext,
                argc: 1,
                args: [3, 0, 0, 0, 0],
            },
            Op::Result(2),
            Op::Platform(0, "Converted"),
            Op::Const(1, 1),
            Op::Invoke {
                target: Call::MakeTextToast,
                argc: 3,
                args: [2, 0, 1, 0, 0],
            },
            Op::Result(0),
        ];
        for _ in 0..shows {
            ops.push(Op::Invoke {
                target: Call::ShowToast,
                argc: 1,
                args: [0; 5],
            });
        }
        ops.push(Op::Invoke {
            target: Call::Navigate(Navigation::Finish),
            argc: 1,
            args: [3, 0, 0, 0, 0],
        });
        ops.push(Op::Return(None));
        p.methods.push(Some(crate::dex::Method {
            pairs: 0,
            guard: None,
            registers: 5,
            params: 2,
            ops,
        }));
        p.screens.get_mut(&p.entry).unwrap().create = id;
        p
    }

    #[test]
    fn launcher_toast_and_finish_returns_one_message_and_no_live_controls() {
        let mut app = Activity::new(with_completion(1), Preferences::default()).unwrap();
        assert_eq!(app.depth(), 0);
        assert!(app.views().is_empty());
        assert!(!app.requests_file_browser() && !app.accepts_drop() && !app.needs_save());
        assert!(app.click(0).is_err());
        let message = app.take_toast().unwrap();
        assert_eq!(message.text, "Converted");
        assert!(message.long);
        assert!(app.take_toast().is_none());
        assert!(!app.back().unwrap());
    }

    #[test]
    fn launcher_toast_requires_a_fresh_main_intent_and_no_hidden_side_effects() {
        for count in [0, 2] {
            assert!(Activity::new(with_completion(count), Preferences::default()).is_err());
        }
        let p = with_completion(1);
        let mut main = Intent::new(p.entry);
        assert!(State::begin(&p, main.clone(), Preferences::default(), None, None).is_err());
        main.main = true;
        assert!(
            State::begin(
                &p,
                main.clone(),
                Preferences::default(),
                Some("hidden".into()),
                None
            )
            .is_err()
        );
        assert!(
            State::begin(
                &p,
                main.clone(),
                Preferences::default(),
                None,
                Some(Default::default())
            )
            .is_err()
        );
        let prefs = Preferences {
            dirty: true,
            ..Preferences::default()
        };
        assert!(State::begin(&p, main.clone(), prefs, None, None).is_err());
        let mut state = State::begin(&p, main, Preferences::default(), None, None).unwrap();
        for changed in 0..7 {
            let mut invalid = state.clone();
            match changed {
                0 => invalid.intent.incoming_text = true,
                1 => invalid.intent.extras = Some(BTreeMap::new()),
                2 => invalid.intent.link = Some(Arc::from("https://example.org")),
                3 => invalid.content = Some(0),
                4 => invalid.web.node = Some(0),
                5 => invalid.created = false,
                _ => invalid.intent.target += 1,
            }
            assert!(!invalid.finished_message(&p));
        }
        state.toast = None;
        assert!(!state.finished_message(&p));
    }

    #[test]
    fn child_initialization_requires_the_parent_to_release_its_executor() {
        let apk = include_bytes!("../../tests/jot/Jot-ids.apk");
        let mut app = Package::inspect(apk.to_vec()).unwrap().launch().unwrap();
        app.replace_text(1, "12 345").unwrap();

        // Replay the old ordering with a live onClick budget. A failed
        // child launch must leave the editor and its unsaved note intact.
        let mut state = app.state.clone();
        let mut budget = Budget::new(&state).unwrap();
        let target = app.views()[2].object;
        let handler = state.object(target).unwrap().listener.as_ref().unwrap();
        let frame = handler
            .frame(&app.program, &state, target, &mut budget)
            .unwrap();
        state.run(&app.program, frame, &mut budget).unwrap();
        assert!(matches!(state.pending, Some(Action::Start(_))));
        assert_eq!(app.publish(state), Err(Bad));
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[1].text, "12 345");
        drop(budget);

        assert_eq!(app.click_for_handoff(2), Ok(None));
        assert_eq!(app.depth(), 2);
        assert_eq!(app.views()[0].text, "12 345");
        assert_eq!(app.views()[1].text, "Characters · 6");
        assert!(!app.needs_save());
    }

    #[test]
    fn non_click_callbacks_can_open_another_screen_after_their_last_frame() {
        let mut app = jot();
        let entry = app.program.entry;
        let child = *app.program.screens.keys().find(|id| **id != entry).unwrap();
        // The same explicit start in callbacks with distinct signatures.
        // v0/v1 are locals, v2 is the Activity receiver for all of them.
        let mut handler = |params, result| {
            let id = app.program.methods.len();
            app.program.methods.push(Some(crate::dex::Method {
                pairs: 0,
                guard: None,
                registers: 2 + params,
                params,
                ops: vec![
                    Op::NewIntent(0),
                    Op::Class(1, ClassId::Activity(child)),
                    Op::Invoke {
                        target: Call::Navigate(Navigation::Init),
                        argc: 3,
                        args: [0, 2, 1, 0, 0],
                    },
                    Op::Invoke {
                        target: Call::Navigate(Navigation::Start),
                        argc: 2,
                        args: [2, 0, 0, 0, 0],
                    },
                    Op::Const(0, 1),
                    Op::Return(result),
                ],
            }));
            id
        };
        let long = handler(2, Some(0));
        let key = handler(3, Some(0));
        let permission = handler(4, None);
        let track = handler(2, None);
        let check = |app: &mut Activity| {
            assert_eq!(app.depth(), 2);
            assert_eq!(app.title(), "Preview");
            assert!(app.back().unwrap());
        };

        app.state.screen.long_click = Some(long);
        app.views[2].long_press = true;
        assert!(app.long_click(2).unwrap());
        check(&mut app);

        app.state.screen.key_handlers[0] = Some(key);
        let enter = KeyEvent {
            code: KeyCode::Enter,
            down: true,
        };
        assert!(app.key_events(&[enter, enter]).unwrap());
        check(&mut app);

        app.state.screen.permission_result = Some(permission);
        app.state.camera.pending = Some(CameraRequest::Permission(7));
        app.camera_permission(true).unwrap();
        check(&mut app);

        // Start a drag at the existing value so only onStartTrackingTouch runs.
        app.state.screen.seek = Some([track, permission, track]);
        let object = &mut app.state.objects[app.views[2].object];
        object.kind = Node::Seek;
        object.change_listener = true;
        app.views[2].kind = Widget::SeekBar;
        app.seek(2, 0, true).unwrap();
        check(&mut app);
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
        for target in [
            ClassId::Activity(usize::MAX),
            ClassId::Application,
            ClassId::FrameworkApplication,
            ClassId::Class,
            ClassId::String,
            ClassId::Integer,
        ] {
            let args = [i, Value::This, Value::Class(target)];
            assert_eq!(
                s.navigate(&app.program, Navigation::Init, &args, &mut budget)
                    .err(),
                Some(Bad)
            );
        }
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
                &[i, Value::This, Value::Class(ClassId::Activity(entry))],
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
