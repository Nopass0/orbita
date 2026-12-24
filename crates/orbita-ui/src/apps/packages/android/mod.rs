//! APKs run only after two distinct, explicit steps. Inspecting metadata
//! and writing the confirmed file never call Android lifecycle methods.
use super::*;
use crate::{
    Color, Vec2,
    apps::{AppKind, ShellDesign},
    system::{ThumbnailRequest, ThumbnailTicket},
    tokens::TextStyle,
    ui::Ui,
};
use alloc::{boxed::Box, sync::Arc};
use core::task::Poll;
use orbita_abi::appearance::Language;
use orbita_apk::{Activity, Error, Operation, Package, installed_path, user_apk};

mod runner;
#[cfg(all(test, feature = "system"))]
mod tests;
mod view;

type Review = Result<Package, Error>;

enum Work {
    Read,
    Ready(Arc<Vec<u8>>),
    Worker(Box<dyn ThumbnailTicket<Review>>),
}

struct Job {
    path: String,
    work: Work,
    remove: bool,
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
    Loading(Job),
    Review {
        package: Package,
        installed: bool,
        deleting: bool,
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
    CopyConsole,
    EditConsole,
    Native,
    RefreshNative,
    Files,
    Edit,
    Select(String),
    Back,
    Remove,
    Confirm,
    Click(usize),
    LongClick(usize),
    Input(usize, String),
}

impl Job {
    fn poll(&mut self, sys: &mut dyn SystemPort) -> Poll<Review> {
        if matches!(self.work, Work::Read) {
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
    fn set(&mut self, page: Page) {
        self.page = page;
        self.entered = None;
        self.scroll = 0.;
        self.selected = None;
        self.sequence = self.sequence.wrapping_add(1);
    }

    /// A new request can supersede a pending review. A running application
    /// belongs to the user and must not be closed by another script.
    pub(super) fn replace_review(&mut self, path: &str, sys: &mut dyn SystemPort) -> bool {
        !matches!(
            self.page,
            Page::Running { .. } | Page::Console(compat::Panel::Running(_)) | Page::Hidden
        ) && self.route(path, sys)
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
            path,
            work: Work::Read,
            remove,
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
        self.downloads(sys, items, false);
    }

    fn downloads(&mut self, sys: &mut dyn SystemPort, mut items: Vec<Entry>, pc: bool) {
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
        if let Page::Console(panel) = &mut self.page {
            if matches!(
                panel,
                compat::Panel::Read(_) | compat::Panel::Checking(_) | compat::Panel::Running(_)
            ) {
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
            Err(e) => Page::Failed(e),
            Ok(package) => {
                let tag = cx
                    .ui
                    .locale
                    .active_tag()
                    .unwrap_or(cx.settings.language.key());
                let package = package.with_language(tag);
                let installed =
                    installed_path(&package.info().id).as_deref() == Some(job.path.as_str());
                let in_library = job
                    .path
                    .strip_prefix(orbita_apk::DIRECTORY)
                    .is_some_and(|p| p.starts_with('/'));
                if (in_library || job.remove) && !installed {
                    Page::Failed(Error::Changed)
                } else {
                    Page::Review {
                        package,
                        installed,
                        deleting: job.remove,
                    }
                }
            }
        };
        self.set(next);
        self.armed_at = now + 0.32;
    }

    fn confirm(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        let lang = cx.settings.language;
        let Page::Review {
            package,
            installed,
            deleting,
        } = &mut self.page
        else {
            return Err(Error::State);
        };
        let path = installed_path(&package.info().id).ok_or(Error::Storage)?;
        let name = package.info().label.clone();
        match (*installed, *deleting) {
            (false, false) => {
                cx.sys.android_apply(Operation::Install, package)?;
                *installed = true;
                self.sequence = self.sequence.wrapping_add(1);
                self.scroll = 0.;
                self.armed_at = cx.ui.now + 0.55;
                cx.notify(
                    Notice::new(
                        lang.text("Приложение установлено", "Application installed"),
                        &name,
                        Status::Success,
                    )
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
                cx.sys.android_apply(Operation::Check, package)?;
                let Page::Review { package, .. } = core::mem::take(&mut self.page) else {
                    return Err(Error::State);
                };
                let activity = package.launch()?;
                self.set(Page::Running {
                    label: name,
                    activity,
                    editors: runner::Editors::default(),
                });
                self.armed_at = cx.ui.now + 0.35;
            }
            _ => return Err(Error::State),
        }
        Ok(())
    }

    fn event(&mut self, cx: &mut AppCx, event: Event) {
        cx.ui.anims.mark_active();
        if cx.focused
            && matches!(event, Event::Back)
            && matches!(
                self.page,
                Page::Running { .. } | Page::Console(compat::Panel::Review(_))
            )
        {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        match event {
            Event::Native | Event::RefreshNative => self.set(Page::Hidden),
            Event::Catalog => self.catalog(cx.sys),
            Event::PcList => self.downloads(cx.sys, Vec::new(), true),
            Event::Select(path) if matches!(self.page, Page::PcList(_)) => {
                self.review_program(path)
            }
            Event::RunConsole if cx.ui.now >= self.armed_at => {
                if let Page::Console(compat::Panel::Review(program)) = &self.page
                    && let Some(next) = program.start()
                {
                    self.set(Page::Console(next));
                    self.armed_at = f64::INFINITY;
                    cx.ui.focus = None;
                    cx.ui.hide_keyboard = true;
                }
            }
            Event::EditConsole if cx.ui.now >= self.armed_at => {
                if let Page::Console(compat::Panel::Done(output)) = &mut self.page
                    && let Some(program) = output.review.take()
                {
                    self.set(Page::Console(compat::Panel::Review(*program)));
                    self.armed_at = cx.ui.now + 0.42;
                }
            }
            Event::CopyConsole if cx.ui.now >= self.armed_at => {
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
            Event::Back => match &mut self.page {
                Page::Catalog(_) | Page::PcList(_) => self.set(Page::Hidden),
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
            Event::Confirm if cx.ui.now >= self.armed_at => {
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
            Event::LongClick(i) if cx.ui.now >= self.armed_at && cx.focused => {
                if let Page::Running { activity, .. } = &mut self.page {
                    match activity.long_click(i) {
                        Ok(true) => cx.ui.active = None,
                        Ok(false) => {}
                        Err(e) => self.set(Page::Failed(e)),
                    }
                }
            }
            Event::Click(i) if cx.ui.now >= self.armed_at && cx.focused => {
                if let Page::Running { activity, .. } = &mut self.page
                    && let Err(e) = activity.click(i)
                {
                    self.set(Page::Failed(e))
                }
            }
            _ => {}
        }
    }

    pub(super) fn ui(&mut self, cx: &mut AppCx, body: Rect, show_tabs: bool) -> Frame {
        let was_visible = !matches!(self.page, Page::Hidden);
        let tab = match self.page {
            Page::Catalog(_) => 1,
            Page::PcList(_) => 2,
            _ => 0,
        };
        if !was_visible && !show_tabs {
            return Frame::Native;
        }
        let design = cx.ui.views.packages;
        let area = body.inset(design.inset);
        let title = Rect { h: 42., ..area };
        let main = Rect::new(area.x, title.bottom() + 12., area.w, (area.h - 54.).max(1.));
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
            Page::Loading(_) => {
                view::loading(cx, main);
                None
            }
            Page::Failed(e) => view::failure(cx, main, *e),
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
                    compat::Action::Copy => Event::CopyConsole,
                    compat::Action::Edit => Event::EditConsole,
                }),
            Page::Review {
                package,
                installed,
                deleting,
            } => view::review(
                cx,
                main,
                package,
                *installed,
                *deleting,
                &mut self.scroll,
                self.sequence,
            ),
            Page::Running {
                activity, editors, ..
            } => runner::draw(cx, main, activity, &mut self.scroll, editors, self.sequence),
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
        }
        if let Some(action) = event {
            self.event(cx, action)
        }
        Frame::Rendered
    }
}
