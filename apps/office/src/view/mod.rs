//! Cached, replaceable shell and a document-owned canvas. UI files only
//! choose actions from a fixed manifest. All hit rectangles come from the
//! same layout used for drawing the most recently presented frame.
mod bar;
mod deck;
mod flow;
mod grid;
mod paper;
use crate::edit::{Desk, Page};
use orbita_office::{File, book::Address};
use orbita_scene::{Bitmap, Color, Font, Rect, Scene, Style};
use orbita_sdk::sys::appearance::{Appearance, Language, Theme};
use std::io::Read;
use std::path::Path;

const DEFAULT: &str = include_str!("../../ui/office.html");
const LIGHT: &str = include_str!("../../ui/office.css");
const DARK: &str = include_str!("../../ui/dark.css");
const FONT: &[u8] = include_bytes!("../../../../assets/fonts/Onest-Variable.ttf");
const TABS: [&str; 3] = ["text", "book", "slides"];
const TOOLS: [&str; 8] = ["t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7"];
const ACTIONS: [&str; 16] = [
    "text", "book", "slides", "undo", "redo", "save", "export", "edit", "t0", "t1", "t2", "t3",
    "t4", "t5", "t6", "t7",
];
const TONES: [&str; 10] = [
    "blue",
    "green",
    "plum",
    "active",
    "hover",
    "edge",
    "muted",
    "surface",
    "highlight",
    "warning",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    Tool(usize),
    Save,
    Export,
    Undo,
    Redo,
    Text(usize),
    Cell(Address),
    Item(usize),
    Show,
    Exit,
}

fn design(html: &str, css: &str, dark: bool) -> Option<Scene> {
    let custom = if dark {
        format!("{css}\n{DARK}")
    } else {
        css.to_owned()
    };
    let scene = Scene::parse(html, &custom, &ACTIONS)?;
    scene.root().background?;
    let bounds = scene.root().rect;
    if bounds.w > 1120 || bounds.h > 740 {
        return None;
    }
    let body = scene.get("body")?;
    if !body.style.visible
        || body.style.rect.w < 880
        || body.style.rect.h < 396
        || body.action.as_deref() != Some("edit")
    {
        return None;
    }
    for token in TONES {
        scene.get(token)?.style.background?;
    }
    if scene
        .items()
        .any(|i| i.action.as_deref() == Some("edit") && i.id != "body")
    {
        return None;
    }
    Some(scene)
}

fn read(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(16385)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= 16384).then_some(text)
}

pub(crate) fn rgb(n: u32) -> Color {
    [(n >> 16) as u8, (n >> 8) as u8, n as u8]
}

pub struct View {
    pub frame: Bitmap,
    scene: Scene,
    appearance: Appearance,
    custom: Option<(String, String)>,
    pub en: bool,
    font: Font,
    bold: Font,
    hits: Vec<(Rect, Hit)>,
}

impl View {
    pub fn new(appearance: Appearance) -> Option<Self> {
        let scene = design(DEFAULT, LIGHT, appearance.theme == Theme::Dark)?;
        let r = scene.root().rect;
        Some(Self {
            frame: Bitmap::new(r.w, r.h)?,
            scene,
            en: appearance.language == Language::English,
            appearance,
            custom: None,
            font: Font::new(FONT, 470)?,
            // Onest at 720 leaves broken contours on 7 and v in small labels.
            bold: Font::new(FONT, 680)?,
            hits: vec![],
        })
    }
    pub fn refresh(&mut self, home: &Path, appearance: Appearance) -> bool {
        let h = home.join("office.html");
        let s = home.join("office.css");
        let custom = read(&h).zip(read(&s));
        if self.appearance == appearance && custom == self.custom {
            return false;
        }
        if custom.is_none() && self.custom.is_some() && (h.exists() || s.exists()) {
            return false;
        }
        let (html, css) = custom
            .as_ref()
            .map(|(h, s)| (h.as_str(), s.as_str()))
            .unwrap_or((DEFAULT, LIGHT));
        let Some(scene) = design(html, css, appearance.theme == Theme::Dark) else {
            return false;
        };
        let r = scene.root().rect;
        if r != self.frame.bounds() {
            let Some(frame) = Bitmap::new(r.w, r.h) else {
                return false;
            };
            self.frame = frame;
        }
        self.scene = scene;
        self.custom = custom;
        self.en = appearance.language == Language::English;
        self.appearance = appearance;
        true
    }
    pub fn hit(&self, x: u16, y: u16) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.hit(x, y))
            .map(|(_, hit)| *hit)
    }
    fn tone(&self, key: &str) -> Color {
        self.scene
            .get(key)
            .and_then(|i| i.style.background)
            .unwrap_or(self.scene.root().color)
    }
    fn lang<'a>(&self, ru: &'a str, en: &'a str) -> &'a str {
        if self.en { en } else { ru }
    }
    fn label(&mut self, r: Rect, text: &str, size: u16, color: Color, bold: bool, center: bool) {
        let s = Style {
            rect: r,
            font: size,
            center,
            color,
            ..Default::default()
        };
        let f = if bold { &mut self.bold } else { &mut self.font };
        f.draw(&mut self.frame, s, text);
    }
    fn fill(&mut self, r: Rect, radius: u16, c: Color) {
        self.frame.fill(r, radius, c);
    }
    fn body(&mut self, r: Rect, page: &mut Page) {
        match page.state.file {
            File::Text(_) => self.paper(r, page),
            File::Book(_) => self.grid(r, page),
            File::Slides(_) => self.deck(r, page),
        }
    }
    pub fn paint(&mut self, desk: &mut Desk, notice: &str, hover: Option<Hit>) {
        self.hits.clear();
        let bounds = self.frame.bounds();
        self.fill(bounds, 0, self.scene.root().background.unwrap());
        if desk.page().show {
            self.deck(bounds, desk.edit());
            return;
        }
        // Keep the installed scene immutable so per-frame state never leaks
        // into a later tab. Buttons are small and contain only plain text.
        for item in self.scene.items().cloned().collect::<Vec<_>>() {
            if item.id == "body" {
                self.body(item.style.rect, desk.edit());
            } else {
                self.control(&item, desk, notice, hover);
            }
        }
    }
}
