//! Input for a renderer-owned surface. Convert the painted viewport back to
//! CSS pixels and keep only unsent user actions for this document.
use super::{AppCx, BrowserApp, Key, Page, Rect, Vec2};
use alloc::{collections::VecDeque, format, string::String};

const MAX_EVENTS: usize = 32;

enum Input {
    Click(u32, u32),
    Scroll(u32, u32, i32, i32),
    Text(String, usize),
    Key(&'static str),
}

impl Input {
    fn message(&self) -> String {
        match self {
            Self::Click(x, y) => format!("servo\nclick\n{x} {y}"),
            Self::Scroll(x, y, dx, dy) => format!("servo\nscroll\n{x} {y} {dx} {dy}"),
            Self::Text(text, _) => format!("servo\ntext\n{text}"),
            Self::Key(name) => format!("servo\nkey\n{name}"),
        }
    }
}

#[derive(Default)]
pub(super) struct Queue {
    entries: VecDeque<Input>,
}

impl Queue {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    fn push(&mut self, event: Input) {
        if self.entries.len() < MAX_EVENTS {
            self.entries.push_back(event);
        }
    }

    fn text(&mut self, input: &str) {
        for c in input.chars().take(4096) {
            // WebDriver reserves private-use scalars for non-text keys.
            if c.is_control() || ('\u{e000}'..='\u{f8ff}').contains(&c) {
                continue;
            }
            if let Some(Input::Text(text, len)) = self.entries.back_mut()
                && *len < 128
            {
                text.push(c);
                *len += 1;
            } else {
                self.push(Input::Text(c.into(), 1));
            }
        }
    }

    fn wheel(&mut self, x: u32, y: u32, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        let (mut dx, mut dy) = (dx.clamp(-4096, 4096), dy.clamp(-4096, 4096));
        if let Some(Input::Scroll(_, _, a, b)) = self.entries.back() {
            dx = (dx + a).clamp(-4096, 4096);
            dy = (dy + b).clamp(-4096, 4096);
            self.entries.pop_back();
        }
        if dx != 0 || dy != 0 {
            self.push(Input::Scroll(x, y, dx, dy));
        }
    }
}

fn map_pointer(area: Rect, size: (usize, usize), at: Vec2) -> Option<(u32, u32)> {
    if size.0 == 0
        || size.1 == 0
        || area.w <= 0.
        || area.h <= 0.
        || !area.contains(at)
        || !at.x.is_finite()
        || !at.y.is_finite()
    {
        return None;
    }
    let x = (at.x - area.x) * size.0 as f32 / area.w;
    let y = (at.y - area.y) * size.1 as f32 / area.h;
    Some((
        (x as u32).min(size.0 as u32 - 1),
        (y as u32).min(size.1 as u32 - 1),
    ))
}

impl BrowserApp {
    pub(super) fn interactive_surface(page: &Page) -> bool {
        Self::uses_surface(page) && page.runs[0].target == "servo:live"
    }

    pub(super) fn surface_input(&mut self, cx: &mut AppCx, bounds: Rect, size: (usize, usize)) {
        if !cx.focused || self.busy || !Self::interactive_surface(&self.page) {
            return;
        }
        let id = cx.id("browser.surface");
        let response = cx.ui.interact(id, bounds);
        if response.pressed {
            cx.ui.focus = Some(id);
        }
        let input = &cx.ui.input;
        if response.hovered
            && let Some((x, y)) = input.mouse.and_then(|p| map_pointer(bounds, size, p))
        {
            if response.clicked {
                self.surface.push(Input::Click(x, y));
            }
            self.surface.wheel(
                x,
                y,
                (input.wheel.x * size.0 as f32 / bounds.w) as i32,
                (input.wheel.y * size.1 as f32 / bounds.h) as i32,
            );
        }
        if cx.ui.focus == Some(id)
            && !cx.ui.keys_taken
            && !input.mods.ctrl
            && !input.mods.alt
            && !input.mods.logo
        {
            self.surface.text(&input.text);
            for event in input.keys.iter().filter(|event| event.down) {
                let key = match event.key {
                    Key::Enter => "enter",
                    Key::Backspace => "backspace",
                    Key::Delete => "delete",
                    Key::Tab => "tab",
                    Key::Escape => "escape",
                    Key::Left => "left",
                    Key::Right => "right",
                    Key::Up => "up",
                    Key::Down => "down",
                    Key::Home => "home",
                    Key::End => "end",
                    Key::PageUp => "pageup",
                    Key::PageDown => "pagedown",
                    Key::Space if input.text.is_empty() => {
                        self.surface.text(" ");
                        continue;
                    }
                    _ => continue,
                };
                self.surface.push(Input::Key(key));
            }
            cx.ui.keys_taken = true;
        }
        if !self.automatic
            && let Some(next) = self.surface.entries.front()
            && let Some(channel) = &mut self.remote
            && channel.idle()
            && channel.post(next.message())
        {
            self.surface.entries.pop_front();
            self.automatic = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_keeps_letterbox_bars_out_of_pointer_coordinates() {
        let area = Rect::new(100., 150., 640., 360.);
        assert_eq!(
            map_pointer(area, (1280, 720), Vec2::new(420., 330.)),
            Some((640, 360))
        );
        assert_eq!(map_pointer(area, (1280, 720), Vec2::new(99., 330.)), None);
        assert_eq!(map_pointer(area, (1280, 720), Vec2::new(640., 149.)), None);
        assert_eq!(
            map_pointer(area, (1280, 720), Vec2::new(f32::NAN, 200.)),
            None
        );
    }

    #[test]
    fn coalescing_preserves_click_and_key_boundaries_and_bounds_backlog() {
        let mut q = Queue::default();
        q.text("По");
        q.text("иск");
        q.push(Input::Key("enter"));
        q.wheel(12, 14, 0, 10);
        q.wheel(25, 30, 0, 60);
        q.push(Input::Click(200, 100));
        q.wheel(99, 41, 0, 40);
        assert_eq!(q.entries.len(), 5);
        assert_eq!(q.entries[0].message(), "servo\ntext\nПоиск");
        assert_eq!(q.entries[1].message(), "servo\nkey\nenter");
        assert_eq!(q.entries[2].message(), "servo\nscroll\n25 30 0 70");
        assert_eq!(q.entries[3].message(), "servo\nclick\n200 100");
        q.text(&"я".repeat(5000));
        assert_eq!(q.entries.len(), MAX_EVENTS);
        q.clear();
        q.text("\n\u{e003}");
        assert!(q.entries.is_empty());
    }
}
