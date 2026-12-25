//! A bottom sheet keeps the actual grid visible as a live preview.
use super::*;

mod sampler;

#[derive(Default)]
pub(super) struct Sheet {
    pub(super) open: bool,
    drag: Option<(f32, f32)>,
    scroll: f32,
    geometry: Option<Geometry>,
    picker: sampler::Picker,
}

#[derive(Clone, Copy)]
struct Geometry {
    rect: Rect,
    margin: f32,
    dy: f32,
    content: f32,
    spectrum: f32,
}

/// A sliding sheet hides whole rows, not the lower halves of glyphs.
/// On short displays the two widgets recede to keep an icon row visible.
#[derive(Clone, Copy, Default)]
pub(super) struct Preview {
    pub(super) lift: f32,
    pub(super) hide_widgets: f32,
    edge: Option<f32>,
}

impl Preview {
    pub(super) fn opacity(self, bottom: f32, row_height: f32) -> f32 {
        self.edge.map_or(1., |edge| {
            let fade = (row_height * 0.40).max(12.);
            ((edge - bottom + fade) / fade).clamp(0., 1.)
        })
    }
}

impl Sheet {
    pub(super) fn preview(&self, origin: f32, head: f32, row: f32) -> Preview {
        let Some(layout) = self.geometry else {
            return Preview::default();
        };
        let edge = layout.rect.y - 7.;
        let hide = ((origin + head + row + 6. - edge) / (row * 0.54).max(1.)).clamp(0., 1.);
        let hide = hide * hide * (3. - 2. * hide);
        Preview {
            lift: head * hide,
            hide_widgets: hide,
            edge: Some(edge),
        }
    }

    pub(super) fn home_opacity(&self) -> f32 {
        1. - self.picker.fade
    }

    pub(super) fn progress(&mut self, d: &mut Desktop, home: bool) -> f32 {
        let style = d.skin.style;
        self.geometry = None;
        let cancelled = self.picker.progress(d, home && self.open);
        if !home || (!cancelled && d.ui.input.pressed(Key::Escape)) {
            self.open = false;
            self.drag = None;
        }
        let target = if self.open { 1. } else { 0. };
        let level = d.ui.anim(
            id("phone-style-sheet"),
            target,
            if home { style.customize_duration } else { 0. },
            Ease::Out,
        );
        if level <= 0.001 {
            return 0.;
        }
        let screen = d.ui.screen();
        let margin = (screen.w * 0.027).clamp(9., 18.);
        let width = (screen.w - 2. * margin).min(540.);
        let spectrum = d.ui.anim(
            id("style-spectrum-height"),
            if d.settings.look.icon_style == 1 {
                1.
            } else {
                0.
            },
            if d.ui.look.animations {
                style.customize_duration
            } else {
                0.
            },
            Ease::Soft,
        );
        let content: f32 = d
            .skin
            .customize
            .iter()
            .map(|&i| height(i, width, spectrum))
            .sum();
        let h = (content + 98.).min(screen.h - TOP - margin - 114.).max(80.);
        let dy = self
            .drag
            .map_or(0., |(start, _)| (d.ui.mouse.y - start).max(0.));
        let offset = d.ui.anim(id("style-release"), 0., 0.24, Ease::Out);
        let slide = dy.max(offset);
        let travel = (1. - level * self.home_opacity()) * (h + margin) + slide;
        let rect = Rect::new(
            screen.center().x - width / 2.,
            screen.bottom() - h - margin + travel,
            width,
            h,
        );
        self.geometry = Some(Geometry {
            rect,
            margin,
            dy,
            content,
            spectrum,
        });
        level
    }

    pub(super) fn draw(&mut self, d: &mut Desktop, level: f32) {
        let Some(Geometry {
            rect,
            margin,
            dy,
            content,
            spectrum,
        }) = self.geometry
        else {
            return;
        };
        let width = rect.w;
        let h = rect.h;
        let screen = d.ui.screen();
        let t = d.ui.theme;
        let style = d.skin.style;
        let language = d.settings.language;
        let header = Rect::new(rect.x, rect.y, rect.w, 74.);
        d.ui.layer(42_000, screen);
        let done = Rect::new(rect.right() - 60., rect.y + 19., 44., 44.);
        let sampling = self.picker.fade > 0.001;
        if sampling {
            self.picker.draw(d);
            if self.picker.fade >= 0.999 {
                return;
            }
        }
        let sample = Rect::new(rect.x + 16., done.y, 44., 44.);
        let available = sampler::Picker::available(d);
        let labels = d.skin.customize.contains(&8);
        let names = if available { sample.translate(Vec2::new(44., 0.)) } else { sample };
        if !sampling && d.ui.left_pressed() && self.open && level > 0.92 {
            if !rect.contains(d.ui.mouse) {
                self.open = false;
                d.ui.anims.mark_active();
                return;
            } else if header.contains(d.ui.mouse) && !done.contains(d.ui.mouse)
                && !(available && sample.contains(d.ui.mouse))
                && !(labels && names.contains(d.ui.mouse)) {
                self.drag = Some((d.ui.mouse.y, d.ui.now as f32));
            }
        }
        if let Some((_, start)) = self.drag
            && (d.ui.left_released() || d.ui.input.mouse.is_none())
        {
            self.drag = None;
            if dy > h * 0.23 || dy > 34. && d.ui.now as f32 - start < 0.27 {
                self.open = false;
                let k = (level - dy / (h + margin)).max(0.);
                d.ui.anims.start(
                    id("phone-style-sheet"),
                    k,
                    0.,
                    style.customize_duration * k,
                    Ease::Out,
                    d.ui.now,
                );
            } else {
                d.ui.anims
                    .start(id("style-release"), dy, 0., 0.24, Ease::Out, d.ui.now);
            }
        }
        let interactive = !sampling && self.open && level > 0.93 && self.drag.is_none();
        let held = (!interactive).then(|| d.ui.hold_input());
        d.ui.p.push_opacity((level * 2.6).min(1.));
        d.ui.lens(
            rect,
            style.customize_radius,
            t.surface_raised.with_alpha(style.customize_opacity),
        );
        let grip = Rect::new(header.center().x - 19., header.y + 10., 38., 4.);
        d.ui.p.rect(grip, 2., Paint::Solid(t.ink.fade(0.37)));
        let liquid = d.ui.controls.liquid;
        let title = if liquid || available || labels {
            let inset = if available && labels { 106. } else { 62. };
            let right = if header.w >= 372. { inset } else { 62. };
            Rect::new(header.x + inset, header.y + 19.,
                (header.w - inset - right).max(0.), 44.)
        } else {
            Rect::new(
                header.x + 20.,
                header.y + 19.,
                (header.w - 86.).max(0.),
                44.,
            )
        };
        let font = if liquid {
            text::TITLE_MD
        } else {
            text::TITLE_LG
        };
        let label =
            d.ui.p
                .ellipsize(&font, language.text("Оформление", "Customize"), title.w);
        d.ui.p
            .text_in(title, &font, &label, t.ink, if liquid { 0.5 } else { 0. });
        if available {
            self.picker.button(d, sample);
        }
        if labels {
            label_button(&mut d.ui, &mut d.settings.look, names);
        }
        let key = id("style-done");
        let accept = if liquid {
            let hit = d.ui.interact(key, done);
            let pushed = d.ui.hover_t(key, hit.down);
            let cap = done.inset(4. + pushed * 2.);
            d.ui.p.rect_ex(
                cap,
                crate::geom::Radii::all(cap.h * 0.5),
                Paint::linear(160., t.ink.fade(0.17 + pushed * 0.09), t.ink.fade(0.085)),
                0.9,
                t.ink.fade(0.17),
            );
            d.ui.icon_w(Icon::ICheck, cap.inset(7.), t.ink, 1.34);
            hit.clicked
        } else {
            d.ui.icon_button(key, done, Icon::ICheck, false).clicked
        };
        if accept {
            self.open = false;
            d.ui.anims.mark_active();
        }
        let body = Rect::new(
            rect.x + 14.,
            header.bottom(),
            width - 28.,
            (rect.h - 98.).max(1.),
        );
        let scroll =
            d.ui.scroll(id("style-scroll"), body, content, &mut self.scroll);
        d.ui.push_clip(body, 0.);
        let mut y = body.y - scroll;
        for row in 0..d.skin.customize.len() {
            let what = d.skin.customize[row];
            let item = Rect::new(body.x, y, body.w, height(what, width, spectrum));
            y += item.h;
            if !item.intersect(&body).is_empty() && self.row(d, what, item) {
                self.open = false;
                d.open(
                    AppKind::Settings,
                    Some(if what == 1 { "desktop" } else { "appearance" }),
                );
            }
        }
        d.ui.pop_clip();
        d.ui.p.pop_opacity();
        if let Some(held) = held {
            d.ui.resume_input(held);
        }
    }

    fn row(&self, d: &mut Desktop, what: usize, r: Rect) -> bool {
        use crate::tokens::AccentChoice;
        let lang = d.settings.language;
        let ui = &mut d.ui;
        let look = &mut d.settings.look;
        let theme = ui.theme;
        match what {
            0 => modes(ui, look, lang, r),
            1 => {
                let mut index = match look.icon_style {
                    3 => 1,
                    4 => 2,
                    1 | 5 => look.icon_tone as usize,
                    _ => 0,
                };
                let tone = [
                    lang.text("Авто", "Auto"),
                    lang.text("Светлые", "Light"),
                    lang.text("Тёмные", "Dark"),
                ];
                if look.icon_style != 2
                    && ui.segmented(id("phone-tone"), r.inset_xy(4., 7.), &tone, &mut index)
                {
                    look.icon_tone = index as u8;
                    if !matches!(look.icon_style, 1 | 5) {
                        look.icon_style = [0, 3, 4][index];
                    }
                } else if look.icon_style == 2 {
                    let key = id("phone-icon-library");
                    let hit = ui.interact(key, r);
                    let button = r.inset_xy(3., 5.);
                    let pressure = ui.hover_t(key, hit.down);
                    ui.p.rect(
                        button,
                        button.h * 0.5,
                        Paint::Solid(theme.ink.fade(0.11 + 0.07 * pressure)),
                    );
                    ui.p.text_in(
                        button.inset_xy(26., 0.),
                        &text::LABEL_MD,
                        lang.text("Назначить свои значки", "Choose custom icons"),
                        theme.ink,
                        0.5,
                    );
                    ui.icon(
                        Icon::IChevR,
                        Rect::new(button.right() - 31., button.center().y - 9., 18., 18.),
                        theme.ink,
                    );
                    return hit.clicked;
                }
            }
            2 => {
                let w = r.w / AccentChoice::ALL.len() as f32;
                let colors = tokens::Theme::for_mode(d.settings.mode);
                for (i, accent) in AccentChoice::ALL.into_iter().enumerate() {
                    let cell = Rect::new(r.x + i as f32 * w, r.y, w, r.h);
                    let key = id2(id("mobile-accent"), i as u64);
                    let hit = ui.interact(key, cell);
                    if hit.clicked {
                        d.settings.accent = accent;
                    }
                    let selected = d.settings.accent == accent;
                    let k = ui.anim(
                        id2(key, 1),
                        if selected { 1. } else { 0. },
                        motion::FAST,
                        Ease::Soft,
                    );
                    let side = (w - 10.).clamp(20., 32.) - ui.hover_t(key, hit.down) * 3.;
                    let dot = cell.center_box(side, side);
                    ui.p.rect(dot, side * 0.5, Paint::Solid(accent.swatch(&colors)));
                    if k > 0.001 {
                        ui.p.stroke_rect(
                            dot.inset(-2. - k * 2.),
                            side * 0.5 + 4.,
                            2.,
                            theme.ink.fade(k * 0.95),
                        );
                    }
                }
            }
            3 | 4 => {
                let scale = what == 3;
                let name = if scale {
                    lang.text("Размер", "Size")
                } else {
                    lang.text("Стекло", "Glass")
                };
                let current = if scale { look.icon_size } else { look.glass };
                let (x, width) = if scale { (75., 40.) } else { (0., 100.) };
                let mut v = (f32::from(current) - x) / width;
                let (title, tail) =
                    r.inset_xy(7., 0.)
                        .split_left(if r.w < 320. { 68. } else { 92. });
                let (track, pct) = tail.split_right(55.);
                ui.p.text_in(title, &text::LABEL_MD, name, theme.ink, 0.);
                if ui.slider(
                    id2(id("style-slider"), what as u64),
                    track.center_box(track.w, 26.),
                    &mut v,
                ) {
                    let next = (x + width * v + 0.5) as u8;
                    if scale {
                        look.icon_size = next.clamp(75, 115)
                    } else {
                        look.glass = next.min(100);
                    }
                }
                ui.p.text_in(pct, &text::LABEL_MD, &format!("{current}%"), theme.ink, 1.);
            }
            5 => {
                let button = r.inset_xy(2., 3.);
                let hit = ui.interact(id("style-wallpaper"), button);
                let press = ui.hover_t(id("style-wallpaper"), hit.down);
                ui.p.rect(
                    button,
                    button.h * 0.5,
                    Paint::Solid(theme.ink.fade(0.09 + 0.10 * press)),
                );
                ui.p.text_in(
                    button,
                    &text::LABEL_MD,
                    lang.text("Выбрать обои", "Choose Wallpaper"),
                    theme.ink,
                    0.5,
                );
                return hit.clicked;
            }
            6 if r.h > 37. => {
                let dim = ((r.h - 37.) / 57.).min(1.);
                let held = (dim < 0.93).then(|| ui.hold_input());
                ui.push_clip(r, 0.);
                ui.p.push_opacity(dim);
                ui.spectrum(
                    id("style-spectrum"),
                    r.center_box(r.w - 14., 94.),
                    &mut d.settings.accent,
                );
                ui.p.pop_opacity();
                ui.pop_clip();
                if let Some(held) = held {
                    ui.resume_input(held);
                }
            }
            _ => {}
        }
        false
    }
}

fn label_button(ui: &mut Ui, look: &mut crate::ui::Look, rect: Rect) {
    let key = id("phone-label-button");
    let hit = ui.interact(key, rect);
    let pressure = ui.hover_t(key, hit.down);
    if hit.clicked {
        look.hide_phone_labels = !look.hide_phone_labels;
        ui.anims.mark_active();
    }
    let on = ui.anim(id("phone-label-caption"), if look.hide_phone_labels { 0. } else { 1. },
                     0.20, Ease::Soft);
    let face = rect.inset(4. + pressure * 2.);
    let ink = ui.theme.ink;
    ui.p.rect_ex(
        face, crate::geom::Radii::all(face.h * 0.5),
        Paint::linear(162., ink.fade(0.14 + pressure * 0.12), ink.fade(0.065)),
        0.9, ink.fade(0.14),
    );
    ui.p.text_in(face.translate(Vec2::new(0., -on * 2.)), &text::LABEL_MD, "Aa", ink, 0.5);
    if on > 0.01 {
        let line = face.center_box(16. * on, 1.8).translate(Vec2::new(0., 8.));
        ui.p.rect(line, 0.9, Paint::Solid(ink.fade(on)));
    }
}

fn height(slot: usize, width: f32, spectrum: f32) -> f32 {
    match slot {
        0 => (width * 0.22).clamp(82., 106.),
        1 => 56.,
        2 => 58.,
        6 => 94. * spectrum,
        7 | 8 => 0., // The eyedropper and label switch live in the header.
        _ => 52.,
    }
}

fn modes(ui: &mut Ui, look: &mut crate::ui::Look, l: orbita_abi::appearance::Language, area: Rect) {
    let t = ui.theme;
    let current = match look.icon_style {
        3 | 4 => 0,
        k => k,
    };
    let options = [
        (0, l.text("Обычные", "Default")),
        (5, l.text("Стекло", "Clear")),
        (1, l.text("Цвет", "Tinted")),
        (2, l.text("Свои", "Custom")),
    ];
    let mut current_index = options
        .iter()
        .position(|&(mode, _)| mode == current)
        .unwrap_or(0);
    let before = current_index;
    let Some(movement) = ui.selection_motion(
        id("style-selection"), area, area, options.len(), &mut current_index,
    ) else { return; };
    let current = options[current_index].0;
    if before != current_index {
        look.icon_style = if current == 0 {
            [0, 3, 4][look.icon_tone.min(2) as usize]
        } else {
            current
        };
    }
    for (index, (mode, label)) in options.into_iter().enumerate() {
        let key = id2(id("style-mode"), mode as u64);
        let w = area.w / 4.;
        let r = Rect::new(area.x + index as f32 * w, area.y, w, area.h);
        let k = ui.anim(
            id2(key, 1),
            if mode == current { 1. } else { 0. },
            motion::BASE,
            Ease::Out,
        );
        let focus = (1. - (movement.target - index as f32).abs()).clamp(0., 1.);
        let press = focus * movement.pressure;
        let side = (r.h - 40.).min(w - 13.).min(56.) * (0.94 + 0.06 * k - 0.08 * press);
        let tile = r.center_box(side, side).translate(Vec2::new(0., -12.));
        let radius = side * 0.25;
        if !crate::apps::icon_pack::sample(ui, mode, tile) {
            let fill = if mode == 2 {
                [Color::rgb_hex(0xFA9F63), Color::rgb_hex(0xDE3255)]
            } else {
                [t.accent, t.accent.mix(Color::BLACK, 0.22)]
            };
            ui.p.lens(tile, radius, fill, ui.app_icons.depth);
            ui.icon_w(
                if mode == 2 {
                    Icon::IPalette
                } else {
                    Icon::IGlobe
                },
                tile.inset(side * 0.2),
                Color::WHITE,
                1.05,
            );
        }
        if k > 0.001 && !ui.controls.liquid {
            ui.p.stroke_rect(tile.inset(-3.5), radius + 3.5, 2.1, t.ink.fade(k));
        }
        let text_box = Rect::new(r.x, r.bottom() - 24., w, 22.);
        let font = if w < 74. {
            text::LABEL_SM
        } else {
            text::LABEL_MD
        };
        let text = ui.p.ellipsize(&font, label, w - 2.);
        let ink = if ui.controls.liquid {
            t.ink.fade(0.83 + k * 0.17)
        } else {
            t.ink
        };
        ui.p.text_in(text_box, &font, &text, ink, 0.5);
    }
    if ui.controls.liquid {
        let w = area.w / options.len() as f32;
        let n = (area.h - 40.).min(w - 13.).min(56.) + 8.;
        let x = movement.position.clamp(0., 3.);
        // The ring stretches in flight then settles around the chosen sample.
        let between = (x - crate::math::round(x)).abs() * 2.;
        let stretch = (x - movement.target).abs().min(1.) * 9.
            + between * 7. * movement.pressure;
        let ring = area
            .center_box(n + stretch, n)
            .translate(Vec2::new((x - 1.5) * w, -12.));
        ui.p.stroke_rect(ring, n * 0.28, 2., t.ink.fade(0.91));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_row_commits_once_on_release_preserves_tone_and_cancels_outside() {
        for animated in [true, false] {
            let mut ui = Ui::new();
            ui.controls.liquid = true;
            ui.touch = true;
            ui.look.animations = animated;
            let mut look = ui.look.clone();
            look.icon_style = 4;
            look.icon_tone = 2;
            for (n, (x, y, down, expected)) in [
                (60., 80., false, 4), (60., 80., true, 4),
                (170., 80., true, 4), (265., 80., true, 4),
                (265., 80., false, 1), (265., 80., true, 1),
                (350., 80., true, 1), (350., 186., false, 1),
                (155., 80., true, 1), (155., 80., false, 5),
                (154., 80., true, 5), (61., 80., false, 4),
            ].into_iter().enumerate() {
                ui.begin(&FrameInput {
                    width: 420, height: 640, scale: 1.,
                    mouse: Some(Vec2::new(x, y)),
                    buttons: crate::MouseButtons(down as u8),
                    time: n as f64 / 60., ..Default::default()
                });
                ui.layer(1, ui.screen());
                modes(&mut ui, &mut look, orbita_abi::appearance::Language::English,
                    Rect::new(10., 24., 400., 100.));
                assert_eq!(look.icon_style, expected, "frame {n}");
                assert_eq!(look.icon_tone, 2);
                ui.end();
            }
        }
    }

    #[test]
    fn live_preview_has_room_for_icons_even_on_compact_phones() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.ui.look.animations = false;
        for (w, h, head, row) in [
            (320, 640, 145., 68.),
            (360, 800, 181., 88.),
            (480, 1040, 262., 116.),
        ] {
            for mode in [0, 1] {
                let mut sheet = Sheet {
                    open: true,
                    ..Sheet::default()
                };
                d.settings.look.icon_style = mode;
                d.ui.begin(&FrameInput {
                    width: w,
                    height: h,
                    scale: 1.,
                    time: 1.,
                    ..Default::default()
                });
                let level = sheet.progress(&mut d, true);
                assert_eq!(level, 1.);
                let preview = sheet.preview(TOP, head, row);
                let first = TOP + head + row - preview.lift;
                assert!(preview.opacity(first, row) > 0.98, "{w} x {h}, mode {mode}");
                assert!(preview.opacity(h as f32, row) < 0.01);
                if w == 480 {
                    assert_eq!(preview.lift, 0.)
                }
                if w <= 360 && mode == 1 {
                    assert_eq!(preview.hide_widgets, 1.)
                }
                sheet.progress(&mut d, false);
                let preview = sheet.preview(TOP, head, row);
                assert_eq!(preview.lift, 0.);
                assert_eq!(preview.opacity(h as f32, row), 1.);
                d.ui.end();
            }
        }
    }
}
