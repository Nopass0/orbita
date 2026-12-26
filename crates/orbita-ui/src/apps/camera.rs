//! Demand-driven virtual viewfinder shared by desktop and phone Photos.
mod controls;
mod design;
pub(crate) mod recording;
use recording::Recording;
#[cfg(all(test, feature = "system"))]
mod tests;
pub(super) use design::Design;

use super::{AppCx, AppKind};
use crate::{
    gfx::bitmap::photos::{Framing, Output, Task},
    shell::{Notice, Status},
    system::{SystemPort, Thumbnail, ThumbnailRequest, ThumbnailTicket},
};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use core::task::Poll;
use orbita_mobile::camera::Capture;

pub(super) struct Work {
    task: Task,
    ticket: Option<Box<dyn ThumbnailTicket<Output>>>,
    at: Option<f64>,
}

impl Work {
    pub(super) fn new(task: Task) -> Self {
        Self {
            task,
            ticket: None,
            at: None,
        }
    }

    pub(super) fn pump(&mut self, sys: &mut dyn SystemPort, now: f64) -> Poll<Option<Output>> {
        if self.at == Some(now) {
            return Poll::Pending;
        }
        self.at = Some(now);
        if let Some(ticket) = &mut self.ticket {
            return ticket.poll();
        }
        match sys.photo(self.task.clone()) {
            ThumbnailRequest::Ready(output) => Poll::Ready(output),
            ThumbnailRequest::Pending(ticket) => {
                self.ticket = Some(ticket);
                Poll::Pending
            }
            ThumbnailRequest::Busy => Poll::Pending,
        }
    }
}

struct Exposure {
    jpeg: Arc<Vec<u8>>,
    bitmap: Thumbnail,
    zoom: u8,
    anchor: Option<[u16; 2]>,
    mirror: bool,
    framing: Framing,
}

#[derive(Default, PartialEq, Eq, Debug, Clone, Copy)]
enum State {
    #[default]
    Starting,
    Live,
    Offline,
    Invalid,
    TimedOut,
    Paused,
}

#[derive(Default)]
pub(super) struct Camera {
    current: Option<Exposure>,
    previous: Option<Thumbnail>,
    decoding: Option<Work>,
    saving: Option<(Work, Thumbnail)>,
    recent: Option<(String, Thumbnail)>,
    state: State,
    grid: Option<bool>,
    clip: Option<Recording>,
    video: bool,
    zoomed: bool,
    anchor: Option<[u16; 2]>,
    reticle: Option<(f64, crate::geom::Vec2)>,
    mirror: bool,
    framing: Framing,
    palette: Option<[crate::color::Color; 2]>,
    outstanding: bool,
    next: f64,
    timer: u8,
    deadline: Option<f64>,
    flash: Option<f64>,
    acquired: Option<f64>,
    pan: Option<crate::geom::Vec2>,
}

pub(super) enum Exit {
    Album,
    Photo(String),
    Movie(String),
}

impl Camera {
    pub(super) fn saving(&self) -> bool {
        self.saving.is_some() || self.clip.as_ref().is_some_and(|clip| clip.stopped)
    }

    pub(super) fn recording(&self) -> bool {
        self.clip.as_ref().is_some_and(|clip| !clip.stopped)
    }

    fn mirror(&self) -> bool {
        !self.video && self.mirror
    }

    fn framing(&self) -> Framing {
        if self.video {
            Framing::Sensor
        } else {
            self.framing
        }
    }

    fn zoom(&self) -> u8 {
        if !self.video && self.zoomed { 2 } else { 1 }
    }

    fn target(&self) -> Option<[u16; 2]> {
        self.anchor.filter(|_| self.zoom() == 2)
    }

    fn matches(&self, frame: &Exposure) -> bool {
        self.zoom() == frame.zoom
            && self.target() == frame.anchor
            && self.mirror() == frame.mirror
            && self.framing() == frame.framing
    }

    fn ready(&self) -> bool {
        !self.saving()
            && self.state == State::Live
            && self.current.as_ref().is_some_and(|f| self.matches(f))
    }

    fn stop(&mut self, why: State) {
        if let Some(clip) = &mut self.clip {
            clip.stopped = true;
        }
        self.state = why;
        self.outstanding = false;
        self.palette = None;
        self.current = None;
        self.previous = None;
        self.decoding = None;
        self.deadline = None;
        self.acquired = None;
        self.pan = None;
        self.reticle = None;
    }

    fn decode(&mut self, data: Arc<Vec<u8>>) {
        self.decoding = Some(Work::new(Task::Exposure {
            data,
            zoom: self.zoom(),
            anchor: self.target(),
            mirror: self.mirror(),
            framing: self.framing(),
        }));
    }

    fn update_transform(&mut self) {
        // Cancel the result, not a worker that might still own the input.
        self.decoding = None;
        if let Some(f) = self.current.as_ref().filter(|f| !self.matches(f)) {
            self.decode(f.jpeg.clone());
        }
    }

    fn receive(&mut self, sys: &mut dyn SystemPort, owner: u64, now: f64, interval: f64) {
        if self.saving() {
            return;
        }
        self.finish_decode(sys, now);
        if self.decoding.is_none() && (self.outstanding || now >= self.next) {
            // Pace from the start of a request. Charging the descriptor
            // round trip on top of every interval loses one UI cycle per
            // exposure. Skip missed intervals instead of bursting later.
            if !self.outstanding {
                if self.next <= 0. || now - self.next >= interval {
                    self.next = now;
                }
                self.next += interval;
            }
            let input = sys.camera_frame(owner);
            self.outstanding = matches!(input, Capture::Pending);
            match input {
                Capture::Offline => {
                    self.stop(State::Offline);
                    self.next = now + 1.;
                }
                Capture::Invalid => {
                    self.stop(State::Invalid);
                    self.next = now + 0.5;
                }
                Capture::TimedOut => {
                    self.stop(State::TimedOut);
                    self.next = now + 0.4;
                }
                Capture::Pending => {}
                Capture::Jpeg(jpeg) => {
                    if self
                        .current
                        .as_ref()
                        .is_some_and(|f| self.matches(f) && *f.jpeg == jpeg)
                    {
                        return;
                    }
                    self.decode(Arc::new(jpeg));
                    self.finish_decode(sys, now);
                }
            }
        }
    }

    fn finish_decode(&mut self, sys: &mut dyn SystemPort, now: f64) {
        let Some(job) = &mut self.decoding else {
            return;
        };
        let Poll::Ready(output) = job.pump(sys, now) else {
            return;
        };
        let Some(Work {
            task:
                Task::Exposure {
                    data,
                    zoom,
                    anchor,
                    mirror,
                    framing,
                },
            ..
        }) = self.decoding.take()
        else {
            return;
        };
        if let Some(Output::Exposure(bitmap)) = output {
            if let Some(prior) = self.current.as_ref().filter(|old| !self.matches(old)) {
                self.previous = Some(prior.bitmap.clone());
                self.acquired = Some(now);
            }
            // Keep the opening palette for this camera session. Changing
            // the gradient per exposure invalidates the full window and
            // makes the letterbox margins flash with the source video.
            self.palette.get_or_insert_with(|| bitmap.1.sensor_tints());
            self.current = Some(Exposure {
                jpeg: data,
                bitmap,
                zoom,
                anchor,
                mirror,
                framing,
            });
            self.acquired.get_or_insert(now);
            self.state = State::Live;
        } else {
            self.stop(State::Invalid);
            self.next = now + 0.5;
        }
    }

    fn saved(&mut self, cx: &mut AppCx, photo: Thumbnail, path: Option<String>) {
        let l = cx.settings.language;
        let notice = if let Some(path) = path {
            self.recent = Some((path.clone(), photo.1.library_card(photo.0)));
            Notice::new(
                l.text("Снимок сохранён", "Photo saved"),
                &path,
                Status::Success,
            )
            .with_file(&path)
        } else {
            Notice::new(
                l.text("Снимок не сохранён", "Capture failed"),
                l.text(
                    "Проверьте свободное место и права на папку «Изображения».",
                    "Check free space and access to Pictures.",
                ),
                Status::Warning,
            )
        };
        cx.notify(notice.from_app(AppKind::Photos));
    }

    fn save_recording(&mut self, cx: &mut AppCx, clip: Option<Recording>) {
        let l = cx.settings.language;
        let file = clip.and_then(|clip| {
            let (thumb, bytes) = clip.finish();
            let path = super::photos::save_clip(cx.sys, &bytes)?;
            self.recent = Some((path.clone(), thumb));
            Some(path)
        });
        let notice = if let Some(path) = file {
            Notice::new(
                l.text("Видео сохранено", "Video saved"),
                &path,
                Status::Success,
            )
            .with_file(&path)
        } else {
            Notice::new(
                l.text("Видео не сохранено", "Recording failed"),
                l.text(
                    "Проверьте свободное место и права на папку «Видео».",
                    "Check free space and access to Videos.",
                ),
                Status::Warning,
            )
        };
        cx.notify(notice.from_app(AppKind::Photos));
    }

    /// A clip or PNG export may complete while the view has left the foreground.
    /// This path never opens a camera, polls a sensor, or fires a timer.
    pub(super) fn service(&mut self, cx: &mut AppCx) {
        if self.clip.as_ref().is_some_and(|clip| clip.stopped) {
            let clip = self.clip.take();
            self.save_recording(cx, clip);
            return;
        }
        let Some((job, _)) = &mut self.saving else {
            return;
        };
        cx.ui.anims.mark_active();
        let Poll::Ready(output) = job.pump(cx.sys, cx.ui.now) else {
            return;
        };
        let Some((_, photo)) = self.saving.take() else {
            return;
        };
        let path = match output {
            Some(Output::Png(bytes)) => super::photos::save_exposure(cx.sys, true, &bytes),
            _ => None,
        };
        self.saved(cx, photo, path);
    }

    fn capture(&mut self, cx: &mut AppCx) {
        self.deadline = None;
        if !self.ready() {
            return;
        }
        let Some(frame) = &self.current else { return };
        if self.video {
            let d = cx.ui.views.photos.camera;
            self.clip = Recording::new(cx.ui.now, d.interval, d.seconds, frame);
            if self.clip.is_none() {
                self.save_recording(cx, None);
            }
            return;
        }
        self.flash = Some(cx.ui.now);
        cx.ui.anims.mark_active();
        let photo = frame.bitmap.clone();
        if frame.zoom == 1 && !frame.mirror && frame.framing == Framing::Sensor {
            let path = super::photos::save_exposure(cx.sys, false, &frame.jpeg);
            self.saved(cx, photo, path);
        } else {
            self.saving = Some((Work::new(Task::Snapshot(photo.1.clone())), photo));
        }
    }

    fn execute(&mut self, cx: &mut AppCx, op: &str) -> Option<Exit> {
        let now = cx.ui.now;
        if self.saving() {
            return None;
        }
        cx.ui.anims.mark_active();
        match op {
            "shutter" | "back" if self.recording() => {
                let clip = self.clip.take();
                self.save_recording(cx, clip);
            }
            "grid" => self.grid = Some(!self.grid.unwrap_or(cx.ui.views.photos.camera.grid)),
            _ if self.recording() => {}
            "video" => {
                self.deadline = None;
                self.video = !self.video;
                self.reticle = None;
                self.update_transform();
            }
            "back" if self.deadline.is_some() => self.deadline = None,
            "back" => return Some(Exit::Album),
            "recent" => {
                return Some(self.recent.as_ref().map_or(Exit::Album, |(path, _)| {
                    if path.ends_with(".avi") {
                        Exit::Movie(path.clone())
                    } else {
                        Exit::Photo(path.clone())
                    }
                }));
            }
            "sensor" | "square" | "portrait" | "zoom" | "mirror" if self.video => {}
            "timer" => {
                self.deadline = None;
                self.timer = match self.timer {
                    0 => 3,
                    3 => 10,
                    _ => 0,
                };
            }
            "sensor" | "square" | "portrait" => {
                self.deadline = None;
                self.reticle = None;
                self.anchor = None;
                self.framing = match op {
                    "square" => Framing::Square,
                    "portrait" => Framing::Portrait,
                    _ => Framing::Sensor,
                };
                self.update_transform();
            }
            "zoom" | "mirror" => {
                self.deadline = None;
                if op == "zoom" {
                    self.zoomed = !self.zoomed;
                    if !self.zoomed {
                        self.anchor = None;
                        self.reticle = None;
                    }
                } else {
                    self.mirror = !self.mirror;
                }
                self.update_transform();
            }
            "shutter" if self.deadline.is_some() => self.deadline = None,
            "shutter" if !self.ready() => self.next = 0.,
            "shutter" if self.timer > 0 => self.deadline = Some(now + self.timer as f64),
            "shutter" => self.capture(cx),
            _ => {}
        }
        None
    }
}
