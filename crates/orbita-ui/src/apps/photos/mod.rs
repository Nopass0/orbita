//! Native albums and picture viewer for mouse, keyboard and touch input.
mod album;
mod collections;
mod controls;
pub(crate) mod design;
mod gallery;
mod inspect;
mod library;
mod loading;
mod paging;
mod pinch;
mod playback;
mod rails;
mod stack;
pub(in crate::apps) mod recordings;
#[cfg(all(test, feature = "system"))]
mod tests;
mod tiles;
mod view;
mod zoom;

use crate::{
    apps::{AppCx, AppKind},
    geom::Vec2,
    gfx::bitmap::photos::{Output, Picture, Task},
    shell::{Notice, Status},
    system::{SystemPort, Thumbnail, ThumbnailRequest, ThumbnailTicket},
};
use album::Album;
pub(in crate::apps) use album::{save_clip, save_exposure};
use alloc::{boxed::Box, collections::BTreeMap, string::String, sync::Arc};
use orbita_abi::appearance::Language;
use zoom::{Pose, Zoom};

const MAX_CARDS: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Decode,
    Card(usize),
    Rotate(bool),
    Save { background: bool },
}

struct Pending {
    load: Option<Box<loading::Load>>,
    closed: bool,
    operation: Operation,
    ticket: Option<Box<dyn ThumbnailTicket<Output>>>,
    polled_at: Option<f64>,
}

#[derive(Default)]
struct Interaction {
    pinch: pinch::Pinch,
    start: Option<(Vec2, Pose)>,
    double: bool,
    hide_at: Option<f64>,
    hidden: bool,
    focus: Option<(f32, Vec2)>,
}

/// One picture window. The library holds small cards. Only the selected
/// image is kept at full resolution, independently of the folder size.
pub struct Photos {
    camera: Option<Box<super::camera::Camera>>,
    album: Album,
    browse: library::Library,
    reload_after_capture: bool,
    gallery: bool,
    image: Option<Arc<Picture>>,
    cards: BTreeMap<usize, Option<Thumbnail>>,
    durations: BTreeMap<usize, f64>,
    signals: BTreeMap<usize, crate::gfx::bitmap::photos::Signal>,
    labels: BTreeMap<usize, (String, String)>,
    accessed: BTreeMap<usize, u64>,
    access: u64,
    stock_preview: crate::shell::wallpaper::PreviewCache,
    pending: Option<Pending>,
    failed: bool,
    zoom: Zoom,
    gesture: Interaction,
    page: paging::Page,
    playback: playback::Playback,
    info: bool,
    strip: Option<bool>,
    slide: Option<f64>,
    offset: f32,
    reveal: bool,
    appear: f64,
    direction: f32,
    menu: alloc::vec::Vec<&'static str>,
    fit: f32,
    header: bool,
    info_scroll: f32,
}

impl Photos {
    /// Open a local image or folder. No argument opens a combined library
    /// of pictures, desktop files, downloads and the bundled backgrounds.
    pub fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        let camera = arg == Some("camera");
        let (album, gallery) = Album::new(sys, arg.filter(|_| !camera));
        Self {
            camera: camera.then(Box::default),
            album,
            browse: library::Library::default(),
            reload_after_capture: false,
            gallery,
            image: None,
            cards: BTreeMap::new(),
            durations: BTreeMap::new(),
            signals: BTreeMap::new(),
            labels: BTreeMap::new(),
            accessed: BTreeMap::new(),
            access: 0,
            stock_preview: Default::default(),
            pending: None,
            failed: false,
            zoom: Zoom::default(),
            gesture: Interaction::default(),
            page: paging::Page::default(),
            playback: playback::Playback::default(),
            info: false,
            strip: None,
            slide: None,
            offset: 0.,
            reveal: false,
            appear: 0.,
            direction: 0.,
            menu: Default::default(),
            fit: 1.,
            header: false,
            info_scroll: 0.,
        }
    }

    pub(super) fn title(&self, l: Language) -> String {
        if self.camera.is_some() {
            return l.text("Камера", "Camera").into();
        }
        if self.gallery {
            return AppKind::Photos.title_in(l).into();
        }
        self.album
            .selected()
            .map_or_else(|| AppKind::Photos.title_in(l).into(), |e| e.name().into())
    }

    pub(super) fn selected_path(&self) -> Option<String> {
        if self.camera.is_some() {
            return Some(String::from("camera"));
        }
        if self.gallery {
            return self.album.folder.clone();
        }
        Some(self.album.selected()?.path.clone())
    }

    pub(crate) fn is_camera(&self) -> bool {
        self.camera.is_some()
    }

    pub(crate) fn leave_camera(&mut self) {
        if self.camera.is_some() && !self.saving() {
            self.suspend_camera();
            self.camera = None;
            self.gallery = true;
            self.reload_after_capture = true;
        }
    }

    pub(super) fn prepare_player(&mut self) {
        self.cancel_contacts();
        self.slide = None;
        self.suspend_camera();
        if !self.saving() {
            self.pending = None;
        }
    }

    pub(crate) fn contains_media(&self, path: &str) -> bool {
        self.in_library() && !self.saving() && !self.is_camera()
            && self.album.grid.iter().any(|&index| {
                self.album.entries.get(index).is_some_and(|entry| entry.movie() && entry.path == path)
            })
    }

    pub(crate) fn in_library(&self) -> bool {
        self.gallery
    }

    pub(crate) fn displayed(&self, path: &str, stamp: Option<(u64, u64)>) -> Option<Arc<Picture>> {
        let picture = self.image.as_ref()?;
        (self.album.selected()?.path == path
            && picture.turns == 0
            && picture.motion.is_none()
            && stamp.is_some()
            && picture.stamp == stamp)
            .then(|| picture.clone())
    }

    pub(crate) fn suspend_camera(&mut self) {
        if let Some(camera) = self.camera.as_mut() {
            camera.pause();
        }
    }

    pub(crate) fn saving(&self) -> bool {
        if self
            .camera
            .as_ref()
            .is_some_and(|camera| camera.saving() || camera.recording())
        {
            return true;
        }
        self.pending
            .as_ref()
            .is_some_and(|p| matches!(p.operation, Operation::Save { .. }))
    }

    fn needs_image(&self) -> bool {
        !self.gallery && !self.failed && self.image.is_none()
    }

    fn schedule(&mut self, operation: Operation) {
        self.pending = Some(Pending {
            load: None,
            closed: false,
            operation,
            ticket: None,
            polled_at: None,
        });
    }

    fn select(&mut self, index: usize, direction: f32) {
        if self.saving()
            || self
                .album
                .entries
                .get(index)
                .is_none_or(album::Entry::movie)
        {
            return;
        }
        let same = !self.gallery && index == self.album.index;
        self.album.index = index;
        self.info_scroll = 0.;
        self.gallery = false;
        self.direction = direction;
        self.failed = false;
        self.appear = 0.;
        self.zoom = Zoom::default();
        self.gesture = Interaction::default();
        self.page = paging::Page::default();
        self.pending = None;
        if !same {
            self.image = None;
        }
    }

    fn step(&mut self, delta: isize) {
        if let Some(index) = self.album.step(delta) {
            self.select(index, delta as f32);
        }
    }

    fn library(&mut self) {
        if self.saving() {
            return;
        }
        self.gallery = true;
        self.reveal = true;
        self.image = None;
        self.pending = None;
        self.failed = false;
        self.slide = None;
        self.gesture = Interaction::default();
    }

    fn touch_card(&mut self, index: usize) {
        self.access = self.access.wrapping_add(1);
        self.accessed.insert(index, self.access);
    }

    fn cache(&mut self, index: usize, photo: Option<Thumbnail>) {
        if self.cards.len() >= MAX_CARDS
            && !self.cards.contains_key(&index)
            && let Some(old) = self
                .accessed
                .iter()
                .min_by_key(|(_, last)| **last)
                .map(|(&i, _)| i)
        {
            self.accessed.remove(&old);
            self.cards.remove(&old);
            self.durations.remove(&old);
            self.signals.remove(&old);
            self.labels.remove(&old);
        }
        self.touch_card(index);
        self.cards.insert(index, photo);
    }

    fn request_card(&mut self, index: usize) {
        if self.pending.is_none() && !self.needs_image() && !self.cards.contains_key(&index) {
            self.schedule(Operation::Card(index));
        }
    }
}

impl Photos {
    fn task(&self, op: Operation) -> Option<Task> {
        match op {
            Operation::Decode => Some(self.album.selected()?.task(false)),
            Operation::Card(i) => Some(self.album.entries.get(i)?.task(true)),
            Operation::Rotate(clockwise) => Some(Task::Rotate(self.image.clone()?, clockwise)),
            Operation::Save { .. } => Some(Task::Export(self.image.clone()?)),
        }
    }

    pub(crate) fn service(&mut self, cx: &mut AppCx) {
        if let Some(camera) = &mut self.camera {
            return camera.service(cx);
        }
        if self.needs_image() && self.pending.is_none() {
            self.schedule(Operation::Decode);
        }
        let Some(mut pending) = self.pending.take() else {
            return;
        };
        if pending.closed || pending.polled_at == Some(cx.ui.now) {
            self.pending = Some(pending);
            return;
        }
        pending.polled_at = Some(cx.ui.now);
        let op = pending.operation;
        let result = pending.poll(cx.sys, || self.task(op));
        cx.ui.anims.mark_active();
        let core::task::Poll::Ready(value) = result else {
            self.pending = Some(pending);
            return;
        };
        let l = cx.settings.language;
        match (op, value) {
            (Operation::Card(i), Some(Output::Card(card))) => self.cache(i, Some(card)),
            (Operation::Card(i), Some(Output::Poster(card, duration))) => {
                self.durations.insert(i, duration);
                self.cache(i, Some(card));
            }
            (
                Operation::Card(i),
                Some(Output::Recording {
                    duration,
                    cover,
                    signal,
                    labels,
                }),
            ) => {
                self.durations.insert(i, duration);
                self.signals.insert(i, signal);
                if let Some(labels) = labels {
                    self.labels.insert(i, labels);
                }
                self.cache(i, cover);
            }
            (Operation::Card(i), _) => self.cache(i, None),
            (Operation::Decode | Operation::Rotate(_), Some(Output::Picture(picture))) => {
                if op == Operation::Decode {
                    self.cache(self.album.index, Some(picture.library_card()));
                } else {
                    self.direction = 0.;
                }
                self.image = Some(picture);
                self.reset_playback(cx.ui);
                self.appear = cx.ui.now;
                self.zoom = Zoom::default();
                if self.slide.is_some() {
                    self.slide = Some(cx.ui.now + cx.ui.views.photos.slide);
                }
            }
            (Operation::Save { background }, output) => {
                let path = output.and_then(|o| match o {
                    Output::Png(bytes) => album::save_copy(cx.sys, self.album.selected()?, &bytes),
                    _ => None,
                });
                let notice = if let Some(path) = path {
                    if let Some(index) = self.album.add_copy(&path)
                        && let Some(pic) = &self.image
                    {
                        self.cache(index, Some(pic.library_card()));
                    }
                    if background {
                        cx.requests
                            .push(crate::apps::Request::Wallpaper(path.clone()));
                    }
                    Notice::new(
                        l.text("Копия сохранена", "Copy saved"),
                        &path,
                        Status::Success,
                    )
                    .with_file(&path)
                } else {
                    Notice::new(
                        l.text("Копия не сохранена", "Copy not saved"),
                        l.text(
                            "Проверьте место на диске. Предел PNG — 8 МиБ.",
                            "Check available space. PNG limit is 8 MiB.",
                        ),
                        Status::Warning,
                    )
                };
                cx.notify(notice.from_app(AppKind::Photos));
            }
            (Operation::Rotate(_), _) => {
                cx.notify(
                    Notice::new(
                        l.text("Фото", "Photos"),
                        l.text("Не удалось повернуть снимок", "Could not rotate image"),
                        Status::Warning,
                    )
                    .from_app(AppKind::Photos),
                );
            }
            _ => {
                self.failed = true;
                self.slide = None;
                self.cache(self.album.index, None);
            }
        }
    }
}
