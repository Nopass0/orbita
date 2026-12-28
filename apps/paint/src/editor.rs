use crate::document::{Document, Edit, History, Point, Tool};
use crate::render::{View, index};
use crate::storage;
use orbita_scene::{Color, Rect};
use orbita_sdk::view::{CanvasInput, CanvasKey, CanvasSample, FrameInput};
use std::path::Path;

mod paste;

pub(crate) const WIDTHS: [usize; 5] = [2, 5, 10, 20, 36];

pub(crate) fn tool(name: &str) -> Option<Tool> {
    Some(match name {
        "brush" => Tool::Brush,
        "line" => Tool::Line,
        "oval" => Tool::Oval,
        "eraser" => Tool::Eraser,
        "fill" => Tool::Fill,
        "rect" => Tool::Rect,
        "picker" => Tool::Picker,
        _ => return None,
    })
}

/// Pressure response for freehand tools. The selected mouse width stays
/// the upper limit for every curve, including light-touch mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pressure {
    Normal,
    Soft,
    Firm,
    Off,
}

impl Pressure {
    fn next(self) -> Self {
        match self {
            Self::Normal => Self::Soft,
            Self::Soft => Self::Firm,
            Self::Firm => Self::Off,
            Self::Off => Self::Normal,
        }
    }

    fn radius(self, tool: Tool, width: usize, pressure: Option<u16>) -> usize {
        let cap = width.div_ceil(2).clamp(1, 32);
        let Some(force) = pressure else { return cap };
        if !matches!(tool, Tool::Brush | Tool::Eraser) {
            return cap;
        }
        let p = usize::from(force);
        let bend = p * (65535 - p) / 65535;
        let value = match self {
            Self::Normal => p,
            Self::Soft => p + bend,
            Self::Firm => p - bend,
            Self::Off => return cap,
        };
        1 + ((cap - 1) * value + 32767) / 65535
    }
}

struct Stroke {
    start: Point,
    last: Point,
    radius: usize,
    pen: bool,
    before: Document,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Redraw {
    None,
    Controls,
    Full,
}

pub(crate) struct Editor {
    pub(crate) history: History,
    pub(crate) tool: Tool,
    pub(crate) color: Color,
    pub(crate) width: usize,
    pub(crate) pressure: Pressure,
    pub(crate) hover: Option<String>,
    pub(crate) status: String,
    pressed: Option<String>,
    stroke: Option<Stroke>,
}
impl Editor {
    pub(crate) fn new(doc: Document) -> Self {
        Self {
            history: History::new(doc),
            tool: Tool::Brush,
            color: [0; 3],
            width: WIDTHS[2],
            pressure: Pressure::Normal,
            hover: None,
            status: "640 × 416".into(),
            pressed: None,
            stroke: None,
        }
    }

    pub(crate) fn idle(&self) -> bool {
        self.stroke.is_none() && self.pressed.is_none()
    }

    fn activate(&mut self, act: &str, view: &View, home: &Path) -> Redraw {
        if act == "pressure" {
            self.pressure = self.pressure.next();
            return Redraw::Controls;
        }
        if let Some(t) = tool(act) {
            self.tool = t;
            return Redraw::Controls;
        }
        if let Some(&size) = index(act, "tip").and_then(|i| WIDTHS.get(i)) {
            self.width = size;
            return Redraw::Controls;
        }
        if act.starts_with("ink") {
            if let Some(c) = view.swatch(act) {
                self.color = c;
            }
            if matches!(self.tool, Tool::Picker | Tool::Eraser) {
                self.tool = Tool::Brush;
            }
            return Redraw::Controls;
        }
        let d = &mut self.history.doc;
        if let Some(slot) = index(act, "eye").or_else(|| index(act, "layer")) {
            if slot < d.layers.len() {
                d.current = d.layers.len() - 1 - slot;
                if act.starts_with("eye") {
                    self.history.edit(Edit::Toggle);
                }
                return Redraw::Full;
            }
            return Redraw::None;
        }
        if matches!(act, "save" | "export") {
            let result = storage::save(d, home, act == "export");
            self.status = match result {
                Ok(path) => path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                Err(e) if view.en => {
                    eprintln!("paint: {e}");
                    "Save failed".into()
                }
                Err(e) => e.into(),
            };
            println!("paint: {act} {}", self.status);
            return Redraw::Controls;
        }
        let changed = match act {
            "undo" | "redo" => self.history.back(act == "redo"),
            "add" => self.history.edit(Edit::New),
            "clone" => self.history.edit(Edit::Duplicate),
            "raise" => self.history.edit(Edit::Raise),
            "lower" => self.history.edit(Edit::Lower),
            "merge" => self.history.edit(Edit::Merge),
            "clear" => self.history.edit(Edit::Clear),
            "remove" => self.history.edit(Edit::Remove),
            "fainter" => self.history.edit(Edit::Fade(-26)),
            "deeper" => self.history.edit(Edit::Fade(26)),
            _ => false,
        };
        if changed {
            self.status = "640 × 416".into();
            Redraw::Full
        } else {
            Redraw::None
        }
    }
    fn start(&mut self, point: Point, en: bool, pressure: Option<u16>) -> Redraw {
        let d = &mut self.history.doc;
        if self.tool == Tool::Picker {
            self.color = d.paper(point.0, point.1);
            self.tool = Tool::Brush;
            return Redraw::Controls;
        }
        if !d.selected().visible || d.selected().opaque == 0 {
            self.status = if en {
                "Layer hidden"
            } else {
                "Слой скрыт"
            }
            .into();
            return Redraw::Controls;
        }
        self.status = "640 × 416".into();
        let before = d.clone();
        let radius = self.pressure.radius(self.tool, self.width, pressure);
        d.layer_mut()
            .draw(self.tool, point, point, radius, self.color);
        if self.tool == Tool::Fill {
            self.history.record(before);
        } else {
            self.stroke = Some(Stroke {
                start: point,
                last: point,
                radius,
                pen: pressure.is_some(),
                before,
            });
        }
        Redraw::Full
    }

    fn extend(&mut self, p: Point, release: bool, pressure: Option<u16>) -> Redraw {
        let Some(g) = self.stroke.as_mut() else {
            return Redraw::None;
        };
        // A pen release can carry hover coordinates after contact ended.
        // A mouse release still contributes its final position as before.
        let p = if g.pen && release { g.last } else { p };
        let radius = if g.pen && pressure.is_none() {
            g.radius
        } else {
            self.pressure
                .radius(self.tool, self.width, pressure.filter(|_| g.pen))
        };
        let changed = p != g.last || radius > g.radius;
        if changed {
            if self.tool.shape() {
                self.history.doc = g.before.clone();
                self.history
                    .doc
                    .layer_mut()
                    .draw(self.tool, g.start, p, radius, self.color);
            } else {
                self.history.doc.layer_mut().stroke(
                    g.last,
                    p,
                    (g.radius, radius),
                    self.color,
                    self.tool == Tool::Eraser,
                );
            }
            g.last = p;
        }
        g.radius = radius;
        if release {
            if let Some(done) = self.stroke.take() {
                self.history.record(done.before);
            }
            Redraw::Full
        } else if changed {
            Redraw::Full
        } else {
            Redraw::None
        }
    }

    pub(crate) fn event(
        &mut self,
        event: impl Into<CanvasSample>,
        view: &View,
        home: &Path,
    ) -> Redraw {
        use CanvasInput::*;
        let CanvasSample { input, pressure } = event.into();
        let key = match input {
            Frame(frame) => return self.input(frame, pressure, view, home),
            Key {
                key: CanvasKey::Escape,
                ..
            } => {
                self.pressed = None;
                if let Some(stroke) = self.stroke.take() {
                    self.history.doc = stroke.before;
                    return Redraw::Full;
                }
                return Redraw::None;
            }
            _ if !self.idle() => return Redraw::None,
            Key {
                key: CanvasKey::Letter(c),
                ctrl: true,
                shift,
            } => match (c, shift) {
                ('z', false) => "undo",
                ('z', true) | ('y', false) => "redo",
                ('s', false) => "save",
                ('s', true) => "export",
                ('n', false) => "add",
                ('v', true) => return self.paste_capture(view.en, orbita_sdk::view::paste_png),
                _ => return Redraw::None,
            },
            Text(c) => match c.to_ascii_lowercase() {
                'b' => "brush",
                'p' => "pressure",
                'e' => "eraser",
                'l' => "line",
                'r' => "rect",
                'o' => "oval",
                'g' => "fill",
                'i' => "picker",
                '1' => "tip0",
                '2' => "tip1",
                '3' => "tip2",
                '4' => "tip3",
                '5' => "tip4",
                _ => return Redraw::None,
            },
            _ => return Redraw::None,
        };
        self.activate(key, view, home)
    }

    fn input(
        &mut self,
        event: FrameInput,
        pressure: Option<u16>,
        view: &View,
        home: &Path,
    ) -> Redraw {
        match event {
            FrameInput::Press { x, y } => {
                if !self.idle() {
                    return Redraw::None;
                }
                let Some(action) = view.scene.hit(x, y) else {
                    return Redraw::None;
                };
                if action == "draw" {
                    return self.start(local(view.paper(), x, y), view.en, pressure);
                }
                self.pressed = Some(action.into());
                Redraw::None
            }
            FrameInput::Move { x, y } if self.stroke.is_some() => {
                self.extend(local(view.paper(), x, y), false, pressure)
            }
            FrameInput::Release { x, y } if self.stroke.is_some() => {
                self.extend(local(view.paper(), x, y), true, None)
            }
            FrameInput::Release { x, y } => {
                if let Some(key) = self.pressed.take()
                    && Some(key.as_str()) == view.scene.hit(x, y)
                {
                    return self.activate(&key, view, home);
                }
                Redraw::None
            }
            FrameInput::Move { x, y } => {
                let hit = view.scene.hit(x, y).filter(|s| *s != "draw");
                if hit == self.hover.as_deref() {
                    return Redraw::None;
                }
                self.hover = hit.map(String::from);
                Redraw::Controls
            }
            FrameInput::Resize { .. } => {
                self.pressed = None;
                if let Some(done) = self.stroke.take() {
                    self.history.record(done.before);
                }
                Redraw::Full
            }
            FrameInput::Closed | FrameInput::Idle => Redraw::None,
        }
    }
}

fn local(r: Rect, x: u16, y: u16) -> Point {
    (
        usize::from(x.saturating_sub(r.x).min(r.w - 1)),
        usize::from(y.saturating_sub(r.y).min(r.h - 1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_cancels_previews_and_never_undoes_inside_an_active_stroke() {
        let v = View::new(Default::default()).unwrap();
        let mut editor = Editor::new(Document::default());
        let home = Path::new(".");
        let key = |c, shift| CanvasInput::Key {
            key: CanvasKey::Letter(c),
            ctrl: true,
            shift,
        };
        editor.event(CanvasInput::Text('R'), &v, home);
        editor.event(CanvasInput::Text('5'), &v, home);
        assert_eq!(editor.tool, Tool::Rect);
        assert_eq!(editor.width, 36);
        editor.event(key('n', false), &v, home);
        editor.start((41, 90), false, None);
        editor.extend((89, 190), false, None);
        assert_eq!(editor.event(key('z', false), &v, home), Redraw::None);
        editor.event(
            CanvasInput::Key {
                key: CanvasKey::Escape,
                ctrl: false,
                shift: false,
            },
            &v,
            home,
        );
        assert!(editor.idle());
        assert_eq!(editor.history.doc.layers.len(), 2);
        assert_eq!(editor.history.doc.pixel(41, 90), 0);
        editor.event(key('z', false), &v, home);
        assert_eq!(editor.history.doc.layers.len(), 1);
        editor.event(key('z', true), &v, home);
        assert_eq!(editor.history.doc.layers.len(), 2);
    }

    #[test]
    fn drag_is_one_change_and_releasing_outside_a_button_cancels_the_action() {
        let view = View::new(Default::default()).unwrap();
        let mut app = Editor::new(Document::default());
        let home = Path::new(".");
        use FrameInput::*;
        for e in [
            Press { x: 840, y: 240 },
            Release { x: 4, y: 4 },
            Press { x: 42, y: 162 },
            Move { x: 140, y: 210 },
            Move { x: 200, y: 266 },
            Release { x: 350, y: 230 },
        ] {
            app.input(e, None, &view, home);
        }
        assert_eq!(app.history.doc.layers.len(), 1);
        assert!(app.history.doc.pixel(20, 20) != 0);
        assert!(app.history.doc.pixel(328, 88) != 0);
        assert!(app.history.back(false));
        assert_eq!(app.history.doc, Document::default());
        assert!(!app.history.can_undo());
        assert!(app.history.can_redo());
    }
    #[test]
    fn preview_replaces_the_prior_shape_and_hidden_layers_are_protected() {
        let v = View::new(Default::default()).unwrap();
        let mut app = Editor::new(Document::default());
        app.tool = Tool::Line;
        app.start((4, 4), false, None);
        app.extend((60, 4), false, None);
        assert_ne!(app.history.doc.pixel(59, 4), 0);
        app.extend((4, 60), true, None);
        assert_eq!(app.history.doc.pixel(59, 4), 0);
        assert_ne!(app.history.doc.pixel(4, 59), 0);
        app.activate("add", &v, Path::new("."));
        app.activate("eye0", &v, Path::new("."));
        assert!(!app.history.doc.selected().visible);
        assert_eq!(app.start((4, 4), false, None), Redraw::Controls);
        assert_eq!(app.history.doc.selected().get(4, 4), 0);
    }
}

#[cfg(test)]
mod pressure_tests;
