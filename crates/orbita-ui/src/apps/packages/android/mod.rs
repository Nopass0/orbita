//! APKs run only after two distinct, explicit steps. Inspecting metadata
//! and writing the confirmed file never call Android lifecycle methods.
use super::*;
use crate::{
    Color, Vec2,
    apps::{AppKind, ShellDesign, icon_pack},
    system::{FileSnapshot, ThumbnailRequest, ThumbnailTicket},
    tokens::TextStyle,
    ui::Ui,
};
use alloc::{boxed::Box, sync::Arc};
use core::task::Poll;
use orbita_abi::appearance::Language;
use orbita_apk::{Activity, Error, Operation, Package, installed_path, user_apk};

mod archive;
mod camera;
mod content;
mod display;
mod drops;
mod haptics;
mod sensors;
mod keys;
mod links;
mod notices;
mod permission;
mod runner;
#[cfg(feature = "stream-launch")]
mod stream;
#[cfg(all(test, feature = "system"))]
mod tests;
mod text_share;
mod view;
mod visibility;
mod web;

type Review = Result<Package, Error>;

enum Work {
    Read,
    Ready(Arc<Vec<u8>>),
    Worker(Box<dyn ThumbnailTicket<Review>>),
}

struct Job {
    sent_text: Option<(crate::apps::SharedText, FileSnapshot)>,
    // Pin the installation before handing its bytes to a review worker.
    // Equal bytes can belong to a new installation or a different home.
    target: Option<FileSnapshot>,
    path: String,
    work: Work,
    remove: bool,
    // Hold the proposed version while the existing installation passes
    // through the same background signature and manifest checks.
    candidate: Option<Box<Package>>,
}

struct Entry {
    name: String,
    path: String,
    installed: bool,
}

#[derive(Default)]
enum Page {
    #[default]
    Hidden,
    Catalog(Vec<Entry>),
    PcList(Vec<Entry>),
    Console(compat::Panel),
    TextShare(Box<text_share::Panel>),
    Message {
        label: String,
        feedback: runner::Feedback,
    },
    Loading(Job),
    Metadata {
        preview: Box<orbita_apk::Preview>,
        logo: Option<icon_pack::Tile>,
        source: String,
    },
    Review {
        package: Package,
        source: String,
        logo: Option<icon_pack::Tile>,
        installed: bool,
        deleting: bool,
        target: Option<FileSnapshot>,
    },
    Running {
        label: String,
        activity: Activity,
        editors: runner::Editors,
    },
    Failed(Error),
}

#[derive(Default)]
pub(super) struct Android {
    page: Page,
    entered: Option<f64>,
    scroll: f32,
    // Confirmation is never triggered by the second half of a double-tap.
    armed_at: f64,
    // Never transfer a held pointer press to a different confirmation.
    sequence: u64,
    selected: Option<usize>,
    offsets: Vec<f32>,
    camera: camera::Bridge,
    notices: notices::Bridge,
    picker: Option<content::Picker>,
    archive: Option<archive::Selection>,
    #[cfg(feature = "stream-launch")]
    stream: stream::Card,
    visibility: Option<visibility::Consent>,
    sensor_prompt: Option<sensors::Consent>,
    attachment: Option<crate::system::Thumbnail>,
    receiver: Option<drops::Recipient>,
    offer: Option<drops::Offer>,
    link: Option<links::Prompt>,
    approved_download: Option<ConfirmedDownload>,
    approved_visit: Option<(orbita_web::Address, orbita_apk::BrowserRoute)>,
    web_prompt: Option<links::Prompt>,
    web: Option<web::Surface>,
}

pub(super) enum Frame {
    Rendered,
    Native,
    RefreshNative,
}

enum Event {
    Catalog,
    PcList,
    RunConsole,
    InputConsole(compat::InputAction),
    ManageConsole,
    ApplyConsole,
    AnswerConsole(orbita_compat::DialogAnswer),
    CopyConsole,
    CopyHash,
    EditConsole,
    ShareText,
    Native,
    RefreshNative,
    Files,
    Edit,
    Select(String),
    Back,
    Remove,
    Confirm,
    Click(usize),
    Notification(orbita_apk::NotificationAction),
    ToggleOptions,
    SelectOption(u32),
    LongClick(usize),
    Seek(usize, u16, bool),
    Touch(usize, orbita_apk::TouchAction, [f32; 2]),
    Input(usize, String),
    Keys(Vec<orbita_apk::KeyEvent>),
}

impl Job {
    fn poll(&mut self, sys: &mut dyn SystemPort) -> Poll<Review> {
        let package = core::task::ready!(self.review(sys))?;
        if let Some(mut next) = self.candidate.take() {
            next.prepare_update(package)?;
            return Poll::Ready(Ok(*next));
        }
        if !self.remove
            && package.installable().is_ok()
            && let Some(dest) = installed_path(&package.info().id)
            && dest != self.path
            && sys.android_catalog()?.contains(&package.info().id)
        {
            self.candidate = Some(Box::new(package));
            self.target = sys.share_snapshot(&dest);
            self.work = Work::Ready(sys.android_snapshot(&dest)?);
            return Poll::Pending;
        }
        Poll::Ready(Ok(package))
    }

    fn review(&mut self, sys: &mut dyn SystemPort) -> Poll<Review> {
        if matches!(self.work, Work::Read) {
            if self.path.starts_with(orbita_apk::DIRECTORY) {
                self.target = sys.share_snapshot(&self.path);
            }
            let bytes = sys.android_snapshot(&self.path)?;
            self.work = Work::Ready(bytes);
        }
        match &mut self.work {
            Work::Ready(bytes) => match sys.android_review(Arc::clone(bytes)) {
                ThumbnailRequest::Busy => Poll::Pending,
                ThumbnailRequest::Pending(ticket) => {
                    self.work = Work::Worker(ticket);
                    Poll::Pending
                }
                ThumbnailRequest::Ready(ready) => Poll::Ready(ready.unwrap_or(Err(Error::Storage))),
            },
            Work::Worker(ticket) => ticket.poll().map(|v| v.unwrap_or(Err(Error::Storage))),
            Work::Read => Poll::Ready(Err(Error::Storage)),
        }
    }
}

impl Android {
    fn revoke_console_input(&mut self) {
        if let Page::Console(panel) = &self.page
            && let Some(next) = panel.revoke_input()
        {
            self.set(Page::Console(next));
        }
    }

    fn set(&mut self, page: Page) {
        self.camera = camera::Bridge::default();
        self.notices = notices::Bridge::default();
        self.archive = None;
        self.picker = None;
        self.visibility = None;
        self.sensor_prompt = None;
        self.attachment = None;
        self.receiver = None;
        self.offer = None;
        self.link = None;
        self.approved_download = None;
        self.approved_visit = None;
        self.web_prompt = None;
        #[cfg(feature = "stream-launch")]
        self.stream.leave(core::mem::replace(&mut self.page, page));
        #[cfg(not(feature = "stream-launch"))]
        {
            self.page = page;
        }
        self.entered = None;
        self.scroll = 0.;
        self.selected = None;
        self.offsets.clear();
        self.sequence = self.sequence.wrapping_add(1);
    }

    /// A new request can supersede a pending review. A running application
    /// belongs to the user and must not be closed by another script.
    pub(super) fn replace_review(&mut self, path: &str, sys: &mut dyn SystemPort) -> bool {
        self.visibility.is_none()
            && self.sensor_prompt.is_none()
            && !matches!(
                self.page,
                Page::Running { .. }
                    | Page::TextShare(_)
                    | Page::Console(
                        compat::Panel::Running(_)
                            | compat::Panel::Input(_)
                            | compat::Panel::Prompt(_)
                            | compat::Panel::Confirm(_)
                    )
                    | Page::Hidden
            )
            && self.route(path, sys)
    }

    pub(super) fn route(&mut self, path: &str, sys: &mut dyn SystemPort) -> bool {
        if let Some(path) = path.strip_prefix("compat:") {
            self.review_program(String::from(path));
            return true;
        }
        if compat::candidate(path) || compat::installer(path) {
            self.review_program(String::from(path));
            return true;
        }
        if path == "android" {
            self.catalog(sys);
            return true;
        }
        if let Some(id) = path.strip_prefix("android-remove:") {
            if let Some(file) = installed_path(id) {
                self.select(file, true)
            } else {
                self.set(Page::Failed(Error::Storage))
            }
            return true;
        }
        if path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("apk"))
        {
            self.select(String::from(path), false);
            return true;
        }
        false
    }

    fn review_program(&mut self, path: String) {
        self.set(Page::Console(compat::Panel::Read(path)));
        self.armed_at = f64::INFINITY;
    }

    fn select(&mut self, path: String, remove: bool) {
        if !user_apk(&path) {
            self.set(Page::Failed(Error::Storage));
            return;
        }
        self.set(Page::Loading(Job {
            sent_text: None,
            target: None,
            path,
            work: Work::Read,
            remove,
            candidate: None,
        }));
    }

    fn catalog(&mut self, sys: &mut dyn SystemPort) {
        let mut items = Vec::new();
        match sys.android_catalog() {
            Ok(names) => {
                for name in names {
                    if let Some(path) = installed_path(&name) {
                        items.push(Entry {
                            name,
                            path,
                            installed: true,
                        })
                    }
                }
            }
            Err(e) => {
                self.set(Page::Failed(e));
                return;
            }
        }
        #[cfg(feature = "stream-launch")]
        if let Err(error) = self.stream_catalog(sys, &mut items) {
            self.set(Page::Failed(error));
            return;
        }
        self.downloads(sys, items, false);
    }

    fn downloads(&mut self, sys: &mut dyn SystemPort, mut items: Vec<Entry>, pc: bool) {
        if pc && let Ok(names) = sys.compat_catalog() {
            for name in names {
                if let Some(path) = orbita_compat::Portable::installed_path(&name) {
                    items.push(Entry {
                        name,
                        path,
                        installed: true,
                    });
                }
            }
        }
        let installed = items.len();
        for dir in ["/home/user/Загрузки", "/home/user/Downloads", "/home/user"] {
            let Ok(names) = sys.list_dir(dir) else {
                continue;
            };
            for file in names {
                if items.len() >= installed + 24 {
                    break;
                }
                let matches = if pc {
                    compat::candidate(&file.name)
                } else {
                    file.name
                        .rsplit_once('.')
                        .is_some_and(|(_, s)| s.eq_ignore_ascii_case("apk"))
                };
                if file.is_dir || !matches {
                    continue;
                }
                let path = format!("{dir}/{}", file.name);
                #[cfg(feature = "stream-launch")]
                if !pc && items.iter().any(|item| item.path == path) {
                    continue;
                }
                if (pc && orbita_compat::user_path(&path)) || (!pc && user_apk(&path)) {
                    items.push(Entry {
                        name: file.name,
                        path,
                        installed: false,
                    })
                }
            }
        }
        self.set(if pc {
            Page::PcList(items)
        } else {
            Page::Catalog(items)
        });
    }

    fn poll(&mut self, cx: &mut AppCx) {
        #[cfg(feature = "stream-launch")]
        {
            self.stream.evict_stale();
            if self.restore_stream(cx.ui.now) {
                return;
            }
        }
        if let Page::Metadata { preview, .. } = &mut self.page {
            #[cfg(feature = "stream-launch")]
            let complete = match self.stream.advance(preview, cx.sys) {
                Ok(complete) => complete,
                Err(error) => {
                    self.set(Page::Failed(error));
                    return;
                }
            };
            #[cfg(not(feature = "stream-launch"))]
            let complete = preview.advance();
            if !complete {
                cx.ui.anims.mark_active();
            } else if let Some(error) = preview.error() {
                self.set(Page::Failed(error));
            } else {
                #[cfg(feature = "stream-launch")]
                if let Err(error) = self.checked_stream(cx) {
                    self.set(Page::Failed(error));
                }
            }
            return;
        }
        if let Page::Console(panel) = &mut self.page {
            if matches!(
                panel,
                compat::Panel::Read(_) | compat::Panel::Checking(_) | compat::Panel::Running(_)
            ) {
                #[cfg(feature = "test-win-input")]
                if cx.focused && matches!(panel, compat::Panel::Running(_)) {
                    cx.sys.win_input_poll(cx.wid, self.sequence);
                }
                match panel.poll(cx.sys, cx.ui.now) {
                    Poll::Ready(next) => {
                        self.set(Page::Console(next));
                        self.armed_at = cx.ui.now + 0.42;
                    }
                    Poll::Pending => cx.ui.anims.mark_active(),
                }
            }
            return;
        }
        let Page::Loading(job) = &mut self.page else {
            return;
        };
        let now = cx.ui.now;
        let since = *self.entered.get_or_insert(now);
        let reply = if now < since || now - since > 45. {
            Poll::Ready(Err(Error::Budget))
        } else {
            job.poll(cx.sys)
        };
        let Poll::Ready(result) = reply else {
            cx.ui.anims.mark_active();
            return;
        };
        let next = match result {
            Err(Error::Limit)
                if !job.remove && job.candidate.is_none() && job.sent_text.is_none() =>
            {
                match cx.sys.android_preview(&job.path) {
                    Ok(mut review) => {
                        cx.ui.anims.mark_active();
                        Page::Metadata {
                            logo: review
                                .info
                                .preview_png
                                .take()
                                .and_then(|png| icon_pack::android(&png, None)),
                            preview: Box::new(review),
                            source: job.path.clone(),
                        }
                    }
                    Err(e) => Page::Failed(e),
                }
            }
            Err(e) => Page::Failed(e),
            Ok(package) => {
                let tag = cx
                    .ui
                    .locale
                    .active_tag()
                    .unwrap_or(cx.settings.language.key());
                let profile = if cx.ui.touch {
                    orbita_apk::DeviceProfile::Phone
                } else {
                    orbita_apk::DeviceProfile::Desktop
                };
                let package = package
                    .with_language(tag)
                    .with_device_profile(profile)
                    .with_time_zone(
                        cx.settings.android_time_zone(),
                        Some(crate::shell::Settings::android_named_zone),
                    );
                let installed =
                    installed_path(&package.info().id).as_deref() == Some(job.path.as_str());
                let in_library = job
                    .path
                    .strip_prefix(orbita_apk::DIRECTORY)
                    .is_some_and(|p| p.starts_with('/'));
                if (in_library || job.remove) && !installed {
                    Page::Failed(Error::Changed)
                } else if let Some((text, stamp)) = job.sent_text.take() {
                    if !installed
                        || !package.accepts_text()
                        || package.uses_preferences()
                        || !text.current(cx.sys)
                        || cx.sys.share_snapshot(&job.path) != Some(stamp)
                        || cx.sys.android_apply(Operation::Check, &package).is_err()
                    {
                        Page::Failed(Error::Changed)
                    } else {
                        Page::TextShare(Box::new(text_share::Panel::selection(
                            package, text, stamp,
                        )))
                    }
                } else {
                    // Decode at most once per reviewed snapshot, never on
                    // every scroll frame or on a transition to deletion.
                    let logo = icon_pack::android_package(&package);
                    Page::Review {
                        package,
                        source: job.path.clone(),
                        logo,
                        installed,
                        deleting: job.remove,
                        target: job.target,
                    }
                }
            }
        };
        self.set(next);
        self.armed_at = now + 0.32;
    }

    fn confirm(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        self.check_archive(cx);
        if !cx.focused || self.visibility.is_some() || self.sensor_prompt.is_some() {
            return Ok(());
        }
        self.confirm_with_visibility(cx, None)
    }

    fn confirm_with_visibility(
        &mut self,
        cx: &mut AppCx,
        visible: Option<Vec<orbita_apk::VisiblePackage>>,
    ) -> Result<(), Error> {
        self.confirm_with_sensors(cx, visible, None)
    }

    fn confirm_with_sensors(
        &mut self,
        cx: &mut AppCx,
        visible: Option<Vec<orbita_apk::VisiblePackage>>,
        decision: Option<sensors::Decision>,
    ) -> Result<(), Error> {
        let lang = cx.settings.language;
        let Page::Review {
            package,
            source,
            installed,
            deleting,
            target,
            ..
        } = &mut self.page
        else {
            return Err(Error::State);
        };
        if !*deleting {
            package.installable()?;
        }
        let path = installed_path(&package.info().id).ok_or(Error::Storage)?;
        if (*installed || package.update_from().is_some())
            && (target.is_none() || cx.sys.share_snapshot(&path) != *target)
        {
            return Err(Error::Changed);
        }
        let name = package.info().label.clone();
        match (*installed, *deleting) {
            (false, false) => {
                let title = if package.update_from().is_some() {
                    cx.sys.android_apply(Operation::Update, package)?;
                    package.finish_update();
                    lang.text("Приложение обновлено", "Application updated")
                } else {
                    cx.sys.android_apply(Operation::Install, package)?;
                    lang.text("Приложение установлено", "Application installed")
                };
                self.archive = None;
                *installed = true;
                *target = cx.sys.share_snapshot(&path);
                source.clone_from(&path);
                self.sequence = self.sequence.wrapping_add(1);
                self.scroll = 0.;
                self.armed_at = cx.ui.now + 0.55;
                cx.notify(
                    Notice::new(title, &name, Status::Success)
                        .from_app(AppKind::Packages)
                        .with_file(&path),
                );
            }
            (true, true) => {
                cx.sys.android_apply(Operation::Remove, package)?;
                cx.notify(
                    Notice::new(
                        lang.text("Приложение удалено", "Application removed"),
                        &name,
                        Status::Info,
                    )
                    .from_app(AppKind::Packages),
                );
                self.catalog(cx.sys);
            }
            (true, false) => {
                if visible.is_none() && package.requests_installed_packages() {
                    cx.sys.android_apply(Operation::Check, package)?;
                    self.sequence = self.sequence.wrapping_add(1);
                    self.visibility = Some(visibility::Consent::begin(path, cx)?);
                    return Ok(());
                }
                if decision.is_none() && let Some(device) = Self::sensor_source(cx)
                    && package.requests_sensors()
                {
                    cx.sys.android_apply(Operation::Check, package)?;
                    self.sequence = self.sequence.wrapping_add(1);
                    self.sensor_prompt = Some(sensors::Consent::open(cx, device, visible));
                    return Ok(());
                }
                package.grant_sensors(match decision {
                    Some(sensors::Decision::Allow(source)) if cx.focused => Some(source),
                    _ => None,
                });
                let values = if package.uses_preferences() {
                    cx.sys.android_preferences(package)?
                } else {
                    cx.sys.android_apply(Operation::Check, package)?;
                    Default::default()
                };
                let Page::Review { mut package, logo, .. } = core::mem::take(&mut self.page) else {
                    return Err(Error::State);
                };
                package.set_drawing_fonts(
                    crate::gfx::text::ONEST_TTF,
                    crate::gfx::text::JETBRAINS_MONO_TTF,
                    crate::gfx::text::HAN_OTF,
                );
                if package.share_only() {
                    self.set(Page::TextShare(Box::new(text_share::Panel::new(package))));
                    self.armed_at = cx.ui.now + 0.42;
                    return Ok(());
                }
                let receiver = drops::Recipient::capture(cx.sys, &path, &package.info().id, logo);
                let signer = package.signature();
                let requester = package.info().id.clone();
                let mut activity =
                    package.launch_with_catalog(values, visible.unwrap_or_default())?;
                if activity.needs_save() {
                    cx.sys.android_save(&mut activity)?;
                }
                if activity.requests_file_browser() {
                    // The headless Activity has finished. Discard it and
                    // any drag receiver before showing a trusted prompt.
                    self.catalog(cx.sys);
                    if !matches!(self.page, Page::Catalog(_)) {
                        return Err(Error::Storage);
                    }
                    self.visibility = Some(visibility::Consent::files(path, requester, cx)?);
                    return Ok(());
                }
                if activity.depth() == 0 {
                    // No live DEX state, event receiver, or application action
                    // survives finish(). The message stays inside this window.
                    let message = activity.take_toast().ok_or(Error::State)?;
                    self.set(Page::Message {
                        label: name,
                        feedback: runner::Feedback::completed(message),
                    });
                    cx.ui.focus = None;
                    cx.ui.active = None;
                    cx.ui.hide_keyboard = true;
                    return Ok(());
                }
                self.set(Page::Running {
                    label: name,
                    activity,
                    editors: runner::Editors::default(),
                });
                self.receiver = receiver;
                self.camera.bind(signer);
                self.notices.bind(signer);
                self.armed_at = cx.ui.now + 0.35;
            }
            _ => return Err(Error::State),
        }
        Ok(())
    }

    // Back and DEX finish restore the same parent screen. Reset editing
    // and interaction IDs so a held touch or key cannot hit the next view.
    fn dispatch(&mut self, cx: &mut AppCx, event: Event) -> Result<(), Error> {
        let Page::Running {
            activity, editors, ..
        } = &mut self.page
        else {
            return Ok(());
        };
        let before = activity.depth();
        let mut handoff = None;
        match event {
            Event::ToggleOptions => {
                let open = editors.menu_scroll.is_none();
                if !open || activity.options().next().is_some() {
                    editors.menu(cx, activity, open);
                }
                return Ok(());
            }
            Event::SelectOption(id) if editors.menu_scroll.is_some() => {
                activity.select_option(id)?;
                editors.menu(cx, activity, false);
            }
            Event::Back if editors.menu_scroll.is_some() => {
                editors.menu(cx, activity, false);
                return Ok(());
            }
            // Minted only by the shell's authenticated notification tap.
            Event::Notification(action) if cx.focused && cx.settings.android_notifications_allowed() => {
                activity.open_notification(&action)?;
            }
            Event::Click(i) => match activity.click_for_handoff(i) {
                Ok(value) => handoff = value,
                Err(Error::TargetUnavailable) => {
                    // The unsuccessful explicit intent made no changes.
                    editors.unavailable(cx);
                    return Ok(());
                }
                Err(e) => return Err(e),
            },
            Event::Keys(keys) => {
                if self
                    .receiver
                    .as_ref()
                    .and_then(|r| r.current_id(cx.sys))
                    .is_none()
                {
                    return Err(Error::Storage);
                }
                if activity.key_events(&keys)? {
                    cx.ui.keys_taken = true;
                }
            }
            Event::Seek(i, value, dragging) => activity.seek(i, value, dragging)?,
            Event::Touch(id, phase, point) => {
                if self.receiver.as_ref().and_then(|r| r.current_id(cx.sys)).is_none() {
                    return Err(Error::Changed);
                }
                editors.touch(cx, activity, id, phase, point)?;
            }
            Event::LongClick(i) => {
                if activity.long_click(i)? {
                    cx.ui.active = None;
                }
            }
            Event::Back => {
                let verified = cx.focused
                    && self.receiver.as_ref().and_then(|r| r.current_id(cx.sys)).is_some();
                if !verified || !activity.back()? {
                    cx.ui.sensors.haptics.revoke((cx.wid, self.sequence));
                    if verified
                        && let Page::Running { activity, .. } = core::mem::take(&mut self.page)
                    {
                        // A failed cleanup callback cannot veto Back or leave
                        // the guest alive. Never invoke a replaced package.
                        let _ = activity.close_root();
                    }
                    cx.ui.active = None;
                    self.catalog(cx.sys);
                    return Ok(());
                }
            }
            _ => return Err(Error::State),
        }
        if activity.needs_save() {
            cx.sys.android_save(activity)?;
        }
        if let Some(request) = handoff {
            return match request {
                orbita_apk::ExternalIntent::Browser(raw) => {
                    self.archive = None;
                    self.request_link(cx, &raw);
                    Ok(())
                }
                orbita_apk::ExternalIntent::Download(request) => {
                    self.archive = None;
                    self.request_destination(cx, &request.url, Some(&request));
                    Ok(())
                }
                orbita_apk::ExternalIntent::ReviewArchive => self.handoff_archive(cx),
                orbita_apk::ExternalIntent::ShareText(line) => self.request_text_share(cx, line),
            };
        }
        if !activity.retains_archive() {
            self.archive = None;
        }
        let after = activity.depth();
        if before == after {
            return Ok(());
        }
        *editors = runner::Editors::default();
        cx.ui.focus = None;
        cx.ui.active = None;
        cx.ui.hide_keyboard = true;
        if after == 0 {
            self.catalog(cx.sys);
            return Ok(());
        }
        if after > before {
            self.offsets.push(self.scroll);
            self.scroll = 0.;
        } else {
            self.scroll = self.offsets.pop().unwrap_or_default();
        }
        self.entered = None;
        self.sequence = self.sequence.wrapping_add(1);
        self.armed_at = cx.ui.now + 0.28;
        Ok(())
    }

    fn event(&mut self, cx: &mut AppCx, event: Event) {
        if self.link.is_some()
            || matches!(&self.page, Page::Running { activity, .. } if activity.camera_request().is_some() || activity.media_request().is_some() || activity.notification_request().is_some())
        {
            return;
        }
        // A foreground options sheet owns the whole APK input surface.
        if matches!(&self.page,Page::Running {editors,..} if editors.menu_scroll.is_some())
            && !matches!(
                event,
                Event::Back | Event::ToggleOptions | Event::SelectOption(_)
            )
        {
            return;
        }
        cx.ui.anims.mark_active();
        if cx.focused
            && matches!(event, Event::Back)
            && matches!(
                self.page,
                Page::Running { .. } | Page::TextShare(_) | Page::Console(compat::Panel::Review(_))
            )
        {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        #[cfg(feature = "stream-launch")]
        if self.stream_event(cx, &event) {
            return;
        }
        match event {
            Event::Native | Event::RefreshNative => self.set(Page::Hidden),
            Event::Catalog => self.catalog(cx.sys),
            Event::PcList => self.downloads(cx.sys, Vec::new(), true),
            Event::Select(path) if matches!(self.page, Page::PcList(_)) => {
                self.review_program(path)
            }
            Event::AnswerConsole(choice) if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Console(panel) = &mut self.page
                    && let Some(next) = panel.answer(choice)
                {
                    self.set(Page::Console(next));
                    self.armed_at = f64::INFINITY;
                }
            }
            Event::InputConsole(action) if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Console(panel) = &self.page
                    && let Some(next) = panel.input_action(cx, action)
                {
                    self.set(Page::Console(next));
                    self.armed_at = cx.ui.now + 0.42;
                    cx.ui.active = None;
                    cx.ui.focus = None;
                    cx.ui.hide_keyboard = true;
                }
            }
            Event::ManageConsole if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Console(compat::Panel::Review(program)) = &self.page
                    && program.change().is_some()
                {
                    self.set(Page::Console(compat::Panel::Confirm(
                        program.without_input(),
                    )));
                    self.armed_at = cx.ui.now + 0.45;
                    cx.ui.focus = None;
                    cx.ui.hide_keyboard = true;
                }
            }
            Event::ApplyConsole if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Console(panel) = &self.page
                    && let Some(result) = panel.apply(cx)
                {
                    match result {
                        Ok(()) => self.downloads(cx.sys, Vec::new(), true),
                        Err(error) => self.set(Page::Console(compat::Panel::unavailable(error))),
                    }
                }
            }
            Event::RunConsole if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Console(compat::Panel::Review(program)) = &self.page
                    && let Some(next) = program.start(cx.sys)
                {
                    #[cfg(feature = "test-win-input")]
                    let win64 = matches!(program, compat::Reviewed::Binary { info, .. }
                        if info.platform == orbita_compat::Platform::Windows
                            && info.bits == 64 && !info.requires_window());
                    self.set(Page::Console(next));
                    #[cfg(feature = "test-win-input")]
                    if win64 && matches!(self.page, Page::Console(compat::Panel::Running(_))) {
                        cx.sys.win_input_approved(cx.wid, self.sequence);
                    }
                    self.armed_at = f64::INFINITY;
                    cx.ui.focus = None;
                    cx.ui.hide_keyboard = true;
                }
            }
            Event::EditConsole if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Console(compat::Panel::Done(output)) = &mut self.page
                    && let Some(program) = output.review.take()
                {
                    self.set(Page::Console(compat::Panel::Review(*program)));
                    self.armed_at = cx.ui.now + 0.42;
                }
            }
            Event::ShareText if cx.focused && cx.ui.now >= self.armed_at => {
                if let Err(error) = self.send_selection(cx) {
                    self.set(Page::Failed(error))
                }
            }
            Event::CopyHash if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Metadata { preview, .. } = &self.page
                    && let Some(hash) = preview.file_sha256()
                    && let Ok(text) = core::str::from_utf8(&view::hex_bytes(hash))
                    && cx.ui.clipboard.set_text(text).is_ok()
                {
                    let l = cx.settings.language;
                    cx.notify(Notice::new(
                        l.text("SHA-256 файла скопирован", "File SHA-256 copied"),
                        &preview.info.label,
                        Status::Success,
                    ));
                }
            }
            Event::CopyConsole if cx.focused && cx.ui.now >= self.armed_at => {
                if let Page::Console(compat::Panel::Done(out)) = &self.page {
                    out.copy(cx)
                }
            }
            Event::Select(path) => self.select(path, false),
            Event::Files => cx.requests.push(Request::Open(
                AppKind::Files,
                Some("/home/user/Загрузки".into()),
            )),
            Event::Edit => cx
                .requests
                .push(Request::AppDesign(AppKind::Packages, ShellDesign::Edit)),
            Event::Back if matches!(self.page, Page::Running { .. }) => {
                self.cancel_web(cx.sys);
                if let Err(e) = self.dispatch(cx, event) {
                    self.set(Page::Failed(e))
                }
            }
            Event::Back => match &mut self.page {
                Page::Catalog(_) | Page::PcList(_) => self.set(Page::Hidden),
                Page::Console(compat::Panel::Input(picker)) => {
                    let next = picker.cancel();
                    self.set(Page::Console(next));
                    self.armed_at = cx.ui.now + 0.42;
                }
                Page::Console(compat::Panel::Confirm(program)) => {
                    let previous = program.clone();
                    self.set(Page::Console(compat::Panel::Review(previous)));
                    self.armed_at = cx.ui.now + 0.42;
                }
                Page::Console(_) => self.downloads(cx.sys, Vec::new(), true),
                Page::Review { deleting, .. } if *deleting => {
                    *deleting = false;
                    self.sequence = self.sequence.wrapping_add(1);
                    self.armed_at = cx.ui.now + 0.4;
                }
                Page::Failed(Error::Storage) => self.set(Page::Hidden),
                _ => self.catalog(cx.sys),
            },
            Event::Remove if cx.ui.now >= self.armed_at => {
                if let Page::Review {
                    installed: true,
                    deleting,
                    ..
                } = &mut self.page
                {
                    *deleting = true;
                    self.sequence = self.sequence.wrapping_add(1);
                    self.armed_at = cx.ui.now + 0.4;
                }
            }
            Event::Confirm
                if cx.ui.now >= self.armed_at && matches!(self.page, Page::Review { .. }) =>
            {
                if let Err(e) = self.confirm(cx) {
                    self.set(Page::Failed(e))
                }
            }
            Event::Input(i, text) if cx.ui.now >= self.armed_at && cx.focused => {
                if let Page::Running { activity, .. } = &mut self.page
                    && let Err(e) = activity.replace_text(i, &text)
                {
                    self.set(Page::Failed(e));
                }
            }
            Event::LongClick(_)
            | Event::Click(_)
            | Event::Seek(..)
            | Event::Touch(..)
            | Event::Keys(_)
            | Event::ToggleOptions
            | Event::SelectOption(_)
                if cx.ui.now >= self.armed_at && cx.focused =>
            {
                if let Err(e) = self.dispatch(cx, event) {
                    self.set(Page::Failed(e))
                }
            }
            _ => {}
        }
    }

    // Run posted work before new input. A tap that posts a Runnable must
    // finish and publish its state before that Runnable can receive a turn.
    fn poll_main_queue(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        let Page::Running { activity, editors, .. } = &mut self.page else {
            return Ok(());
        };
        let Some(due) = activity.main_deadline_ms() else { return Ok(()) };
        if !cx.focused || editors.menu_scroll.is_some() || self.web.is_some()
            || self.web_prompt.is_some() || self.link.is_some() || self.offer.is_some()
            || cx.ui.active.is_some() || cx.ui.input.buttons.0 != 0 || cx.ui.left_released()
        {
            return Ok(());
        }
        let now = cx.sys.android_uptime_ms().ok_or(Error::Framework)?;
        if due > now {
            // Use the idle heartbeat for distant timers. Avoid spinning a
            // full-rate animation for the duration of a long delay.
            if due - now <= 125 { cx.ui.anims.mark_active(); }
            return Ok(());
        }
        if self.receiver.as_ref().and_then(|r| r.current_id(cx.sys)).is_none() {
            return Err(Error::Changed);
        }
        if activity.dispatch_main(now)? {
            if activity.needs_save() { cx.sys.android_save(activity)?; }
            cx.ui.anims.mark_active();
        }
        Ok(())
    }

    pub(super) fn ui(&mut self, cx: &mut AppCx, body: Rect, show_tabs: bool) -> Frame {
        // A confirmation belongs to this frame's foreground dispatch only.
        self.approved_download = None;
        self.approved_visit = None;
        let design = cx.ui.views.packages;
        let area = body.inset(design.inset);
        let title = Rect { h: 42., ..area };
        let main = Rect::new(area.x, title.bottom() + 12., area.w, (area.h - 54.).max(1.));
        self.sync_display(cx, main);
        self.resume_if_focused(cx);
        if (self.link.is_some()
            || self.offer.is_some()
            || self.web.is_some()
            || self.web_prompt.is_some()
            || !cx.focused
            || cx.ui.now < self.armed_at)
            && let Page::Running { activity, .. } = &mut self.page
        {
            activity.reset_keys();
            activity.release_touch();
            if !cx.focused {
                activity.revoke_sensors();
            }
        }
        self.check_archive(cx);
        if self.sensor_consent_ui(cx, body) {
            return Frame::Rendered;
        }
        if self.notices_ui(cx, body) || self.visibility_ui(cx, body) || self.camera_ui(cx, body) || self.media_ui(cx, body) {
            return Frame::Rendered;
        }
        if self.link.is_some() {
            self.link_ui(cx, body);
            return Frame::Rendered;
        }
        if self.offer.is_some() {
            self.share_ui(cx, body);
            return Frame::Rendered;
        }
        if self.web_consent(cx, body) {
            return Frame::Rendered;
        }
        if let Err(error) = self.poll_main_queue(cx)
            .and_then(|()| self.notify_configuration(cx))
            .and_then(|()| self.poll_sensors(cx))
        {
            self.set(Page::Failed(error));
        }
        let was_visible = !matches!(self.page, Page::Hidden);
        let tab = match self.page {
            Page::Catalog(_) => 1,
            Page::PcList(_) => 2,
            _ => 0,
        };
        if !was_visible && !show_tabs {
            return Frame::Native;
        }
        let mut event = None;
        if was_visible {
            self.poll(cx);
            let t = cx.ui.theme;
            cx.ui.p.rect(body, 0., Paint::Solid(design.surface(t)));
        }
        if !was_visible || tab > 0 {
            event = view::tabs(cx, title, tab)
        } else if view::title(cx, title, &self.page) {
            event = Some(Event::Back)
        }
        if !was_visible {
            match event {
                Some(Event::RefreshNative) => return Frame::RefreshNative,
                Some(event) => self.event(cx, event),
                None => {}
            }
            return Frame::Native;
        }
        let now = cx.ui.now;
        let elapsed = (now - *self.entered.get_or_insert(now)) as f32;
        let x = if cx.ui.look.animations {
            (elapsed / design.duration).clamp(0., 1.)
        } else {
            1.
        };
        let progress = 1. - (1. - x) * (1. - x) * (1. - x);
        if x < 1. {
            cx.ui.anims.mark_active()
        }
        cx.ui.push_clip(main, 0.);
        cx.ui.p.push_opacity(0.42 + 0.58 * progress);
        cx.ui.p.push_transform(
            main.center(),
            1.,
            Vec2::new(0., design.distance * (1. - progress)),
        );
        let inner = match &mut self.page {
            #[cfg(feature = "stream-launch")]
            Page::Metadata { .. } if self.stream.linking() => {
                view::loading(cx, main);
                None
            }
            Page::Metadata {
                preview,
                source,
                logo,
            } => view::review(
                cx,
                main,
                view::Sheet::Manifest {
                    #[cfg(feature = "stream-launch")]
                    stream: self.stream.status(),
                    preview,
                    logo: logo.as_ref(),
                    source,
                },
                &mut self.scroll,
                self.sequence,
            ),
            Page::Loading(_) => {
                view::loading(cx, main);
                None
            }
            Page::Failed(e) => view::failure(cx, main, *e),
            Page::Message { feedback, .. } => {
                if let Some((bounds, opacity)) = feedback.layout(cx, main) {
                    feedback.draw(cx, bounds, opacity);
                    None
                } else {
                    Some(Event::Catalog)
                }
            }
            Page::TextShare(panel) => panel.draw(
                cx,
                main,
                &mut self.scroll,
                self.sequence,
                now >= self.armed_at,
            ),
            Page::Catalog(entries) | Page::PcList(entries) => view::list(
                cx,
                main,
                entries,
                &mut self.scroll,
                &mut self.selected,
                tab == 2,
            ),
            Page::Console(panel) => panel
                .ui(
                    cx,
                    main,
                    &mut self.scroll,
                    self.sequence,
                    now >= self.armed_at,
                )
                .map(|event| match event {
                    compat::Action::Back => Event::Back,
                    compat::Action::Run => Event::RunConsole,
                    compat::Action::Input(action) => Event::InputConsole(action),
                    compat::Action::Manage => Event::ManageConsole,
                    compat::Action::Apply => Event::ApplyConsole,
                    compat::Action::Answer(choice) => Event::AnswerConsole(choice),
                    compat::Action::Copy => Event::CopyConsole,
                    compat::Action::Edit => Event::EditConsole,
                }),
            Page::Review {
                package,
                source,
                logo,
                installed,
                deleting,
                ..
            } => view::review(
                cx,
                main,
                view::Sheet::Package {
                    package,
                    source,
                    logo: logo.as_ref(),
                    installed: *installed,
                    deleting: *deleting,
                },
                &mut self.scroll,
                self.sequence,
            ),
            Page::Running {
                activity, editors, ..
            } => {
                if let Some(web) = self.web.as_mut() {
                    web.draw(cx, main, activity, editors);
                    None
                } else {
                    if editors.menu_scroll.is_none()
                        && self.receiver.is_some()
                        && activity.accepts_drop()
                    {
                        cx.ui.drop_android(main, cx.wid);
                    }
                    runner::draw(
                        cx,
                        main,
                        activity,
                        &mut self.scroll,
                        editors,
                        self.sequence,
                        runner::Images {
                            photo: self.camera.display.as_ref(),
                            attachment: self.attachment.as_ref(),
                        },
                    )
                }
            }
            Page::Hidden => None,
        };
        cx.ui.p.pop_transform();
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
        if event.is_none() && (x >= 0.5 || !cx.ui.look.animations) {
            event = inner
        }
        if cx.focused && cx.ui.input.pressed(Key::Escape) {
            event = Some(Event::Back)
        } else if event.is_none()
            && cx.ui.now >= self.armed_at
            && let Page::Running {
                activity, editors, ..
            } = &mut self.page
            && editors.menu_scroll.is_none()
        {
            event = keys::collect(cx, activity);
        }
        if let Err(error) = self.paint_posted(cx) {
            self.set(Page::Failed(error));
        } else if let Some(action) = event {
            self.event(cx, action);
            if let Page::Running { activity, .. } = &self.page
                && activity.posted_view().is_some()
            {
                cx.ui.anims.mark_active();
            }
        }
        self.haptics_ui(cx);
        self.collect_notices(cx);
        #[cfg(feature = "test-win-input")]
        if cx.focused && matches!(self.page, Page::Console(compat::Panel::Done(_))) {
            cx.sys.win_input_drawn(cx.wid, self.sequence);
        }
        Frame::Rendered
    }
}
