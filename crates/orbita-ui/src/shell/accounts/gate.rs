//! Protected input state. Neither the command interpreter, clipboard nor
//! the general text editing widget receives the secret.
use super::*;
use crate::{input::Key, shell::phone::Phone};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Unlock,
    Setup,
    Add,
    Change,
    Root,
    Remove(usize),
    Role(usize, bool),
    Disable,
    Timeout(u8),
    Fault,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Cover,
    Challenge,
    Name,
    First,
    Confirm,
    Done,
}

#[derive(Clone, Copy)]
pub(super) enum Problem {
    Wrong,
    Login,
    ShortPin,
    ShortPassword,
    TooLong,
    Mismatch,
    Storage,
    Switch,
    Entropy,
    Worker,
}

impl Problem {
    pub fn label(self, l: Language) -> &'static str {
        match self {
            Self::Wrong => l.text("Проверьте данные входа", "Check your sign-in details"),
            Self::Login => l.text("Имя занято или недопустимо", "Name unavailable or invalid"),
            Self::ShortPin => l.text("Нужно от 6 до 12 цифр", "Use 6 to 12 digits"),
            Self::ShortPassword => l.text("Нужно от 8 символов", "Use at least 8 characters"),
            Self::TooLong => l.text("Пароль длиннее 128 байт", "Password exceeds 128 bytes"),
            Self::Mismatch => l.text(
                "Повтор не совпал. Введите заново",
                "No match. Enter a new value",
            ),
            Self::Storage => l.text("Не удалось записать на диск", "Could not save to disk"),
            Self::Switch => l.text("Не удалось открыть профиль", "Profile unavailable"),
            Self::Entropy => l.text(
                "Нет безопасного источника данных",
                "Secure randomness unavailable",
            ),
            Self::Worker => l.text(
                "Проверка недоступна. Повторите",
                "Check unavailable. Try again",
            ),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) enum Hit {
    #[default]
    None,
    Next,
    Back,
    Pick(usize),
    Method(bool),
    Digit(char),
    Erase,
    Retry,
}

pub(super) struct Gate {
    pub mode: Mode,
    pub page: Page,
    pub actor: usize,
    pub choose: bool,
    pub login: String,
    pub pin: bool,
    pub secret: Secret,
    pub previous: Secret,
    pub problem: Option<(Problem, f64)>,
    pub start: Option<f64>,
    pub changed: f64,
    pub drag: Option<f32>,
    pub keyboard: Phone,
}

impl Gate {
    pub(super) fn new(mode: Mode, actor: usize, choose: bool) -> Self {
        let page = match mode {
            Mode::Unlock => Page::Cover,
            Mode::Setup => Page::Name,
            _ => Page::Challenge,
        };
        Self {
            mode,
            page,
            actor,
            choose,
            login: String::new(),
            pin: false,
            secret: Secret::default(),
            previous: Secret::default(),
            problem: None,
            start: None,
            changed: 0.,
            drag: None,
            keyboard: Phone::default(),
        }
    }

    pub fn is_pin(&self, db: &Database) -> bool {
        match self.page {
            Page::Challenge => db.users.get(self.actor).is_some_and(|u| u.pin),
            Page::First | Page::Confirm => self.pin,
            _ => false,
        }
    }

    fn goto(&mut self, page: Page, now: f64) {
        self.page = page;
        self.changed = now;
        self.problem = None;
        self.drag = None;
        self.secret.clear();
    }

    fn editing_name(&self) -> bool {
        self.page == Page::Name && self.mode != Mode::Change
    }

    fn append(&mut self, c: char, pin: bool) {
        if self.editing_name() {
            if store::name_char(c)
                && self.login.len() + c.len_utf8() <= store::MAX_LOGIN
                && self.login.chars().count() < 24
            {
                self.login.push(c);
            }
        } else if self.page != Page::Name {
            self.secret.push(c, pin);
        }
    }
}

impl Session {
    pub(super) fn handle(&mut self, d: &mut Desktop, hit: Hit) {
        let Some(g) = &mut self.gate else { return };
        if self.job.is_some() || g.page == Page::Done {
            return;
        }
        let now = d.ui.now;
        let input = &d.ui.input;
        let enter = matches!(hit, Hit::Next) || input.pressed(Key::Enter);
        if g.mode == Mode::Fault {
            if matches!(hit, Hit::Retry) || enter {
                let mut recovered = Self::load(d.sys.as_mut());
                // A transient device failure must never turn a previously
                // locked session into an unauthenticated desktop.
                if recovered.available && !recovered.db.users.is_empty() {
                    recovered.reload_user = true;
                    recovered.last_input = Some(now);
                    recovered.sync(&mut d.ui);
                    *self = recovered;
                } else {
                    self.problem(now, Problem::Storage);
                }
                d.ui.anims.mark_active();
            }
            return;
        }
        if matches!(hit, Hit::Back) || input.pressed(Key::Escape) {
            if g.mode == Mode::Unlock {
                g.goto(Page::Cover, now);
            } else if g.page == Page::Confirm {
                g.previous.clear();
                g.goto(Page::First, now);
            } else if g.page == Page::First {
                g.goto(Page::Name, now);
            } else {
                self.gate = None;
            }
            d.ui.anims.mark_active();
            return;
        }
        if g.page == Page::Cover {
            if !(enter || input.pressed(Key::Space) || !input.text.is_empty()) {
                return;
            }
            g.goto(Page::Challenge, now);
            d.ui.anims.mark_active();
            if input.text.is_empty() || input.text == " " {
                return;
            }
        }
        if g.choose && g.mode == Mode::Unlock && g.page == Page::Challenge {
            let n = self.db.users.len();
            let target = match hit {
                Hit::Pick(i) if i < n => Some(i),
                _ if input.pressed(Key::Left) => Some((g.actor + n - 1) % n),
                _ if input.pressed(Key::Right) || input.pressed(Key::Tab) => {
                    Some((g.actor + 1) % n)
                }
                _ => None,
            };
            if let Some(target) = target {
                g.actor = target;
                g.goto(Page::Challenge, now);
                d.ui.anims.mark_active();
                return;
            }
        }
        if self.retry > now {
            return;
        }
        if g.page == Page::Name {
            if let Hit::Method(pin) = hit {
                g.pin = pin;
                d.ui.anims.mark_active();
            } else if input.pressed(Key::Tab) {
                g.pin = !g.pin;
            }
        }
        let pin = g.is_pin(&self.db);
        if matches!(hit, Hit::Erase) || input.pressed(Key::Backspace) {
            if g.editing_name() {
                g.login.pop();
            } else {
                g.secret.pop();
            }
            g.problem = None;
        }
        if let Hit::Digit(c) = hit {
            g.append(c, pin);
            g.problem = None;
        }
        if !input.text.is_empty() {
            for c in input.text.chars() {
                g.append(c, pin);
            }
            g.problem = None;
        }
        if g.secret.overflow() {
            if g.problem.is_none() {
                g.problem = Some((
                    if pin {
                        Problem::ShortPin
                    } else {
                        Problem::TooLong
                    },
                    now,
                ));
                d.ui.anims.mark_active();
            }
            return;
        }
        if !enter {
            return;
        }
        d.ui.anims.mark_active();
        match g.page {
            Page::Name => {
                if g.editing_name() && !self.db.available(&g.login) {
                    self.problem(now, Problem::Login);
                    return;
                }
                g.goto(Page::First, now);
            }
            Page::First => {
                if !g.secret.valid(g.pin) {
                    self.problem(
                        now,
                        if pin {
                            Problem::ShortPin
                        } else {
                            Problem::ShortPassword
                        },
                    );
                    return;
                }
                g.previous = core::mem::take(&mut g.secret);
                g.goto(Page::Confirm, now);
            }
            Page::Confirm => {
                if !g.secret.matches(&g.previous) {
                    self.problem(now, Problem::Mismatch);
                    return;
                }
                g.previous.clear();
                let Some(seed) = self.db.enrollment(d.sys.as_ref(), g.mode != Mode::Change) else {
                    self.problem(now, Problem::Entropy);
                    return;
                };
                let secret = core::mem::take(&mut g.secret);
                self.launch(d, secret, seed.salt, Some(seed));
            }
            Page::Challenge => {
                if g.secret.len() == 0 {
                    return;
                }
                let Some(user) = self.db.users.get(g.actor) else {
                    return;
                };
                let secret = core::mem::take(&mut g.secret);
                self.launch(d, secret, user.salt, None);
            }
            Page::Cover | Page::Done => {}
        }
    }
}
