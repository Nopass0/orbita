//! Search grows out of its own Home button. The same parameter controls
//! its footprint, the moving keyboard and the foreground material. Closing
//! reverses the in-flight tween, including on a slow or irregular scanout.
use super::*;

pub(super) struct Bottom {
    pub(super) margin: f32,
    pub(super) dock: Rect,
    pub(super) dock_side: f32,
    pub(super) search: Rect,
}

impl Bottom {
    pub(super) fn new(r: Rect, skin: skin::Style, dock_count: usize) -> Self {
        let margin = (r.w * 0.045).clamp(12., 30.);
        let dock_side = skin
            .phone_icon
            .min(skin.phone_dock_icon)
            .min((r.w - 3. * margin) / dock_count.max(1) as f32 - 12.)
            .min(r.h * 0.115)
            .max(18.);
        let dock_h = dock_side + (margin * 2.).min(52.);
        let dock = Rect::new(r.x + margin, r.bottom() - dock_h, r.w - margin * 2., dock_h);
        let search = Rect::new(r.center().x - 61., dock.y - (r.h * 0.079).clamp(56., 78.), 122., 44.);
        Self { margin, dock, dock_side, search }
    }
}

const PITCH: f32 = 68.;
const INSET: f32 = 10.;

struct Layout {
    field: Rect,
    cancel: Rect,
    list: Rect,
}

impl Layout {
    fn new(area: Rect, bottom: f32, button: Rect, phase: f32) -> Self {
        // Use the visible boundary, not the requested keyboard height.
        // This also works if the user folds the keyboard mid-animation.
        let width = (area.w - 32.).clamp(148., 610.).min(area.w);
        let left = area.center().x - width * 0.5;
        let y = bottom - 64.;
        let target = Rect::new(left, y, (width - 62.).max(1.), 52.);
        let origin = button.center_box(96., 35.);
        let mut field = origin.lerp(&target, phase);
        // Apply keyboard displacement exactly once. Interpolating to the
        // already moving target would make the field dip before rising.
        field.y = (field.y + (area.bottom() - bottom)).min(area.bottom() - 12. - field.h);
        let cancel = Rect::new(left + width - 52., field.center().y - 26., 52., 52.);
        let bottom = field.y - 14.;
        let h = (bottom - area.y - 12.).clamp(0., PITCH * 9. + 2. * INSET);
        let list = Rect::new(left, bottom - h, width, h);
        Self { field, cancel, list }
    }

    fn results(&self, count: usize) -> Rect {
        // Keep the upper edge fixed as a filter narrows a long list. A
        // small number of matches can then be tapped without chasing them.
        Rect { h: self.list.h.min(count.max(1) as f32 * PITCH + 2. * INSET), ..self.list }
    }
}

impl Phone {
    pub(super) fn begin_search(&mut self) {
        self.search = true;
        self.keyboard = true;
        self.editing = false;
        self.icon_start = None;
        self.query = Default::default();
        self.query_scroll = 0.;
        self.query_index = None;
    }

    fn move_selection(&mut self, count: usize, step: isize, height: f32) {
        if count == 0 {
            self.query_index = None;
            self.query_scroll = 0.;
            return;
        }
        let next = match self.query_index {
            Some(i) => (i as isize + step).rem_euclid(count as isize) as usize,
            None if step > 0 => 0,
            None => count - 1,
        };
        self.query_index = Some(next);
        let top = next as f32 * PITCH;
        self.query_scroll = self.query_scroll.min(top).max(top + PITCH - height);
    }
}

impl Desktop {
    /// Stable wallpaper sample. The icon does not flip between white and
    /// black as the glass contracts or the field travels up the screen.
    pub(super) fn find_colors(&self, search: Rect) -> (Color, Color) {
        let adapt = self.skin.style.wallpaper_contrast;
        let t = self.ui.theme;
        if adapt > 0. && self.ui.p.frame().bitmap_background.is_some() {
            let (foreground, shade) = chrome::wallpaper_ink(&self.ui, search);
            (
                t.ink.mix(foreground, (adapt * 1.25).min(1.)),
                t.surface_raised.mix(shade.with_alpha(1.), adapt),
            )
        } else {
            (t.ink, t.surface_raised)
        }
    }

    pub(super) fn phone_search(&mut self, phone: &mut Phone, area: Rect, full: Rect, phase: f32) {
        let lang = self.settings.language;
        let t = self.ui.theme;
        let locale = self.ui.locale.clone();
        let origin = Bottom::new(full, self.skin.style, self.skin.phone_dock.len()).search;
        let layout = Layout::new(area, self.ui.screen().h - BOTTOM, origin, phase);
        let field = layout.field;
        let (ink, shade) = self.find_colors(origin);
        let text_level = ((phase - 0.25) * 2.5).clamp(0., 1.);
        let show_results = ((phase - 0.30) / 0.7).clamp(0., 1.);
        let interactive = phone.search && phase > 0.62;
        let sid = id("phone-query");
        let mut close = false;
        // The glass mask reveals the real wallpaper. Avoid a second
        // full-display blur pass and keep the icon plane out of the input.
        if phase > 0.001 {
            self.ui.p.rect(area, 0., Paint::Solid(t.surface_base.with_alpha(0.42 * phase)));
        }
        self.ui.p.fresh_lenses();
        let fill = shade.with_alpha(0.28).mix(t.surface_raised.with_alpha(0.84), phase);
        self.ui.lens(field, field.h * 0.5, fill);
        if text_level < 0.999 {
            self.ui.p.push_opacity(1. - text_level);
            let start = field.center_box(96., 35.);
            self.ui.icon(Icon::ISearch, Rect::new(start.x+15., start.center().y-8., 16., 16.), ink);
            self.ui.p.text_in(Rect::new(start.x+36., start.y, 60., start.h), &text::LABEL_MD,
                lang.text("Поиск", "Search"), ink, 0.);
            self.ui.p.pop_opacity();
        }
        // Process real keys even on the very first frame of a transition.
        // The previous page has relinquished its soft keyboard focus.
        if phone.search {
            self.ui.focus = Some(sid);
        }
        self.ui.p.push_opacity(text_level);
        let before = (phone.query.text.len(), phone.query.cursor, phone.query.anchor);
        let enter = self.ui.inline_search(
            sid, Rect::new(field.x + 11., field.y, (field.w - 14.).max(1.), field.h),
            &mut phone.query, lang.text("Поиск приложений", "Find apps"),
        );
        self.ui.p.pop_opacity();
        if enter.pressed && interactive {
            phone.keyboard = true;
        }
        if show_results > 0.001 {
            let cancel = layout.cancel;
            let key = id("phone-cancel");
            let down = if interactive {
                let resp = self.ui.interact(key, cancel);
                close = resp.clicked;
                resp.down
            } else { false };
            let push = self.ui.hover_t(id2(key, 1), down);
            let disc = cancel.inset(4. * (1. - show_results) + push * 2.);
            self.ui.p.push_opacity(show_results);
            self.ui.lens(disc, disc.h / 2., t.surface_raised.with_alpha(0.72 + push * 0.14));
            self.ui.icon(Icon::IClose, disc.center_box(19.,19.), t.ink);
            self.ui.p.pop_opacity();
        }
        let query = phone.query.text.trim().to_lowercase();
        self.prepare_android_menu();
        let mut matches = [0usize; android_menu::CAPACITY];
        let mut count = 0;
        for &item in &self.skin.launcher {
            let entry = &chrome::LAUNCH[item];
            if !self.phone_app_visible(entry.kind) {
                continue;
            }
            if query.is_empty()
                || entry.key().contains(&query)
                || entry.arg.is_none() && entry.kind.media_alias(&query)
                || entry
                    .localized(lang, &locale)
                    .to_lowercase()
                    .contains(&query)
            {
                matches[count] = item;
                count += 1;
            }
        }
        self.android_menu.append(&mut matches, &mut count, &query);

        let card = layout.results(count);
        let list = card.inset(INSET);
        if phone.query.text.len() != before.0 || !self.ui.input.text.is_empty()
            || (before.1 != before.2 && phone.query.cursor == phone.query.anchor
                && self.ui.input.mods.ctrl && self.ui.input.pressed(Key::Char('v')))
        {
            phone.query_scroll = 0.;
            phone.query_index = None;
            // A fresh result list must not inherit the previous animation.
            self.ui.reset_scroll(id("phone-results"));
        }
        if phone.search {
            if self.ui.input.pressed(Key::Down) {
                phone.move_selection(count, 1, list.h);
            } else if self.ui.input.pressed(Key::Up) {
                phone.move_selection(count, -1, list.h);
            }
        }
        let mut launch = None;
        if show_results > 0.001 && list.h > 1. {
            self.ui.p.push_opacity(show_results);
            self.ui.lens(card, 30., t.surface_base.with_alpha(0.78));
            let offset = self.ui.scroll(
                id("phone-results"), list, count as f32 * PITCH, &mut phone.query_scroll,
            );
            self.ui.push_clip(list, 16.);
            for (i, &item) in matches[..count].iter().enumerate() {
                let row = Rect::new(list.x, list.y + i as f32 * PITCH - offset, list.w, PITCH - 2.);
                if row.intersect(&list).is_empty() { continue; }
                let key = self.android_menu.key(id("phone-result"), item);
                let resp = if interactive { self.ui.interact(key, row) } else { Default::default() };
                let selected = phone.query_index == Some(i) || resp.down;
                let focus = self.ui.hover_t(id2(key, 77), selected);
                let arrive = (show_results * 1.32 - 0.04 * (i as f32).min(8.)).clamp(0., 1.);
                let shown = row.translate(Vec2::new(0., 10. * (1. - arrive)));
                self.ui.p.push_opacity(arrive);
                if focus > 0.001 {
                    self.ui.p.rect(shown, 18., Paint::Solid(t.accent_soft.fade(focus)));
                }
                let tile = Rect::new(shown.x + 9., shown.y + 9., 48., 48.);
                let face = crate::apps::icon_pack::pressed(&mut self.ui, key, tile, resp.down);
                self.draw_menu_icon(item, face, tile.w);
                let label = self.ui.p.ellipsize(&text::TITLE_MD,
                    self.android_menu.title(item, lang, &locale), (row.w - 108.).max(0.));
                self.ui.p.text_in(Rect::new(shown.x+71., shown.y, (row.w-108.).max(0.), shown.h),
                    &text::TITLE_MD, &label, t.ink, 0.);
                self.ui.icon(Icon::IChevR, Rect::new(shown.right()-27.,shown.center().y-7.,14.,14.),
                    t.ink_muted.mix(t.accent_text,focus));
                if i + 1 < count {
                    self.ui.p.rect(Rect::new(shown.x+71.,shown.bottom(),(row.w-86.).max(0.),1.),
                        0., Paint::Solid(t.stroke_subtle.fade(1.-focus)));
                }
                self.ui.p.pop_opacity();
                if resp.clicked { launch = Some((item, tile)); }
            }
            if count == 0 {
                self.ui.p.text_in(list, &text::BODY_MD, lang.text("Ничего не найдено", "No results"),
                    t.ink_muted, 0.5);
            }
            self.ui.pop_clip();
            self.ui.p.pop_opacity();
        }
        if interactive && card.bottom() + 6. < field.y {
            let gap = Rect::new(card.x, card.bottom(), card.w, field.y - card.bottom());
            close |= self.ui.interact(id("phone-results-gap"), gap).clicked;
        }
        if close {
            phone.search = false;
            phone.keyboard = false;
            self.ui.focus = None;
            self.ui.anims.mark_active();
        } else if phone.search && enter.clicked && count > 0 {
            let item = matches[phone.query_index.unwrap_or(0).min(count - 1)];
            self.phone_open(phone, item, field.center());
        } else if phone.search && let Some((item, tile)) = launch {
            self.phone_open(phone, item, tile.center());
            if let Some(id) = self.focused {
                phone.motion.tile(id, tile, tile.w * self.skin.style.icon_radius);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::DemoSystem;
    use crate::{FrameInput, KeyEvent, Modifiers};

    #[test]
    fn field_rises_from_the_button_without_a_dip_or_keyboard_overlap() {
        let d = Desktop::new(DemoSystem::boxed());
        let style = d.skin.style;
        for (w,h) in [(320.,544.),(360.,640.),(480.,1040.),(600.,1024.),(1040.,480.)] {
            let full = Rect::new(0., TOP, w, h - TOP - style.phone_dock_inset.min(h * 0.14));
            let button = Bottom::new(full, style, 4).search;
            let bottom = h - BOTTOM;
            let height = bottom - TOP;
            let mut prev = button.center_box(96.,35.);
            for tick in 0..=40 {
                let phase = tick as f32 / 40.;
                let area = Rect::new(0., TOP, w, height - KEYS.min(height * 0.48) * phase);
                let view = Layout::new(area, bottom, button, phase);
                if tick == 0 {
                    assert_eq!(view.field, prev);
                }
                assert!(view.field.y <= prev.y + 0.01);
                assert!(view.field.bottom() + 11.99 <= area.bottom());
                assert!(view.field.w >= prev.w);
                assert!(view.field.x >= area.x && view.cancel.right() <= area.right());
                assert!(view.field.right() <= view.cancel.x);
                assert!(view.list.y >= area.y);
                assert!(view.results(18).bottom() <= view.field.y);
                prev = view.field;
            }
        }
    }

    fn send(d: &mut Desktop, dt: f64, text: &str, key: Option<Key>) {
        let keys = key.map(|key| KeyEvent { key, down: true, mods: Modifiers::default() }).into_iter().collect();
        d.frame_without_cursor(&FrameInput {
            width: 480, height: 1040, scale: 1., time: d.ui.now + dt,
            text: text.into(), keys, ..FrameInput::default()
        });
    }

    #[test]
    fn search_keeps_early_input_and_reverses_without_a_focus_or_click_leak() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations = true;
        send(&mut d, 0.1, "", None);
        d.toggle_launcher();
        send(&mut d, 0.01, "te", None);
        send(&mut d, 0.16, "", None);
        let phase = |d: &Desktop| d.ui.anims.get(id("phone-search-phase"), d.ui.now).unwrap();
        let start = phase(&d);
        assert!(start > 0.1 && start < 0.96);
        assert_eq!(d.phone.as_ref().unwrap().query.text, "te");
        send(&mut d, 0.001, "", Some(Key::Escape));
        assert!(!d.phone.as_ref().unwrap().search);
        assert_ne!(d.ui.focus, Some(id("phone-query")));
        assert!((phase(&d) - start).abs() < 0.04);
        send(&mut d, 0.1, "", None);
        assert!(phase(&d) < start);
        send(&mut d, 0.6, "", None);
        assert!(d.windows.is_empty() && d.focused.is_none());
        assert_eq!(phase(&d), 0.);
    }

    #[test]
    fn keyboard_moves_selection_and_launches_only_a_matching_application() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations = false;
        send(&mut d, 0.1, "", None);
        d.toggle_launcher();
        send(&mut d, 0.1, "", Some(Key::Up));
        let p = d.phone.as_ref().unwrap();
        assert!(p.query_index.is_some_and(|i| i > 0));
        assert!(p.query_scroll > 0.);
        send(&mut d, 0.1, "zz-missing", Some(Key::Enter));
        assert!(d.windows.is_empty());
        assert_eq!(d.phone.as_ref().unwrap().query_index, None);
        send(&mut d, 0.1, "", Some(Key::Escape));
        d.toggle_launcher();
        send(&mut d, 0.1, "browser", Some(Key::Enter));
        assert_eq!(d.windows.last().unwrap().app.kind(), AppKind::Browser);
        assert!(!d.phone.as_ref().unwrap().search);
    }
}
