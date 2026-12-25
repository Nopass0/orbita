//! The start page uses the same process-owned form and link IDs as a
//! document. Local design resources control the palette and card geometry.
use super::*;
use crate::{anim::Ease, tokens::text};

impl BrowserApp {
    pub(super) fn start_page(&mut self, cx: &mut AppCx, area: Rect) -> bool {
        if self.page.url != "orbita:home" {
            return false;
        }
        let runs = &self.page.runs;
        let Some(field) = runs.iter().position(|r| r.role == Role::Field) else {
            return false;
        };
        let Some(submit) = runs.iter().position(|r| r.role == Role::Submit) else {
            return false;
        };
        let theme = cx.ui.theme;
        let Some((bg, _, pad, span, _)) = self.panel.document_box("welcome", &theme) else {
            return false;
        };
        let (brand, brand_ink, brand_gap, brand_h) = self
            .panel
            .document_style("wordmark", &theme)
            .unwrap_or((text::BODY_MD, theme.ink, 0., 0.));
        let word = self
            .panel
            .control_label("wordmark", cx.settings.language)
            .map_or("", |l| l.0);
        let (tile_bg, round, gap, tile_h, motion) = self
            .panel
            .document_box("shortcut", &theme)
            .unwrap_or((theme.surface_raised, 0., 8., 52., 0.));
        let (label, ink, _, _) = self.panel.document_style("shortcut", &theme).unwrap_or((
            text::LABEL_MD,
            theme.ink,
            0.,
            0.,
        ));
        let (note, muted, _, _) = self.panel.document_style("note", &theme).unwrap_or((
            text::LABEL_MD,
            theme.ink_muted,
            0.,
            0.,
        ));
        let field_h = self
            .panel
            .document_box("field", &theme)
            .map_or(38., |s| s.3)
            .max(28.);
        let width = (area.w - 2. * pad).min(span * 1.25).max(1.);
        let left = area.center().x - width * 0.5;
        let section_height = pad + note.line + gap;
        let mut y = pad + brand_h + pad + field_h;
        let mut cards = Vec::new();
        let mut headers = Vec::new();
        for (i, section) in runs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.role == Role::Section)
        {
            let links: Vec<_> = runs
                .iter()
                .enumerate()
                .skip(i + 1)
                .take_while(|(_, r)| r.role != Role::Section)
                .filter(|(_, r)| r.role == Role::Link)
                .map(|p| p.0)
                .collect();
            if links.is_empty() {
                continue;
            }
            let columns = (width / (label.size * 10.)).max(1.) as usize;
            let columns = columns.min(links.len()).min(6);
            let cell_w = ((width + gap) / columns as f32 - gap).max(1.);
            headers.push((y + pad, section.text.as_str()));
            y += section_height;
            for (n, &idx) in links.iter().enumerate() {
                let x = left + (n % columns) as f32 * (cell_w + gap);
                let top = y + (n / columns) as f32 * (tile_h + gap);
                cards.push((idx, Rect::new(x, top, cell_w, tile_h)));
            }
            y += links.len().div_ceil(columns) as f32 * (tile_h + gap);
        }
        let content = y + pad;
        if let Some(i) = self.jump.take() {
            let top = cards
                .iter()
                .find(|(idx, _)| *idx == i)
                .map_or(0., |(_, r)| r.y);
            self.scroll = (top - (area.h - tile_h) * 0.5).max(0.);
        }
        cx.ui.p.rect(
            area,
            0.,
            Paint::linear(135., bg.mix(theme.accent_soft, 0.4), bg),
        );
        let scroll = cx
            .ui
            .scroll(cx.id("browser.home"), area, content, &mut self.scroll)
            .clamp(0., (content - area.h).max(0.));
        let origin = area.y + (area.h - content).max(0.) * 0.4 - scroll;
        let word_w = cx.ui.p.measure(&brand, word);
        let x = area.center().x - (brand_h + brand_gap + word_w) * 0.5;
        let logo = Rect::new(x, origin + pad, brand_h, brand_h);
        cx.ui.icon(Icon::Logo, logo, theme.accent);
        cx.ui.p.text_in(
            Rect::new(logo.right() + brand_gap, logo.y, word_w, brand_h),
            &brand,
            word,
            brand_ink,
            0.,
        );
        let bar = Rect::new(left, logo.bottom() + pad, width, field_h);
        let button_width =
            (cx.ui.p.measure(&text::LABEL_MD, &runs[submit].text) + 2. * pad).min(width * 0.35);
        let (entry, button) = bar.split_right(button_width);
        let entry = entry.split_right(gap).0;
        let mut follow = None;
        self.hovered = None;
        if !bar.intersect(&area).is_empty() {
            let search = self.forms.entry(field).or_default();
            let find_id = id2(cx.id("doc.run"), field as u64);
            if cx
                .ui
                .scrolling_field(
                    find_id,
                    entry,
                    &mut search.edit,
                    &runs[field].text,
                    (entry.w >= 140.).then_some(Icon::ISearch),
                    &mut search.offset,
                    2048,
                )
                .clicked
                && cx.focused
                && cx.ui.input.pressed(Key::Enter)
            {
                follow = Some(field);
            }
            if self.tab == Some(submit) {
                cx.ui.focus_ring(button, round, 2.);
            }
            if cx
                .ui
                .button(
                    id2(cx.id("doc.run"), submit as u64),
                    button,
                    &runs[submit].text,
                    ButtonKind::Primary,
                    ButtonSize::Md,
                    None,
                )
                .clicked
            {
                follow = Some(submit);
            }
        }
        for (y, title) in headers {
            cx.ui
                .p
                .text(Vec2::new(left, origin + y), &note, title, muted);
        }
        let palette = [
            theme.amb_blue,
            theme.amb_teal,
            theme.amb_indigo,
            theme.amb_amber,
            theme.amb_rose,
        ];
        for (n, (i, mut r)) in cards.into_iter().enumerate() {
            r.y += origin;
            if r.intersect(&area).is_empty() {
                continue;
            }
            let id = id2(cx.id("doc.run"), i as u64);
            let res = cx.ui.interact(id, r.intersect(&area));
            if res.clicked {
                follow = Some(i);
            }
            let link = &runs[i];
            if res.right_clicked {
                let _ = cx.ui.clipboard.set_text(&link.target);
            }
            if res.hovered {
                self.hovered = Some(i);
                cx.ui.cursor = CursorKind::Hand;
            }
            let hover = cx.ui.anim(
                id2(id, 7),
                if res.hovered { 1. } else { 0. },
                if cx.ui.look.animations { motion } else { 0. },
                Ease::Out,
            );
            r.y -= hover * 2.;
            if self.tab == Some(i) {
                cx.ui.focus_ring(r, round, 2.);
            }
            let accent = palette[n % palette.len()];
            cx.ui
                .p
                .rect(r, round, Paint::Solid(tile_bg.mix(accent, hover * 0.1)));
            cx.ui
                .p
                .stroke_rect(r, round, 1., theme.stroke_subtle.mix(accent, hover * 0.5));
            let initial = link.text.chars().next().unwrap_or('•');
            let size = (r.h - label.line - gap).clamp(0., 26.).min(r.w);
            let region = Rect::new(r.x, r.y + (r.h - size - label.line) * 0.35, r.w, size);
            let badge = region.center_box(size, size);
            cx.ui
                .p
                .rect(badge, size * 0.4, Paint::Solid(accent.fade(0.23)));
            cx.ui
                .p
                .text_in(badge, &label, &format!("{initial}"), ink, 0.5);
            let title = cx.ui.p.ellipsize(&label, &link.text, (r.w - gap).max(0.));
            let caption = Rect::new(r.x, region.bottom() + gap * 0.4, r.w, label.line);
            cx.ui.p.text_in(caption, &label, &title, ink, 0.5);
        }
        if let Some(i) = follow {
            cx.ui.focus = None;
            self.follow(i);
        }
        true
    }
}
