//! Stationary glass and orbit artwork. No per-frame blur or tessellation.
use super::*;

fn phase(page: Page) -> usize {
    match page {
        Page::Locale | Page::Zone => 0,
        Page::Network => 1,
        Page::Disk => 2,
        Page::Partitions => 3,
        Page::Owner => 4,
        Page::Review | Page::Confirm => 5,
        Page::Working | Page::Complete => 6,
        Page::Failure | Page::Home | Page::Booting => 7,
    }
}
impl Canvas<'_> {
    pub(super) fn paint_shell(&mut self, screen: Rect) {
        let panel = self.panel;
        let rail = Rect::new(panel.x + 9., panel.y + 9., RAIL_WIDTH - 9., panel.h - 18.);
        let home = matches!(
            self.w.page,
            Page::Home | Page::Complete | Page::Failure | Page::Booting
        );
        let dark = self.c.dark;
        let key = 0x1041 + u32::from(dark) + 2 * u32::from(self.w.contrast);
        self.p.begin_cached(key);
        let (top, bottom) = if dark {
            (0x0b142e, 0x232760)
        } else {
            (0xc0d7ff, 0xeaeefc)
        };
        self.p.rect(
            screen,
            0.,
            Paint::linear(128., Color::rgb_hex(top), Color::rgb_hex(bottom)),
        );
        for (x, y, rx, ry, color, alpha) in [
            (0.94, 0.02, 0.67, 0.79, 0x765fe9, 0.74),
            (0.23, 1.09, 0.77, 0.75, 0x0ecce1, 0.76),
            (-0.08, 0.14, 0.6, 0.9, 0x1672eb, 0.8),
            (0.87, 0.96, 0.35, 0.51, 0xffcfbb, 0.65),
        ] {
            self.p.rect(
                screen,
                0.,
                Paint::blob(
                    x,
                    y,
                    rx,
                    ry,
                    Color::rgb_hex(color).with_alpha(if dark { alpha * 0.36 } else { alpha }),
                    1.,
                ),
            );
        }
        // Wide intersecting arcs continue outside the display, giving a
        // recognisable foreground to the otherwise translucent surface.
        for (rx, ry, sz, tone) in [(0.01, 1.61, 1.22, 0.15), (0.99, -0.52, 0.92, 0.09)] {
            let r = sz * screen.h;
            let circle = Rect::new(rx * screen.w - r, ry * screen.h - r, 2. * r, 2. * r);
            self.p.rect(
                circle,
                r,
                Paint::linear(132., WHITE.with_alpha(tone), WHITE.with_alpha(0.)),
            );
            self.p.stroke_rect(circle, r, 1.1, WHITE.with_alpha(tone));
        }
        let shadow = Shadow::new(
            0.,
            17.,
            55.,
            -8.,
            Color::rgb_hex(0x081b45).with_alpha(if dark { 0.55 } else { 0.26 }),
        );
        self.p.glass(
            panel,
            CORNER,
            &GlassStyle {
                fill: self
                    .c
                    .paper
                    .with_alpha(if self.w.contrast { 1. } else { 0.88 }),
                blur: 18.,
                saturate: 1.14,
                noise: 0.,
                border: WHITE.with_alpha(if dark { 0.18 } else { 0.74 }),
                highlight: WHITE.with_alpha(0.16),
            },
            &[shadow],
        );
        self.p.push_clip(rail, CORNER - 7.);
        self.p
            .rect(rail, 0., Paint::linear(157., SKY, Color::rgb_hex(0x061c54)));
        self.p.rect(
            rail,
            0.,
            Paint::blob(0.05, 0.43, 1.05, 0.65, WAVE.with_alpha(0.87), 1.),
        );
        self.p.rect(
            rail,
            0.,
            Paint::blob(0.96, 1.05, 0.83, 0.48, GLOW.with_alpha(0.80), 1.),
        );
        self.orbit(rail);
        self.p.pop_clip();
        self.p.end_cached();
        // The expensive screen, glass and illustration stay cached on
        // navigation. Cover just the rail before drawing the step list.
        if !home {
            self.p.push_clip(rail, CORNER - 7.);
            self.p
                .rect(rail, 0., Paint::linear(150., SKY, Color::rgb_hex(0x082957)));
            self.p.rect(
                rail,
                0.,
                Paint::blob(0.0, 0.48, 1.05, 0.83, WAVE.with_alpha(0.46), 1.),
            );
            self.p.rect(
                rail,
                0.,
                Paint::blob(1.0, 1.0, 0.82, 0.5, GLOW.with_alpha(0.27), 1.),
            );
            self.p.pop_clip();
        }
        let top = Rect::new(rail.x + 23., rail.y + 22., rail.w - 46., 40.);
        self.icon(Rect::new(top.x, top.y, 35., 40.), Icon::Logo, WHITE, 34.);
        self.label(
            Rect::new(top.x + 44., top.y, top.w - 44., 40.),
            "Orbita OS",
            font(22., Face::Sans600),
            WHITE,
        );
        if !home {
            self.steps(rail)
        }
        if self.w.input.inspecting {
            self.centered(
                Rect::new(rail.x, rail.bottom() - 64., rail.w, 40.),
                self.tr("Проверка ввода", "Input test"),
                BODY,
                WHITE,
            );
        } else {
            if self.w.input.keyboard {
                self.centered(
                    Rect::new(rail.x, rail.bottom() - 85., rail.w, 24.),
                    self.tr(
                        "Указатель    ↑ ↓ ← →   Enter    Esc",
                        "Mouse keys    ↑ ↓ ← →   Enter    Esc",
                    ),
                    CAP,
                    WHITE,
                );
            }
            self.accessibility(rail);
        }
    }

    fn orbit(&mut self, rail: Rect) {
        let c = Vec2::new(rail.center().x, rail.center().y - 4.);
        let orb = rail.center_box(161., 161.).translate(Vec2::new(0., -4.));
        self.p.rect(
            rail,
            0.,
            Paint::blob(0.5, 0.52, 0.83, 0.41, GLOW.with_alpha(0.48), 1.),
        );
        for (radius, alpha) in [(192., 0.14), (163., 0.18), (121., 0.27)] {
            self.p.stroke_rect(
                orb.center_box(2. * radius, 2. * radius),
                radius,
                1.,
                WHITE.with_alpha(alpha),
            );
        }
        self.ring(c, false);
        self.p.rect(
            orb,
            81.,
            Paint::Radial {
                cx: 0.23,
                cy: 0.12,
                rx: 0.89,
                ry: 0.94,
                c0: Color::rgb_hex(0xecffff),
                c1: Color::rgb_hex(0x74c4ff),
                c2: Color::rgb_hex(0x253ec1),
                mid: 0.53,
                end: 1.,
            },
        );
        self.p.rect(
            orb,
            81.,
            Paint::blob(
                0.83,
                0.97,
                0.74,
                0.47,
                Color::rgb_hex(0xa994ff).with_alpha(0.94),
                1.,
            ),
        );
        self.p.stroke_rect(orb, 81., 1.45, WHITE.with_alpha(0.44));
        self.ring(c, true);
        for (x, y, r) in [
            (0.235, 0.28, 3.),
            (0.83, 0.67, 4.),
            (0.89, 0.32, 1.7),
            (0.14, 0.74, 1.6),
        ] {
            let disk = Rect::new(
                rail.x + x * rail.w - r,
                rail.y + y * rail.h - r,
                2. * r,
                2. * r,
            );
            self.fill(disk, r, WHITE.with_alpha(0.96));
        }
    }
    fn ring(&mut self, c: Vec2, front: bool) {
        let mut path = [Vec2::ZERO; 49];
        for (i, p) in path.iter_mut().enumerate() {
            let angle = (i as f32 / 48. + if front { 0. } else { 1. }) * core::f32::consts::PI;
            let x = 136. * libm::cosf(angle);
            let y = 38. * libm::sinf(angle);
            *p = Vec2::new(c.x + x * 0.895 + y * 0.446, c.y - x * 0.446 + y * 0.895)
        }
        let bounds = Rect::new(c.x - 136., c.y - 78., 272., 156.);
        self.p.polyline(
            &path,
            false,
            8.0,
            1.,
            Paint::Solid(WHITE.with_alpha(if front { 0.21 } else { 0.11 })),
            bounds,
        );
        self.p.polyline(
            &path,
            false,
            2.8,
            1.,
            Paint::Solid(WHITE.with_alpha(if front { 0.94 } else { 0.56 })),
            bounds,
        );
    }
    fn steps(&mut self, rail: Rect) {
        let current = phase(self.w.page);
        let labels = [
            self.tr("Язык и регион", "Language & region"),
            self.tr("Сеть", "Network"),
            self.tr("Диск", "Disk"),
            self.tr("Разделы", "Partitions"),
            self.tr("Владелец", "Owner"),
            self.tr("Проверка", "Review"),
            self.tr("Установка", "Install"),
        ];
        let icons = [
            Icon::IGlobe,
            Icon::ILink,
            Icon::IDrive,
            Icon::IGrid,
            Icon::IUser,
            Icon::IList,
            Icon::IDownload,
        ];
        for (i, (s, icon)) in labels.iter().zip(icons).enumerate() {
            let r = Rect::new(
                rail.x + 15.,
                rail.y + 91. + 48. * i as f32,
                rail.w - 30.,
                43.,
            );
            let ink = WHITE.with_alpha(if i == current || self.w.contrast {
                1.
            } else {
                0.78
            });
            if i == current {
                self.fill(r, 14., WHITE.with_alpha(0.19));
                self.p.stroke_rect(r, 14., 1., WHITE.with_alpha(0.19));
            }
            let tile = Rect::new(r.x + 13., r.y, 24., r.h);
            self.icon(
                tile,
                if i < current { Icon::ICheck } else { icon },
                ink,
                20.,
            );
            self.label(
                Rect::new(r.x + 49., r.y, r.w - 56., r.h),
                s,
                if i == current { text::TITLE_SM } else { BODY },
                ink,
            );
        }
    }
    fn accessibility(&mut self, rail: Rect) {
        let x = rail.x + 19.;
        let y = rail.bottom() - 59.;
        let language = if self.w.prefs.language == Language::English {
            "EN"
        } else {
            "RU"
        };
        let gap = (rail.w - 38. - 100. - 84.) * 0.5;
        for (item, icon, at, width, on) in [
            (Item::Language, Icon::IGlobe, x, 100., false),
            (
                Item::Contrast,
                Icon::IContrast,
                x + 100. + gap,
                42.,
                self.w.contrast,
            ),
            (
                Item::Motion,
                Icon::IMotion,
                x + 142. + 2. * gap,
                42.,
                self.w.prefs.reduce_motion,
            ),
        ] {
            let r = Rect::new(at, y, width, 40.);
            self.target(item, r);
            let hot = self.active(item);
            self.fill(
                r,
                20.,
                WHITE.with_alpha(if on {
                    0.94
                } else if hot {
                    0.26
                } else {
                    0.12
                }),
            );
            self.p
                .stroke_rect(r, 20., 1., WHITE.with_alpha(if hot { 0.94 } else { 0.18 }));
            let ink = if on { SKY } else { WHITE };
            if item == Item::Language {
                self.icon(Rect::new(r.x + 10., y, 22., 40.), icon, ink, 19.);
                self.centered(
                    Rect::new(r.x + 33., y, 36., 40.),
                    language,
                    text::TITLE_SM,
                    ink,
                );
                self.icon(Rect::new(r.x + 70., y, 20., 40.), Icon::IChevD, ink, 15.);
            } else {
                self.icon(r, icon, ink, 20.);
            }
        }
    }
}
