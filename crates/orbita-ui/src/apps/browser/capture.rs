//! A foreground-only camera session. The page can request a camera but
//! cannot supply the identity shown by the permission sheet. No HTTP job,
//! background tab or WebView has access to the compositor or camera port.
mod photo;
mod prompt;
#[cfg(all(test, feature = "system"))]
mod tests;

use crate::{
    apps::{AppCx, camera::Work},
    geom::Rect,
    gfx::bitmap::photos::{Framing, Output, Task},
    media_access::CameraGrant,
    system::Thumbnail,
    ui::id2,
};
use alloc::{boxed::Box, format, string::String, sync::Arc, vec::Vec};
use core::{
    sync::atomic::{AtomicU64, Ordering},
    task::Poll,
};
use orbita_mobile::camera::Capture;
use orbita_web::Address;

const DENIED: &str = "NotAllowedError";
const DISCONNECTED: &str = "NotReadableError";
static SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Command {
    Start(u32),
    State {
        request: u32,
        enabled: bool,
        video: u32,
        photo: u32,
    },
    Stop(u32),
}

#[derive(Default)]
pub(super) struct Bridge {
    // The usual case (no camera) does not allocate a decoder or frame.
    current: Option<Box<Session>>,
    failure: Option<(u32, &'static str)>,
    // A rejected request must not allow script to keep the page behind a
    // permission sheet. Only a new native page click can ask again.
    needs_click: bool,
}

struct Session {
    id: u32,
    owner: u64,
    entered: Option<f64>,
    consent: Option<CameraGrant>,
    enabled: bool,
    sent: bool,
    video: u32,
    shot: u32,
    last_shot: u32,
    transfer: Option<photo::Transfer>,
    frame: Option<Thumbnail>,
    jpeg: Option<Arc<Vec<u8>>>,
    decoder: Option<Work>,
    due: f64,
    deadline: f64,
}

impl Session {
    fn new(id: u32) -> Self {
        Self {
            id,
            // A request ID from JS can start again at one on a reload.
            // The device must never return that previous owner's reply.
            owner: id2(0x43414d57, SEQUENCE.fetch_add(1, Ordering::Relaxed)),
            entered: None,
            consent: None,
            enabled: true,
            sent: false,
            video: 0,
            shot: 0,
            last_shot: 0,
            transfer: None,
            frame: None,
            jpeg: None,
            decoder: None,
            due: 0.,
            deadline: 0.,
        }
    }

    fn pump(&mut self, cx: &mut AppCx) -> Result<(), &'static str> {
        let now = cx.ui.now;
        if !self.enabled || self.sent && self.video == 0 && self.shot == 0 {
            self.deadline = now + 6.;
            return Ok(());
        }
        if now >= self.deadline {
            return Err(DISCONNECTED);
        }
        cx.ui.anims.mark_active();
        if self.decoder.is_none() && now >= self.due {
            let bytes = match cx.sys.camera_frame(self.owner) {
                Capture::Offline if !self.sent => return Err("NotFoundError"),
                Capture::Pending => return Ok(()),
                Capture::Jpeg(bytes) if bytes.len() <= orbita_mobile::camera::FRAME_LIMIT => bytes,
                _ => return Err(DISCONNECTED),
            };
            if self.frame.is_some() && self.jpeg.as_deref() == Some(&bytes) {
                self.exposed(now)?;
                return Ok(());
            }
            let data = Arc::new(bytes);
            self.jpeg = Some(Arc::clone(&data));
            self.decoder = Some(Work::new(Task::Exposure {
                data,
                zoom: 1,
                mirror: false,
                framing: Framing::Sensor,
                anchor: None,
            }));
        }
        if let Some(job) = self.decoder.as_mut()
            && let Poll::Ready(output) = job.pump(cx.sys, now)
        {
            let Some(Output::Exposure(frame)) = output else {
                return Err(DISCONNECTED);
            };
            self.decoder = None;
            self.frame = Some(frame);
            self.exposed(now)?;
        }
        Ok(())
    }

    fn exposed(&mut self, now: f64) -> Result<(), &'static str> {
        self.deadline = now + 6.;
        self.due = now + 1. / 12.;
        if self.shot != 0 {
            let bytes = self.jpeg.as_ref().ok_or(DISCONNECTED)?;
            self.transfer = Some(photo::Transfer::new(self.shot, bytes).ok_or(DISCONNECTED)?);
            self.last_shot = core::mem::take(&mut self.shot);
        }
        Ok(())
    }
}

impl Bridge {
    pub(super) fn apply(&mut self, cmd: Command, eligible: bool, page_click: bool) {
        match cmd {
            Command::Start(id) if self.current.is_none() && self.failure.is_none() => {
                if eligible && (!self.needs_click || page_click) {
                    self.current = Some(Box::new(Session::new(id)));
                } else {
                    self.needs_click = true;
                    self.failure = Some((id, DENIED));
                }
            }
            Command::Stop(id) if self.current.as_ref().is_some_and(|s| s.id == id) => {
                self.current = None;
            }
            Command::State {
                request,
                enabled,
                video,
                photo,
            } => {
                if !eligible {
                    self.revoke();
                    return;
                }
                let Some(s) = self.current.as_mut().filter(|s| s.sent && s.id == request) else {
                    return;
                };
                if !enabled {
                    if photo != 0 || s.transfer.is_some() || s.shot != 0 {
                        self.revoke();
                        return;
                    }
                    s.decoder = None;
                    s.frame = None;
                    s.jpeg = None;
                }
                s.enabled = enabled;
                s.video = video;
                if enabled && photo != 0 && s.last_shot != photo && s.transfer.is_none() {
                    s.shot = photo;
                    s.due = 0.;
                }
            }
            _ => {}
        }
    }

    pub(super) fn revoke(&mut self) {
        if let Some(session) = self.current.take() {
            self.needs_click = true;
            self.failure = Some((session.id, DENIED));
        }
    }

    pub(super) fn active(&self) -> bool {
        self.current.is_some()
    }

    // Errors carry no private data. In particular a denied WebView can
    // settle the Promise without ever executing an interactive camera step.
    pub(super) fn failure(&mut self) -> Option<String> {
        self.failure
            .take()
            .map(|(id, error)| format!("[11,{id},\"{error}\"]"))
    }

    pub(super) fn ready(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|s| !s.sent && s.frame.is_some() || s.transfer.is_some())
    }

    // Called only in the trusted UI callback, with an idle foreground JS
    // realm. Validate the document and window again for EACH photo chunk.
    pub(super) fn reply(&mut self, cx: &AppCx, url: &str, epoch: u64) -> Option<String> {
        let s = self.current.as_mut()?;
        if !s.consent.as_ref()?.valid_site(cx, url, epoch) {
            self.revoke();
            return None;
        }
        if !s.sent {
            let (w, h) = s.frame.as_ref()?.1.dimensions();
            s.sent = true;
            return Some(format!("[11,{},0,{w},{h}]", s.id));
        }
        let transfer = s.transfer.as_mut()?;
        let (packet, done) = transfer.next(s.id);
        if done {
            s.transfer = None;
        }
        Some(packet)
    }

    /// Return the remaining page rectangle. While asking, suppress all
    /// document hit-testing, including the event that closes the sheet.
    pub(super) fn ui(&mut self, cx: &mut AppCx, body: Rect, url: &str, epoch: u64) -> Option<Rect> {
        let Some(s) = self.current.as_mut() else {
            return Some(body);
        };
        if !cx.focused || !cx.settings.camera_allowed() || epoch == 0 {
            self.revoke();
            return Some(body);
        }
        let Some(origin) = Address::parse(url).filter(|u| u.secure()) else {
            self.revoke();
            return Some(body);
        };
        if let Some(consent) = s.consent.as_ref() {
            if !consent.valid_site(cx, url, epoch) {
                self.revoke();
                return Some(body);
            }
            let Some(area) = prompt::status(cx, body, origin.authority(), s.owner, s.sent) else {
                self.revoke();
                cx.ui.anims.mark_active();
                return None;
            };
            if let Err(error) = s.pump(cx) {
                self.failure = Some((s.id, error));
                self.current = None;
            }
            return Some(area);
        }
        let start = *s.entered.get_or_insert(cx.ui.now);
        let allow = prompt::ask(cx, body, origin.authority(), s.owner, start)?;
        cx.ui.anims.mark_active();
        if allow {
            s.consent = CameraGrant::for_site(cx, url, epoch);
            s.deadline = cx.ui.now + 6.;
            if s.consent.is_none() {
                self.revoke();
            }
        } else {
            self.revoke();
        }
        None
    }

    pub(super) fn draw(
        &self,
        cx: &mut AppCx,
        key: u32,
        area: Rect,
        radius: f32,
        cover: bool,
    ) -> bool {
        let Some(s) = self
            .current
            .as_deref()
            .filter(|s| s.sent && key != 0 && s.video == key)
        else {
            return false;
        };
        if area.is_empty() {
            return true;
        }
        cx.ui
            .p
            .rect(area, radius, crate::gfx::Paint::Solid(crate::Color::BLACK));
        if let Some((image, bytes)) = s.frame.as_ref().filter(|_| s.enabled) {
            let (w, h) = bytes.dimensions();
            let (x, y) = (area.w / w as f32, area.h / h as f32);
            let scale = if cover { x.max(y) } else { x.min(y) };
            let rect = area.center_box(w as f32 * scale, h as f32 * scale);
            cx.ui.push_clip(area, radius);
            cx.ui.p.media_frame(s.owner, rect, *image, bytes);
            cx.ui.pop_clip();
        }
        true
    }
}
