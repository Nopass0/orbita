//! A single in-flight Java invocation per terminal tab. Drop clears its
//! ticket and cancels the bounded interpreter, including after a tab closes.
use super::*;
use crate::{
    icons::Icon,
    system::{ThumbnailRequest, ThumbnailTicket},
    ui::id2,
};
use alloc::boxed::Box;
use core::task::Poll;
use orbita_abi::appearance::Language;
use orbita_jvm::{Cancellation, Error, Output, Task};

type Reply = Result<Output, Error>;

enum State {
    Ready(Task),
    Worker(Box<dyn ThumbnailTicket<Reply>>),
}
pub(super) struct Job {
    state: State,
    signal: Cancellation,
    since: Option<f64>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.signal.cancel()
    }
}

impl Job {
    fn poll(&mut self, sys: &mut dyn SystemPort, now: f64) -> Poll<Reply> {
        let since = *self.since.get_or_insert(now);
        if now < since || now - since > 45. {
            return Poll::Ready(Err(Error::Budget));
        }
        match &mut self.state {
            State::Ready(task) => match sys.java_run(task.clone()) {
                ThumbnailRequest::Busy => Poll::Pending,
                ThumbnailRequest::Pending(ticket) => {
                    self.state = State::Worker(ticket);
                    Poll::Pending
                }
                ThumbnailRequest::Ready(out) => Poll::Ready(out.unwrap_or(Err(Error::State))),
            },
            State::Worker(ticket) => ticket.poll().map(|v| v.unwrap_or(Err(Error::State))),
        }
    }
}

impl Session {
    pub(super) fn begin_java(
        &mut self,
        sys: &mut dyn SystemPort,
        lang: Language,
        line: &str,
    ) -> bool {
        if self.installing.is_some() || self.owner.is_none() {
            return false;
        }
        let Some(request) = sys.java_task(&self.cwd, line) else {
            return false;
        };
        match request {
            Ok(task) => {
                self.java = Some(Job {
                    signal: task.cancellation(),
                    state: State::Ready(task),
                    since: None,
                })
            }
            Err(e) => self.end_java(sys, lang, Err(e)),
        }
        true
    }

    fn end_java(&mut self, sys: &mut dyn SystemPort, lang: Language, reply: Reply) {
        self.java = None;
        match reply {
            Ok(output) => {
                sys.java_status(0);
                for line in output.text.lines() {
                    self.lines.push(Line {
                        text: String::from(line),
                        tone: Tone::Normal,
                        cwd: String::new(),
                    })
                }
                self.trim_scrollback();
                self.follow = true;
            }
            Err(e) => {
                sys.java_status(if e == Error::Cancelled { 130 } else { 1 });
                self.command_result(String::from(e.describe(lang == Language::Russian)), false)
            }
        }
    }

    pub(super) fn java_progress(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        cx.ui.p.rect(area, 0., Paint::Solid(t.accent.fade(0.07)));
        let (body, close) = area.split_right(46.);
        let (icon, title) = body.split_left(46.);
        cx.ui.activity(icon.center_box(20., 20.), t.accent_text);
        let message = lang.text("Выполняется Java…", "Running Java…");
        cx.ui.p.text_in(title, &text::LABEL_13, message, t.ink, 0.);
        if title.w > 250. {
            cx.ui
                .p
                .text_in(title, &text::LABEL_SM, "Ctrl C", t.ink_muted, 1.);
        }
        if tabs::button(
            cx,
            id2(cx.id("stop-java"), self.id),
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
            self.end_java(cx.sys, lang, Err(Error::Cancelled));
            cx.ui.keys_taken = true;
        }
    }
}

impl TerminalApp {
    pub(super) fn poll_java(&mut self, cx: &mut AppCx) {
        for tab in &mut self.sessions {
            let Some(job) = &mut tab.java else { continue };
            cx.ui.anims.mark_active();
            if let Poll::Ready(result) = job.poll(cx.sys, cx.ui.now) {
                tab.end_java(cx.sys, cx.settings.language, result)
            }
        }
    }
}
