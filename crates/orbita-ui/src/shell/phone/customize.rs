//! A bottom sheet keeps the actual grid visible as a live preview.
use super::*;

#[derive(Default)]
pub(super) struct Sheet {
    pub(super) open: bool,
    drag: Option<(f32, f32)>,
    scroll: f32,
}

impl Sheet {
    pub(super) fn progress(&mut self, ui: &mut Ui, style: skin::Style, home: bool) -> f32 {
        if !home || ui.input.pressed(Key::Escape) {
            self.open = false;
            self.drag = None;
        }
        let target = if self.open { 1. } else { 0. };
        ui.anim(
            id("phone-style-sheet"),
            target,
            if home { style.customize_duration } else { 0. },
            Ease::Out,
        )
    }

    pub(super) fn draw(&mut self, d: &mut Desktop, level: f32) {
        if level <= 0.001 {
            return;
        }
        let style = d.skin.style;
        let t = d.ui.theme;
        let screen = d.ui.screen();
        let language = d.settings.language;
        let margin = (screen.w * 0.027).clamp(9., 18.);
        let width = (screen.w - 2. * margin).min(540.);
        let spectrum = d.ui.anim(
            id("style-spectrum-height"),
            if d.settings.look.icon_style == 1 { 1. } else { 0. },
            if d.ui.look.animations { style.customize_duration } else { 0. },
            Ease::Soft,
        );
        let content: f32 = d.skin.customize.iter().map(|&i| height(i, width, spectrum)).sum();
        let h = (content + 98.).min(screen.h - TOP - margin * 2.).max(80.);
        let dy = self
            .drag
            .map_or(0., |(start, _)| (d.ui.mouse.y - start).max(0.));
        let offset = d.ui.anim(id("style-release"), 0., 0.24, Ease::Out);
        let slide = dy.max(offset);
        let travel = (1. - level) * (h + margin) + slide;
        let rect = Rect::new(
            screen.center().x - width / 2.,
            screen.bottom() - h - margin + travel,
            width,
            h,
        );
        let header = Rect::new(rect.x, rect.y, rect.w, 74.);
        d.ui.layer(42_000, screen);
        let done = Rect::new(rect.right() - 60., rect.y + 19., 44., 44.);
        if d.ui.left_pressed() && self.open && level > 0.92 {
            if !rect.contains(d.ui.mouse) {
                self.open = false;
                d.ui.anims.mark_active();
                return;
            } else if header.contains(d.ui.mouse) && !done.contains(d.ui.mouse) {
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
        let interactive = self.open && level > 0.93 && self.drag.is_none();
        let held = (!interactive).then(|| d.ui.hold_input());
        d.ui.p.push_opacity((level * 2.6).min(1.));
        d.ui.lens(
            rect,
            style.customize_radius,
            t.surface_raised.with_alpha(style.customize_opacity),
        );
        let grip = Rect::new(header.center().x - 19., header.y + 10., 38., 4.);
        d.ui.p.rect(grip, 2., Paint::Solid(t.ink.fade(0.37)));
        let title = Rect::new(header.x + 20., header.y + 19., header.w - 86., 44.);
        d.ui.p.text_in(
            title,
            &text::TITLE_LG,
            language.text("Оформление", "Customize"),
            t.ink,
            0.,
        );
        if d.ui
            .icon_button(id("style-done"), done, Icon::ICheck, false)
            .clicked
        {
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
                d.open(AppKind::Settings, Some("appearance"));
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
                    ui.p.text_in(
                        r,
                        &text::LABEL_MD,
                        lang.text("Значки из вашей коллекции", "Icons from your collection"),
                        theme.ink,
                        0.5,
                    );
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
                ui.spectrum(id("style-spectrum"), r.center_box(r.w - 14., 94.), &mut d.settings.accent);
                ui.p.pop_opacity();
                ui.pop_clip();
                if let Some(held) = held { ui.resume_input(held); }
            }
            _ => {}
        }
        false
    }
}

fn height(slot: usize, width: f32, spectrum: f32) -> f32 {
    match slot {
        0 => (width * 0.22).clamp(82., 106.),
        1 => 56.,
        2 => 58.,
        6 => 94. * spectrum,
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
    for (index, (mode, label)) in options.into_iter().enumerate() {
        let key = id2(id("style-mode"), mode as u64);
        let w = area.w / 4.;
        let r = Rect::new(area.x + index as f32 * w, area.y, w, area.h);
        let hit = ui.interact(key, r);
        if hit.clicked {
            look.icon_style = if mode == 0 {
                [0, 3, 4][look.icon_tone.min(2) as usize]
            } else {
                mode
            };
        }
        let k = ui.anim(
            id2(key, 1),
            if mode == current { 1. } else { 0. },
            motion::BASE,
            Ease::Out,
        );
        let press = ui.hover_t(key, hit.down);
        let side = (r.h - 40.).min(w - 13.).min(56.) * (0.94 + 0.06 * k - 0.08 * press);
        let tile = r.center_box(side, side).translate(Vec2::new(0., -12.));
        let radius = side * 0.25;
        if !crate::apps::icon_pack::sample(ui,mode,tile) {
            let fill = if mode == 2 {
                [Color::rgb_hex(0xFA9F63), Color::rgb_hex(0xDE3255)]
            } else {
                [t.accent, t.accent.mix(Color::BLACK, 0.22)]
            };
            ui.p.lens(tile, radius, fill, ui.app_icons.depth);
            ui.icon_w(
                if mode==2 { Icon::IPalette } else { Icon::IGlobe },
                tile.inset(side * 0.2),Color::WHITE,1.05,
            );
        }
        if k > 0.001 {
            ui.p.stroke_rect(tile.inset(-3.5), radius + 3.5, 2.1, t.ink.fade(k));
        }
        let text_box = Rect::new(r.x, r.bottom() - 24., w, 22.);
        let font = if w < 74. {
            text::LABEL_SM
        } else {
            text::LABEL_MD
        };
        let text = ui.p.ellipsize(&font, label, w - 2.);
        ui.p.text_in(text_box, &font, &text, t.ink, 0.5);
    }
}
