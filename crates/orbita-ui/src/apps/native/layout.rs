//! Width-relative placement and keyboard navigation share the retained node order.
use super::{NativeView, Node};
use crate::{FrameInput, Key, Rect};

impl NativeView {
    // All positions are relative to the body, so a window drag or vertical scroll
    // only needs a translation. Invisible nodes consume no space or tab stops.
    pub(super) fn layout(&mut self, width: f32) {
        if self.width == Some(width) { return; }
        self.width = Some(width);
        let padding = self.root.padding.min(width / 3.);
        let available = width - 2. * padding;
        let mut bottom = 0.;
        let mut first = true;
        let mut start = 0;
        while start < self.nodes.len() {
            let mut end = start + 1;
            if let Some(row) = self.nodes[start].row {
                while end < self.nodes.len() && self.nodes[end].row == Some(row) { end += 1; }
            }
            let group = &mut self.nodes[start..end];
            start = end;
            if group[0].titlebar || group[0].sidebar || group[0].tag == "widget" || group[0].in_menu() { continue; }
            let mut count = 0;
            let mut weight = 0.;
            let mut height = 0.0_f32;
            for n in group.iter().filter(|n| !n.hidden) {
                count += 1;
                weight += n.grow;
                height = height.max(n.height);
            }
            if count == 0 { continue; }
            let gap = group[0].row_gap.min(available / (2 * count) as f32);
            let space = available - gap * (count - 1) as f32;
            let y = if first { self.root.padding } else { bottom + self.root.gap };
            first = false;
            let mut x = padding;
            for n in group.iter_mut().filter(|n| !n.hidden) {
                let w = space * n.grow / weight;
                n.rect = Rect::new(x, y, w, n.height);
                x += w + gap;
            }
            bottom = y + height;
        }
        self.content_h = if first { 0. } else { bottom + self.root.padding };
    }

    fn tab(&mut self, reverse: bool, height: f32) {
        let count = self.nodes.len();
        let mut i = self.focused.unwrap_or(if reverse { 0 } else { count.saturating_sub(1) });
        for _ in 0..count {
            i = if reverse { (i + count - 1) % count } else { (i + 1) % count };
            let n = &self.nodes[i];
            if n.hidden || !n.enabled || n.in_menu() ||
                (n.menu.is_none() && (n.action.is_none() || n.tag == "progress")) { continue; }
            self.focused = Some(i);
            let margin = self.root.padding.min((height - n.rect.h).max(0.) * 0.5);
            self.scroll = self.scroll.max(n.rect.bottom() + margin - height).min(n.rect.y - margin);
            return;
        }
    }

    fn shortcut(&mut self, key: Key) {
        let focus = self.focused.and_then(|i| self.nodes.get(i))
            .filter(|_| matches!(key, Key::Enter | Key::Space));
        let target = focus.or_else(|| self.nodes.iter().find(|n| !n.hidden &&
            (n.shortcut == Some(key) || n.alternate == Some(key))));
        if focus.is_some_and(|n| n.popup && n.enabled) {
            self.context.keyboard = self.focused;
        } else if let Some(action) = target.filter(|n| n.enabled && n.tag != "progress").and_then(|n: &Node| n.action) {
            if self.events.len() < 32 { self.events.push_back(action.into()); }
            if focus.is_none() { self.focused = None; }
        }
    }

    // Paste is an explicit user gesture. Validate the entire sequence before
    // enqueuing anything. No raw clipboard contents cross the ABI.
    pub(super) fn paste_keys(&mut self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() || text.len() > 32 - self.events.len() { return false; }
        let mut pending = [0u64; 32];
        for (i, c) in text.chars().enumerate() {
            let action = self.nodes.iter().find(|n|
                n.paste && n.enabled && !n.hidden && n.shortcut == Some(Key::Char(c))
            ).and_then(|n| n.action);
            let Some(code) = action else { return false; };
            pending[i] = code;
        }
        self.focused = None;
        self.events.extend(pending[..text.len()].iter().copied().map(super::WindowEvent::from));
        true
    }

    pub(super) fn keyboard(&mut self, input: &FrameInput, height: f32) {
        // FrameInput separates text from physical keys. Dispatch translated
        // characters once, before Enter, just like the built-in calculator.
        if !input.mods.ctrl && !input.mods.alt && !input.mods.logo {
            for c in input.text.chars().take(32) {
                if c != ' ' { self.shortcut(Key::Char(c)); }
            }
        }
        for k in &input.keys {
            if k.down && k.mods.ctrl && !k.mods.alt && !k.mods.logo && k.key == Key::Char('c') {
                if let Some(code) = self.nodes.iter().find(|n| n.enabled && !n.hidden && n.copy_key).and_then(|n| n.action) {
                    if self.events.len() < 32 { self.events.push_back(code.into()); }
                }
            }
            if !k.down || k.mods.alt || k.mods.ctrl || k.mods.logo { continue; }
            match k.key {
                Key::Tab => self.tab(k.mods.shift, height),
                Key::F(10) if k.mods.shift => {
                    self.context.keyboard = self.focused.or_else(|| {
                        let (i, media) = self.standalone_media()?;
                        (media.enabled && media.menu.is_some()).then_some(i)
                    });
                }
                Key::Enter | Key::Backspace | Key::Space | Key::Escape | Key::Up | Key::Down
                | Key::Left | Key::Right => self.shortcut(k.key),
                Key::PageUp => self.scroll -= height,
                Key::PageDown => self.scroll += height,
                Key::Home => self.scroll = 0.,
                Key::End => self.scroll = self.content_h,
                _ => {}
            }
            if self.context.keyboard.is_some() { break; }
        }
    }
}
