//! A single Android platform Fragment in an empty FrameLayout. Commit
//! schedules work for the end of the Activity callback. Neither the host
//! nor the application surface exposes a half-created view.
use super::*;
use crate::dex::{Fragment as Plan, FragmentOp};
mod document;
pub(super) use document::Recipient;
mod options;
mod settings;
mod slots;

#[derive(Clone, Copy, Default, PartialEq)]
enum Phase {
    #[default]
    Empty,
    Allocated,
    Await(FragmentOp),
    Ready,
    Inflating(usize),
    CreatingMenu,
    Preferences,
    Preparing(usize),
    Selecting,
    Receiving,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Transaction {
    #[default]
    Idle,
    Begun,
    Target(usize),
    Committed(usize),
    Mounted {
        host: usize,
        root: usize,
    },
}

#[derive(Clone, Default)]
pub(super) struct Manager {
    phase: Phase,
    transaction: Transaction,
    options: options::Options,
    settings: Option<Arc<settings::Page>>,
}

impl Manager {
    fn in_view(&self, plan: Plan, method: usize) -> bool {
        (Some(method) == plan.view && matches!(self.phase, Phase::Inflating(_)))
            || (plan.view.is_some() && plan.created == Some(method) && self.phase == Phase::Ready)
    }

    pub(super) fn idle(&self) -> bool {
        self.transaction == Transaction::Idle
    }

    pub(super) fn permits_parent(&self, parent: Value) -> bool {
        match self.transaction {
            Transaction::Committed(host) => {
                matches!(self.phase, Phase::Inflating(_)) && parent == Value::Object(host)
            }
            _ => true,
        }
    }

    pub(super) fn mounted(&self, root: usize) -> bool {
        matches!(self.transaction,Transaction::Mounted{root:id,..} if id==root)
    }
}

impl State {
    pub(super) fn display_root(&self) -> Result<usize> {
        let root = self.content.ok_or(Bad)?;
        match self.fragments.transaction {
            Transaction::Idle => Ok(root),
            Transaction::Mounted { host, root: child }
                if root == host && self.object(host)?.children == [child] =>
            {
                Ok(child)
            }
            _ => Err(Bad),
        }
    }

    fn frame_host(&self) -> Result<usize> {
        let host = self.content.ok_or(Bad)?;
        let frame = self.object(host)?;
        if frame.kind != Node::Frame
            || !frame.children.is_empty()
            || frame.id <= 0
            || frame.padding != [0; 4]
        {
            return Err(Error::Framework);
        }
        Ok(host)
    }

    pub(super) fn allocate_fragment(&mut self, caller: usize) -> Result<Value> {
        if caller != self.screen.create
            || !self.created
            || self.pending.is_some()
            || self.fragments.phase != Phase::Empty
        {
            return Err(Bad);
        }
        self.fragments.phase = Phase::Allocated;
        Ok(Value::Fragment)
    }

    pub(super) fn fragment_arguments(
        &self,
        p: &Program,
        method: usize,
        op: FragmentOp,
        args: &[Value],
        budget: &mut Budget,
    ) -> Result<Option<Value>> {
        use Value::{Bundle, Fragment, Int};
        let plan = p.fragment.ok_or(Bad)?;
        if !self.attached
            || !self.created
            || self.pending.is_some()
            || budget.watching
            || budget.selected
            || budget.transfer.is_some()
        {
            return Err(Bad);
        }
        match (op, args, self.fragments.transaction) {
            (
                FragmentOp::SetArguments,
                [Fragment, Bundle(index)],
                Transaction::Idle | Transaction::Begun,
            ) if method == self.screen.create
                && self.fragments.phase == Phase::Ready
                && budget.fragment_arguments.is_none()
                && budget
                    .bundles
                    .get(usize::from(*index))
                    .is_some_and(Option::is_some) =>
            {
                // setArguments holds this very Bundle. Later putString calls
                // before Activity return must be visible without copying it.
                budget.fragment_arguments = Some(*index);
                Ok(None)
            }
            (FragmentOp::GetArguments, [Fragment], Transaction::Committed(_))
                if self.fragments.in_view(plan, method) =>
            {
                Ok(Some(budget.fragment_arguments.map_or(Int(0), Bundle)))
            }
            _ => Err(Bad),
        }
    }

    pub(super) fn fragment_call(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        op: FragmentOp,
        args: &[Value],
    ) -> Result<Option<Frame>> {
        use FragmentOp::*;
        use Value::{Fragment, FragmentManager, FragmentTransaction, Int, This};
        let plan = p.fragment.ok_or(Bad)?;
        if !self.attached || !self.created || self.pending.is_some() {
            return Err(Bad);
        }
        if self.fragments.phase == Phase::Await(op) {
            // invoke-direct/invoke-super must be the original callback's
            // first action and must use that callback's argument registers.
            let expected = match (op, args) {
                (BaseInit, [Fragment]) => Some(plan.init),
                (Attach, [Fragment, This]) => plan.attach,
                (Create, [Fragment, Int(0)]) => plan.create,
                (Created, [Fragment, Value::Object(root), Int(0)])
                    if self.object(*root)?.detached
                        && (plan.view.is_some()
                            || self.fragments.prepared_root(plan) == Some(*root)) =>
                {
                    plan.created
                }
                (Resume, [Fragment]) => plan.resume,
                (CreateMenu, [Fragment, Value::Menu, Value::MenuInflater])
                    if self.fragments.options.requested
                        && matches!(self.fragments.transaction, Transaction::Committed(_)) =>
                {
                    plan.options
                }
                _ => None,
            };
            let settings = op == Create && plan.view.is_none();
            // Only the verified 0..2 primitive local constants can precede
            // PreferenceFragment.onCreate. Every other super call stays first.
            let after_base = if settings {
                plan.preference_base(p)?
            } else {
                1
            };
            if expected != Some(frame.method) || frame.ip != after_base {
                return Err(Bad);
            }
            self.fragments.phase = if settings {
                Phase::Preferences
            } else if plan.view.is_none() && matches!(op, Created | Resume) {
                Phase::Preparing(frame.method)
            } else if op == CreateMenu {
                Phase::CreatingMenu
            } else {
                Phase::Ready
            };
            return Ok(None);
        }
        if op == HostActivity && args == [Fragment] && self.fragments.receiving(plan, frame.method)
        {
            self.display_root()?;
            frame.result = Some(This);
            return Ok(None);
        }
        if matches!(op, HasOptions | InflateMenu | FindItem | ShowItem | ItemId) {
            frame.result = self
                .fragments
                .option_call(p, plan, frame.method, op, args)?;
            return Ok(None);
        }
        if matches!(self.fragments.transaction, Transaction::Committed(_)) && args == [Fragment] {
            let view = self.fragments.in_view(plan, frame.method);
            let prepared = self.fragments.phase == Phase::Preparing(frame.method)
                && (plan.created == Some(frame.method) || plan.resume == Some(frame.method))
                && self.fragments.prepared_root(plan).is_some_and(|root| {
                    self.objects
                        .get(root)
                        .is_some_and(|object| object.detached && object.kind == Node::Column)
                });
            let helper = plan.defaults == Some(frame.method)
                && matches!(self.fragments.phase, Phase::Ready | Phase::Inflating(_));
            frame.result = Some(match op {
                Defaults if view => {
                    return Frame::new(p, plan.defaults.ok_or(Bad)?, args).map(Some);
                }
                HostActivity if view || helper || prepared => This,
                HostResources if view || prepared => Value::Resources,
                _ => return Err(Bad),
            });
            return Ok(None);
        }
        if frame.method != self.screen.create {
            return Err(Bad);
        }
        frame.result = Some(match (op, args, self.fragments.transaction) {
            (Init, [Fragment], _) if self.fragments.phase == Phase::Allocated => {
                self.fragments.phase = Phase::Await(BaseInit);
                return Frame::new(p, plan.init, args).map(Some);
            }
            (Manager, [This], Transaction::Idle) => FragmentManager,
            (Begin, [FragmentManager], Transaction::Idle) => {
                self.fragments.transaction = Transaction::Begun;
                FragmentTransaction
            }
            (
                Replace,
                [FragmentTransaction, Int(id), Fragment, Value::String(_)],
                Transaction::Begun,
            ) if self.fragments.phase == Phase::Ready => {
                let host = self.frame_host()?;
                if self.objects[host].id != *id || !crate::xml::visible(&args[3].text(p, self)?, 64)
                {
                    return Err(Bad);
                }
                self.fragments.transaction = Transaction::Target(host);
                FragmentTransaction
            }
            (Commit, [FragmentTransaction], Transaction::Target(host)) => {
                self.fragments.transaction = Transaction::Committed(host);
                // Android returns a negative index without addToBackStack.
                Int(-1)
            }
            _ => return Err(Bad),
        });
        Ok(None)
    }

    pub(super) fn fragment_events(
        &mut self,
        p: &Program,
        plan: Plan,
        budget: &mut Budget,
    ) -> Result<()> {
        let mut sequence = Sequence::start(self, plan)?;
        let mut result = None;
        while let Some(frame) = sequence.advance(self, p, result)? {
            result = self.run(p, frame, budget)?;
        }
        Ok(())
    }
}

pub(super) struct Sequence {
    plan: Plan,
    host: usize,
    root: Option<usize>,
    next: u8,
}

impl Sequence {
    pub(super) fn start(state: &State, plan: Plan) -> Result<Self> {
        let Transaction::Committed(host) = state.fragments.transaction else {
            return Err(Bad);
        };
        if state.pending.is_some()
            || state.fragments.phase != Phase::Ready
            || state.frame_host()? != host
        {
            return Err(Bad);
        }
        Ok(Self {
            plan,
            host,
            root: None,
            next: 0,
        })
    }

    pub(super) fn advance(
        &mut self,
        state: &mut State,
        p: &Program,
        result: Option<Value>,
    ) -> Result<Option<Frame>> {
        use FragmentOp::*;
        use Value::{Fragment, Inflater, Int, This};
        if state.pending.is_some()
            || state.fragments.transaction != Transaction::Committed(self.host)
        {
            return Err(Bad);
        }
        match (state.fragments.phase, result) {
            (Phase::Ready, None) => {}
            (Phase::Preparing(method), None)
                if self.plan.view.is_none()
                    && ((self.next == 4 && self.plan.created == Some(method))
                        || (self.next == 5 && self.plan.resume == Some(method))) =>
            {
                state.fragments.phase = Phase::Ready;
            }
            (Phase::Preferences, None) if self.next == 2 && self.plan.view.is_none() => {
                state.fragments.phase = Phase::Ready;
            }
            (Phase::CreatingMenu, None)
                if self.next == 6 && state.fragments.options.inflated.is_some() =>
            {
                state.fragments.phase = Phase::Ready;
            }
            (Phase::Inflating(first), Some(Value::Object(root)))
                if root == first
                    && state.object(root)?.detached
                    && state.object(root)?.kind == Node::Frame =>
            {
                self.root = Some(root);
                state.fragments.phase = Phase::Ready;
            }
            _ => return Err(Bad),
        }
        loop {
            let step = self.next;
            self.next += 1;
            let created_args = [Fragment, self.root.map_or(Int(0), Value::Object), Int(0)];
            let (method, op, args) = match step {
                0 => (self.plan.attach, Attach, &[Fragment, This][..]),
                1 => (self.plan.create, Create, &[Fragment, Int(0)][..]),
                2 => {
                    let Some(method) = self.plan.view else {
                        self.root = Some(state.settings_root()?);
                        continue;
                    };
                    state.fragments.phase = Phase::Inflating(state.objects.len());
                    return Frame::new(
                        p,
                        method,
                        &[Fragment, Inflater, Value::Object(self.host), Int(0)],
                    )
                    .map(Some);
                }
                3 => (self.plan.created, Created, &created_args[..]),
                4 => (self.plan.resume, Resume, &[Fragment][..]),
                5 => {
                    if state.fragments.options.requested != self.plan.options.is_some() {
                        return Err(Bad);
                    }
                    (
                        self.plan.options,
                        CreateMenu,
                        &[Fragment, Value::Menu, Value::MenuInflater][..],
                    )
                }
                6 => {
                    let root = self.root.ok_or(Bad)?;
                    if state.frame_host()? != self.host || !state.object(root)?.detached {
                        return Err(Bad);
                    }
                    state.objects[self.host].children.push(root);
                    state.objects[root].detached = false;
                    state.fragments.transaction = Transaction::Mounted {
                        host: self.host,
                        root,
                    };
                    return Ok(None);
                }
                _ => return Err(Bad),
            };
            if let Some(id) = method {
                state.fragments.phase = Phase::Await(op);
                return Frame::new(p, id, args).map(Some);
            }
        }
    }
}
