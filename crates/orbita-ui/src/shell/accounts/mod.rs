//! Local account enrollment and trusted sign-in screens. Only the desktop
//! owns the authorization token. Applications request actions by name.
mod store;
pub use store::{Answer, Authority, Identity, MAX_STORE, Storage, Task, accepts_owner, provision_owner};

// Deferred input, rendering and command handling all share one controller.
mod desktop;
mod lock_media;
mod gate;
mod screen;
pub(crate) use screen::avatar;
pub(crate) use store::{MAX_USERS, TIMEOUTS};

use super::{App, AppKind, Desktop, Language, Notice, Status, SystemPort, Ui, Vec2, skin};
use crate::{
    apps::{ShellDesign, accounts::Design},
    system::{ThumbnailRequest, ThumbnailTicket},
};
use alloc::{boxed::Box, string::String, vec::Vec};
use gate::{Gate, Mode, Page, Problem};
use store::{Database, Enrollment, Secret, authority};
use zeroize::Zeroizing;

pub(in crate::shell) const PAIR: skin::Files<Design> = skin::Files {
    dir: skin::DIR,
    layout: "/home/user/Interface/accounts.html",
    style: "/home/user/Interface/accounts.css",
    applied: "/home/user/Interface/.accounts-v1",
    html: crate::apps::accounts::HTML,
    css: crate::apps::accounts::CSS,
    parse: Design::parse,
};

/// Action requests contain no secrets. The controller rechecks the current
/// principal, target and operation before opening a protected input form.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Action {
    Settings,
    Setup,
    Lock,
    LockMedia(bool),
    Switch,
    Change,
    Add,
    Remove(usize),
    Role(usize, bool),
    Root,
    Drop,
    Disable,
    Timeout(u8),
    Design(ShellDesign),
}

#[derive(Clone)]
pub(crate) struct Person {
    pub name: String,
    pub admin: bool,
    pub pin: bool,
}

/// Read-only presentation data for the account page. The trusted database
/// and the worker ticket are private to Desktop, never copied into settings.
#[derive(Default)]
pub(crate) struct Panel {
    pub design: Design,
    pub available: bool,
    pub selected: Option<usize>,
    pub people: Vec<Person>,
    pub elevated_until: Option<f64>,
    pub minutes: u8,
    pub lock_media: bool,
    pub pending: Option<Action>,
}

impl Panel {
    pub fn current(&self) -> Option<&Person> {
        self.people.get(self.selected?)
    }

    pub fn can_manage(&self, target: usize) -> bool {
        let Some(current) = self.selected else {
            return false;
        };
        target != 0
            && target != current
            && self.current().is_some_and(|p| p.admin)
            && self
                .people
                .get(target)
                .is_some_and(|p| !p.admin || current == 0)
    }
}

impl Ui {
    /// Whether the current local session may administer global services.
    /// This presentation hint never replaces the host's authorization check.
    pub fn can_administer(&self) -> bool {
        self.accounts.people.is_empty() || self.accounts.current().is_some_and(|p| p.admin)
    }

    /// True during the short, authenticated root grant.
    pub fn root_active(&self) -> bool {
        self.accounts
            .elevated_until
            .is_some_and(|deadline| self.now < deadline)
    }
}

enum Work {
    Queue(Task, f64),
    Pending(Box<dyn ThumbnailTicket<Answer>>, f64),
}

struct Job {
    work: Work,
    seed: Option<Enrollment>,
}

#[derive(Default)]
pub(super) struct Session {
    db: Database,
    current: Option<u32>,
    locked: Option<lock_media::Locked>,
    available: bool,
    gate: Option<Gate>,
    job: Option<Job>,
    failures: u8,
    retry: f64,
    elevated_until: Option<f64>,
    last_input: Option<f64>,
    last_mouse: Option<Vec2>,
    reload_user: bool,
    finish_at: Option<f64>,
}

impl Session {
    pub(super) fn load(sys: &mut dyn SystemPort) -> Self {
        let db = match sys.account_store(authority()) {
            Storage::Unavailable => return Self::default(),
            Storage::Empty => Some(Database::default()),
            Storage::Saved(bytes) => Database::decode(&Zeroizing::new(bytes)),
            Storage::Fault => None,
        };
        let Some(db) = db else {
            return Self {
                gate: Some(Gate::new(Mode::Fault, 0, false)),
                ..Self::default()
            };
        };
        let gate = (!db.users.is_empty()).then(|| Gate::new(Mode::Unlock, 0, true));
        Self {
            db,
            available: true,
            gate,
            ..Self::default()
        }
    }

    fn selected(&self) -> Option<usize> {
        self.db
            .users
            .iter()
            .position(|u| Some(u.uid) == self.current)
    }

    pub(super) fn init_panel(&self, ui: &mut Ui, sys: &mut dyn SystemPort) {
        ui.accounts.design = PAIR.load(sys).unwrap_or_default();
        self.read_media_preference(ui, sys);
        self.sync(ui);
    }

    fn sync(&self, ui: &mut Ui) {
        let p = &mut ui.accounts;
        p.available = self.available;
        p.selected = self.selected();
        p.people = self
            .db
            .users
            .iter()
            .map(|u| Person {
                name: u.name.clone(),
                admin: u.admin,
                pin: u.pin,
            })
            .collect();
        p.minutes = self.db.minutes;
        p.elevated_until = self.elevated_until;
    }

    fn revoke(&mut self, d: &mut Desktop) -> bool {
        if self.elevated_until.take().is_some() {
            d.ui.accounts.elevated_until = None;
            if !d
                .sys
                .account_identity(authority(), Identity::Elevate(false))
            {
                self.gate = Some(Gate::new(Mode::Fault, 0, false));
                self.job = None;
                self.finish_at = None;
                return false;
            }
        }
        true
    }

    fn lock(&mut self, d: &mut Desktop, choose: bool) {
        let Some(actor) = self.selected() else { return };
        if !self.revoke(d) {
            return;
        }
        self.gate = Some(Gate::new(Mode::Unlock, actor, choose));
        self.job = None;
        self.finish_at = None;
        self.last_input = Some(d.ui.now);
    }

    fn request(&mut self, d: &mut Desktop, action: Action) {
        if self.gate.is_some() {
            return;
        }
        let l = d.settings.language;
        let deny = |d: &mut Desktop, text: &str| {
            d.notify(Notice::new(
                l.text("Вход", "Sign-in"),
                text,
                Status::Warning,
            ));
        };
        match action {
            Action::Settings => {
                d.open(AppKind::Settings, Some("account"));
                return;
            }
            Action::Design(op) => {
                d.account_design(op);
                return;
            }
            Action::Drop => {
                self.revoke(d);
                return;
            }
            _ => {}
        }
        if !self.available {
            deny(
                d,
                l.text(
                    "Нужен системный диск OrbitaFS",
                    "Requires an OrbitaFS system disk",
                ),
            );
            return;
        }
        if self.db.users.is_empty() {
            if matches!(action, Action::Setup) && d.sys.account_switch_allowed() {
                self.gate = Some(Gate::new(Mode::Setup, 0, false));
            } else {
                deny(
                    d,
                    l.text(
                        "Сначала настройте вход и завершите фоновые приложения",
                        "Configure sign-in and finish background apps first",
                    ),
                );
            }
            return;
        }
        let Some(actor) = self.selected() else { return };
        if let Action::LockMedia(enabled) = action {
            self.write_media_preference(d, enabled);
            return;
        }
        if matches!(action, Action::Lock | Action::Switch) {
            let choose = action == Action::Switch;
            if choose && !d.account_switch_ready() {
                deny(
                    d,
                    l.text(
                        "Сохраните работу и закройте приложения перед сменой пользователя",
                        "Save your work and close apps before switching users",
                    ),
                );
                return;
            }
            self.lock(d, choose);
            return;
        }
        let admin = self.db.users[actor].admin;
        let mode = match action {
            Action::Change => Mode::Change,
            Action::Root if admin => Mode::Root,
            Action::Add if admin && self.db.users.len() < store::MAX_USERS => Mode::Add,
            Action::Remove(i) if self.db.can_change(actor, i) => Mode::Remove(i),
            Action::Role(i, value) if actor == 0 && self.db.can_change(actor, i) => {
                Mode::Role(i, value)
            }
            Action::Disable
                if actor == 0 && self.db.users.len() == 1 && d.sys.account_switch_allowed() =>
            {
                Mode::Disable
            }
            Action::Timeout(minutes) if admin && TIMEOUTS.contains(&minutes) => {
                Mode::Timeout(minutes)
            }
            _ => {
                deny(
                    d,
                    l.text(
                        "Действие недоступно этой учётной записи",
                        "Action unavailable for this account",
                    ),
                );
                return;
            }
        };
        if !self.revoke(d) {
            return;
        }
        self.gate = Some(Gate::new(mode, actor, false));
    }

    fn parse(&self, command: &str) -> Option<Action> {
        let (verb, arg) = command.split_once(' ').unwrap_or((command, ""));
        Some(match verb {
            "settings" => Action::Settings,
            "setup" => Action::Setup,
            "lock" => Action::Lock,
            "switch" => Action::Switch,
            "password" => Action::Change,
            "add" => Action::Add,
            "remove" => Action::Remove(self.db.index(arg)?),
            "promote" | "demote" => Action::Role(self.db.index(arg)?, verb == "promote"),
            "root" => Action::Root,
            "drop" => Action::Drop,
            "disable" => Action::Disable,
            "timeout" => Action::Timeout(arg.parse().ok()?),
            "edit" => Action::Design(ShellDesign::Edit),
            "reload" => Action::Design(ShellDesign::Reload),
            "reset" => Action::Design(ShellDesign::Reset),
            _ => return None,
        })
    }

    fn advance(&mut self, d: &mut Desktop) {
        let now = d.ui.now;
        let input = &d.ui.input;
        let lock_key = input
            .keys
            .iter()
            .any(|k| k.down && k.mods.logo && k.key == crate::input::Key::Char('l'));
        let activity = input.mouse != self.last_mouse
            || input.wheel != Vec2::ZERO
            || d.ui.left_pressed()
            || !input.text.is_empty()
            || input.keys.iter().any(|k| k.down);
        self.last_mouse = input.mouse;
        let elapsed = now - self.last_input.unwrap_or(now);
        if self
            .elevated_until
            .is_some_and(|end| now >= end || elapsed < 0.)
            && !self.revoke(d)
        {
            return;
        }
        let minutes = self.db.minutes;
        let due = minutes > 0 && elapsed >= f64::from(minutes) * 60.;
        let protected = self
            .gate
            .as_ref()
            .is_some_and(|g| g.mode == Mode::Unlock || g.mode == Mode::Fault);
        if self.current.is_some() && !protected && (lock_key || due || elapsed < 0.) {
            self.lock(d, false);
        }
        // An unfinished secret or a previously authorized enrollment must
        // not remain usable when someone returns to an unattended prompt.
        if self.job.is_none()
            && let Some(g) = &mut self.gate
            && g.mode != Mode::Fault
            && !matches!(g.page, Page::Done | Page::Cover)
            && (elapsed >= 60. || elapsed < 0. || now - g.changed >= 300.)
        {
            *g = Gate::new(g.mode, g.actor, g.choose);
            self.last_input = Some(now);
        }
        if activity || self.last_input.is_none() || elapsed < 0. {
            self.last_input = Some(now);
        }
        let pending = d.ui.accounts.pending.take();
        let shell = d.sys.account_request();
        if self.gate.is_none() {
            if let Some(action) = pending {
                self.request(d, action);
            } else if let Some(command) = shell {
                if let Some(action) = self.parse(&command) {
                    self.request(d, action);
                } else {
                    let l = d.settings.language;
                    d.notify(Notice::new(
                        l.text("Вход", "Sign-in"),
                        l.text("Пользователь не найден", "User not found"),
                        Status::Warning,
                    ));
                }
            }
        }
        if let Some(g) = &mut self.gate
            && g.start.is_none()
        {
            g.start = Some(now);
            g.changed = now;
            self.last_input = Some(now);
            if g.mode == Mode::Setup {
                g.pin = d.ui.touch;
            }
            self.locked = lock_media::Locked::select(d, self.current, g);
            d.enter_protected_screen(self.locked.as_ref().map(lock_media::Locked::window));
            if self.current.is_some() || g.mode != Mode::Unlock {
                d.ui.input.clear_sign_in_input();
            }
        }
        if self.job.is_some() {
            self.poll(d);
            // Keystrokes while the worker runs belong to the old challenge.
            d.ui.input.clear_sign_in_input();
        }
    }

    fn launch(&mut self, d: &mut Desktop, value: Secret, salt: [u8; 16], seed: Option<Enrollment>) {
        self.job = Some(Job {
            work: Work::Queue(Task::new(value, salt), d.ui.now),
            seed,
        });
        d.ui.anims.mark_active();
    }

    fn poll(&mut self, d: &mut Desktop) {
        use core::task::Poll;
        let Some(mut job) = self.job.take() else {
            return;
        };
        d.ui.anims.mark_active();
        let result = match &mut job.work {
            Work::Queue(_, start) if d.ui.now - *start > 10. => None,
            Work::Queue(task, _) => match d.sys.account_job(task.clone()) {
                ThumbnailRequest::Ready(value) => value,
                ThumbnailRequest::Busy => {
                    self.job = Some(job);
                    return;
                }
                ThumbnailRequest::Pending(ticket) => {
                    job.work = Work::Pending(ticket, d.ui.now);
                    self.job = Some(job);
                    return;
                }
            },
            Work::Pending(_, start) if d.ui.now < *start || d.ui.now - *start > 120. => None,
            Work::Pending(ticket, _) => match ticket.poll() {
                Poll::Pending => {
                    self.job = Some(job);
                    return;
                }
                Poll::Ready(value) => value,
            },
        };
        let Some(answer) = result else {
            self.problem(d.ui.now, Problem::Worker);
            return;
        };
        if let Some(seed) = job.seed {
            self.commit(d, Some((seed, answer)));
        } else {
            self.verify(d, answer);
        }
    }

    fn problem(&mut self, now: f64, message: Problem) {
        if let Some(g) = &mut self.gate {
            g.problem = Some((message, now));
            g.secret.clear();
            g.previous.clear();
            if g.page == Page::Confirm {
                g.page = Page::First;
            }
        }
    }

    fn verify(&mut self, d: &mut Desktop, answer: Answer) {
        let Some(g) = &mut self.gate else { return };
        let now = d.ui.now;
        if !self
            .db
            .users
            .get(g.actor)
            .is_some_and(|u| u.verifies(&answer))
        {
            self.failures = self.failures.saturating_add(1);
            if self.failures >= 5 {
                let factor = 1_u32 << (self.failures - 5).min(5);
                self.retry = now + f64::from((15 * factor).min(300));
            }
            self.problem(now, Problem::Wrong);
            return;
        }
        self.failures = 0;
        self.retry = 0.;
        match g.mode {
            Mode::Unlock => {
                let next_uid = self.db.users[g.actor].uid;
                let switch = self.current != Some(next_uid);
                if switch
                    && (self.current.is_some() && !d.account_switch_ready()
                        || !self.db.identity(d.sys.as_mut(), g.actor))
                {
                    self.problem(now, Problem::Switch);
                    return;
                }
                self.reload_user = switch;
                self.current = Some(next_uid);
                self.finish(d);
            }
            Mode::Add | Mode::Change => {
                g.page = Page::Name;
                g.pin = if g.mode == Mode::Change {
                    self.db.users[g.actor].pin
                } else {
                    d.ui.touch
                };
                g.changed = now;
            }
            Mode::Root => {
                if d.sys.account_identity(authority(), Identity::Elevate(true)) {
                    self.elevated_until = Some(now + 300.);
                    self.finish(d);
                } else {
                    self.problem(now, Problem::Switch);
                }
            }
            _ => self.commit(d, None),
        }
    }

    fn commit(&mut self, d: &mut Desktop, credential: Option<(Enrollment, Answer)>) {
        let Some(g) = &mut self.gate else { return };
        let actor = g.actor;
        let mode = g.mode;
        let uid = self.db.users.get(actor).map_or(store::OWNER, |u| u.uid);
        let mut updated = self.db.clone();
        let allowed = match (mode, credential) {
            (Mode::Setup | Mode::Add, Some((seed, answer))) => {
                updated.enroll(actor, g.login.clone(), g.pin, seed, answer)
            }
            (Mode::Change, Some((seed, answer))) => {
                updated.change_password(actor, g.pin, seed, answer)
            }
            (Mode::Remove(i), None) => updated.remove(actor, i),
            (Mode::Role(i, value), None) => updated.change_role(actor, i, value),
            (Mode::Disable, None) => updated.disable(actor),
            (Mode::Timeout(value), None)
                if updated.users[actor].admin && TIMEOUTS.contains(&value) =>
            {
                updated.minutes = value;
                true
            }
            _ => false,
        };
        let now = d.ui.now;
        if !allowed
            || matches!(mode, Mode::Setup | Mode::Disable) && !d.sys.account_switch_allowed()
        {
            self.problem(now, Problem::Switch);
            return;
        }
        let bytes = updated.encode();
        if Database::decode(&bytes).is_none() || !d.sys.account_commit(authority(), &bytes) {
            self.problem(now, Problem::Storage);
            return;
        }
        let active = updated.users.iter().position(|u| u.uid == uid);
        let installed = if let Some(index) = active {
            updated.identity(d.sys.as_mut(), index)
        } else {
            d.sys.account_identity(authority(), Identity::Automatic)
        };
        self.db = updated;
        if !installed {
            self.gate = Some(Gate::new(Mode::Fault, 0, false));
            self.current = None;
            self.sync(&mut d.ui);
            return;
        }
        self.current = active.map(|_| uid);
        if matches!(mode, Mode::Setup | Mode::Disable) {
            d.ui.accounts.lock_media = false;
        }
        self.finish(d);
    }

    fn finish(&mut self, d: &mut Desktop) {
        self.sync(&mut d.ui);
        let duration = if d.ui.look.animations {
            f64::from(d.ui.accounts.design.motion)
        } else {
            0.
        };
        self.last_input = Some(d.ui.now);
        self.finish_at = Some(d.ui.now + duration);
        if let Some(g) = &mut self.gate {
            g.page = Page::Done;
            g.changed = d.ui.now;
            g.problem = None;
        }
        d.ui.anims.mark_active();
    }
}

#[cfg(all(test, feature = "system"))]
mod tests;
