//! Trusted camera flow for an installed Android Activity. A grant is scoped
//! to its certificate, file stamp, window and foreground session. No DEX
//! runs in the viewfinder. Only an accepted thumbnail can cross the boundary.
use super::*;
use crate::{
    apps::camera::Work as Decode,
    gfx::bitmap::{
        BitmapWallpaper,
        photos::{Framing, Output, Task},
    },
    media_access::CameraGrant,
    system::Thumbnail,
};
use orbita_apk::{CameraRequest, CameraThumbnail, Signature};
use orbita_mobile::camera::Capture;

mod prompt;
#[cfg(all(test, feature = "system"))]
mod tests;
pub(super) use prompt::present;

#[derive(Default)]
pub(super) struct Bridge {
    signer: Option<[u8; 32]>,
    grant: Option<CameraGrant>,
    dialog: Option<Dialog>,
    pub(super) display: Option<Thumbnail>,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Permission,
    Open,
    Live,
    Review,
}

struct Dialog {
    step: Step,
    entered: f64,
    preview: Option<Thumbnail>,
    // Scoped to a live dialog. Never reuse a frame across owners or grants.
    last_jpeg: Option<Arc<Vec<u8>>>,
    photo: Option<CameraThumbnail>,
    job: Option<Decode>,
    due: f64,
    deadline: f64,
    owner: u64,
}

impl Dialog {
    fn new(step: Step, now: f64, owner: u64) -> Self {
        Self {
            step,
            entered: now,
            preview: None,
            last_jpeg: None,
            photo: None,
            job: None,
            due: now,
            deadline: now + 6.,
            owner,
        }
    }

    // Receive and decode independently of UI input. A worker ticket is
    // dropped on cancel, even if a decoder will finish later.
    fn pump(
        &mut self,
        cx: &mut AppCx,
        grant: &CameraGrant,
        package: &str,
        cert: &[u8; 32],
    ) -> Result<(), Capture> {
        let now = cx.ui.now;
        if self.step != Step::Live {
            return Ok(());
        }
        if now >= self.deadline {
            return Err(Capture::TimedOut);
        }
        cx.ui.anims.mark_active();
        if self.job.is_none() && now >= self.due {
            if !grant.valid_apk(cx, package, cert) {
                return Err(Capture::Offline);
            }
            match cx.sys.camera_frame(self.owner) {
                Capture::Pending => return Ok(()),
                Capture::Jpeg(data) => {
                    // A virtual camera or a slow device may return the exact
                    // same exposure more than once. Keep polling the sensor
                    // and checking access, but avoid repeating a decode.
                    if self.preview.is_some() && self.last_jpeg.as_deref() == Some(&data) {
                        self.deadline = now + 6.;
                        self.due = now + 1. / 12.;
                        return Ok(());
                    }
                    let data = Arc::new(data);
                    self.last_jpeg = Some(Arc::clone(&data));
                    self.job = Some(Decode::new(Task::Exposure {
                        data,
                        zoom: 1,
                        mirror: false,
                        framing: Framing::Sensor,
                        anchor: None,
                    }));
                }
                error => return Err(error),
            }
        }
        if let Some(job) = &mut self.job {
            if !grant.valid_apk(cx, package, cert) {
                return Err(Capture::Offline);
            }
            if let Poll::Ready(output) = job.pump(cx.sys, now) {
                let Some(Output::Exposure(image)) = output else {
                    return Err(Capture::Invalid);
                };
                self.job = None;
                self.preview = Some(image);
                self.deadline = now + 6.;
                self.due = now + 1. / 12.;
            }
        }
        Ok(())
    }

    fn freeze(&mut self, now: f64) -> Result<(), Error> {
        let (id, frame) = self.preview.as_ref().ok_or(Error::State)?;
        let photo = frame.android_photo().ok_or(Error::State)?;
        let image = BitmapWallpaper::from_android_photo(&photo);
        self.preview = Some((id.rotate_left(3) ^ 0xaca5, Arc::new(image)));
        self.photo = Some(photo);
        self.last_jpeg = None;
        self.job = None;
        self.step = Step::Review;
        self.entered = now;
        Ok(())
    }
}

impl Bridge {
    pub(super) fn bind(&mut self, signature: Signature) {
        if let Signature::V2(hash) = signature {
            self.signer = Some(hash);
        }
    }

    fn forget(&mut self) {
        self.dialog = None;
        self.display = None;
        self.grant = None;
    }

    fn valid(&self, cx: &AppCx, recipient: Option<&drops::Recipient>) -> bool {
        let Some(id) = recipient.and_then(|r| r.current_id(cx.sys)) else {
            return false;
        };
        self.signer
            .as_ref()
            .zip(self.grant.as_ref())
            .is_some_and(|(cert, grant)| grant.valid_apk(cx, id, cert))
    }
}

impl Android {
    pub(super) fn revoke_camera(&mut self) {
        if let Page::Running { activity, .. } = &mut self.page {
            activity.revoke_camera();
        }
        self.camera.forget();
    }

    fn reset_camera_input(&mut self, cx: &mut AppCx) {
        self.sequence = self.sequence.wrapping_add(1);
        self.entered = None;
        self.armed_at = cx.ui.now + 0.35;
        if cx.focused {
            cx.ui.active = None;
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        cx.ui.anims.mark_active();
    }

    fn finish_camera(
        &mut self,
        cx: &mut AppCx,
        answer: Option<CameraThumbnail>,
    ) -> Result<(), Error> {
        // Recheck both the policy and the *installed* file, not the text of
        // the package label the application put in its manifest.
        if answer.is_some() && !self.camera.valid(cx, self.receiver.as_ref()) {
            return Err(Error::Storage);
        }
        let Page::Running { activity, .. } = &mut self.page else {
            return Err(Error::State);
        };
        match activity.camera_request() {
            Some(CameraRequest::Permission(_)) => activity.camera_permission(false)?,
            Some(CameraRequest::Capture(_)) => activity.camera_result(answer)?,
            None => return Err(Error::State),
        }
        if activity.needs_save() {
            cx.sys.android_save(activity)?;
        }
        if !activity
            .views()
            .iter()
            .any(|v| activity.camera_image(v.identity()).is_some())
        {
            self.camera.forget();
        }
        self.reset_camera_input(cx);
        Ok(())
    }

    pub(super) fn camera_ui(&mut self, cx: &mut AppCx, body: Rect) -> bool {
        let Page::Running { activity, .. } = &self.page else {
            return false;
        };
        if activity.camera_request().is_none() && self.camera.grant.is_none() {
            return false;
        }
        if !cx.focused {
            self.revoke_camera();
            return false;
        }
        match self.render_camera(cx, body) {
            Ok(rendered) => rendered,
            Err(error) => {
                self.revoke_camera();
                self.set(Page::Failed(error));
                cx.ui.anims.mark_active();
                true
            }
        }
    }

    fn render_camera(&mut self, cx: &mut AppCx, body: Rect) -> Result<bool, Error> {
        let Page::Running { activity, .. } = &self.page else {
            return Err(Error::State);
        };
        let request = activity.camera_request();
        let lang = cx.settings.language;
        if self
            .receiver
            .as_ref()
            .and_then(|r| r.current_id(cx.sys))
            .is_none()
        {
            return Err(Error::Storage);
        }
        if !cx.settings.camera_allowed()
            || (self.camera.grant.is_some() && !self.camera.valid(cx, self.receiver.as_ref()))
        {
            self.camera.forget();
            if request.is_some() {
                self.finish_camera(cx, None)?;
            } else {
                self.revoke_camera();
            }
            cx.notify(
                Notice::new(
                    lang.text("Доступ к камере закрыт", "Camera access blocked"),
                    lang.text("Проверьте настройки доступа", "Check your privacy settings"),
                    Status::Warning,
                )
                .from_app(AppKind::Packages),
            );
            return Ok(true);
        }
        let Some(request) = request else {
            if self.camera.display.is_some()
                && !activity
                    .views()
                    .iter()
                    .any(|v| activity.camera_image(v.identity()).is_some())
            {
                self.revoke_camera();
            }
            return Ok(false);
        };
        if self.camera.dialog.is_none() {
            self.camera.display = None;
            self.reset_camera_input(cx);
            let step = match request {
                CameraRequest::Permission(_) => Step::Permission,
                CameraRequest::Capture(_) if self.camera.grant.is_some() => Step::Live,
                CameraRequest::Capture(_) => Step::Open,
            };
            // A delayed reply to a cancelled sensor request must not cross
            // into the next request in the same window.
            self.camera.dialog = Some(Dialog::new(step, cx.ui.now, id2(cx.wid, self.sequence)));
        }
        let id = self
            .receiver
            .as_ref()
            .and_then(|r| r.current_id(cx.sys))
            .ok_or(Error::Storage)?;
        let cert = self.camera.signer.ok_or(Error::SignerUnsupported)?;
        let mut dialog = self.camera.dialog.take().ok_or(Error::State)?;
        if dialog.step == Step::Live {
            let grant = self.camera.grant.as_ref().ok_or(Error::State)?;
            if let Err(failure) = dialog.pump(cx, grant, id, &cert) {
                self.camera.forget();
                self.finish_camera(cx, None)?;
                let reason = match failure {
                    Capture::Invalid => lang.text("Повреждённый кадр", "Invalid camera frame"),
                    Capture::TimedOut => lang.text("Камера не ответила", "Camera timed out"),
                    _ => lang.text("Камера не подключена", "Camera disconnected"),
                };
                cx.notify(
                    Notice::new(
                        lang.text("Снимок не передан", "No photo shared"),
                        reason,
                        Status::Warning,
                    )
                    .from_app(AppKind::Packages),
                );
                return Ok(true);
            }
        }
        let decision = dialog.render(cx, body, id, &cert, self.sequence);
        match decision {
            None => self.camera.dialog = Some(dialog),
            Some(false) => {
                self.camera.forget();
                self.finish_camera(cx, None)?;
            }
            Some(true) => match dialog.step {
                Step::Permission | Step::Open => {
                    self.camera.grant =
                        Some(CameraGrant::for_apk(cx, id, &cert).ok_or(Error::State)?);
                    if dialog.step == Step::Permission {
                        let Page::Running { activity, .. } = &mut self.page else {
                            return Err(Error::State);
                        };
                        activity.camera_permission(true)?;
                        if activity.needs_save() {
                            cx.sys.android_save(activity)?;
                        }
                    }
                    self.reset_camera_input(cx);
                }
                Step::Live => {
                    if !self.camera.valid(cx, self.receiver.as_ref()) {
                        return Err(Error::Storage);
                    }
                    dialog.freeze(cx.ui.now)?;
                    self.camera.dialog = Some(dialog);
                    self.reset_camera_input(cx);
                }
                Step::Review => {
                    self.camera.display = dialog.preview.take();
                    self.finish_camera(cx, Some(dialog.photo.take().ok_or(Error::State)?))?;
                }
            },
        }
        Ok(true)
    }
}
