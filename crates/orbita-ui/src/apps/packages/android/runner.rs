//! Android controls are clipped to the untrusted activity surface. A button
//! dispatches only its own numeric reference to the protected APK event.
use super::*;
mod canvas;
mod choice;
mod feedback;
pub(super) use feedback::Feedback;
mod layout;
mod list;
mod meter;
mod options;
mod paragraphs;
mod touch;
use crate::ui::TextEdit;
use orbita_apk::{View, Widget, WindowTheme};

// Android ARGB uses the high byte for opacity. The surface underneath
// may be an animated keycap rather than the root layout.
fn over_argb(paper: Color, argb: u32) -> Color {
    match argb >> 24 {
        0 => paper,
        255 => Color::rgb_hex(argb & 0xffffff),
        a => paper.mix(Color::rgb_hex(argb & 0xffffff), a as f32 / 255.),
    }
}

fn guest_label(ink: Color, foreground: Option<u32>, paper: Color, custom: bool) -> Color {
    match foreground {
        Some(argb) => crate::tokens::on_surface(over_argb(paper, argb), paper),
        None if custom => crate::tokens::on_surface(ink, paper),
        None => ink,
    }
}

// Android ems describe text capacity. The XML margin is external to that
// width. Subtracting it twice used to turn a two-digit slider value into
// an ellipsis while the actual DEX callback kept advancing the progress.
fn em_width(ems: u8, size: f32, padding: [u16; 4], cell_limit: f32) -> f32 {
    if ems == 0 {
        return 0.;
    }
    (f32::from(ems) * size + f32::from(padding[0]) + f32::from(padding[2])).min(cell_limit)
}

#[derive(Default)]
pub(super) struct Editors {
    feedback: feedback::Feedback,
    captions: paragraphs::Cache,
    drawings: canvas::Cache,
    gesture: touch::Gesture,
    frame: orbita_apk::FrameLayout,
    pub(super) display_pending: Option<(orbita_apk::Viewport, f64)>,
    fields: Vec<(usize, TextEdit)>,
    rejected_until: f64,
    previous: Option<(u64, f32)>,
    tracking: Option<u64>,
    pub(super) menu_scroll: Option<f32>,
}

fn field_key(cx: &AppCx, sequence: u64, view: &View) -> u64 {
    id2(id2(cx.id("android-edit"), sequence), view.identity() as u64)
}

impl Editors {
    pub(super) fn menu(&mut self, cx: &mut AppCx, activity: &mut Activity, open: bool) {
        self.menu_scroll = open.then_some(0.);
        self.tracking = None;
        self.previous = None;
        activity.reset_keys();
        activity.release_touch();
        cx.ui.active = None;
        cx.ui.focus = None;
        cx.ui.hide_keyboard = true;
    }

    pub(super) fn unavailable(&mut self, cx: &AppCx) {
        let message = cx.settings.language.text(
            "Приложение для передачи недоступно",
            "Requested receiving app unavailable",
        );
        self.feedback.alert(message.into(), cx.ui.now);
    }

    pub(super) fn embedded(
        &mut self,
        cx: &mut AppCx,
        area: Rect,
        app: &mut Activity,
        page: &mut crate::apps::browser::WebView,
    ) {
        if let Some(message) = page.take_alert() {
            if !app.web_alert(&message).unwrap_or(false) {
                self.feedback.alert(message, cx.ui.now);
            }
        }
        self.feedback.begin(cx, app);
        let overlay = self.feedback.layout(cx, area);
        let held = overlay
            .filter(|(r, _)| r.contains(cx.ui.mouse))
            .map(|_| cx.ui.hold_input());
        page.ui(cx, area);
        if let Some(input) = held {
            cx.ui.resume_input(input);
        }
        if let Some((bounds, opacity)) = overlay {
            cx.ui.push_clip(area, 0.);
            self.feedback.draw(cx, bounds, opacity);
            cx.ui.pop_clip();
        }
    }

    #[cfg(all(test, feature = "system"))]
    pub(super) fn message(&self) -> Option<&str> {
        self.feedback.message()
    }

    /// Keep the caret in view while the soft keyboard changes the viewport.
    /// Once the size is stable the user's own scroll position takes priority.
    fn reveal(
        &mut self,
        cx: &AppCx,
        sequence: u64,
        app: &Activity,
        metrics: layout::Metrics<'_>,
        available: f32,
        target: &mut f32,
    ) {
        let previous = self.previous.take();
        let Some(focus) = cx.ui.focus.filter(|_| cx.focused) else {
            return;
        };
        self.previous = Some((focus, available));
        let keys = !cx.ui.input.text.is_empty() || cx.ui.input.keys.iter().any(|e| e.down);
        if (!keys && previous == self.previous) || cx.ui.panning() || cx.ui.input.wheel.y != 0. {
            return;
        }
        let mut top = metrics.inset + f32::from(app.insets()[1]);
        for row in app.rows() {
            let h = metrics.row(row);
            if row.iter().any(|v| {
                v.input.as_ref().is_some_and(|i| i.enabled) && field_key(cx, sequence, v) == focus
            }) {
                layout::reveal(target, top, h, available);
                return;
            }
            top += h + metrics.gap;
        }
    }

    fn field(
        &mut self,
        cx: &mut AppCx,
        row: Rect,
        view: &View,
        index: usize,
        sequence: u64,
    ) -> Option<Event> {
        let input = view.input.as_ref()?;
        let id = field_key(cx, sequence, view);
        if !input.enabled {
            if cx.ui.focus == Some(id) {
                cx.ui.focus = None;
                cx.ui.hide_keyboard = true;
            }
            let t = cx.ui.theme;
            let label = cx
                .ui
                .p
                .ellipsize(&text::BODY_MD, &view.text, (row.w - 24.).max(1.));
            cx.ui
                .p
                .text_in(row.inset(8.), &text::BODY_MD, &label, t.ink_muted, 0.);
            return None;
        }
        let pos = self
            .fields
            .iter()
            .position(|f| f.0 == view.identity())
            .unwrap_or_else(|| {
                self.fields
                    .push((view.identity(), TextEdit::new(&view.text)));
                self.fields.len() - 1
            });
        let edit = &mut self.fields[pos].1;
        if edit.text != view.text {
            edit.set(&view.text);
        }
        let (submitted, rejected) =
            cx.ui
                .filtered_field(id, row, edit, &input.hint, None, 512, &|s| input.accepts(s));
        if rejected {
            self.rejected_until = cx.ui.now + 1.8;
        }
        if submitted.clicked {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
        if edit.text != view.text {
            self.rejected_until = 0.;
            return Some(Event::Input(index, edit.text.clone()));
        }
        None
    }
}

fn label_style(view: &View) -> TextStyle {
    let mut style = if view.kind == Widget::Button || view.text_sp.is_some_and(|n| n >= 20.) {
        text::TITLE_MD
    } else {
        text::BODY_LG
    };
    if let Some(bold) = view.bold {
        style.face = if bold {
            text::DISPLAY_XL.face
        } else {
            text::BODY_LG.face
        };
    }
    if let Some(size) = view.text_sp {
        style.size = size;
        style.line = line_height(view);
    }
    style
}

fn line_height(view: &View) -> f32 {
    view.text_sp.map_or(24., |n| n * 1.24)
}

fn text_height(view: &View) -> f32 {
    let gaps = view
        .text
        .as_bytes()
        .iter()
        .filter(|&&ch| ch == b'\n')
        .count();
    line_height(view) * (1. + view.spacing * gaps as f32)
}

pub(super) struct Images<'a> {
    pub photo: Option<&'a crate::system::Thumbnail>,
    pub attachment: Option<&'a crate::system::Thumbnail>,
}

pub(super) fn viewport(cx: &AppCx, r: Rect, app: Option<&Activity>) -> (Rect, f32, Option<Rect>) {
    let area = Rect {
        h: (r.h - 42.).max(1.),
        ..r
    };
    let width = (area.w - 14.).clamp(1., 442.);
    if app.is_some_and(|a| a.options().next().is_some()) {
        let style = cx.ui.views.packages;
        let (content, bar) = options::split(area, width, style.compact_height, style.compact_gap);
        (content, width, Some(bar))
    } else {
        (area, width, None)
    }
}

pub(super) fn draw(
    cx: &mut AppCx,
    r: Rect,
    app: &mut Activity,
    scroll: &mut f32,
    editors: &mut Editors,
    sequence: u64,
    images: Images<'_>,
) -> Option<Event> {
    let s = cx.ui.views.packages;
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let footer = Rect::new(r.x, r.bottom() - 34., r.w, 34.);
    editors.drawings.retain_views(app);
    editors.gesture.begin();
    let rejected = editors.rejected_until > cx.ui.now;
    let note = if rejected {
        cx.ui.anims.mark_active();
        l.text(
            "Проверьте длину и символы",
            "Check text length and characters",
        )
    } else if images.attachment.is_some() {
        l.text(
            "Открыта одна копия · доступ к папке закрыт",
            "One image · no folder access",
        )
    } else if images.photo.is_some() {
        l.text(
            "Передан только снимок · камера выключена",
            "Photo shared · camera off",
        )
    } else if app.observes_input() {
        l.text(
            "Приложение видит ввод · без паролей",
            "App can see typing · no passwords",
        )
    } else if app.views().iter().any(|v| v.input.is_some()) {
        l.text(
            "Изолировано · не вводите пароли",
            "Isolated · do not enter passwords",
        )
    } else if app.sensor_access() && app.notifications_enabled() {
        l.text("Разрешены датчики и уведомления", "Sensors and notifications allowed")
    } else if app.sensor_access() {
        l.text("Разрешён доступ к датчикам", "Sensors allowed")
    } else if app.notifications_enabled() {
        l.text("Уведомления разрешены", "Notifications allowed")
    } else if Android::vibration_available(cx, app) {
        l.text("Вибрация разрешена", "Vibration allowed")
    } else {
        l.text("Изолированное приложение", "Isolated application")
    };
    let text = cx.ui.p.ellipsize(&text::LABEL_13, note, r.w.max(1.));
    cx.ui.p.text_in(
        footer,
        &text::LABEL_13,
        &text,
        if rejected { t.danger } else { t.ink_muted },
        0.5,
    );
    let (area, width, bar) = viewport(cx, r, Some(app));
    let mut toggle = None;
    if let Some(bar) = bar {
        if options::toggle(cx, bar, sequence, editors.menu_scroll.is_some()) {
            toggle = Some(Event::ToggleOptions);
        }
        if let Some(scroll) = &mut editors.menu_scroll {
            return toggle.or(options::draw(cx, area, width, sequence, app, scroll));
        }
    } else {
        editors.menu_scroll = None;
    }
    let [start, before, end, _] = app.insets().map(f32::from);
    let grid = app.arrange_grid((width - s.inset * 2. - start - end).max(1.) as u16);
    let mut captions = core::mem::take(&mut editors.captions);
    captions.prepare(&mut cx.ui.p.fonts, app, width - s.inset * 2. - start - end);
    let (metrics, h) = layout::Metrics::measure(s, app, area.h, Some(&captions));
    // A root FrameLayout occupies the viewport. Its layers share one
    // origin, and only the actual ScrollView receives the scroll offset.
    let mut layers = core::mem::take(&mut editors.frame);
    let framed = layers.measure(
        app,
        [width, area.h],
        metrics.inset,
        metrics.gap,
        |view, wrap| {
            let row = metrics.row(core::slice::from_ref(view));
            if !wrap {
                return [0., row];
            }
            let style = label_style(view);
            let text = view
                .text
                .split('\n')
                .map(|line| cx.ui.p.measure(&style, line))
                .fold(0., f32::max);
            let preferred = if view.kind == Widget::Button {
                (text + 32.).max(64.)
            } else {
                text + 10.
            };
            [preferred, row]
        },
    );
    let frame = framed.then_some(&layers);
    let h = frame.map_or(h, |frame| frame.content_height());
    editors.reveal(cx, sequence, app, metrics, area.h, scroll);
    editors.feedback.begin(cx, app);
    let overlay = editors.feedback.layout(cx, area);
    // A press on a transient message must never activate a control below it.
    let held = overlay
        .filter(|(bounds, _)| bounds.contains(cx.ui.mouse))
        .map(|_| cx.ui.hold_input());
    let header = metrics.header(app, area.h);
    let frozen = layout::Metrics::frozen_rows(app);
    let (saved, viewport) = area.split_top(header);
    let offset = cx
        .ui
        .scroll(cx.id("android-content"), viewport, h - saved.h, scroll);
    let mut card = area.center_box(width, h.min(area.h));
    let gravity = app.column_gravity();
    if let Some((_, vertical)) = gravity {
        card.y = area.y + (area.h - card.h) * vertical;
    }
    // Opening a menu must not move the editor or selector under a finger.
    if app.has_picker() || grid.is_some() {
        card.y = area.y;
    }
    let frame_hit = frame
        .as_ref()
        .and_then(|frame| frame.hit(cx.ui.mouse.x - card.x, cx.ui.mouse.y - card.y, offset));
    // Window colors apply only inside the untrusted card. Keep host
    // warnings, navigation and feedback in the shell's own palette.
    let shell = t;
    let theme = app.window_theme();
    let t = match theme {
        Some(WindowTheme::Dark | WindowTheme::Black) => crate::tokens::DARK,
        Some(WindowTheme::Light | WindowTheme::White) => crate::tokens::LIGHT,
        None => shell,
    };
    let paper = match theme {
        Some(WindowTheme::Black) => Color::rgb_hex(0),
        Some(WindowTheme::White) => Color::rgb_hex(0xffffff),
        _ => s.sheet(t),
    };
    let dimming = if cx.focused {
        app.window_brightness().map_or(0., |level| 1. - level)
    } else {
        0.
    };
    let mut dim_cap = 0.78;
    let background = app.content_background();
    let paper = background.map_or(paper, |argb| over_argb(paper, argb));
    cx.ui.theme = t;
    cx.ui.p.rect(card, s.radius, Paint::Solid(paper));
    cx.ui.push_clip(card, s.radius);
    let mut y = card.y + metrics.inset + before;
    if header == 0. {
        y -= offset;
    }
    let mut clip = card;
    let mut event = None;
    let mut first = 0;
    for views in app.rows() {
        if first == frozen && header > 0. {
            clip = card.split_top(header).1;
            cx.ui.push_clip(clip, 0.);
            y -= offset;
        }
        let total = metrics.row(views);
        let cells = grid.filter(|_| views[0].kind == Widget::GridCell);
        let count = cells.map_or(views.len(), |g| g.0) as f32;
        let usable = (card.w - s.inset * 2. - start - end).max(1.);
        let gap = cells
            .map_or(s.column_gap, |g| f32::from(g.1))
            .min(usable / (count * 4.));
        let available = (usable - gap * (count - 1.)).max(1.);
        let fixed = |v: &View| {
            em_width(
                v.ems(),
                v.text_sp.unwrap_or(16.),
                v.padding,
                available / (count * 1.15),
            )
        };
        let reserved = views.iter().map(fixed).sum::<f32>();
        let weighted = (count - views.iter().filter(|v| v.ems() != 0).count() as f32).max(1.);
        let width = ((available - reserved) / weighted).max(1.);
        let mut x = card.x + s.inset + start;
        for (column, v) in views.iter().enumerate() {
            let width = if v.ems() != 0 { fixed(v) } else { width };
            let index = first + column;
            let [left, top, right, bottom] = v.padding.map(f32::from);
            let top = top + f32::from(v.margin_top);
            let row = if let Some(frame) = &frame {
                let Some([x, y, w, h]) = frame.bounds(index, offset) else {
                    continue;
                };
                Rect::new(card.x + x, card.y + y, w, h)
            } else {
                Rect::new(
                    x + left,
                    y + top,
                    (width - left - right).max(1.),
                    total - top - bottom,
                )
            };
            x += width + gap;
            let clipped = row.intersect(&clip);
            if clipped.is_empty() || v.kind == Widget::Spacer {
                continue;
            }
            if v.kind == Widget::Edit {
                if let Some(input) = editors.field(cx, row, v, index, sequence) {
                    event = Some(input);
                }
                continue;
            }
            let key = id2(id2(cx.id("android-widget"), sequence), v.identity() as u64);
            if v.kind == Widget::ImageView {
                if let Some(plot) = app.drawing_image(v.identity()) {
                    // Keep the entire View visible while a resize is pending
                    // or its backing bitmap was downsampled to the pixel cap.
                    let image = editors.drawings.get(v.identity(), plot, key);
                    let bounds = camera::present(cx, row, key, image);
                    if app.is_custom_view(v.identity())
                        && let Some(pointer) = editors.gesture.input(
                            cx,
                            app,
                            (v.identity(), key),
                            bounds,
                            clipped,
                            frame.is_none() || frame_hit == Some(index),
                        )
                    {
                        event = Some(pointer);
                    }
                    continue;
                }
                cx.ui.p.rect(row, s.radius, Paint::Solid(t.surface_raised));
                cx.ui.push_clip(row, s.radius);
                if let Some(image) = images
                    .attachment
                    .filter(|_| app.media_view() == Some(v.identity()))
                    .or_else(|| {
                        images
                            .photo
                            .filter(|_| app.camera_image(v.identity()).is_some())
                    })
                {
                    camera::present(cx, row, key, image);
                } else {
                    cx.ui
                        .icon(Icon::ICamera, row.center_box(30., 30.), t.ink_muted);
                }
                cx.ui.pop_clip();
                continue;
            }
            if let Some(range) = v.progress() {
                if let Some(next) =
                    meter::draw(cx, row, key, v, range, &mut editors.tracking, index)
                {
                    event = Some(next);
                }
                continue;
            }
            if matches!(v.kind, Widget::Spinner | Widget::GridCell) {
                if list::tile(cx, row, clipped, v, key) {
                    cx.ui.focus = None;
                    cx.ui.hide_keyboard = true;
                    event = Some(Event::Click(index));
                }
                continue;
            }
            if matches!(v.kind, Widget::ListRow | Widget::ChoiceRow) {
                if list::draw(cx, row, clipped, v, key) {
                    if app.picker_open() {
                        cx.ui.focus = None;
                        cx.ui.hide_keyboard = true;
                    }
                    event = Some(Event::Click(index));
                }
                continue;
            }
            if matches!(
                v.kind,
                Widget::CheckBox | Widget::Switch | Widget::RadioButton | Widget::ToggleButton
            ) {
                if choice::draw(cx, row, v, key) {
                    event = Some(Event::Click(index));
                }
                continue;
            }
            // Resolve ownership before the first interaction. Otherwise
            // the lower child could capture a press before the top is drawn.
            let hit = if frame.is_some() && frame_hit != Some(index) {
                Default::default()
            } else {
                cx.ui.interact(key, clipped)
            };
            let can_press = v.interactive || v.long_press;
            let hover = if can_press {
                cx.ui.hover_t(key, hit.hovered)
            } else {
                0.
            };
            let mut label_paper = paper;
            let ink = if v.kind == Widget::Button {
                let press = cx.ui.hover_t(id2(key, 1), can_press && hit.down);
                let keypad = views.len() > 1;
                let numeric = keypad && v.text.bytes().all(|c| c.is_ascii_digit());
                let strength = if numeric { 0.065 } else { 0.115 } + hover * 0.075 + press * 0.09;
                let radius = if keypad { s.key_radius } else { s.radius };
                let keycap = row.inset(press * 1.8);
                let color = if numeric { t.ink } else { t.accent };
                label_paper = paper.mix(color, color.a * strength);
                if frame.is_some() {
                    // The normal keycap uses a translucent tint. Cover the
                    // previous label so stacked buttons remain legible.
                    cx.ui
                        .p
                        .rect(row, radius.min(row.h * 0.5), Paint::Solid(paper));
                }
                cx.ui.p.rect(
                    keycap,
                    radius.min(keycap.h * 0.5),
                    Paint::Solid(color.fade(strength)),
                );
                if !can_press {
                    t.ink_muted
                } else if numeric {
                    t.ink
                } else {
                    t.accent_text
                }
            } else if v.text_sp.is_some_and(|n| n >= 32.) {
                t.accent_text
            } else {
                t.ink
            };
            let style = label_style(v);
            let ink = if v.kind == Widget::Button && v.color.is_none() && style.size <= 18. {
                crate::tokens::on_small_control(ink, label_paper)
            } else {
                guest_label(ink, v.color, label_paper, background.is_some())
            };
            if dimming > 0. && !v.text.is_empty() {
                dim_cap = crate::tokens::dim_limit(ink, label_paper, dim_cap, can_press);
            }
            let line = line_height(v);
            let mut baseline = row.center().y - metrics.text_height(v) * 0.5;
            let align = if v.centered {
                0.5
            } else if v.right_aligned {
                1.
            } else {
                gravity.map_or(0., |(horizontal, _)| horizontal)
            };
            let text_width = if v.ems() > 0 {
                row.w
            } else {
                (row.w - 10.).max(1.)
            };
            let mut draw = |part: &str| {
                let x = row.x + (row.w - text_width) * align;
                let bounds = Rect::new(x, baseline, text_width, line);
                if !bounds.intersect(&card).is_empty() {
                    cx.ui.p.text_in(bounds, &style, part, ink, align);
                }
                baseline += line * v.spacing;
            };
            if let Some(lines) = captions.lines(v) {
                for line in lines {
                    draw(line);
                }
            } else {
                for part in v.text.split('\n') {
                    draw(part);
                }
            }
            if v.long_press && editors.feedback.long_press(cx, key, hit, clipped) {
                event = Some(Event::LongClick(index))
            } else if v.interactive && hit.clicked {
                event = Some(Event::Click(index))
            }
        }
        first += views.len();
        y += total + metrics.gap;
    }
    if header > 0. {
        cx.ui.pop_clip();
    }
    // Scope the brightness request to this Activity. Shell chrome,
    // permission prompts and the user's persistent setting stay untouched.
    if dimming > 0. && dim_cap > 0. {
        let dim = Color::BLACK.with_alpha(dimming * dim_cap);
        cx.ui.p.rect(card, s.radius, Paint::Solid(dim));
    }
    cx.ui.pop_clip();
    cx.ui.theme = shell;
    if let Some(snapshot) = held {
        cx.ui.resume_input(snapshot);
    }
    if let Some((bounds, opacity)) = overlay {
        cx.ui.push_clip(area, 0.);
        editors.feedback.draw(cx, bounds, opacity);
        cx.ui.pop_clip();
    }
    if !editors.gesture.visible() {
        app.release_touch();
    }
    editors.captions = captions;
    editors.frame = layers;
    toggle.or(event)
}

#[test]
fn android_custom_surfaces_preserve_argb_and_contrast_for_labels_and_buttons() {
    let green = Color::rgb_hex(0x243d16);
    for paper in [Color::WHITE, Color::BLACK] {
        assert_eq!(over_argb(paper, 0x00243d16), paper);
        assert_eq!(over_argb(paper, 0x80243d16), paper.mix(green, 128. / 255.));
        assert_eq!(over_argb(paper, 0xff243d16), green);
    }
    assert_eq!(guest_label(Color::BLACK, Some(u32::MAX), green, true), Color::WHITE);
    assert_eq!(guest_label(Color::BLACK, None, green, false), Color::BLACK);
    for bg in [green, green.mix(crate::tokens::LIGHT.accent, 0.28)] {
        let fallback = crate::tokens::on_surface(Color::BLACK, bg);
        assert_ne!(fallback, Color::BLACK);
        assert_eq!(guest_label(Color::BLACK, None, bg, true), fallback);
        assert_eq!(guest_label(Color::WHITE, Some(0xff000000), bg, true), fallback);
    }
}

#[test]
fn android_short_label_preserves_digit_capacity_before_clamping_to_the_card() {
    assert_eq!(em_width(2, 22., [0, 0, 10, 0], 165.), 54.);
    assert_eq!(em_width(2, 22., [4, 0, 14, 0], 165.), 62.);
    assert_eq!(em_width(0, 22., [8; 4], 165.), 0.);
    assert_eq!(em_width(10, 42., [8; 4], 95.), 95.);
}
