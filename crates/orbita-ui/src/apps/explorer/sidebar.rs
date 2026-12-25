//! Navigation in a desktop sidebar or a separate touch view.
use super::*;
use crate::tokens::Theme;
use crate::ui::MenuItem;

pub(super) fn badge_color(t: Theme, tag: Tag) -> crate::Color {
    match tag {
        Tag::Work => t.accent_text,
        Tag::Archive => t.success,
        Tag::Urgent => t.danger,
        Tag::Favorite => t.warning,
        Tag::Personal => t.amb_teal,
        Tag::Design => t.amb_rose,
        Tag::Code => t.accent_line,
        Tag::Media => t.amb_cyan,
    }
}

impl ExplorerApp {
    fn capacity(&self, cx: &mut AppCx, r: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let (used, total) = self.usage;
        if total == 0 {
            return;
        }
        let content = r.inset_xy(20., 8.);
        let icon = Rect::new(content.x, content.y, 18., 18.);
        cx.ui.icon(Icon::IDrive, icon, t.ink_muted);
        let label = content.split_left(26.).1.split_top(18.).0;
        cx.ui.p.text_in(
            label,
            &text::LABEL_MD,
            lang.text("Система", "System"),
            t.ink,
            0.,
        );
        let value = format!(
            "{} {} {}",
            format_size(used),
            lang.text("из", "of"),
            format_size(total)
        );
        let metric = Rect::new(content.x, content.y + 22., content.w, 18.);
        cx.ui
            .p
            .text_in(metric, &text::BODY_SM, &value, t.ink_muted, 0.);
        let bar = Rect::new(content.x, content.y + 47., content.w, 5.);
        cx.ui.p.rect(bar, 2.5, Paint::Solid(t.stroke_default));
        let portion = (used as f32 / total as f32).clamp(0., 1.);
        if portion > 0. {
            cx.ui.p.rect(
                Rect {
                    w: (portion * bar.w).max(2.),
                    ..bar
                },
                2.5,
                Paint::linear(90., t.accent, t.amb_cyan),
            );
        }
    }

    pub(super) fn sidebar(&mut self, cx: &mut AppCx, side: Rect, compact: bool) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let d = cx.ui.views.files;
        let step = if compact { d.touch.max(d.step) } else { d.step };
        if compact {
            cx.ui.p.rect(side, 0., Paint::Solid(d.surface.color(t)));
            if cx.focused
                && cx.ui.popup.is_none()
                && !cx.ui.keys_taken
                && (cx.ui.input.pressed(Key::Escape) || cx.ui.input.pressed(Key::Backspace))
            {
                self.browsing = false;
                cx.ui.keys_taken = true;
            }
        } else {
            cx.ui.p.rect(
                Rect::new(side.right() - 1., side.y, 1., side.h),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
        }
        let places = [
            (Icon::IHome, lang.text("Домашняя", "Home"), "/home/user"),
            (
                Icon::IFolder,
                lang.text("Проекты", "Projects"),
                "/home/user/Проекты",
            ),
            (
                Icon::IDownload,
                lang.text("Загрузки", "Downloads"),
                "/home/user/Загрузки",
            ),
            (
                Icon::IImage,
                lang.text("Изображения", "Pictures"),
                "/home/user/Изображения",
            ),
            (
                Icon::IFile,
                lang.text("Документы", "Documents"),
                "/home/user/Документы",
            ),
            (Icon::IDrive, lang.text("Корень", "Root"), "/"),
        ];
        let storage = d.nav.contains(2) && self.usage.1 != 0;
        let pinned = storage && d.nav.iter().last() == Some(2) && side.h >= 244.;
        let (navigation, foot) = side.split_bottom(if pinned { 76. } else { 0. });
        if pinned {
            cx.ui.p.rect(
                Rect::new(foot.x + 16., foot.y, foot.w - 32., 1.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
            self.capacity(cx, foot);
        }
        let height = 20.
            + d.nav
                .iter()
                .map(|slot| match slot {
                    0 => 32. + step * d.places.iter().len() as f32,
                    1 => 32. + step * d.tags.iter().len() as f32,
                    _ if storage && !pinned => 76.,
                    _ => 0.,
                })
                .sum::<f32>();
        let offset = cx.ui.scroll(
            cx.id("sidebar"),
            navigation,
            height,
            &mut self.sidebar_scroll,
        );
        cx.ui.push_clip(navigation, 0.);
        let mut y = side.y + 8. - offset;
        let mut go_to = None;
        let mut tag_click = None;
        let icon_popup = cx.id("tag-icon");
        for section in d.nav.iter() {
            if section == 2 {
                if storage && !pinned {
                    self.capacity(cx, Rect::new(side.x, y, side.w, 76.));
                    y += 76.;
                }
                continue;
            }
            let label = if section == 0 {
                lang.text("Быстрый доступ", "Quick access")
            } else {
                lang.text("Теги", "Tags")
            };
            let title = Rect::new(side.x + 20., y, side.w - 40., 22.);
            cx.ui
                .p
                .text_in(title, &text::LABEL_SM, label, t.ink_muted, 0.);
            y += 24.;
            let row = |top| Rect::new(side.x + 10., top, side.w - 20., step - 2.);
            if section == 0 {
                for i in d.places.iter() {
                    let (icon, label, path) = places[i];
                    let active = self.tag.is_none() && path == self.path;
                    let r = row(y);
                    if r.bottom() > navigation.y
                        && r.y < navigation.bottom()
                        && cx
                            .ui
                            .nav_item(id2(cx.id("place"), i as u64), r, Some(icon), label, active)
                            .clicked
                    {
                        go_to = Some(path);
                    }
                    y += step;
                }
            } else {
                for i in d.tags.iter() {
                    let tag = Tag::ALL[i];
                    let r = row(y);
                    y += step;
                    if r.bottom() <= navigation.y || r.y >= navigation.bottom() {
                        continue;
                    }
                    let id = id2(cx.id("tag"), i as u64);
                    let (pick, edit) = r.split_right(if compact { d.touch } else { 0. });
                    let resp = cx.ui.interact(id, pick);
                    let color = badge_color(t, tag);
                    let h = cx.ui.hover_t(id, resp.hovered || self.tag == Some(tag));
                    let bg = if self.tag == Some(tag) {
                        color.fade(0.16)
                    } else {
                        t.stroke_subtle
                    };
                    cx.ui.p.rect(r, radius::SM, Paint::Solid(bg.fade(h)));
                    let badge = Rect::new(r.x + 8., r.center().y - 12., 24., 24.);
                    cx.ui.p.rect(badge, 8., Paint::Solid(color.fade(0.14)));
                    self.tags
                        .paint(cx.ui, tag, badge.center_box(17., 17.), color);
                    cx.ui.p.text_in(
                        pick.split_left(42.).1,
                        &text::LABEL_MD,
                        tag.title(lang),
                        t.ink,
                        0.,
                    );
                    if resp.clicked {
                        tag_click = Some(tag);
                    }
                    if resp.hovered {
                        cx.ui.cursor = CursorKind::Hand;
                    }
                    let change = compact
                        && cx
                            .ui
                            .icon_button(id2(id, 3), edit, Icon::IPencil, false)
                            .clicked;
                    if resp.right_clicked || change {
                        self.icon_target = Some(tag);
                        self.icon_choices = cx.ui.app_icons.names();
                        let chosen = self.tags.custom(tag);
                        let items = tags::ICONS
                            .iter()
                            .map(|&(_, icon, ru, en)| {
                                MenuItem::new(lang.text(ru, en), Some(icon))
                                    .checked(chosen.is_none() && icon == self.tags.icon(tag))
                            })
                            .chain(self.icon_choices.iter().map(|name| {
                                MenuItem::new(name, Some(Icon::IImage))
                                    .image(Some(name))
                                    .checked(chosen == Some(name.as_str()))
                            }))
                            .collect();
                        cx.ui
                            .open_keyboard_popup(icon_popup, cx.ui.mouse, 222., items);
                    }
                }
            }
            y += 8.;
        }
        cx.ui.pop_clip();
        if let Some(index) = cx.ui.take_popup_result(icon_popup)
            && let Some(tag) = self.icon_target.take()
        {
            let selected = tags::ICONS
                .get(index)
                .map(|item| String::from(item.0))
                .or_else(|| {
                    self.icon_choices
                        .get(index.checked_sub(tags::ICONS.len())?)
                        .map(|s| format!("@{s}"))
                });
            if let Some(icon) = selected {
                match Tags::assign(cx.sys, cx.ui, tag.key(), &icon) {
                    Ok(tags) => {
                        self.tags = tags;
                        cx.requests.push(Request::RefreshTags);
                    }
                    Err(e) => cx.notify(Notice::new(
                        lang.text("Значок не сохранён", "Icon not saved"),
                        &e,
                        Status::Danger,
                    )),
                }
            }
        }
        if let Some(tag) = tag_click {
            self.tag = (self.tag != Some(tag)).then_some(tag);
            self.browsing = false;
            self.scroll = 0.;
            self.reload(cx.sys);
        }
        if let Some(p) = go_to {
            self.browsing = false;
            if self.path == p && self.tag.is_some() {
                self.tag = None;
                self.scroll = 0.;
                self.reload(cx.sys);
            } else {
                self.go(p, cx.sys);
            }
        }
    }
}
