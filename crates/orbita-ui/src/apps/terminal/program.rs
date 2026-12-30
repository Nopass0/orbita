//! A terminal tab owns exactly one running interpreter and receives only
//! its own captured text. Closing a tab cancels its background work.
use super::*;
use crate::{apps::program::Execution, icons::Icon, ui::id2};
use core::task::Poll;
use orbita_abi::appearance::Language;

pub(super) enum Job {
    Java(Execution<orbita_jvm::Task>),
    Compat(
        Execution<orbita_compat::Task>,
        Option<orbita_compat::Destination>,
    ),
}

enum Reply {
    Java(Result<orbita_jvm::Output, orbita_jvm::Error>),
    Compat(Result<orbita_compat::Output, orbita_compat::Error>),
}

impl Job {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Java(_) => "Java",
            Self::Compat(..) => "x86-64",
        }
    }
    fn poll(&mut self, sys: &mut dyn SystemPort, now: f64) -> Poll<Reply> {
        match self {
            Self::Java(job) => job.poll(sys, now).map(Reply::Java),
            Self::Compat(job, destination) => job.poll(sys, now).map(|reply| {
                Reply::Compat(reply.and_then(|mut output| {
                    if let Some(target) = destination.take() {
                        sys.compat_save(target, &output.take_file_transcript())?;
                    }
                    Ok(output)
                }))
            }),
        }
    }
}

impl Session {
    pub(super) fn begin_program(
        &mut self,
        sys: &mut dyn SystemPort,
        lang: Language,
        line: &str,
    ) -> bool {
        if self.installing.is_some() || self.owner.is_none() {
            return false;
        }
        if line.starts_with("java ") {
            let Some(request) = sys.java_task(&self.cwd, line) else {
                return false;
            };
            match request {
                Ok(task) => self.program = Some(Job::Java(Execution::new(task))),
                Err(e) => self.finish_program(sys, lang, Reply::Java(Err(e))),
            }
            true
        } else if line.starts_with("compat ") {
            let Some(request) = sys.compat_task(&self.cwd, line) else {
                return false;
            };
            match request {
                Ok(invocation) => {
                    self.program = Some(Job::Compat(
                        Execution::new(invocation.task),
                        invocation.destination,
                    ))
                }
                Err(e) => self.finish_program(sys, lang, Reply::Compat(Err(e))),
            }
            true
        } else {
            false
        }
    }

    fn finish_program(&mut self, sys: &mut dyn SystemPort, lang: Language, reply: Reply) {
        self.program = None;
        let ru = lang == Language::Russian;
        let mut write = |text: &str, tone: Tone| {
            for line in text.lines() {
                self.lines.push(Line {
                    text: String::from(line),
                    tone,
                    cwd: String::new(),
                });
            }
        };
        match reply {
            Reply::Java(Ok(output)) => {
                sys.program_status(0);
                write(&output.text, Tone::Normal)
            }
            Reply::Compat(Ok(output)) => {
                sys.program_status(output.code);
                write(&output.stdout, Tone::Normal);
                write(&output.stderr, Tone::Error);
                let label = lang.text("Код завершения", "Exit code");
                write(&format!("{label} · {}", output.code), Tone::Dim)
            }
            Reply::Java(Err(e)) => {
                sys.program_status(if e == orbita_jvm::Error::Cancelled {
                    130
                } else {
                    1
                });
                write(e.describe(ru), Tone::Error)
            }
            Reply::Compat(Err(e)) => {
                sys.program_status(if e == orbita_compat::Error::Cancelled {
                    130
                } else {
                    1
                });
                write(&e.diagnostic(ru), Tone::Error)
            }
        }
        self.trim_scrollback();
        self.follow = true;
    }

    pub(super) fn program_progress(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        cx.ui.p.rect(area, 0., Paint::Solid(t.accent.fade(0.07)));
        let (body, close) = area.split_right(46.);
        let (icon, title) = body.split_left(46.);
        cx.ui.activity(icon.center_box(20., 20.), t.accent_text);
        let message = match self.program {
            Some(Job::Java(_)) => lang.text("Выполняется Java…", "Running Java…"),
            _ => lang.text("Выполняется x86-64…", "Running x86-64…"),
        };
        cx.ui.p.text_in(title, &text::LABEL_13, message, t.ink, 0.);
        if title.w > 250. {
            cx.ui
                .p
                .text_in(title, &text::LABEL_SM, "Ctrl C", t.ink_muted, 1.);
        }
        if tabs::button(
            cx,
            id2(cx.id("stop-program"), self.id),
            close.inset(4.),
            Icon::IClose,
            lang.text("Отменить", "Cancel"),
        ) || (cx.focused
            && !cx.ui.keys_taken
            && cx.ui.popup.is_none()
            && cx
                .ui
                .input
                .keys
                .iter()
                .any(|k| k.down && k.key == Key::Char('c') && k.mods.ctrl && !k.mods.shift))
        {
            let reply = match self.program {
                Some(Job::Java(_)) => Reply::Java(Err(orbita_jvm::Error::Cancelled)),
                _ => Reply::Compat(Err(orbita_compat::Error::Cancelled)),
            };
            self.finish_program(cx.sys, lang, reply);
            cx.ui.keys_taken = true;
        }
    }
}

impl TerminalApp {
    /// Drop pending workers and any one-shot file receipts before the
    /// closing animation or sign-in screen can render another frame.
    pub(crate) fn cancel_programs(&mut self) {
        for tab in &mut self.sessions {
            #[cfg(feature = "system")]
            { tab.question = None; }
            tab.program = None;
        }
    }

    pub(super) fn poll_programs(&mut self, cx: &mut AppCx) {
        for tab in &mut self.sessions {
            if tab.owner != Some(cx.wid) {
                tab.program = None;
                continue;
            }
            let Some(job) = &mut tab.program else {
                continue;
            };
            cx.ui.anims.mark_active();
            if let Poll::Ready(result) = job.poll(cx.sys, cx.ui.now) {
                tab.finish_program(cx.sys, cx.settings.language, result)
            }
        }
    }
}
