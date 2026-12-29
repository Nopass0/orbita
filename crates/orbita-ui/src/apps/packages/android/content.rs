//! ACTION_GET_CONTENT is an explicit choice in Orbita. Directory listings
//! and thumbnails stay here. Only the selected item reaches the established
//! one-shot sharing review and bounded snapshot copy.
use super::*;
use crate::system::{FileSnapshot, Thumbnail};
use orbita_apk::{APK_MIME, MAX_DROP_BYTES, MediaRequest};

const FOLDERS: &[&str] = &[
    "/home/user/Изображения",
    "/home/user/Видео",
    "/home/user/Загрузки",
    "/home/user/Рабочий стол",
    "/home/user",
];
const DOWNLOADS: &[&str] = &["/home/user/Загрузки", "/home/user/Downloads"];
const DOCUMENTS: &[&str] = &[
    "/home/user/Документы",
    "/home/user/Documents",
    "/home/user/Загрузки",
    "/home/user/Downloads",
    "/home/user/Рабочий стол",
    "/home/user",
    "/home/user/Изображения",
    "/home/user/Видео",
];

fn folders(mime: &str) -> &'static [&'static str] {
    match mime {
        APK_MIME => DOWNLOADS,
        "*/*" | "application/pdf" => DOCUMENTS,
        _ if mime.starts_with("text/") => DOCUMENTS,
        _ => FOLDERS,
    }
}

const MAX_ITEMS: usize = 96;

pub(super) fn download(path: &str) -> bool {
    user_apk(path)
        && drops::extension(path).is_some()
        && path
            .rsplit_once('/')
            .is_some_and(|(folder, _)| DOWNLOADS.contains(&folder))
}

struct Item {
    path: String,
    folder: &'static str,
    mime: &'static str,
    stamp: FileSnapshot,
    size: String,
    image: Option<Thumbnail>,
    tried: bool,
}

pub(super) struct Picker {
    opened: f64,
    scroll: f32,
    next: usize,
    items: Vec<Item>,
    loading: Option<(usize, Box<dyn ThumbnailTicket>)>,
}

fn media_type(path: &str) -> Option<&'static str> {
    Some(
        match drops::extension(path)?.to_ascii_lowercase().as_str() {
            "apk" if download(path) => APK_MIME,
            "webp" => "image/webp",
            "avi" => "video/x-msvideo",
            "mp4" => "video/mp4",
            _ => return drops::mime_type(path),
        },
    )
}

impl Picker {
    fn new(now: f64) -> Self {
        Self {
            opened: now,
            scroll: 0.,
            next: 0,
            items: Vec::new(),
            loading: None,
        }
    }

    // Inspect at most one of the native library's folders per frame. Keep
    // row order stable even as more directories finish loading.
    fn advance(&mut self, cx: &mut AppCx, request: MediaRequest) {
        let folders = folders(request.mime());
        if self.items.len() >= MAX_ITEMS {
            self.next = folders.len();
        }
        if let Some(&directory) = folders.get(self.next) {
            self.next += 1;
            cx.ui.anims.mark_active();
            let mut entries = cx.sys.list_dir(directory).unwrap_or_default();
            entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
            for file in entries {
                if self.items.len() >= MAX_ITEMS {
                    break;
                }
                if file.is_dir
                    || file.name.contains('/')
                    || file.size == 0
                    || file.size > MAX_DROP_BYTES as u64
                {
                    continue;
                }
                let path = format!("{directory}/{}", file.name);
                let Some(mime) = media_type(&path).filter(|mime| request.accepts(mime)) else {
                    continue;
                };
                let Some(stamp) = cx
                    .sys
                    .share_snapshot(&path)
                    .filter(|s| s.size() == file.size)
                else {
                    continue;
                };
                self.items.push(Item {
                    path,
                    folder: directory.rsplit('/').next().unwrap_or(""),
                    mime,
                    stamp,
                    size: format!("{} KiB", file.size.div_ceil(1024)),
                    image: None,
                    tried: false,
                });
            }
        }
        if let Some((i, ticket)) = self.loading.as_mut() {
            cx.ui.anims.mark_active();
            if let Poll::Ready(image) = ticket.poll() {
                let file = &mut self.items[*i];
                if cx.sys.share_snapshot(&file.path) == Some(file.stamp) {
                    file.image = image;
                }
                self.loading = None;
            }
        }
    }

    fn preview(&mut self, cx: &mut AppCx, i: usize) {
        let file = &mut self.items[i];
        if self.loading.is_some()
            || file.tried
            || !file.mime.starts_with("image/")
            || cx.sys.share_snapshot(&file.path) != Some(file.stamp)
        {
            return;
        }
        match cx.sys.thumbnail(&file.path) {
            ThumbnailRequest::Pending(ticket) => self.loading = Some((i, ticket)),
            ThumbnailRequest::Ready(preview) => {
                if cx.sys.share_snapshot(&file.path) == Some(file.stamp) {
                    file.image = preview;
                }
            }
            ThumbnailRequest::Busy => {
                cx.ui.anims.mark_active();
                return;
            }
        }
        file.tried = true;
        cx.ui.anims.mark_active();
    }

    fn draw(
        &mut self,
        cx: &mut AppCx,
        body: Rect,
        request: MediaRequest,
        package: &str,
        sequence: u64,
    ) -> Option<Option<usize>> {
        let s = cx.ui.views.packages;
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let elapsed = cx.ui.now - self.opened;
        let progress = if cx.ui.look.animations {
            (elapsed as f32 / s.duration.max(0.01)).clamp(0., 1.)
        } else {
            1.
        };
        if elapsed < 0.35 || progress < 1. {
            cx.ui.anims.mark_active();
        }
        cx.ui.p.rect(body, 0., Paint::Solid(s.surface(t)));
        let card = body
            .center_box(
                (body.w - 2. * s.gap).clamp(1., 540.),
                (body.h - 2. * s.gap).clamp(1., 760.),
            )
            .translate(Vec2::new(
                0.,
                s.distance * (1. - progress) * (1. - progress),
            ));
        cx.ui.push_clip(body, 0.);
        cx.ui.p.push_opacity(progress);
        cx.ui.p.rect(card, s.radius, Paint::Solid(s.sheet(t)));
        let (head, rest) = card.inset(s.inset).split_top(s.control);
        let (caption, content) = rest.split_top(26.);
        let (list, button) = content.split_bottom(s.button + s.gap);
        let archive = request.mime() == APK_MIME;
        let title = if archive {
            lang.text("Выберите APK", "Choose an APK")
        } else if request.mime().starts_with("image/") {
            lang.text("Выберите фото", "Choose a photo")
        } else if request.mime().starts_with("video/") {
            lang.text("Выберите видео", "Choose a video")
        } else {
            lang.text("Выберите один файл", "Choose one file")
        };
        let (label, limit) = head.split_right(78.);
        view::text_line(cx.ui, label, &text::TITLE_MD, title, t.ink, 0.);
        view::text_line(
            cx.ui,
            limit,
            &text::LABEL_13,
            lang.text("До 4 МиБ", "≤ 4 MiB"),
            t.ink_muted,
            1.,
        );
        view::text_line(cx.ui, caption, &text::MONO_SM, package, t.accent_text, 0.);
        let row_h = (s.control + 30.).max(72.);
        let mut result = None;
        if self.items.is_empty() {
            let label = if archive && self.next < DOWNLOADS.len() {
                lang.text("Поиск в загрузках…", "Checking Downloads…")
            } else if archive {
                lang.text("В загрузках нет APK", "No APKs in Downloads")
            } else if self.next < folders(request.mime()).len() {
                lang.text("Поиск файлов…", "Looking for files…")
            } else {
                lang.text("Подходящих файлов нет", "No matching files")
            };
            view::text_line(cx.ui, list, &text::BODY_MD, label, t.ink_muted, 0.5);
        }
        let geometry = u64::from(body.w.to_bits()) << 32 | u64::from(body.h.to_bits());
        let id = id2(id2(cx.id("android-media-picker"), sequence), geometry);
        let scroll = cx
            .ui
            .scroll(id, list, self.items.len() as f32 * row_h, &mut self.scroll);
        cx.ui.push_clip(list, 0.);
        let mut preview = None;
        for (i, file) in self.items.iter().enumerate() {
            let row = Rect::new(
                list.x,
                list.y + i as f32 * row_h - scroll,
                list.w,
                (row_h - 5.).max(1.),
            );
            let clip = row.intersect(&list);
            if clip.is_empty() {
                continue;
            }
            let key = id2(id, i as u64 + 1);
            let hit = cx.ui.interact(key, clip);
            let amount = cx.ui.hover_t(key, hit.hovered);
            let press = cx.ui.hover_t(id2(key, 1), hit.down);
            let rect = row.inset(1.4 * press);
            cx.ui.p.rect(rect, s.radius, Paint::Solid(t.surface_raised));
            cx.ui.p.rect(
                rect,
                s.radius,
                Paint::Solid(t.accent.fade(0.08 * amount + 0.11 * press)),
            );
            let (thumb, info) = rect.inset(6.).split_left(76.);
            let picture = file.mime.starts_with("image/");
            if let Some(image) = &file.image {
                cx.ui
                    .p
                    .bitmap_card(thumb, 10., t.surface_raised, || Some(image.clone()));
            } else {
                cx.ui.icon(
                    if archive {
                        Icon::IArchive
                    } else if picture {
                        Icon::IImage
                    } else if file.mime.starts_with("video/") {
                        Icon::IFilmstrip
                    } else {
                        Icon::IFile
                    },
                    thumb.center_box(26., 26.),
                    t.accent_text,
                );
                if !file.tried && picture {
                    preview.get_or_insert(i);
                }
            }
            let (name, meta) = info.split_left(s.gap).1.split_top(thumb.h * 0.5);
            view::text_line(
                cx.ui,
                name,
                &text::BODY_MD,
                file.path.rsplit('/').next().unwrap_or(""),
                t.ink,
                0.,
            );
            let (dir, size) = meta.split_right(80.);
            view::text_line(cx.ui, dir, &text::LABEL_13, file.folder, t.ink_muted, 0.);
            view::text_line(cx.ui, size, &text::MONO_SM, &file.size, t.ink_muted, 1.);
            if hit.clicked && elapsed >= 0.35 && progress >= 1. {
                result = Some(Some(i));
            }
        }
        cx.ui.pop_clip();
        if let Some(index) = preview {
            self.preview(cx, index);
        }
        if cx
            .ui
            .button(
                id2(id, 0),
                button.split_top(s.gap).1,
                lang.text("Отмена", "Cancel"),
                ButtonKind::Neutral,
                ButtonSize::Md,
                None,
            )
            .clicked
            || cx.ui.input.pressed(Key::Escape)
        {
            result = Some(None);
        }
        cx.ui.p.pop_opacity();
        cx.ui.pop_clip();
        result
    }
}

impl Android {
    pub(super) fn cancel_selection(&mut self, cx: &mut AppCx) {
        self.picker = None;
        if let Page::Running { activity, .. } = &mut self.page
            && activity.media_request().is_some()
        {
            if !cx.focused
                || self
                    .receiver
                    .as_ref()
                    .and_then(|r| r.current_id(cx.sys))
                    .is_none()
            {
                activity.revoke_media();
            } else if let Err(error) = activity.media_result(None) {
                self.set(Page::Failed(error));
            }
        }
    }

    pub(super) fn media_ui(&mut self, cx: &mut AppCx, body: Rect) -> bool {
        let Page::Running { activity, .. } = &mut self.page else {
            return false;
        };
        if self.attachment.is_some() {
            if !cx.focused || activity.media_view().is_none() {
                self.attachment = None;
                if !cx.focused {
                    activity.revoke_media();
                }
            } else if self
                .receiver
                .as_ref()
                .and_then(|r| r.current_id(cx.sys))
                .is_none()
            {
                self.set(Page::Failed(Error::Changed));
                return true;
            }
        }
        let Some(request) = activity.media_request() else {
            return false;
        };
        activity.reset_keys();
        if !cx.focused {
            self.picker = None;
            self.offer = None;
            activity.revoke_media();
            return false;
        }
        let Some(id) = self.receiver.as_ref().and_then(|r| r.current_id(cx.sys)) else {
            self.set(Page::Failed(Error::Changed));
            return true;
        };
        if self.offer.is_some() {
            return false;
        }
        if self.picker.is_none() {
            self.sequence = self.sequence.wrapping_add(1);
            cx.ui.active = None;
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        let picker = self.picker.get_or_insert_with(|| Picker::new(cx.ui.now));
        picker.advance(cx, request);
        if let Some(choice) = picker.draw(cx, body, request, id, self.sequence) {
            self.sequence = self.sequence.wrapping_add(1);
            self.armed_at = cx.ui.now + 0.35;
            self.entered = None;
            cx.ui.active = None;
            cx.ui.anims.mark_active();
            if let Some(index) = choice {
                let entry = picker.items.swap_remove(index);
                self.picker = None;
                if cx.sys.share_snapshot(&entry.path) == Some(entry.stamp) {
                    self.offer = Some(drops::Offer::attachment(
                        entry.path,
                        entry.mime,
                        entry.stamp,
                    ));
                } else {
                    self.cancel_selection(cx);
                }
            } else {
                self.cancel_selection(cx);
            }
        }
        true
    }
}
