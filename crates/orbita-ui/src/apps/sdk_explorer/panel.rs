//! SDK controls shared by the title bar, sidebar and file-management toolbar.
use super::{Action, AppCx, ButtonKind, ButtonSize, ExplorerApp, Rect, Tag, Target, View,
    Icon, draw_file, format_size, image_path, join_path, kind_text, parent_path, text};
use crate::apps::hosted::Panel;
use alloc::{format, string::String};
use orbita_abi::appearance::Language;

#[derive(Clone, Copy)]
pub(in crate::apps) enum Tool {
    Back,
    Forward,
    Up,
    View(View),
    Details,
    Place(&'static str),
    Filter(Tag),
    Background(Action),
    Preview,
    Name,
    Type,
    Size,
    Path,
    Folders,
    Files,
    CopyFolder,
    OpenDirectory,
    OpenDocument,
    OpenImage,
    OpenVideo,
}

const TOOLS: &[(&str, Tool)] = &[
    ("explorer.back", Tool::Back),
    ("explorer.forward", Tool::Forward),
    ("explorer.up", Tool::Up),
    ("explorer.grid", Tool::View(View::Grid)),
    ("explorer.list", Tool::View(View::List)),
    ("explorer.details", Tool::Details),
    ("explorer.home", Tool::Place("/home/user")),
    ("explorer.projects", Tool::Place("/home/user/Проекты")),
    ("explorer.downloads", Tool::Place("/home/user/Загрузки")),
    ("explorer.pictures", Tool::Place("/home/user/Изображения")),
    ("explorer.documents", Tool::Place("/home/user/Документы")),
    ("explorer.root", Tool::Place("/")),
    ("explorer.work", Tool::Filter(Tag::Work)),
    ("explorer.archive", Tool::Filter(Tag::Archive)),
    ("explorer.new-dir", Tool::Background(Action::NewDir)),
    ("explorer.new-file", Tool::Background(Action::NewFile)),
    ("explorer.refresh", Tool::Background(Action::Refresh)),
    ("explorer.terminal", Tool::Background(Action::Terminal)),
    ("detail-preview", Tool::Preview),
    ("detail-name", Tool::Name),
    ("detail-type", Tool::Type),
    ("detail-size", Tool::Size),
    ("detail-path", Tool::Path),
    ("folder-count", Tool::Folders),
    ("file-count", Tool::Files),
    ("copy-folder", Tool::CopyFolder),
    ("open-directory", Tool::OpenDirectory),
    ("open-document", Tool::OpenDocument),
    ("open-image", Tool::OpenImage),
    ("open-video", Tool::OpenVideo),
];

pub(super) fn mount() -> Panel<Tool> {
    Panel::new(
        include_str!("../../../../../assets/ui/explorer/layout.html"),
        include_str!("../../../../../assets/ui/explorer/style.css"),
        TOOLS,
    )
}

impl ExplorerApp {
    pub(super) fn sync_controls(&mut self, language: Language) {
        for &(name, tool) in TOOLS {
            let id = name.trim_start_matches("explorer.");
            match tool {
                Tool::Up => self.panel.enabled(id, self.path != "/"),
                Tool::Place(path) => self.panel.active(id, self.path == path),
                Tool::Filter(tag) => self.panel.active(id, self.tag == Some(tag)),
                _ => {}
            }
        }
        if let Some(error) = self.location_error() {
            let message = String::from(error);
            self.status_key = None;
            self.panel.text("status", message);
            return;
        }
        let key = (self.entries.len(), self.picked.len(), language);
        if self.status_key == Some(key) { return; }
        self.status_key = Some(key);
        let selection = if key.1 == 0 {
            String::from(language.text("ничего не выбрано", "nothing selected"))
        } else {
            match language {
                Language::Russian => format!("выбрано {}", key.1),
                Language::English => format!("{} selected", key.1),
            }
        };
        self.panel.text("status", format!("{} {} · {selection}", key.0, language.text("объектов", "items")));
    }

    pub(super) fn take_controls(&mut self, cx: &mut AppCx) {
        while let Some(action) = self.panel.take() {
            match action {
                Tool::Back | Tool::Forward => {
                    let (from, to) = if matches!(action, Tool::Back) {
                        (&mut self.back, &mut self.forward)
                    } else {
                        (&mut self.forward, &mut self.back)
                    };
                    let Some(path) = from.pop() else { continue };
                    to.push(core::mem::replace(&mut self.path, path));
                    self.location = None;
                    self.tag = None;
                    self.scroll = 0.;
                    self.select_one(None);
                    self.reload(cx.sys);
                }
                Tool::Up => self.go(&parent_path(&self.path), cx.sys),
                Tool::Details => self.show_details = !self.show_details,
                Tool::View(view) => {
                    if self.view != view { self.scroll = 0.; }
                    self.view = view;
                }
                Tool::Place(path) => self.go(path, cx.sys),
                Tool::Filter(tag) => {
                    self.tag = (self.tag != Some(tag)).then_some(tag);
                    self.scroll = 0.;
                    self.reload(cx.sys);
                }
                Tool::Background(command) => self.dispatch(Target::Background, command, cx),
                _ => {} // The detail widgets dispatch directly from their own controls.
            }
        }
    }

    /// Return the column to the directory view if the design hides all widgets.
    pub(super) fn details(&mut self, cx: &mut AppCx, area: Rect) -> bool {
        let entry = self.selected.and_then(|i| self.entries.get(i));
        let image = entry.is_some_and(|e| !e.is_dir && image_path(&e.name));
        let video = entry.is_some_and(|e| !e.is_dir && super::video_path(&e.name));
        let visible = |(_, tool)| match tool {
            Tool::OpenDirectory => entry.is_some_and(|e| e.is_dir),
            Tool::OpenDocument => entry.is_some_and(|e| !e.is_dir) && !image && !video,
            Tool::OpenImage => image,
            Tool::OpenVideo => video,
            Tool::Type | Tool::Size => entry.is_some(),
            Tool::Files | Tool::Folders | Tool::CopyFolder => entry.is_none(),
            Tool::Preview | Tool::Name | Tool::Path => true,
            _ => false,
        };
        let mut clicked = false;
        let mut rendered = false;
        self.panel.draw_widgets(cx, area, &mut self.detail_scroll, TOOLS, visible, |cx, (_, tool), w| {
            rendered = true;
            let r = w.rect;
            match tool {
                Tool::Preview => {
                    let side = r.h.min(r.w) * 0.75;
                    let icon = r.center_box(side, side);
                    if let (Some(e), Some(i)) = (entry, self.selected) {
                        draw_file(cx.ui, e, icon, w.ink, self.thumbnails[i].get());
                    } else {
                        let folder = if self.path == "/" { Icon::IDrive } else { Icon::FiFolder };
                        cx.ui.icon(folder, icon, w.ink);
                    }
                }
                Tool::Name => {
                    let name = entry.map(|e| e.name.as_str())
                        .or_else(|| self.path.rsplit('/').find(|s| !s.is_empty()))
                        .unwrap_or_else(|| cx.settings.language.text("Корень", "Root"));
                    cx.ui.p.text_in(r, &w.style, name, w.ink, 0.5);
                }
                Tool::OpenDirectory | Tool::OpenDocument | Tool::OpenImage | Tool::OpenVideo | Tool::CopyFolder => {
                    clicked |= cx.ui.button(cx.id(w.id), r, w.label, ButtonKind::Primary,
                        ButtonSize::Md, None).clicked;
                }
                Tool::Type | Tool::Size | Tool::Path | Tool::Files | Tool::Folders => {
                    let value = match (tool, entry) {
                        (Tool::Type, Some(e)) => String::from(kind_text(e, cx.settings.language)),
                        (Tool::Size, Some(e)) if e.is_dir => String::from("—"),
                        (Tool::Size, Some(e)) => format_size(e.size),
                        (Tool::Folders, _) => format!("{}", self.directory_count),
                        (Tool::Files, _) => format!("{}", self.entries.len() - self.directory_count),
                        (_, Some(e)) => crate::apps::terminal::short_path(&join_path(&self.path, &e.name)),
                        (_, None) => self.path.clone(),
                    };
                    let (label, value_rect) = r.split_left(r.w / 3.);
                    cx.ui.p.text_in(label, &w.style, w.label, w.ink, 0.);
                    cx.ui.p.text_in(value_rect, &text::MONO_SM, &value, cx.ui.theme.ink, 1.);
                }
                _ => {}
            }
        });
        if clicked {
            if let Some(i) = self.selected {
                self.open_entry(i, cx);
            } else {
                self.dispatch(Target::Directory(self.path.clone()), Action::Copy, cx);
            }
        }
        rendered
    }
}
