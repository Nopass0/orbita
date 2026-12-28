//! Cached interface resources. All physical positions, colors and action
//! placements are defined by the installed versioned HTML and CSS pair.
use crate::document::{Composite, HEIGHT, MAX_LAYERS, WIDTH};
use crate::editor::{Editor, Pressure, WIDTHS, tool};
use orbita_scene::{Bitmap, Color, Font, Rect, Scene, Style};
use orbita_sdk::sys::appearance::{Appearance, Language, Theme};
use std::io::Read;
use std::path::Path;

pub(crate) const DEFAULT_HTML: &str = include_str!("../ui/paint.html");
pub(crate) const DEFAULT_CSS: &str = include_str!("../ui/paint.css");
const DARK: &str = include_str!("../ui/dark.css");
const EN: &str = include_str!("../ui/en.txt");
const TYPEFACE: &[u8] = include_bytes!("../../../assets/fonts/Onest-Variable.ttf");
const ACTIONS: &[&str] = &[
    "draw", "save", "export", "undo", "redo", "brush", "eraser", "line", "rect", "oval", "fill",
    "picker", "add", "clone", "clear", "remove", "raise", "lower", "merge", "fainter", "deeper",
    "ink0", "ink1", "ink2", "ink3", "ink4", "ink5", "ink6", "ink7", "ink8", "ink9", "ink10",
    "ink11", "layer0", "layer1", "layer2", "layer3", "layer4", "layer5", "eye0", "eye1", "eye2",
    "eye3", "eye4", "eye5", "tip0", "tip1", "tip2", "tip3", "tip4", "pressure",
];

fn design(html: &str, css: &str, dark: bool) -> Option<Scene> {
    let css = if dark {
        format!("{css}\n{DARK}")
    } else {
        css.to_owned()
    };
    let scene = Scene::parse(html, &css, ACTIONS)?;
    scene.root().background?;
    let paper = scene.get("paper")?;
    if paper.action.as_deref() != Some("draw")
        || !paper.style.visible
        || (paper.style.rect.w, paper.style.rect.h) != (WIDTH as u16, HEIGHT as u16)
    {
        return None;
    }
    for key in ["selection", "muted", "hoverb", "edge", "ink0"] {
        scene.get(key)?.style.background?;
    }
    for item in scene.items() {
        if item.action.as_deref() == Some("draw") && item.id != "paper" {
            return None;
        }
    }
    Some(scene)
}

fn read_text(path: &Path) -> Option<String> {
    let mut s = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(16385)
        .read_to_string(&mut s)
        .ok()?;
    (s.len() <= 16384).then_some(s)
}

pub(crate) struct View {
    pub(crate) scene: Scene,
    pub(crate) frame: Bitmap,
    pub(crate) en: bool,
    appearance: Appearance,
    design: Option<(String, String)>,
    composite: Composite,
    font: Font,
    header: Font,
}

impl View {
    pub(crate) fn new(appearance: Appearance) -> Option<Self> {
        let scene = design(DEFAULT_HTML, DEFAULT_CSS, appearance.theme == Theme::Dark)?;
        let r = scene.root().rect;
        Some(Self {
            scene,
            frame: Bitmap::new(r.w, r.h)?,
            en: appearance.language == Language::English,
            appearance,
            design: None,
            composite: Composite::default(),
            font: Font::new(TYPEFACE, 510)?,
            header: Font::new(TYPEFACE, 690)?,
        })
    }

    pub(crate) fn refresh(&mut self, home: &Path, appearance: Appearance) -> bool {
        let custom = read_text(&home.join("paint.html")).zip(read_text(&home.join("paint.css")));
        if custom == self.design && appearance == self.appearance {
            return false;
        }
        if custom.is_none()
            && self.design.is_some()
            && (home.join("paint.html").exists() || home.join("paint.css").exists())
        {
            return false;
        }
        let (html, css) = custom
            .as_ref()
            .map(|(h, c)| (h.as_str(), c.as_str()))
            .unwrap_or((DEFAULT_HTML, DEFAULT_CSS));
        let Some(scene) = design(html, css, appearance.theme == Theme::Dark) else {
            return false;
        };
        let r = scene.root().rect;
        let Some(frame) = Bitmap::new(r.w, r.h) else {
            return false;
        };
        self.frame = frame;
        self.scene = scene;
        self.appearance = appearance;
        self.en = appearance.language == Language::English;
        self.design = custom;
        true
    }

    pub(crate) fn paper(&self) -> Rect {
        self.scene.get("paper").unwrap().style.rect
    }
    pub(crate) fn swatch(&self, id: &str) -> Option<Color> {
        self.scene
            .items()
            .find(|it| it.action.as_deref() == Some(id))?
            .style
            .background
    }
    fn style(&self, key: &str) -> Style {
        self.scene.get(key).unwrap().style
    }

    fn label(&self, editor: &Editor, id: &str, standard: &str) -> String {
        let d = &editor.history.doc;
        let caption = match (id, editor.pressure) {
            ("pressure", Pressure::Soft) => self.scene.get("pressure-soft"),
            ("pressure", Pressure::Firm) => self.scene.get("pressure-firm"),
            ("pressure", Pressure::Off) => self.scene.get("pressure-off"),
            _ => None,
        };
        let (id, standard) = caption.map_or((id, standard), |n| (n.id.as_str(), n.label.as_str()));
        match id {
            "hex" => {
                let [r, g, b] = editor.color;
                format!("#{r:02X}{g:02X}{b:02X}")
            }
            "status" => editor.status.clone(),
            "opacity" => format!(
                "{}  {}%",
                if self.en {
                    "Opacity"
                } else {
                    "Непрозр."
                },
                (u16::from(d.selected().opaque) * 100 + 127) / 255
            ),
            _ => {
                if self.en {
                    EN.lines()
                        .filter_map(|s| s.split_once('='))
                        .find(|(k, _)| *k == id)
                        .map_or(standard, |(_, v)| v)
                        .to_owned()
                } else {
                    standard.into()
                }
            }
        }
    }

    fn image(frame: &mut Bitmap, r: Rect, composite: &Composite) {
        let start = usize::from(r.x) * 3;
        for y in 0..HEIGHT {
            if let Some(line) = frame.row(r.y + y as u16) {
                line[start..start + WIDTH * 3].copy_from_slice(composite.row(y));
            }
        }
    }

    /// Cache only the drawing. Rebuild the surrounding controls from their
    /// background so antialiased edges never blend against a previous hover.
    pub(crate) fn paint(&mut self, editor: &Editor, whole: bool) {
        let selected = self.style("selection");
        let muted = self.style("muted");
        let hover = self.style("hoverb");
        let edge = self.style("edge").background.unwrap();
        let d = &editor.history.doc;
        let n = d.layers.len();
        if whole {
            self.composite.update(d);
        }
        self.frame.fill(
            self.frame.bounds(),
            0,
            self.scene.root().background.unwrap(),
        );
        let board = self.paper();
        for item in self.scene.items() {
            if item.id == "paper" {
                Self::image(&mut self.frame, board, &self.composite);
                continue;
            }
            let mut s = item.style;
            let act = item.action.as_deref().unwrap_or("");
            let r = s.rect;
            let mut label = self.label(editor, &item.id, &item.label);
            let mut active = tool(act) == Some(editor.tool);
            if let Some(slot) = index(act, "tip") {
                active = WIDTHS.get(slot).copied() == Some(editor.width);
            }
            let mut disabled = match act {
                "undo" => !editor.history.can_undo(),
                "redo" => !editor.history.can_redo(),
                "add" | "clone" => n >= MAX_LAYERS,
                "raise" => d.current + 1 == n,
                "lower" => d.current == 0,
                "remove" => n == 1,
                "merge" => {
                    d.current == 0 || !d.selected().visible || !d.layers[d.current - 1].visible
                }
                "deeper" => d.selected().opaque == 255,
                "fainter" => d.selected().opaque == 0,
                _ => false,
            };
            if let Some(slot) = index(act, "layer").or_else(|| index(act, "eye")) {
                if slot >= n {
                    continue;
                }
                let i = n - 1 - slot;
                let visible = d.layers[i].visible;
                active = d.current == i && act.starts_with("layer");
                if act.starts_with("layer") {
                    label = format!("{} {}", if self.en { "Layer" } else { "Слой" }, i + 1);
                    if !visible && !active {
                        s.color = muted.color;
                    }
                } else {
                    label = match (visible, self.en) {
                        (true, true) => "On",
                        (false, true) => "Off",
                        (true, false) => "Вкл",
                        (false, false) => "Выкл",
                    }
                    .into();
                    disabled = !visible;
                }
            }
            let hovered = editor.hover.as_deref() == Some(act);
            if act.starts_with("ink") {
                if let Some(bg) = s.background {
                    let r1 = if bg == editor.color {
                        selected.background.unwrap()
                    } else if hovered {
                        hover.color
                    } else {
                        edge
                    };
                    self.frame.fill(r, s.radius, r1);
                    self.frame.fill(
                        r.inset(2),
                        s.radius,
                        self.scene
                            .get("inspector")
                            .and_then(|it| it.style.background)
                            .unwrap_or(edge),
                    );
                    self.frame.fill(
                        r.inset(if bg == editor.color { 4 } else { 1 }),
                        s.radius,
                        bg,
                    );
                }
                continue;
            }
            let alt = if active {
                Some(selected)
            } else if disabled {
                Some(muted)
            } else if hovered {
                Some(hover)
            } else {
                None
            };
            if let Some(alt) = alt {
                s.background = alt.background;
                s.color = alt.color;
            }
            if let Some(bg) = s.background {
                self.frame.fill(s.rect, s.radius, bg);
            }
            if s.font >= 20 || active {
                self.header.draw(&mut self.frame, s, &label);
            } else {
                self.font.draw(&mut self.frame, s, &label);
            }
        }
    }
}

pub(crate) fn index(name: &str, prefix: &str) -> Option<usize> {
    name.strip_prefix(prefix)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stock_layout_switches_theme_and_preserves_input_geometry() {
        for theme in [Theme::Light, Theme::Dark] {
            for language in [Language::Russian, Language::English] {
                let mut v = View::new(Appearance { theme, language }).unwrap();
                let mut app = Editor::new(Default::default());
                assert_eq!(v.scene.hit(22, 142), Some("draw"));
                assert_eq!(v.scene.hit(662, 558), None);
                assert_eq!(v.scene.hit(650, 32), Some("save"));
                assert_eq!(v.scene.hit(545, 32), Some("pressure"));
                for (mode, ru, en) in [
                    (Pressure::Soft, "Лёгкий нажим", "Light touch"),
                    (Pressure::Firm, "Сильный нажим", "Firm touch"),
                    (Pressure::Off, "Без нажима", "Pressure off"),
                    (Pressure::Normal, "Обычный нажим", "Pen pressure"),
                ] {
                    app.pressure = mode;
                    let item = v.scene.get("pressure").unwrap();
                    assert_eq!(
                        v.label(&app, &item.id, &item.label),
                        if v.en { en } else { ru }
                    );
                }
                assert_eq!(v.scene.hit(851, 245), Some("add"));
                v.paint(&app, true);
                let before = v.frame.bytes().to_vec();
                app.hover = Some("line".into());
                v.paint(&app, false);
                assert_ne!(before, v.frame.bytes());
                let partial = v.frame.bytes().to_vec();
                v.paint(&app, true);
                assert!(partial == v.frame.bytes());
            }
        }
        assert!(
            design(
                &DEFAULT_HTML.replace("data-action=\"draw\"", "data-action=\"save\""),
                DEFAULT_CSS,
                false
            )
            .is_none()
        );
        assert!(design(DEFAULT_HTML, &DEFAULT_CSS.replace("640px", "641px"), false).is_none());
    }
}
