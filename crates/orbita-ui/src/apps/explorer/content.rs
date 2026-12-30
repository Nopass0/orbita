//! Only visible cells are drawn or hit-tested. Pointer and touch share
//! selection state, but a pan or a long press never opens a file.
use super::*;

fn local_kind(e: &DirEntry, lang: orbita_abi::appearance::Language) -> &'static str {
    crate::apps::icon_pack::documents::Kind::for_file(&e.name, e.is_dir).title(lang)
}

fn row_kind(e: &DirEntry, program: bool, lang: orbita_abi::appearance::Language) -> &'static str {
    if program { lang.text("Программа Linux", "Linux program") } else { local_kind(e, lang) }
}

fn draw_entry(
    ui: &mut crate::ui::Ui, e: &DirEntry, r: Rect, thumb: Option<&Thumb>, program: bool,
) {
    if program {
        crate::apps::icon_pack::accent(ui, r, Icon::ITerminal);
    } else {
        draw_file(ui, e, r, ui.theme.ink, thumb);
    }
}

impl ExplorerApp {
    // Use the identity already captured on selection for all representations.
    // Never probe files while scrolling, hovering or updating a thumbnail.
    fn program_row(&self, _index: usize, _touch: bool) -> bool {
        #[cfg(feature = "source-window")]
        if !_touch && self.selected == Some(_index) && self.picked.len() == 1
            && let Some(source) = &self.source
            && let Some(entry) = self.entries.get(_index)
        {
            return !entry.is_dir && source.matches_row(&self.path, &entry.name);
        }
        false
    }

    pub(super) fn content(&mut self, cx: &mut AppCx, inner: Rect, compact: bool) {
        let d = cx.ui.views.files;
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let mut over_entry = false;
        let mut pick = None;
        let mut open = None;
        let mut context = None;
        let list = self.view == View::List;
        let grid = d.grid(inner.w, compact);
        let grid = if compact {
            grid
        } else {
            grid.fit(inner.h, self.entries.len())
        };
        let row = if compact {
            d.pitch.max(d.touch + 8.)
        } else {
            d.pitch
        };
        let cols = if list { 1 } else { grid.columns };
        let pitch = if list { row } else { grid.row };
        let c2 = if inner.w >= 480. && !compact {
            120.
        } else {
            0.
        };
        let c3 = if inner.w >= 360. && !compact { 90. } else { 0. };
        let view = if list && !compact {
            let (head, view) = inner.split_top(32.);
            let width = head.w - c2 - c3;
            for (n, (key, label, x, w, sort)) in [
                (
                    "name",
                    lang.text("Имя", "Name"),
                    head.x + 12.,
                    width - 24.,
                    tools::Sort::Name,
                ),
                (
                    "kind",
                    lang.text("Тип", "Kind"),
                    head.right() - c2 - c3 - 12.,
                    c2,
                    tools::Sort::Kind,
                ),
                (
                    "size",
                    lang.text("Размер", "Size"),
                    head.right() - c3 - 12.,
                    c3,
                    tools::Sort::Size,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if w <= 0. {
                    continue;
                }
                let r = Rect::new(x, head.y, w, 28.);
                let id = id2(cx.id("sort"), crate::ui::id(key));
                let resp = cx.ui.interact(id, r);
                let on = self.order == sort;
                let fg = if on || resp.hovered {
                    t.accent_text
                } else {
                    t.ink_muted
                };
                let align = if n == 2 { 1. } else { 0. };
                let (label_box, arrow) = if n != 2 {
                    r.split_left(cx.ui.p.measure(&text::LABEL_SM, label) + 4.)
                } else {
                    (
                        r,
                        r.split_right(cx.ui.p.measure(&text::LABEL_SM, label) + 18.)
                            .1,
                    )
                };
                cx.ui
                    .p
                    .text_in(label_box, &text::LABEL_SM, label, fg, align);
                if on {
                    let symbol = if self.descending {
                        Icon::IChevD
                    } else {
                        Icon::IChevU
                    };
                    cx.ui
                        .icon(symbol, arrow.split_left(14.).0.center_box(12., 12.), fg);
                }
                if resp.clicked {
                    self.rearrange(sort, on && !self.descending);
                }
            }
            cx.ui.p.rect(
                Rect::new(head.x, head.bottom() - 2., head.w, 1.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
            view
        } else {
            inner
        };
        let sid = cx.id(if list { "list-scroll" } else { "grid-scroll" });
        let (off, cells) = self.viewport(cx, sid, view, cols, pitch);
        cx.ui.push_clip(view, 0.);
        if self.entries.is_empty() {
            let x = view.center().x;
            let y = view.center().y;
            let icon = Rect::new(x - 31., y - 55., 62., 62.);
            cx.ui.icon(
                if self.tag.is_some() {
                    Icon::IStar
                } else {
                    Icon::IFolder
                },
                icon,
                t.ink_faint,
            );
            let (caption, color) = if let Some(err) = &self.error {
                (err.as_str(), t.danger)
            } else if self.tag.is_some() {
                (
                    lang.text(
                        "Здесь нет файлов с этим тегом",
                        "No items with this tag here",
                    ),
                    t.ink_muted,
                )
            } else {
                (lang.text("Папка пуста", "Folder is empty"), t.ink_muted)
            };
            cx.ui.p.text_in(
                Rect::new(view.x, y + 15., view.w, 24.),
                &text::LABEL_MD,
                caption,
                color,
                0.5,
            );
        }
        for i in cells {
            let r = if list {
                Rect::new(
                    view.x,
                    view.y + i as f32 * pitch - off,
                    view.w - 4.,
                    pitch - 2.,
                )
            } else {
                Rect::new(
                    view.x + (i % cols) as f32 * grid.pitch,
                    view.y + (i / cols) as f32 * pitch - off,
                    grid.tile,
                    grid.height,
                )
            };
            let id = id2(cx.id(if list { "row" } else { "tile" }), i as u64);
            cx.ui.drop_entry(r.intersect(&view),&self.path,&self.entries[i],cx.wid);
            over_entry |= cx.ui.hovering(r);
            let resp = cx.ui.interact(id, r);
            let t_press = cx.ui.anim(
                id2(id, 2),
                if resp.down && resp.hovered { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            let h = cx.ui.hover_t(id, resp.hovered && !cx.ui.touch);
            let selected = self.picked.contains(&i);
            let s = cx.ui.anim(
                id2(id, 1),
                if selected { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            let e = &self.entries[i];
            let program = self.program_row(i, cx.ui.touch);
            let thumb = if program { None } else { self.thumbnails.get(i) };
            if list {
                let bg = t.stroke_subtle.fade(h.max(t_press)).mix(t.accent_soft, s);
                cx.ui.p.rect_ex(
                    r,
                    Radii::all(d.radius.min(10.)),
                    Paint::Solid(bg),
                    1.,
                    t.accent_line.fade(s * 0.55),
                );
                let sz = if compact {
                    38.
                } else {
                    (row - 10.).clamp(20., 36.)
                };
                let icon = r.split_left(sz + 18.).0.center_box(sz, sz);
                draw_entry(cx.ui, e, icon, thumb, program);
                let name = Rect::new(
                    icon.right() + 10.,
                    r.y,
                    (r.w - sz - c2 - c3 - 32.).max(0.),
                    r.h,
                );
                let title = if compact {
                    name.split_top(r.h * 0.58).0
                } else {
                    name
                };
                cx.ui.p.text_in(title, &text::BODY_MD, &e.name, t.ink, 0.);
                if compact {
                    let detail = if e.is_dir {
                        String::from(local_kind(e, lang))
                    } else {
                        format_size(e.size)
                    };
                    cx.ui.p.text_in(
                        name.split_top(r.h * 0.5).1,
                        &text::LABEL_SM,
                        &detail,
                        t.ink_muted,
                        0.,
                    );
                }
                if c2 > 0. {
                    cx.ui.p.text_in(
                        Rect::new(r.right() - c2 - c3 - 8., r.y, c2, r.h),
                        &text::BODY_SM,
                        row_kind(e, program, lang),
                        t.ink_muted,
                        0.,
                    );
                }
                if c3 > 0. && !e.is_dir {
                    cx.ui.p.text_in(
                        Rect::new(r.right() - c3 - 8., r.y, c3, r.h),
                        &text::MONO_SM,
                        &format_size(e.size),
                        t.ink_muted,
                        1.,
                    );
                }
            } else {
                let base = t.ink.with_alpha(d.fill);
                let bg = base
                    .mix(t.stroke_subtle, h)
                    .mix(t.accent_soft, s.max(t_press));
                if bg.a > 0.001 || s > 0.001 {
                    cx.ui.p.rect_ex(
                        r,
                        Radii::all(d.radius),
                        Paint::Solid(bg),
                        1.5,
                        t.accent_line.fade(s * 0.82),
                    );
                }
                let side = (r.h - 54.).min(r.w - 18.) * (1. + h * 0.042);
                let zone = r.split_bottom(46.).0;
                let icon = zone.center_box(
                    if thumb.is_some() {
                        (side * 1.6).min(r.w - 8.)
                    } else {
                        side
                    },
                    side,
                );
                let icon = crate::apps::icon_pack::pressed(cx.ui, id, icon, resp.down && resp.hovered);
                draw_entry(cx.ui, e, icon, thumb, program);
                if self.tags.any() {
                    let path = join_path(&self.path, &e.name);
                    for (slot, tag) in Tag::ALL
                        .iter()
                        .copied()
                        .filter(|&tag| self.tags.has(tag, &path))
                        .take(2)
                        .enumerate()
                    {
                        let badge =
                            Rect::new(r.right() - 23., r.y + 6. + slot as f32 * 20., 20., 20.);
                        cx.ui.p.rect(badge, 10., Paint::Solid(t.surface_raised));
                        self.tags.paint(
                            cx.ui,
                            tag,
                            badge.center_box(15., 15.),
                            sidebar::badge_color(t, tag),
                        );
                    }
                }
                let title = Rect::new(r.x + 4., zone.bottom() + 1., r.w - 8., 20.);
                let st = if selected {
                    text::LABEL_13.with_face(crate::gfx::text::Face::Sans600)
                } else {
                    text::LABEL_13
                };
                cx.ui.p.text_in(title, &st, &e.name, t.ink, 0.5);
                let size = if e.is_dir {
                    String::from(local_kind(e, lang))
                } else {
                    format_size(e.size)
                };
                cx.ui.p.text_in(
                    Rect {
                        y: title.bottom(),
                        ..title
                    },
                    &text::LABEL_SM,
                    &size,
                    t.ink_muted,
                    0.5,
                );
                if resp.hovered && cx.ui.p.measure(&st, &e.name) > title.w {
                    cx.ui.show_tooltip(&e.name, r);
                }
            }

            if resp.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            if cx.ui.touch {
                if resp.pressed {
                    self.touch_start = Some((i, cx.ui.now, cx.ui.mouse));
                }
                if let Some((_, start, origin)) = self.touch_start.filter(|(idx, _, _)| *idx == i) {
                    if cx.ui.panning() || cx.ui.mouse.sub(origin).length() > 9. || !resp.hovered {
                        self.touch_start = None;
                    } else if (resp.down || resp.clicked) && cx.ui.now - start >= 0.46 {
                        self.touch_start = None;
                        cx.ui.active = None;
                        pick = Some((i, false, false));
                        context = Some(Some(i));
                    } else if resp.clicked {
                        self.touch_start = None;
                        pick = Some((i, false, false));
                        open = Some(i);
                    } else if resp.down {
                        cx.ui.anims.mark_active();
                    }
                }
            } else if resp.pressed {
                let mods = cx.ui.input.mods;
                pick = Some((i, mods.ctrl, mods.shift));
                if resp.double_clicked && !mods.ctrl && !mods.shift {
                    open = Some(i);
                }
            }
            if resp.right_clicked {
                pick = Some((i, false, false));
                context = Some(Some(i));
            }
        }
        cx.ui.pop_clip();
        if cx.ui.left_released() || cx.ui.panning() {
            self.touch_start = None;
        }
        if let Some((i, ctrl, shift)) = pick {
            let start=!cx.ui.touch && context.is_none() && open.is_none();
            if !start || ctrl || shift || !self.picked.contains(&i) {
                self.pick(i, ctrl, shift);
            }
            // Select once on the first press. Never resolve a fresh file
            // at the same path on the second half of a double-click.
            #[cfg(feature = "source-window")]
            if open.is_none() || cx.ui.touch {
                if ctrl || shift { self.source = None; } else { self.pick_source(cx); }
            }
            if start && self.picked.contains(&i) {
                let names=self.picked.iter().filter_map(|&pos|self.entries.get(pos))
                    .map(|entry|entry.name.clone()).collect();
                let entry=&self.entries[i];
                let source = if self.program_row(i, cx.ui.touch) {
                    (&*entry.name, Icon::ITerminal, None)
                } else {
                    (&*entry.name, file_icon(&entry.name, entry.is_dir), self.thumbnails.get(i))
                };
                cx.ui.files.arm(cx.ui.mouse,Some(cx.wid),&self.path,names,source);
            }
        }
        if !over_entry {
            let bg = cx.ui.interact(cx.id("bg"), view);
            if bg.clicked {
                self.select_one(None);
            }
            if bg.right_clicked && context.is_none() {
                context = Some(None);
            }
        }
        let ctx_id = cx.id("ctx");
        if let Some(target) = context {
            self.context = target
                .and_then(|i| self.entries.get(i))
                .map_or(Target::Background, |e| {
                    Target::entry(join_path(&self.path, &e.name), e, cx.sys.nearby().is_some_and(|l| l.status().online), cx.ui.has_file_recipients())
                });
            let items = self.context.items_in(&self.tags, lang);
            #[cfg(feature = "source-window")]
            let (ctx_id, items) = self.source_menu(cx, ctx_id, items);
            cx.ui.open_keyboard_popup(ctx_id, cx.ui.mouse, 254., items);
        }
        #[cfg(feature = "source-window")]
        if self.source_choice(cx) {
            return;
        }
        if let Some(choice) = cx.ui.take_popup_path(ctx_id) {
            self.context_action(choice, cx);
        } else if let Some(i) = open {
            self.open_entry(i, cx);
        }
    }

    pub(super) fn inspector(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let pane = area.inset_xy(16., 18.);
        let selected = self.selected.filter(|_| self.picked.len() == 1);
        cx.ui.p.rect(
            Rect::new(area.x, pane.y, 1., pane.h),
            0.,
            Paint::Solid(t.stroke_subtle),
        );
        let mut y;
        let mut open = false;
        #[cfg(feature = "source-window")]
        let mut action = None;
        #[cfg(not(feature = "source-window"))]
        let action: Option<(&str, Icon)> = None;
        let name;
        let values;
        let mut tagline = None;
        if let Some(index) = selected
            && let Some(e) = self.entries.get(index)
        {
            let program = self.program_row(index, cx.ui.touch);
            let thumb = if program { None } else { self.thumbnails.get(index) };
            let icon_zone = pane.split_top((pane.h * 0.32).clamp(88., 164.)).0;
            let side = (icon_zone.h - 12.).min(108.);
            let icon = if thumb.is_some() {
                icon_zone.center_box((side * 1.6).min(pane.w), side)
            } else {
                icon_zone.center_box(side, side)
            };
            draw_entry(cx.ui, e, icon, thumb, program);
            y = icon_zone.bottom();
            name = e.name.as_str();
            let path = join_path(&self.path, &e.name);
            let kind = row_kind(e, program, lang);
            #[cfg(feature = "source-window")]
            if program && self.source.as_ref().is_some_and(|s| s.permitted()) {
                action = Some((lang.text("Запустить", "Run"), Icon::IPlay));
            }
            values = [
                (lang.text("Тип", "Kind"), String::from(kind)),
                (
                    lang.text("Размер", "Size"),
                    if e.is_dir {
                        String::from("—")
                    } else {
                        format_size(e.size)
                    },
                ),
                (
                    lang.text("Путь", "Path"),
                    crate::apps::terminal::short_path(&path),
                ),
            ];
            if self.tags.any() {
                tagline = Some(path);
            }
            open = true;
        } else {
            let group = self.picked.len() > 1;
            let icon_zone = pane.split_top((pane.h * 0.27).clamp(78., 140.)).0;
            let side = (icon_zone.h - 12.).min(92.);
            let icon = icon_zone.center_box(side, side);
            if group {
                cx.ui.icon(
                    Icon::FiFolder,
                    Rect {
                        x: icon.x + 7.,
                        y: icon.y - 5.,
                        ..icon
                    },
                    t.ink,
                );
            }
            crate::apps::icon_pack::documents::file(
                cx.ui,
                if group { "" } else { self.folder_title(lang) },
                true,
                icon,
                t.ink,
            );
            y = icon_zone.bottom();
            name = if group {
                lang.text("Выделение", "Selection")
            } else {
                self.folder_title(lang)
            };
            let (folders, size) = if group {
                self.picked
                    .iter()
                    .filter_map(|i| self.entries.get(*i))
                    .fold((0, 0u64), |(folders, size), e| {
                        if e.is_dir {
                            (folders + 1, size)
                        } else {
                            (folders, size.saturating_add(e.size))
                        }
                    })
            } else {
                self.stats
            };
            let total = if group {
                self.picked.len()
            } else {
                self.entries.len()
            };
            values = [
                (lang.text("Папки", "Folders"), format!("{folders}")),
                (lang.text("Файлы", "Files"), format!("{}", total - folders)),
                (lang.text("Размер", "Size"), format_size(size)),
            ];
        }
        cx.ui.p.text_in(
            Rect::new(pane.x, y, pane.w, 26.),
            &text::TITLE_SM,
            name,
            t.ink,
            0.5,
        );
        y += 44.;
        for (label, value) in values {
            let row = Rect::new(pane.x, y, pane.w, 34.);
            let (key, detail) = row.split_left(62.);
            cx.ui.p.text_in(key, &text::BODY_SM, label, t.ink_muted, 0.);
            cx.ui.p.text_in(detail, &text::LABEL_13, &value, t.ink, 1.);
            if cx.ui.hovering(detail) && cx.ui.p.measure(&text::LABEL_13, &value) > detail.w {
                cx.ui.show_tooltip(&value, detail);
            }
            cx.ui.p.rect(
                Rect::new(row.x, row.bottom(), row.w, 1.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
            y = row.bottom();
        }
        if let Some(path) = tagline
            && pane.bottom() - y > 78.
        {
            for (slot, tag) in Tag::ALL
                .iter()
                .copied()
                .filter(|tag| self.tags.has(*tag, &path))
                .enumerate()
            {
                let icon = Rect::new(pane.x + slot as f32 * 21., y + 12., 18., 18.);
                self.tags
                    .paint(cx.ui, tag, icon, sidebar::badge_color(t, tag));
                if cx.ui.hovering(icon) {
                    cx.ui.show_tooltip(tag.title(lang), icon);
                }
            }
        }
        if open && let Some(i) = selected {
            let button = pane.split_bottom(38.).1;
            if cx
                .ui
                .button(
                    cx.id("info-open"),
                    button,
                    action.map_or(lang.text("Открыть", "Open"), |(text, _)| text),
                    ButtonKind::Primary,
                    ButtonSize::Md,
                    action.map(|(_, icon)| icon),
                )
                .clicked
            {
                self.open_entry(i, cx);
            }
        } else if self.picked.is_empty() {
            let button = pane.split_bottom(38.).1;
            if cx
                .ui
                .button(
                    cx.id("info-copy"),
                    button,
                    lang.text("Копировать путь", "Copy path"),
                    ButtonKind::Neutral,
                    ButtonSize::Md,
                    Some(Icon::ICopy),
                )
                .clicked
                && cx.ui.clipboard.set_text(&self.path).is_ok()
            {
                cx.notify(Notice::new(
                    lang.text("Путь скопирован", "Path copied"),
                    &self.path,
                    Status::Success,
                ));
            }
        }
    }

    pub(super) fn summary(&self, cx: &mut AppCx, status: Rect, compact: bool) {
        let lang = cx.settings.language;
        let t = cx.ui.theme;
        let area = status.inset_xy(16., 0.);
        cx.ui.p.rect(
            Rect::new(area.x, status.y, area.w, 1.),
            0.,
            Paint::Solid(t.stroke_subtle),
        );
        if self.find_status(cx, area) {
            return;
        }
        if let Some(err) = self.location_error() {
            cx.ui.p.text_in(area, &text::BODY_SM, err, t.danger, 0.);
            return;
        }
        #[cfg(feature = "source-window")]
        if let Some(picker) = &self.folder {
            let label = picker.hint(lang);
            cx.ui.p.text_in(area, &text::BODY_SM, &label, t.ink, 0.);
            return;
        }
        #[cfg(feature = "source-window")]
        if !cx.ui.touch && let Some(reason) = self.source.as_ref().and_then(|s| s.failure) {
            use crate::system::source_window::Failure;
            let message = match reason {
                Failure::Changed => lang.text("Файл изменился. Выберите его снова.", "File changed. Select it again."),
                Failure::Access => lang.text("Нет разрешения на запуск файла.", "No permission to run this file."),
                Failure::Unavailable => lang.text("Приложение или его библиотеки недоступны.", "Application or libraries unavailable."),
            };
            cx.ui.p.text_in(area, &text::BODY_SM, message, t.warning, 0.);
            return;
        }
        let summary = if !self.picked.is_empty() {
            format!("{} {}", lang.text("Выбрано", "Selected"), self.picked.len())
        } else {
            format!("{} {}", lang.text("Объектов", "Items"), self.entries.len())
        };
        if compact {
            cx.ui
                .p
                .text_in(area, &text::LABEL_SM, &summary, t.ink_muted, 0.5);
        } else {
            let (left, right) = area.split_left(area.w.min(144.));
            cx.ui
                .p
                .text_in(left, &text::LABEL_SM, &summary, t.ink_muted, 0.);
            cx.ui
                .p
                .text_in(right, &text::MONO_SM, &self.path, t.ink_muted, 1.);
        }
    }
}
