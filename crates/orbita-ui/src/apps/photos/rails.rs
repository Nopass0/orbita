//! Responsive navigation. A narrow window keeps library destinations in a
//! floating switcher within thumb reach. Desktop uses a scrollable sidebar.
use super::{Photos, album::Scope, library::kind};
use crate::{
    anim::Ease,
    apps::AppCx,
    color::Color,
    geom::Rect,
    gfx::{Paint, Shadow},
    icons::Icon,
    tokens::{TextStyle, motion, text},
    ui::{CursorKind, id, id2},
};
use alloc::{format, vec::Vec};
use orbita_abi::{appearance::Language, shell_actions as sdk};

fn count_word(l: Language, n: usize, recordings: bool) -> &'static str {
    let form = match (n % 100, n % 10) {
        (11..=14, _) => 2,
        (_, 1) => 0,
        (_, 2..=4) => 1,
        _ => 2,
    };
    if recordings {
        l.text(
            ["запись", "записи", "записей"][form],
            if n == 1 { "recording" } else { "recordings" },
        )
    } else {
        l.text(
            ["файл", "файла", "файлов"][form],
            if n == 1 { "file" } else { "files" },
        )
    }
}

impl Photos {
    fn has_tool(&self, cx: &AppCx, op: &str) -> bool {
        cx.ui
            .views
            .photos
            .library
            .iter()
            .any(|i| sdk::PHOTOS_LIBRARY[i] == op)
    }

    fn new_tool(&self, cx: &AppCx) -> bool {
        cx.ui
            .views
            .photos
            .options
            .iter()
            .any(|i| sdk::PHOTOS_OPTIONS[i] == "new-album")
    }

    fn category_count(&self, op: &str) -> usize {
        match op {
            "pictures" => self.album.counts[0],
            "videos" => self.album.counts[1],
            "audio" => self.album.audio_count,
            "starred" => self.album.counts[2],
            "albums" => self.album.catalog.entries.len(),
            _ => self.album.entries.len(),
        }
    }

    fn library_heading(&self, cx: &mut AppCx, r: Rect, touch: bool) {
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let label = self.library_title(l);
        let font = TextStyle {
            size: if touch && r.w > 174. {
                29.
            } else if r.w > 158. {
                24.
            } else {
                19.
            },
            line: 34.,
            tracking: -0.7,
            ..text::TITLE_LG
        };
        let label = cx.ui.p.ellipsize(&font, label, r.w.max(0.));
        let sub = if self.browse.albums {
            format!("{}", self.album.catalog.entries.len())
        } else {
            let still = self.album.visible.len();
            let movies = self.album.grid.len().saturating_sub(still);
            if self.album.scope == Scope::Audio {
                format!("{movies} {}", count_word(l, movies, true))
            } else if self.album.audio_count > 0
                && !matches!(self.album.scope, Scope::Videos | Scope::Photos)
            {
                let n = self.album.grid.len();
                format!("{n} {}", count_word(l, n, false))
            } else if movies == 0 && self.album.scope != Scope::Videos {
                format!(
                    "{still} {}",
                    l.text("фото", if still == 1 { "photo" } else { "photos" })
                )
            } else if still == 0 {
                format!(
                    "{movies} {}",
                    l.text("видео", if movies == 1 { "video" } else { "videos" })
                )
            } else {
                format!(
                    "{still} {}  ·  {movies} {}",
                    l.text("фото", if still == 1 { "photo" } else { "photos" }),
                    l.text("видео", if movies == 1 { "video" } else { "videos" })
                )
            }
        };
        let block = r.center_box(r.w, r.h.min(52.));
        let (name, count) = block.split_top(32.);
        cx.ui.p.text_in(name, &font, &label, t.ink, 0.);
        if count.h > 13. {
            let sub = cx.ui.p.ellipsize(&text::LABEL_SM, &sub, r.w.max(0.));
            cx.ui
                .p
                .text_in(count, &text::LABEL_SM, &sub, t.ink_muted, 0.);
        }
    }

    fn field_row(&mut self, cx: &mut AppCx, r: Rect, new: bool, close: bool) {
        let h = r.h.min(if cx.ui.touch { 46. } else { 38. });
        let row = r.center_box(r.w, h);
        let l = cx.settings.language;
        let (field, tools) = row.split_right(if new {
            h * 2. + 10.
        } else if close {
            h + 6.
        } else {
            0.
        });
        let ok = tools.split_left(h).0;
        let cancel = tools.split_right(h).1;
        let confirm = if new && let Some(input) = &mut self.browse.form {
            let uid = cx.id("media-new");
            let enter = cx
                .ui
                .text_field(
                    uid,
                    field,
                    &mut input.name,
                    l.text("Название альбома", "Album name"),
                    None,
                )
                .clicked;
            let uid = cx.id("media-create");
            let hit = cx.ui.interact(uid, ok);
            let t = cx.ui.theme;
            let k = cx.ui.hover_t(uid, hit.down);
            let cap = ok.inset(2. + 2. * k);
            cx.ui.p.rect(cap, cap.h / 2., Paint::Solid(t.accent));
            cx.ui
                .icon(Icon::ICheck, ok.center_box(21., 21.), t.on_accent);
            hit.clicked || enter
        } else {
            let uid = cx.id("media-query");
            let entered = cx
                .ui
                .text_field(
                    uid,
                    field,
                    &mut self.browse.query,
                    l.text("Поиск по имени", "Search filenames"),
                    Some(Icon::ISearch),
                )
                .clicked;
            self.update_query(cx);
            if entered {
                cx.ui.focus = None;
                cx.ui.hide_keyboard = true;
                self.browse.focus = true;
            }
            false
        };
        if confirm {
            self.save_album(cx);
        } else if close
            && cx
                .ui
                .icon_button(cx.id("media-cancel"), cancel, Icon::IClose, false)
                .clicked
        {
            self.clear_query(cx);
        }
    }

    pub(super) fn library_header(
        &mut self,
        cx: &mut AppCx,
        r: Rect,
        compact: bool,
        top_tabs: bool,
    ) {
        let d = cx.ui.views.photos;
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let margin = if compact {
            d.inset.max(14.)
        } else {
            d.spacing + 8.
        };
        let r = r.inset_xy(margin, 0.);
        if self.browse.form.is_some() {
            self.field_row(cx, r, true, true);
            return;
        }
        if compact && (self.browse.finding || !self.album.query.is_empty()) {
            self.field_row(cx, r, false, true);
            return;
        }
        let search = !compact && self.has_tool(cx, "search");
        let show = |op: &str| !kind(op) && !(op == "search" && search);
        let buttons = d
            .library
            .iter()
            .filter(|&i| show(sdk::PHOTOS_LIBRARY[i]))
            .count();
        let size = (r.w / (buttons as f32 + 1.) - 6.).clamp(24., if compact { 43. } else { 36. });
        let (left, mut tools) = r.split_right((size + 6.) * buttons as f32);
        let (title, field) = if search && left.w > 216. {
            left.split_right((left.w * 0.52).min(258.))
        } else {
            left.split_right(0.)
        };
        let title = if top_tabs {
            let reserve = (tools.w + 8.).max(178.).min(r.w * 0.29);
            let tabs = r.inset_xy(reserve, 0.);
            self.library_tabs(cx, tabs);
            title.split_left((tabs.x - title.x - 4.).max(0.)).0
        } else {
            title
        };
        self.library_heading(cx, title, compact);
        if field.w > 88. {
            self.field_row(cx, field, false, false);
        }
        for i in d.library.iter() {
            let op = sdk::PHOTOS_LIBRARY[i];
            if !show(op) {
                continue;
            }
            let (slot, next) = tools.split_left(size + 6.);
            tools = next;
            let cell = slot.split_right(size).1.center_box(size, size);
            let (label, icon) = self.lib_label(l, op);
            let uid = id2(cx.id("media-top"), i as u64);
            let hit = cx.ui.interact(uid, cell);
            let k = cx.ui.hover_t(uid, hit.down);
            let hover = cx.ui.hover_t(id2(uid, 1), !compact && hit.hovered);
            let surface = d.floating.color(t).mix(t.ink, hover * 0.07).fade(d.glass);
            let chip = cell.inset(k * 2.);
            cx.ui.lens(chip, chip.h / 2., surface);
            let side = (d.icon + 2.).min(cell.w - 5.) * (1. - 0.09 * k);
            cx.ui.icon_w(icon, cell.center_box(side, side), t.ink, 1.08);
            if hit.hovered {
                cx.ui.cursor = CursorKind::Hand;
                if !cx.ui.touch {
                    cx.ui.show_tooltip(label, cell);
                }
            }
            if hit.clicked {
                self.library_action(cx, op, cell);
            }
        }
    }

    fn nav_row(
        &mut self,
        cx: &mut AppCx,
        r: Rect,
        op: &str,
        title: &str,
        icon: Icon,
        count: usize,
        selected: bool,
    ) -> bool {
        let uid = id2(cx.id("media-side"), id(op));
        let t = cx.ui.theme;
        let hit = cx.ui.interact(uid, r);
        let k = cx.ui.anim(
            id2(uid, 1),
            if selected { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        let hover = cx.ui.hover_t(uid, hit.hovered);
        let pressed = cx.ui.hover_t(id2(uid, 2), hit.down);
        let area = r.inset(1.5 * pressed);
        let fill = t.ink.fade(0.065 * hover).mix(t.accent_soft, k);
        cx.ui
            .p
            .rect(area, (r.h * 0.32).min(13.), Paint::Solid(fill));
        let row = r.inset_xy(12., 0.);
        let (glyph, rest) = row.split_left(27.);
        let count = format!("{count}");
        let (label, total) = rest.split_right(cx.ui.p.measure(&text::LABEL_SM, &count) + 7.);
        let size = 18. + 1.5 * k - 2.5 * pressed;
        let color = if op == "starred" {
            t.amb_rose
        } else {
            t.accent_text
        };
        cx.ui.icon_w(
            icon,
            glyph.split_left(20.).0.center_box(size, size),
            color,
            1.12,
        );
        let ink = t.ink.mix(t.accent_text, k);
        if hit.hovered && cx.ui.p.measure(&text::LABEL_MD, title) > label.w {
            cx.ui.show_tooltip(title, r);
        }
        let title = cx.ui.p.ellipsize(&text::LABEL_MD, title, label.w.max(0.));
        cx.ui.p.text_in(label, &text::LABEL_MD, &title, ink, 0.);
        cx.ui
            .p
            .text_in(total, &text::LABEL_SM, &count, t.ink_muted, 1.);
        if hit.hovered {
            cx.ui.cursor = CursorKind::Hand;
        }
        hit.clicked
    }

    pub(super) fn library_rail(&mut self, cx: &mut AppCx, area: Rect) {
        let d = cx.ui.views.photos;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let fill = d.surface.color(t).mix(t.ink, 0.037);
        cx.ui.p.rect(area, 0., Paint::Solid(fill));
        cx.ui
            .p
            .rect(area.split_right(1.).1, 0., Paint::Solid(t.stroke_subtle));
        let top = area.inset_xy(12., 14.);
        let (header, list) = top.split_top(40.);
        cx.ui.p.text_in(
            header.inset_xy(10., 0.),
            &text::TITLE_MD,
            l.text("Медиатека", "Library"),
            t.ink,
            0.,
        );
        let show_albums = self.has_tool(cx, "albums");
        let count = d
            .library
            .iter()
            .filter(|&i| kind(sdk::PHOTOS_LIBRARY[i]))
            .count();
        let n = if show_albums {
            self.album.catalog.entries.len()
        } else {
            0
        };
        let h = d.step.max(34.) + 4.;
        let total = (count + n) as f32 * h + if show_albums { 56. } else { 0. };
        let off = cx.ui.scroll(
            cx.id("media-rail"),
            list,
            total,
            &mut self.browse.rail_offset,
        );
        cx.ui.push_clip(list, 0.);
        let mut y = list.y - off;
        for i in d.library.iter() {
            let op = sdk::PHOTOS_LIBRARY[i];
            if !kind(op) {
                continue;
            }
            let r = Rect::new(list.x, y, list.w, h - 3.);
            let (label, icon) = self.lib_label(l, op);
            let selected = self.category_active(op) && !(op == "albums" && !self.browse.albums);
            if self.nav_row(cx, r, op, label, icon, self.category_count(op), selected) {
                self.library_action(cx, op, r);
            }
            y += h;
        }
        if show_albums {
            let header = Rect::new(list.x + 10., y + 8., list.w - 10., 38.);
            let (title, add) = header.split_right(38.);
            let lbl =
                cx.ui
                    .p
                    .ellipsize(&text::LABEL_SM, l.text("Мои альбомы", "My albums"), title.w);
            cx.ui
                .p
                .text_in(title, &text::LABEL_SM, &lbl, t.ink_muted, 0.);
            if self.new_tool(cx)
                && cx
                    .ui
                    .icon_button(cx.id("media-rail-add"), add, Icon::IPlus, false)
                    .clicked
            {
                self.library_action(cx, "new-album", add);
            }
            y += 50.;
            let names: Vec<_> = self
                .album
                .catalog
                .entries
                .iter()
                .map(|(s, set)| (s.clone(), set.len()))
                .collect();
            for (name, count) in names {
                let r = Rect::new(list.x, y, list.w, h - 3.);
                if !r.intersect(&list).is_empty() {
                    let selected = matches!(&self.album.scope,Scope::Album(a) if *a==name)
                        && !self.browse.albums;
                    if self.nav_row(
                        cx,
                        r,
                        &format!("album/{name}"),
                        &name,
                        Icon::IBook,
                        count,
                        selected,
                    ) {
                        self.switch_source(cx, Scope::Album(name));
                    }
                }
                y += h;
            }
        }
        cx.ui.pop_clip();
    }

    pub(super) fn library_tabs(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        let d = cx.ui.views.photos;
        let l = cx.settings.language;
        let audio = self.album.audio_count > 0 || self.album.scope == Scope::Audio;
        let cats = || {
            d.library
                .iter()
                .map(|i| sdk::PHOTOS_LIBRARY[i])
                .filter(|op| kind(op) && (*op != "audio" || audio))
        };
        let count = cats().count();
        if count == 0 {
            return;
        }
        let base = cx.id("media-tabs");
        let height = (area.h - 10.).clamp(36., 68.);
        let w = (area.w - d.inset * 2.)
            .max(area.w * 0.87)
            .min(count as f32 * 94. + 10.);
        let cap = area.center_box(w, height);
        cx.ui.p.shadow(
            cap,
            height * 0.5,
            Shadow::new(0., 4., 12., 0., Color::BLACK.fade(0.12)),
        );
        cx.ui
            .lens(cap, height * 0.5, d.floating.color(t).fade(d.glass));
        let row = cap.inset(5.);
        let step = row.w / count as f32;
        let pick = cats().position(|op| self.category_active(op)).unwrap_or(0);
        let focus = cx
            .ui
            .anim(id2(base, 1), pick as f32, motion::BASE, Ease::Soft);
        let stretch = (pick as f32 - focus).abs().min(0.5) * 0.14;
        let center = row.x + step * (0.5 + focus);
        let width = step * (1. + stretch);
        let h = row.h * (1. - stretch);
        let select = Rect::new(center - width / 2., row.center().y - h / 2., width, h);
        let color = t.accent.mix(t.accent_soft, 0.62);
        cx.ui
            .p
            .rect(select, h / 2., Paint::Solid(color.with_alpha(0.32)));
        for (j, op) in cats().enumerate() {
            let uid = id2(base, id(op));
            let slot = Rect::new(row.x + j as f32 * step, row.y, step, row.h);
            let hit = cx.ui.interact(uid, slot.inset_xy(0., -3.));
            let pressed = cx.ui.hover_t(uid, hit.down);
            let active = (1. - (j as f32 - focus).abs()).clamp(0., 1.);
            let ink = t.ink.fade(0.85).mix(t.accent_text, active);
            let (label, icon) = self.lib_label(l, op);
            let side = (d.icon + 3. + active * 1.7 - pressed * 2.).min(step - 4.);
            if step > 56. && h > 44. {
                let (picture, text_row) = slot.center_box(step, 40.).split_top(23.);
                let font = TextStyle {
                    size: 10.5,
                    line: 15.,
                    tracking: -0.1,
                    ..text::LABEL_SM
                };
                let font = TextStyle {
                    size: font.size * ((step - 2.) / cx.ui.p.measure(&font, label)).clamp(0.84, 1.),
                    ..font
                };
                let label = cx.ui.p.ellipsize(&font, label, step - 2.);
                cx.ui.p.text_in(text_row, &font, &label, ink, 0.5);
                cx.ui
                    .icon_w(icon, picture.center_box(side, side), ink, 1.13);
            } else {
                cx.ui.icon_w(icon, slot.center_box(side, side), ink, 1.13);
            }
            if hit.hovered {
                cx.ui.cursor = CursorKind::Hand;
                if !cx.ui.touch {
                    cx.ui.show_tooltip(label, slot);
                }
            }
            if hit.clicked {
                self.library_action(cx, op, slot);
            }
        }
    }

    pub(super) fn albums_view(&mut self, cx: &mut AppCx, area: Rect) {
        let d = cx.ui.views.photos;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let spacing = d.spacing.min(14.);
        let height = if cx.ui.touch { 78. } else { 72. };
        let content = area.inset_xy(d.inset, 0.);
        let add = self.new_tool(cx);
        let count = self.album.catalog.entries.len() + usize::from(add);
        let scroll = cx.ui.scroll(
            cx.id("media-albums"),
            area,
            (height + spacing) * count as f32,
            &mut self.browse.album_offset,
        );
        let scope = cx.id("media-album-card");
        let mut current = None;
        cx.ui.push_clip(area, 0.);
        for i in 0..count {
            let y = content.y + (height + spacing) * i as f32 - scroll;
            let r = Rect::new(content.x, y, content.w, height);
            if r.intersect(&area).is_empty() {
                continue;
            }
            let id = id2(scope, i as u64);
            let hit = cx.ui.interact(id, r);
            let press = cx.ui.hover_t(id, hit.down);
            let shape = r.inset(2. * press);
            let (art, rest) = shape.inset_xy(10., 8.).split_left(height - 6.);
            let (title, arrow) = rest.split_right(34.);
            let tile = art.split_left(art.h).0;
            let fill = d.floating.color(t).mix(t.ink, 0.04 * press);
            cx.ui.p.rect(shape, d.media_radius + 4., Paint::Solid(fill));
            cx.ui
                .p
                .stroke_rect(shape, d.media_radius + 4., 1., t.stroke_subtle);
            if add && i == 0 {
                cx.ui
                    .p
                    .rect(tile, d.media_radius, Paint::Solid(t.accent_soft));
                cx.ui
                    .icon(Icon::IPlus, tile.center_box(23., 23.), t.accent_text);
                let label =
                    cx.ui
                        .p
                        .ellipsize(&text::TITLE_SM, l.text("Новый альбом", "New album"), rest.w);
                cx.ui
                    .p
                    .text_in(rest, &text::TITLE_SM, &label, t.accent_text, 0.);
                if hit.clicked {
                    self.library_action(cx, "new-album", r);
                }
            } else if let Some((name, items)) =
                self.album.catalog.entries.iter().nth(i - usize::from(add))
            {
                let (name_row, details) = title.center_box(title.w, 40.).split_top(22.);
                let short = cx.ui.p.ellipsize(&text::TITLE_SM, name, title.w.max(0.));
                let cover = self
                    .album
                    .entries
                    .iter()
                    .position(|e| items.contains(&e.path));
                cx.ui
                    .p
                    .text_in(name_row, &text::TITLE_SM, &short, t.ink, 0.);
                cx.ui.p.text_in(
                    details,
                    &text::LABEL_SM,
                    &format!("{}", items.len()),
                    t.ink_muted,
                    0.,
                );
                cx.ui
                    .icon(Icon::IChevR, arrow.center_box(17., 17.), t.ink_muted);
                if hit.clicked {
                    current = Some(name.clone());
                }
                if let Some(item) = cover {
                    self.card(cx.ui, item, tile, d.media_radius, t);
                } else {
                    cx.ui
                        .icon(Icon::IBook, tile.center_box(27., 27.), t.ink_muted);
                }
            }
            if hit.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
        }
        cx.ui.pop_clip();
        if let Some(name) = current {
            self.switch_source(cx, Scope::Album(name));
        }
    }
}

#[test]
fn plurals_respect_teen_exceptions_in_the_library() {
    use Language::{English, Russian};
    assert_eq!(count_word(Russian, 1, true), "запись");
    assert_eq!(count_word(Russian, 4, true), "записи");
    assert_eq!(count_word(Russian, 0, true), "записей");
    assert_eq!(count_word(Russian, 111, true), "записей");
    assert_eq!(count_word(Russian, 121, true), "запись");
    assert_eq!(count_word(English, 21, true), "recordings");
    assert_eq!(count_word(English, 1, false), "file");
}
