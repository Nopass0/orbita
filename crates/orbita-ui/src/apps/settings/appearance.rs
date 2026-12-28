//! Personalization. Document order and geometry come from the active settings skin.
use super::{design::Part, *};
use crate::{
    apps::{AppKind, ShellDesign},
    tokens::Theme,
    ui::MotionPace,
};

const GALLERY: [Wallpaper; Wallpaper::ALL.len()] = [
    Wallpaper::TideDay,
    Wallpaper::Tide,
    Wallpaper::LumenDay,
    Wallpaper::Lumen,
    Wallpaper::Dawn,
    Wallpaper::Orbit,
    Wallpaper::Lagoon,
    Wallpaper::GlacierArc,
    Wallpaper::Alpine,
    Wallpaper::Rainforest,
    Wallpaper::CloudCastle,
    Wallpaper::RiceTerraces,
    Wallpaper::PixelCastle,
    Wallpaper::WallA,
    Wallpaper::WallB,
    Wallpaper::Aurora,
    Wallpaper::Mesh,
    Wallpaper::Spot,
    Wallpaper::Linear,
    Wallpaper::Flat,
];

fn name(w: Wallpaper, l: Language) -> &'static str {
    l.text(
        w.title().strip_suffix(" · PNG").unwrap_or(w.title()),
        match w {
            Wallpaper::TideDay => "Tide · Day",
            Wallpaper::Tide => "Tide · Night",
            Wallpaper::LumenDay => "Lumen · Day",
            Wallpaper::Lumen => "Lumen · Night",
            Wallpaper::Dawn => "Dawn",
            Wallpaper::Orbit => "Orbit",
            Wallpaper::Lagoon => "Lagoon",
            Wallpaper::GlacierArc => "Glacier arc",
            Wallpaper::Alpine => "Alpine lake",
            Wallpaper::Rainforest => "Mist forest",
            Wallpaper::RiceTerraces => "Rice terraces",
            Wallpaper::PixelCastle => "Pixel castle",
            Wallpaper::CloudCastle => "Sky fortress",
            Wallpaper::WallA => "Orbita",
            Wallpaper::WallB => "Surf",
            Wallpaper::Flat => "Solid",
            _ => w.title(),
        },
    )
}

struct Gallery {
    columns: usize,
    width: f32,
    height: f32,
    gap: f32,
}

impl Gallery {
    fn new(d: Design, w: f32) -> Self {
        let gap = d.gap;
        let columns = d.columns.min(((w + gap) / (gap + 96.)) as usize).max(1);
        let width = (w + gap) / columns as f32 - gap;
        let height = (width * 0.625).min(136.);
        Self {
            columns,
            width,
            height,
            gap,
        }
    }

    fn row_height(&self) -> f32 {
        52. + GALLERY.len().div_ceil(self.columns) as f32 * (self.height + self.gap) - self.gap
    }
}

const PACES: [MotionPace; 3] = [MotionPace::Calm, MotionPace::Standard, MotionPace::Fast];

fn pace_labels(lang: Language) -> [&'static str; 3] {
    PACES.map(|pace| match pace {
        MotionPace::Calm => lang.text("Спокойно", "Calm"),
        MotionPace::Standard => lang.text("Обычно", "Standard"),
        MotionPace::Fast => lang.text("Быстро", "Fast"),
    })
}

struct Effects {
    sliders: [(f32, Rect); 2],
    grain: Rect,
    animations: Rect,
    toggle: Rect,
    pace: Rect,
}

impl Effects {
    fn new(d: Design, a: Rect, touch: bool) -> Self {
        let (slider_height, offset, width) = if a.w < 428. {
            (102., 59., a.w - 36.)
        } else {
            (68., 26., (a.w * 0.43).min(258.))
        };
        let sliders = [a.y, a.y + slider_height].map(|y| {
            (
                y,
                Rect::new(a.right() - 18. - width, y + offset, width, 20.),
            )
        });
        let grain = Rect::new(a.x, a.y + 2. * slider_height, a.w, 66.);
        let toggle = Rect::new(a.right() - 62., grain.bottom() + 20., 44., 26.);
        let mut animations = Rect::new(a.x + 16., grain.bottom(), a.w - 78. - d.spacing, 66.);
        // Classic segments inset the hit area by three pixels on each side.
        let h = if touch { d.touch.max(44.) + 6. } else { 38. };
        // Keep room for all three labels in both languages.
        let w = d.control.max(240.);
        let pace = if animations.w >= w + d.spacing + 116. {
            animations.w -= w + d.spacing;
            Rect::new(
                animations.right() + d.spacing,
                toggle.center().y - h / 2.,
                w,
                h,
            )
        } else {
            Rect::new(animations.x, animations.bottom(), a.w - 32., h)
        };
        Self {
            sliders,
            grain,
            animations,
            toggle,
            pace,
        }
    }

    fn bottom(&self) -> f32 {
        self.animations.bottom().max(self.pace.bottom()) + 8.
    }
}

impl Part {
    fn height(self, d: Design, w: f32, touch: bool) -> f32 {
        match self {
            Part::Theme => d.preview + 34.,
            Part::Accent => {
                let base = if w < 474. { 102. } else { 72. };
                base + if d.spectrum { 96. } else { 0. }
            }
            Part::Wallpaper => Gallery::new(d, w).row_height(),
            Part::Effects => Effects::new(d, Rect::new(0., 0., w, 0.), touch).bottom(),
            Part::Interface => {
                if w < 428. {
                    200.
                } else {
                    132.
                }
            }
        }
    }
}

pub(super) fn height(d: Design, w: f32, touch: bool) -> f32 {
    48. + d.parts[..d.visible]
        .iter()
        .map(|part| part.height(d, w, touch) + 18.)
        .sum::<f32>()
}

fn check(ui: &mut Ui, r: Rect) {
    let t = ui.theme;
    ui.p.rect_ex(
        r,
        (r.w / 2.).into(),
        Paint::Solid(t.accent),
        1.5,
        Color::WHITE,
    );
    ui.icon_w(Icon::ICheck, r.inset(4.), t.on_accent, 1.4);
}

impl SettingsApp {
    pub(super) fn appearance(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let d = cx.ui.settings_design;
        cx.ui.p.text(
            Vec2::new(a.x, a.y),
            &text::TITLE_LG,
            cx.ui
                .locale
                .section("appearance", Section::Appearance.title(l)),
            t.ink,
        );
        let mut y = a.y + 48.;
        for &part in &d.parts[..d.visible] {
            let row = Rect::new(a.x, y, a.w, part.height(d, a.w, cx.ui.touch));
            y = row.bottom() + 18.;
            if row.intersect(&cx.ui.screen()).is_empty() {
                continue;
            }
            match part {
                Part::Theme => self.themes(cx, row),
                Part::Accent => self.accent(cx, row),
                Part::Wallpaper => self.gallery(cx, row),
                Part::Effects => self.effects(cx, row),
                Part::Interface => self.interface(cx, row),
            }
        }
    }

    fn themes(&mut self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let d = cx.ui.settings_design;
        let w = (a.w - 18.) / 2.;
        for (i, (mode, wp, label)) in [
            (
                ThemeMode::Light,
                cx.settings.wallpaper.variant(ThemeMode::Light),
                lang.text("Светлая", "Light"),
            ),
            (
                ThemeMode::Dark,
                cx.settings.wallpaper.variant(ThemeMode::Dark),
                lang.text("Тёмная", "Dark"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let tile = Rect::new(a.x + (w + 18.) * i as f32, a.y, w, d.preview);
            let text_box = Rect::new(tile.x, tile.bottom() + 6., tile.w, 30.);
            let id = id2(cx.id("theme"), i as u64);
            let hit = cx.ui.interact(id, tile.union(&text_box));
            if hit.clicked {
                cx.settings.mode = mode;
            }
            if hit.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            let selected = cx.settings.mode == mode;
            let hover = cx.ui.hover_t(id, hit.hovered);
            let theme = Theme::for_mode(mode).with_accent(cx.settings.accent);
            let radius = d.radius.min(d.preview * 0.24);
            cx.ui.p.wallpaper_preview(
                tile,
                radius,
                theme.surface_base,
                wp,
                &mut self.wallpaper_previews,
            );
            // A miniature Orbita window, always using the prospective palette.
            let panel = tile.center_box((tile.h * 1.8).min(w * 0.65), tile.h * 0.72);
            let r = radius.min(7.);
            cx.ui.p.shadow(
                panel,
                r,
                crate::gfx::Shadow::new(0., 3., 9., 0., Color::hex(0x10214345)),
            );
            cx.ui.p.rect_ex(
                panel,
                r.into(),
                Paint::Solid(theme.surface_base.percent(0.94)),
                1.,
                theme.glass_border,
            );
            let unit = (panel.h / 82.).clamp(0.6, 1.5);
            for n in 0..3 {
                cx.ui.p.rect(
                    Rect::new(
                        panel.x + 8. + n as f32 * 7. * unit,
                        panel.y + 7.,
                        4. * unit,
                        4. * unit,
                    ),
                    2. * unit,
                    Paint::Solid(if n == 0 {
                        theme.accent
                    } else {
                        theme.ink_faint.fade(0.5)
                    }),
                );
            }
            let tx = panel.x + panel.w * 0.38;
            let top = panel.y + panel.h * 0.28;
            for j in 0..3 {
                let y = top + panel.h * 0.192 * j as f32;
                cx.ui.p.rect(
                    Rect::new(
                        panel.x + panel.w * 0.047,
                        y,
                        panel.w * 0.256,
                        panel.h * 0.113,
                    ),
                    r * 0.46,
                    Paint::Solid(if j == 0 {
                        theme.accent
                    } else {
                        theme.ink.with_alpha(0.11)
                    }),
                );
            }
            cx.ui.p.rect(
                Rect::new(tx, top, panel.w * 0.31, 5. * unit),
                2. * unit,
                Paint::Solid(theme.ink.fade(0.62)),
            );
            for j in 0..2 {
                cx.ui.p.rect(
                    Rect::new(
                        tx,
                        top + unit * (12. + j as f32 * 8.),
                        panel.w * (0.54 - j as f32 * 0.12),
                        4. * unit,
                    ),
                    2. * unit,
                    Paint::Solid(theme.ink.with_alpha(0.2)),
                );
            }
            cx.ui.p.rect(
                Rect::new(
                    panel.right() - panel.w * 0.30,
                    panel.bottom() - panel.h * 0.23,
                    panel.w * 0.24,
                    panel.h * 0.13,
                ),
                r * 0.65,
                Paint::Solid(theme.accent),
            );
            if selected {
                cx.ui
                    .p
                    .stroke_rect(tile.inset(-4.), radius + 4., 2., t.accent_line);
                check(
                    cx.ui,
                    Rect::new(tile.right() - 32., tile.bottom() - 32., 24., 24.),
                );
            } else {
                cx.ui
                    .p
                    .stroke_rect(tile, radius, 1. + hover, t.stroke_default);
            }
            cx.ui.p.text_in(
                text_box,
                &text::TITLE_SM,
                label,
                if selected { t.accent_text } else { t.ink },
                0.5,
            );
        }
    }

    fn accent(&self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let language = cx.settings.language;
        group(cx.ui, a);
        let a = if cx.ui.settings_design.spectrum {
            let (head, body) = a.split_bottom(96.);
            let key = cx.id("accent-spectrum");
            cx.ui.spectrum(key, body.inset_xy(20., 2.), &mut cx.settings.accent);
            head
        } else { a };
        let narrow = a.w < 474.;
        let names = language.text("Акцентный цвет", "Accent color");
        cx.ui.p.text_in(
            Rect::new(
                a.x + 16.,
                a.y + if narrow { 4. } else { 0. },
                160.,
                if narrow { 42. } else { a.h },
            ),
            &text::TITLE_SM,
            names,
            t.ink,
            0.,
        );
        let labels = [
            language.text("Синий", "Blue"),
            language.text("Голубой", "Cyan"),
            language.text("Бирюзовый", "Teal"),
            language.text("Индиго", "Indigo"),
            language.text("Розовый", "Rose"),
            language.text("Янтарный", "Amber"),
            language.text("Фиолетовый", "Violet"),
        ];
        let step = ((a.w - if narrow { 22. } else { 178. }) / 7.).min(46.);
        let size = (step - 11.).min(31.);
        let x = if narrow {
            a.center().x - step * 3.5
        } else {
            a.right() - step * 7. - 12.
        };
        let base = Theme::for_mode(cx.settings.mode);
        for (i, ac) in AccentChoice::ALL.into_iter().enumerate() {
            let c = ac.swatch(&base);
            let hit = Rect::new(
                x + i as f32 * step,
                if narrow {
                    a.bottom() - 58.
                } else {
                    a.center().y - 24.
                },
                step,
                48.,
            );
            let id = id2(cx.id("swatch"), i as u64);
            let resp = cx.ui.interact(id, hit);
            let hover = cx.ui.hover_t(id, resp.hovered);
            if resp.clicked {
                cx.settings.accent = ac;
            }
            if resp.hovered {
                cx.ui.cursor = CursorKind::Hand;
                cx.ui.show_tooltip(labels[i], hit);
            }
            let on = cx.settings.accent == ac;
            let r = hit.center_box(size, size).inset(-hover);
            cx.ui.p.rect(r, r.w * 0.5, Paint::Solid(c));
            if on {
                cx.ui
                    .p
                    .stroke_rect(r.inset(-4.), r.w * 0.5 + 4., 2., t.accent_line);
                cx.ui.icon_w(
                    Icon::ICheck,
                    r.inset(5.),
                    if c.r * 0.3 + c.g * 0.6 + c.b * 0.1 > 0.63 {
                        Color::rgb_hex(0x101931)
                    } else {
                        Color::WHITE
                    },
                    1.32,
                );
            }
        }
    }

    fn gallery(&mut self, cx: &mut AppCx, a: Rect) {
        let d = cx.ui.settings_design;
        let gallery = Gallery::new(d, a.w);
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let title = lang.text("Обои", "Wallpaper");
        let screen = cx.ui.screen();
        let browse = Rect::new(a.right() - 44., a.y, 44., 38.);
        let width = (a.w - 172.).clamp(78., 208.);
        let select = Rect::new(browse.x - 10. - width, a.y, width, 38.);
        cx.ui.p.text_in(
            Rect::new(a.x, a.y, select.x - a.x - 4., 38.),
            &text::TITLE_MD,
            title,
            t.ink,
            0.,
        );
        let mut names = GALLERY.map(|w| name(w, lang)).to_vec();
        if cx.settings.custom_wallpaper {
            names.push(lang.text("Свои обои", "Custom image"));
        }
        let index = if cx.settings.custom_wallpaper {
            GALLERY.len()
        } else {
            GALLERY
                .iter()
                .position(|&w| w == cx.settings.wallpaper)
                .unwrap_or(0)
        };
        if let Some(i) = cx
            .ui
            .select(cx.id("wp-select"), select, &names, index)
            .filter(|i| *i < GALLERY.len())
        {
            cx.settings.wallpaper = GALLERY[i];
            cx.settings.custom_wallpaper = false;
        }
        let resp = cx
            .ui
            .icon_button(cx.id("choose-background"), browse, Icon::IPlus, false);
        if resp.hovered {
            cx.ui
                .show_tooltip(lang.text("Выбрать свои обои", "Choose an image"), browse);
        }
        if resp.clicked {
            cx.requests
                .push(Request::Open(AppKind::Files, Some("/home/user".into())));
            cx.notify(Notice::new(
                lang.text("Свои обои", "Custom image"),
                lang.text(
                    "В меню изображения выберите «Сделать фоном»",
                    "Choose Set as wallpaper in the image menu",
                ),
                Status::Info,
            ));
        }
        for (i, &wp) in GALLERY.iter().enumerate() {
            let r = Rect::new(
                a.x + (i % gallery.columns) as f32 * (gallery.width + gallery.gap),
                a.y + 52. + (i / gallery.columns) as f32 * (gallery.height + gallery.gap),
                gallery.width,
                gallery.height,
            );
            if r.intersect(&screen).is_empty() {
                continue;
            }
            let id = id2(cx.id("wp"), wp.index() as u64);
            let resp = cx.ui.interact(id, r);
            let on = !cx.settings.custom_wallpaper && cx.settings.wallpaper == wp;
            let h = cx.ui.hover_t(id, resp.hovered);
            let rad = d.radius.min(12.);
            if wp.preview_png().is_some() {
                cx.ui
                    .p
                    .wallpaper_preview(r, rad, t.accent, wp, &mut self.wallpaper_previews);
            } else {
                cx.ui.push_clip(r, rad);
                let k = r.w / screen.w;
                cx.ui.p.push_transform(Vec2::ZERO, k, Vec2::new(r.x, r.y));
                wallpaper::draw(
                    &mut cx.ui.p,
                    &t,
                    wp,
                    Rect::new(0., 0., screen.w, r.h / k),
                    false,
                );
                cx.ui.p.pop_transform();
                cx.ui.pop_clip();
            }
            if on {
                cx.ui
                    .p
                    .stroke_rect(r.inset(-3.), rad + 3., 2., t.accent_line);
                check(
                    cx.ui,
                    Rect::new(r.right() - 26., r.bottom() - 26., 20., 20.),
                );
            } else {
                cx.ui.p.stroke_rect(r, rad, 1. + h, t.stroke_default);
            }
            if resp.clicked {
                cx.settings.custom_wallpaper = false;
                cx.settings.wallpaper = wp;
            }
            if resp.hovered {
                cx.ui.cursor = CursorKind::Hand;
                cx.ui.show_tooltip(name(wp, lang), r);
            }
        }
    }

    fn effects(&self, cx: &mut AppCx, a: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        group(cx.ui, a);
        let layout = Effects::new(cx.ui.settings_design, a, cx.ui.touch);
        for ((y, slider), (key, label, mut value, scale)) in layout.sliders.into_iter().zip([
            (
                "blur",
                lang.text("Размытие стекла", "Glass blur"),
                cx.settings.look.blur / 1.5,
                150.,
            ),
            (
                "glass",
                lang.text("Жидкое стекло", "Liquid glass"),
                cx.settings.look.glass as f32 / 100.,
                100.,
            ),
        ]) {
            if y > a.y {
                divider(cx.ui, a, y);
            }
            let changed = cx.ui.slider(cx.id(key), slider, &mut value);
            let percent = (value * scale + 0.5) as u8;
            if changed {
                if key == "glass" {
                    cx.settings.look.glass = percent;
                } else {
                    cx.settings.look.blur = value * 1.5;
                }
            }
            row_label(cx.ui, a, y + 4., label, Some(&format!("{percent}%")));
        }
        let grain = layout.grain;
        divider(cx.ui, a, grain.y);
        let detail = lang.text(
            "Текстура прозрачных панелей",
            "Texture on translucent panels",
        );
        let sub = cx
            .ui
            .p
            .ellipsize(&text::BODY_SM, detail, (grain.w - 100.).max(1.));
        cx.ui.p.text(
            Vec2::new(grain.x + 16., grain.y + 11.),
            &text::LABEL_MD,
            lang.text("Зернистость", "Grain"),
            t.ink,
        );
        cx.ui.p.text(
            Vec2::new(grain.x + 16., grain.y + 32.),
            &text::BODY_SM,
            &sub,
            t.ink_muted,
        );
        cx.ui.toggle(
            cx.id("noise"),
            Rect::new(grain.right() - 62., grain.y + 20., 44., 26.),
            &mut cx.settings.look.noise,
        );

        divider(cx.ui, a, layout.animations.y);
        cx.ui.p.text_in(
            layout.animations,
            &text::LABEL_MD,
            lang.text("Анимации", "Animations"),
            t.ink,
            0.,
        );
        cx.ui.toggle(
            cx.id("anim"),
            layout.toggle,
            &mut cx.settings.look.animations,
        );
        let mut selected = PACES
            .iter()
            .position(|&p| p == cx.settings.look.motion_pace)
            .unwrap_or(1);
        if cx.ui.segmented(
            cx.id("motion-pace"),
            layout.pace,
            &pace_labels(lang),
            &mut selected,
        ) {
            cx.settings.look.motion_pace = PACES[selected];
        }
    }

    fn interface(&mut self, cx: &mut AppCx, a: Rect) {
        use crate::shell::skin_views::EDITABLE;
        let l = cx.settings.language;
        group(cx.ui, a);
        let mut options = [""; EDITABLE.len()];
        for (s, &kind) in options.iter_mut().zip(EDITABLE) {
            *s = kind.title_in(l);
        }
        let narrow = a.w < 428.;
        let area = a.inset_xy(16., 12.);
        let (head, rest) = area.split_top(if narrow { 80. } else { 46. });
        let (title, choose) = if narrow {
            head.split_bottom(44.)
        } else {
            head.split_right(204.)
        };
        cx.ui.p.text_in(
            title,
            &text::TITLE_SM,
            l.text("Вид приложения", "App layout"),
            cx.ui.theme.ink,
            0.,
        );
        if let Some(n) = cx
            .ui
            .select(cx.id("layout-target"), choose, &options, self.design_target)
        {
            self.design_target = n;
        }
        let kind = EDITABLE[self.design_target];
        for (i, (caption, action)) in [
            (
                l.text("Править HTML и CSS", "Edit HTML and CSS"),
                ShellDesign::Edit,
            ),
            (
                l.text("Вернуть исходный вид", "Restore defaults"),
                ShellDesign::Reset,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let width = (rest.w - 8.) * 0.5;
            let button = if narrow {
                Rect::new(rest.x, rest.y + 6. + i as f32 * 48., rest.w, 44.)
            } else {
                Rect::new(
                    rest.x + i as f32 * (width + 8.),
                    rest.bottom() - 44.,
                    width,
                    44.,
                )
            };
            if cx
                .ui
                .button(
                    id2(cx.id("layout-action"), i as u64),
                    button,
                    caption,
                    ButtonKind::Neutral,
                    ButtonSize::Md,
                    None,
                )
                .clicked
            {
                cx.requests.push(if kind == AppKind::Settings {
                    Request::SettingsDesign(action)
                } else {
                    Request::AppDesign(kind, action)
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_pace_and_switch_are_independent_on_phone_and_desktop() {
        use crate::{FrameInput, MouseButtons, shell::Settings, system::NullSystem};

        // Stock appearance page scrolled to its end, including the layout editor.
        for (touch, language, body, toggle, pace_y, xs) in [
            (
                true,
                Language::English,
                Rect::new(0., 50., 360., 696.),
                (300., 409.),
                467.,
                [84., 179., 274.],
            ),
            (
                true,
                Language::Russian,
                Rect::new(0., 50., 480., 936.),
                (420., 717.),
                775.,
                [104., 239., 374.],
            ),
            (
                false,
                Language::English,
                Rect::new(0., 46., 900., 554.),
                (824., 375.),
                375.,
                [590., 668., 746.],
            ),
        ] {
            let mut ui = Ui::new();
            ui.touch = touch;
            ui.controls.liquid = touch;
            let mut settings = Settings::default();
            settings.language = language;
            let mut app = SettingsApp::new(Some("appearance"));
            app.scroll = f32::MAX;
            let mut click = |x, y| {
                for buttons in [MouseButtons::LEFT, 0] {
                    ui.look = settings.look;
                    ui.begin(&FrameInput {
                        width: body.w as u32,
                        height: body.bottom() as u32 + if touch { 54 } else { 0 },
                        scale: 1.,
                        time: ui.now + 0.5,
                        mouse: Some(Vec2::new(x, y)),
                        buttons: MouseButtons(buttons),
                        ..Default::default()
                    });
                    app.ui(
                        &mut AppCx {
                            ui: &mut ui,
                            sys: &mut NullSystem,
                            settings: &mut settings,
                            stats: &Default::default(),
                            requests: &mut alloc::vec::Vec::new(),
                            focused: true,
                            wid: 7,
                        },
                        body,
                    );
                    ui.end();
                }
                (settings.look.animations, settings.look.motion_pace)
            };
            assert_eq!(click(xs[2], pace_y), (true, MotionPace::Fast));
            assert_eq!(click(toggle.0, toggle.1), (false, MotionPace::Fast));
            assert_eq!(click(xs[0], pace_y), (false, MotionPace::Calm));
            assert_eq!(click(toggle.0, toggle.1), (true, MotionPace::Calm));
            assert_eq!(click(xs[1], pace_y), (true, MotionPace::Standard));
        }
    }

    #[test]
    fn motion_targets_fit_phone_widths_and_custom_controls() {
        let fonts = crate::gfx::text::Fonts::new();
        let mut d = Design::default();
        for (control, touch, spacing) in [(222., 44., 14.), (180., 40., 8.), (320., 56., 32.)] {
            d.control = control;
            d.touch = touch;
            d.spacing = spacing;
            for screen in (360..=480).chain([500, 600]) {
                let w = screen as f32 - 38.; // Single-page navigation and scroll bar.
                let area = Rect::new(18., 50., w, Part::Effects.height(d, w, true));
                let layout = Effects::new(d, area, true);
                let hit = layout.toggle.inset_xy(-4., -9.);
                let pace = layout.pace;
                assert!(pace.intersect(&hit).is_empty());
                assert!(pace.intersect(&layout.animations).is_empty());
                assert!(hit.intersect(&layout.animations).is_empty());
                assert!(pace.y >= layout.grain.bottom() && hit.y >= layout.grain.bottom());
                assert_eq!(area.intersect(&pace), pace);
                assert_eq!(area.intersect(&hit), hit);
                assert!(pace.inset(3.).h >= touch.max(44.));
                for lang in [Language::Russian, Language::English] {
                    for label in pace_labels(lang) {
                        assert!(
                            fonts.measure(&text::LABEL_MD, label, 1.) <= (pace.w - 10.) / 3. - 7.
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn grid_never_loses_a_preset_or_extends_past_its_scroll_area() {
        for w in Wallpaper::ALL {
            assert_eq!(GALLERY.iter().filter(|&&choice| choice == w).count(), 1);
        }
        let mut d = Design::default();
        for width in [270., 337., 436., 610., 760., 1400.] {
            for max in 2..9 {
                d.columns = max;
                let g = Gallery::new(d, width);
                assert!(g.columns <= max && g.width > 79.);
                assert!(((g.width + g.gap) * g.columns as f32 - g.gap - width).abs() < 0.01);
                let start = 52. + ((GALLERY.len() - 1) / g.columns) as f32 * (g.height + g.gap);
                assert!((start + g.height - g.row_height()).abs() < 0.01);
            }
        }
    }
}
