use super::*;

pub(super) struct Palette {
    pub theme: Theme,
    pub dark: bool,
    pub paper: Color,
    pub surface: Color,
    pub text: Color,
    pub hint: Color,
    pub accent: Color,
    pub warn: Color,
    pub button: Color,
}
impl Palette {
    pub fn new(w: &Wizard) -> Self {
        let dark = w.prefs.theme == Choice::Dark;
        let theme = Theme::for_mode(if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        });
        let mut p = if dark {
            Self {
                theme,
                dark,
                paper: NIGHT_PAPER,
                surface: NIGHT_SURFACE,
                text: NIGHT_TEXT,
                hint: NIGHT_HINT,
                accent: NIGHT_ACCENT,
                warn: NIGHT_WARN,
                button: Color::rgb_hex(0x153681),
            }
        } else {
            Self {
                theme,
                dark,
                paper: PAPER,
                surface: SURFACE,
                text: TEXT,
                hint: HINT,
                accent: ACCENT,
                warn: WARN,
                button: ACCENT,
            }
        };
        if w.contrast {
            p.paper = if dark { Color::BLACK } else { Color::WHITE };
            p.text = if dark { Color::WHITE } else { Color::BLACK };
            p.hint = p.text;
            p.surface = p.paper;
            p.button = Color::rgb_hex(0x003da1);
        }
        p
    }
}
pub(super) const fn font(size: f32, weight: Face) -> TextStyle {
    TextStyle {
        face: weight,
        size,
        line: size * 1.32,
        tracking: if size >= 23. { -0.54 } else { 0. },
    }
}
pub(super) const TITLE: TextStyle = font(31., Face::Sans600);
pub(super) const CAP: TextStyle = font(13., Face::Sans500);
pub(super) const DETAIL: TextStyle = font(14., Face::Sans500);
pub(super) const BODY: TextStyle = font(16., Face::Sans500);
pub(super) const SMALL_TITLE: TextStyle = font(18., Face::Sans600);
pub(super) const WHITE: Color = Color::WHITE;

impl Canvas<'_> {
    pub fn tr<'a>(&self, ru: &'a str, en: &'a str) -> &'a str {
        self.w.prefs.language.text(ru, en)
    }
    pub fn rect(&self, y: f32, h: f32) -> Rect {
        Rect::new(self.body.x, self.body.y + y, self.body.w, h)
    }
    pub fn label(&mut self, r: Rect, s: &str, style: TextStyle, ink: Color) {
        self.p.text_in(r, &style, s, ink, 0.);
    }
    pub fn centered(&mut self, r: Rect, s: &str, style: TextStyle, ink: Color) {
        self.p.text_in(r, &style, s, ink, 0.5);
    }
    pub fn icon(&mut self, r: Rect, icon: Icon, ink: Color, size: f32) {
        self.p
            .icon(icon, r.center_box(size, size), ink, &self.c.theme, 1.08);
    }
    pub fn fill(&mut self, r: Rect, radius: f32, ink: Color) {
        self.p.rect(r, radius, Paint::Solid(ink));
    }
    pub fn target(&mut self, item: Item, r: Rect) {
        self.hits.push((item, r))
    }
    pub fn active(&self, item: Item) -> bool {
        self.w.focus == item || self.hover == Some(item)
    }
    pub fn tile(&mut self, item: Item, r: Rect, picked: bool, rad: f32) -> Rect {
        self.target(item, r);
        let hot = self.active(item);
        let ink = if hot || picked {
            self.c.accent
        } else {
            self.c.hint
        };
        let inset = if self.down == Some(item) { 1.5 } else { 0. };
        let face = r.inset(inset);
        let tint = if picked {
            0.14
        } else if hot {
            0.08
        } else {
            0.
        };
        self.fill(
            face,
            rad,
            self.c
                .surface
                .mix(ink, tint)
                .with_alpha(if self.w.contrast { 1. } else { 0.9 }),
        );
        self.p.stroke_rect(
            face,
            rad,
            if hot { 1.8 } else { 1. },
            ink.with_alpha(if self.w.contrast || hot {
                1.
            } else if picked {
                0.55
            } else {
                0.16
            }),
        );
        face
    }
}
