//! Stage a regular file on the GUI thread in bounded portions. All parsing
//! is delegated to the same scheduler as video decoding. A request owns its
//! snapshot and a single ticket. Dropping it invalidates any late reply.
use super::{
    DecodeJob, DecodeReply, Error, Movie, Player, VideoApp, audio_extension, avi::MAX_FILE,
    captions,
};
use crate::{
    apps::{AppCx, Request},
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    system::{FileSnapshot, ReadFault, SystemPort, ThumbnailRequest, ThumbnailTicket},
    tokens::text,
    ui::id2,
};
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::task::Poll;

const CHUNK: usize = FileSnapshot::CHUNK;

#[derive(Default)]
pub(super) struct Import {
    plan: Option<FileSnapshot>,
    bytes: Vec<u8>,
    job: Option<DecodeJob>,
    ticket: Option<Box<dyn ThumbnailTicket<DecodeReply>>>,
}

impl Import {
    pub(super) fn poll(
        &mut self,
        sys: &mut dyn SystemPort,
        path: &str,
        audio_only: bool,
    ) -> Poll<Result<Movie, Error>> {
        if let Some(ticket) = self.ticket.as_mut() {
            // Even after the last copy, an indexing reply must still belong
            // to the selected file in the current account.
            if let Poll::Ready(output) = ticket.poll() {
                if self.plan.is_some() && self.plan != sys.file_snapshot(path) {
                    return Poll::Ready(Err(Error::Open));
                }
                return Poll::Ready(DecodeReply::indexed(output));
            }
            return Poll::Pending;
        }
        if self.job.is_none() {
            if self.plan.is_none() {
                self.plan = sys.file_snapshot(path);
            }
            if let Some(plan) = self.plan {
                let size = usize::try_from(plan.size()).map_err(|_| Error::Limit)?;
                if size > MAX_FILE {
                    return Poll::Ready(Err(Error::Limit));
                }
                match plan.read_step(sys, path, &mut self.bytes) {
                    Ok(true) => {}
                    Ok(false) => return Poll::Pending,
                    Err(ReadFault::Changed) => return Poll::Ready(Err(Error::Open)),
                    Err(ReadFault::Capacity) => return Poll::Ready(Err(Error::Limit)),
                }
            } else {
                // Minimal ports without a range-capable volume still enforce
                // the same byte ceiling. Only used for playlist traversal.
                self.bytes = sys.read_limited(path, MAX_FILE).ok_or(Error::Open)?;
            }
            let bytes = core::mem::take(&mut self.bytes);
            self.job = Some(DecodeJob::index(bytes, audio_only));
        } else if self.plan.is_some() && self.plan != sys.file_snapshot(path) {
            return Poll::Ready(Err(Error::Open));
        }
        match sys.video(&mut self.job) {
            ThumbnailRequest::Ready(reply) => Poll::Ready(DecodeReply::indexed(reply)),
            ThumbnailRequest::Pending(ticket) => {
                self.ticket = Some(ticket);
                Poll::Pending
            }
            // Busy means retry the exact same job without a second copy.
            ThumbnailRequest::Busy if self.job.is_some() => Poll::Pending,
            ThumbnailRequest::Busy => Poll::Ready(Err(Error::Open)),
        }
    }

    fn progress(&self) -> f32 {
        if self.job.is_some() || self.ticket.is_some() {
            return 1.;
        }
        self.plan.map_or(0., |file| {
            self.bytes.len() as f32 / file.size().max(1) as f32
        })
    }
}

pub(super) struct Opening {
    source: Import,
    path: String,
    pub(super) audio: bool,
    pub(super) paused: bool,
    hidden: bool,
    last: Option<f64>,
}

impl Opening {
    pub(super) fn new(path: &str, sys: &dyn SystemPort) -> Option<Box<Self>> {
        if path.len() > 1024 || path.rsplit('/').next()?.starts_with('.') {
            return None;
        }
        let plan = sys.file_snapshot(path)?;
        if plan.size() <= CHUNK as u64 || plan.size() > MAX_FILE as u64 {
            return None;
        }
        Some(Box::new(Self {
            source: Import {
                plan: Some(plan),
                ..Default::default()
            },
            path: String::from(path),
            audio: path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| audio_extension(ext)),
            paused: false,
            hidden: false,
            last: None,
        }))
    }

    /// Release the temporary prefix and any worker ticket. Keep only
    /// the original identity, so resumption cannot open a replacement.
    fn reset(&mut self) {
        self.source = Import {
            plan: self.source.plan,
            ..Default::default()
        };
        self.last = None;
        self.paused = true;
    }

    pub(super) fn suspend(&mut self, hidden: bool) -> bool {
        if hidden == self.hidden {
            return false;
        }
        self.hidden = hidden;
        if self.audio && hidden {
            // Audio remains active on Home. Its only explicit suspension
            // is a close or session change, never a minimization.
            self.reset();
        }
        true
    }
}

pub(super) fn ready(movie: Movie) -> Player {
    let mut player = Player::new(movie);
    player.pipeline.want_tags = player.movie.audio_only.is_some();
    player
}

impl VideoApp {
    pub(crate) fn importing_recording(&self) -> Option<u64> {
        let source = self.opening.as_ref()?;
        (source.audio && !source.paused && !source.hidden).then_some(self.file_id?)
    }

    /// Called after all window actions, before choosing the active stream.
    /// A closing window never submits more work.
    pub(crate) fn poll_open(&mut self, sys: &mut dyn SystemPort, now: f64) -> bool {
        let Some(source) = self.opening.as_mut() else {
            return false;
        };
        if source.paused || source.hidden {
            return false;
        }
        if source.last == Some(now) {
            return true;
        }
        source.last = Some(now);
        let Poll::Ready(outcome) = source.source.poll(sys, &source.path, source.audio) else {
            return true;
        };
        if outcome
            .as_ref()
            .is_ok_and(|movie| movie.audio_only.is_none())
        {
            self.subtitles = captions::Local::new(Some(&source.path), sys);
        }
        if outcome.is_err() && source.audio {
            self.controls.queue.failed = Some(self.name.clone());
        }
        self.player = outcome.map(ready);
        self.opening = None;
        true
    }

    pub(crate) fn cancel_open(&mut self) {
        if let Some(source) = &mut self.opening {
            source.reset();
        }
    }

    pub(super) fn loading_view(&mut self, cx: &mut AppCx, body: Rect) {
        let Some(source) = &mut self.opening else {
            return;
        };
        let lang = cx.settings.language;
        let scope = cx.id("media-loading");
        let ui = &mut *cx.ui;
        let t = ui.theme;
        let design = ui.views.video;
        let event = if cx.focused && !ui.keys_taken && ui.popup.is_none() {
            if ui.input.pressed(Key::Escape) {
                Some(1)
            } else if ui.input.pressed(Key::Space) || ui.input.pressed(Key::Enter) {
                Some(0)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(action) = event {
            ui.keys_taken = true;
            ui.anims.mark_active();
            if action == 0 {
                source.paused = !source.paused;
            } else {
                source.reset();
                cx.requests.push(if self.catalogue.is_some() {
                    Request::Open(crate::apps::AppKind::Photos, None)
                } else {
                    Request::CloseSelf
                });
                return;
            }
        }
        ui.p.rect(body, 0., Paint::Solid(t.surface_sunken));
        if body.w < 164. || body.h < 90. {
            if source.paused {
                ui.icon(Icon::IPause, body.center_box(20., 20.), t.ink_muted);
            } else {
                ui.activity(body.center_box(20., 20.), t.accent_text);
            }
            return;
        }
        let card = body.center_box(
            (body.w - 16.).min(design.open_width),
            (body.h - 8.).min(118.),
        );
        let corner = design.radius.min(card.h * 0.45);
        ui.p.fresh_lenses();
        if design.glass {
            ui.lens(card, corner, t.surface_raised.fade(design.opacity));
        } else {
            ui.p.rect(card, corner, Paint::Solid(t.surface_raised));
        }
        let inner = card.inset_xy(14., 8.);
        let (main, buttons) = inner.split_right(80.);
        let progress = source.source.progress();
        let action = if source.paused {
            String::from(lang.text("Пауза", "Paused"))
        } else if progress == 1. {
            String::from(lang.text("Проверка файла", "Reading tracks"))
        } else {
            format!(
                "{} · {:.0}%",
                lang.text("Открытие", "Opening"),
                progress * 100.
            )
        };
        let (spinner, text_box) = main.split_left(if main.w >= 135. { 36. } else { 0. });
        if !spinner.is_empty() {
            if source.paused {
                ui.icon(Icon::IPause, spinner.center_box(20., 20.), t.ink_muted);
            } else {
                ui.activity(spinner.center_box(20., 20.), t.accent_text);
            }
        }
        let label = ui.p.ellipsize(&text::LABEL_MD, &self.name, text_box.w - 2.);
        let hint = ui.p.ellipsize(&text::BODY_SM, &action, text_box.w - 2.);
        let title = text_box
            .center_box(text_box.w, 44.)
            .translate(crate::geom::Vec2::new(0., -5.));
        let (top, bottom) = title.split_top(24.);
        ui.p.text_in(top, &text::LABEL_MD, &label, t.ink, 0.);
        ui.p.text_in(bottom, &text::BODY_SM, &hint, t.ink_muted, 0.);
        let track = inner.split_bottom(design.track).1;
        ui.p.rect(track, design.track * 0.5, Paint::Solid(t.ink.fade(0.12)));
        if progress > 0. {
            ui.p.rect(
                track.split_left(track.w * progress).0,
                design.track * 0.5,
                Paint::Solid(t.accent),
            );
        }
        for (index, action) in design.open_actions.iter().enumerate() {
            let slot = Rect::new(
                buttons.x + index as f32 * 40.,
                buttons.center().y - 24.,
                40.,
                40.,
            );
            let (icon, hint) = match action {
                0 if source.paused => (Icon::IPlay, lang.text("Продолжить", "Resume")),
                0 => (Icon::IPause, lang.text("Приостановить", "Pause")),
                _ => (Icon::IClose, lang.text("Отменить", "Cancel")),
            };
            let hit = ui.icon_button(id2(scope, action as u64), slot, icon, false);
            if hit.hovered {
                ui.show_tooltip(hint, slot);
            }
            if event.is_none() && hit.clicked {
                ui.keys_taken = true;
                if action == 0 {
                    source.paused = !source.paused;
                } else {
                    source.reset();
                    if cx.focused {
                        cx.requests.push(if self.catalogue.is_some() {
                            Request::Open(crate::apps::AppKind::Photos, None)
                        } else {
                            Request::CloseSelf
                        });
                    }
                }
                ui.anims.mark_active();
            }
        }
    }
}

#[cfg(test)]
mod tests;
