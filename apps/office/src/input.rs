use crate::edit::Desk;
use crate::view::{Hit, View};
use orbita_sdk::view::{CanvasInput, CanvasKey, FrameInput};
use std::path::Path;

pub(crate) struct Editor {
    pub desk: Desk,
    pub notice: String,
    pub hover: Option<Hit>,
    pressed: Option<Hit>,
    clipboard: String,
    last_text: u64,
}

impl Editor {
    pub fn new(desk: Desk) -> Self {
        Self {
            desk,
            notice: String::new(),
            hover: None,
            pressed: None,
            clipboard: String::new(),
            last_text: 0,
        }
    }

    pub fn idle(&self) -> bool {
        self.pressed.is_none()
    }

    fn save(&mut self, home: &Path, export: bool, en: bool) {
        let page = self.desk.edit();
        if !page.commit() {
            return;
        }
        let sheet = export.then_some(page.state.index);
        self.notice = match crate::storage::save(&page.state.file, home, sheet) {
            Ok(path) => {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if !export {
                    page.saved(name.clone());
                }
                format!("{}  {name}", if en { "Verified" } else { "Проверено" })
            }
            Err(e) => if en {
                "Unable to write and verify a new copy"
            } else {
                e
            }
            .into(),
        };
    }

    fn activate(&mut self, hit: Hit, home: &Path, en: bool) {
        self.notice.clear();
        match hit {
            Hit::Tab(i) => self.desk.switch(i),
            Hit::Cell(address) => self.desk.edit().pick_cell(address),
            Hit::Item(i) => self.desk.edit().pick_item(i),
            Hit::Tool(i) => self.desk.edit().tool(i),
            Hit::Undo | Hit::Redo => self.desk.edit().revert(hit == Hit::Redo),
            Hit::Show => self.desk.edit().key(CanvasKey::Right, false, false),
            Hit::Exit => self.desk.edit().show = false,
            Hit::Save | Hit::Export => self.save(home, hit == Hit::Export, en),
            Hit::Text(i) => self.desk.edit().select(i, false),
        }
    }

    fn extend(&mut self, hit: Option<Hit>) -> bool {
        let Some(Hit::Text(at)) = hit else {
            return false;
        };
        if self.desk.page().state.pos.head == at {
            return false;
        }
        self.desk.edit().select(at, true);
        true
    }

    fn frame(&mut self, input: FrameInput, view: &View, home: &Path) -> bool {
        match input {
            FrameInput::Press { x, y } => {
                self.pressed = view.hit(x, y);
                if let Some(hit @ Hit::Text(_)) = self.pressed {
                    self.activate(hit, home, view.en);
                    return true;
                }
                false
            }
            FrameInput::Move { x, y } => {
                let hit = view.hit(x, y);
                if matches!(self.pressed, Some(Hit::Text(_))) {
                    return self.extend(hit);
                }
                if let (Some(Hit::Cell(start)), Some(Hit::Cell(end))) = (self.pressed, hit) {
                    let moved = self.desk.edit().drag_cells(start, end);
                    if moved {
                        self.notice.clear();
                    }
                    return moved;
                }
                let next = hit.filter(|h| {
                    matches!(
                        h,
                        Hit::Tab(_)
                            | Hit::Tool(_)
                            | Hit::Save
                            | Hit::Undo
                            | Hit::Redo
                            | Hit::Export
                    )
                });
                if next == self.hover {
                    return false;
                }
                self.hover = next;
                true
            }
            FrameInput::Release { x, y } => {
                let current = view.hit(x, y);
                match self.pressed.take() {
                    Some(Hit::Text(_)) => self.extend(current),
                    Some(hit) if Some(hit) == current => {
                        self.activate(hit, home, view.en);
                        true
                    }
                    Some(Hit::Cell(start)) if let Some(Hit::Cell(end)) = current => {
                        self.notice.clear();
                        self.desk.edit().drag_cells(start, end)
                    }
                    _ => false,
                }
            }
            FrameInput::Resize { .. } => {
                self.pressed = None;
                true
            }
            FrameInput::Idle | FrameInput::Closed => false,
        }
    }

    pub fn event(&mut self, event: CanvasInput, view: &View, home: &Path, now: u64) -> bool {
        use CanvasInput::*;
        match event {
            Frame(f) => return self.frame(f, view, home),
            // A frame may deliver text or a shortcut before the matching
            // pointer release. Keep keyboard focus, and cancel the pending
            // gesture so a later release cannot act on the edited layout.
            Text(_) | Key { .. } => {
                self.pressed = None;
                self.notice.clear();
            }
        }
        let page = self.desk.edit();
        match event {
            Text(' ') if page.show => page.key(CanvasKey::Right, false, false),
            Text(c) => {
                if now.saturating_sub(self.last_text) > 1000 {
                    page.break_group();
                }
                self.last_text = now;
                page.insert(c.encode_utf8(&mut [0; 4]));
            }
            Key {
                key: CanvasKey::Letter(c),
                ctrl: true,
                shift,
            } if !page.show => match c {
                's' => self.save(home, shift, view.en),
                'c' | 'x' if !shift => {
                    let Ok(selected) = page.copy_selection() else {
                        self.notice = if view.en {
                            "Selection exceeds 4096 bytes"
                        } else {
                            "Выделено больше 4096 байт"
                        }
                        .into();
                        return true;
                    };
                    if !selected.is_empty() {
                        let copied = orbita_sdk::view::copy_text(&selected);
                        self.clipboard = selected;
                        if c == 'x' && copied {
                            page.erase_selection();
                        }
                        self.notice = match (copied, view.en) {
                            (true, true) => "Copied",
                            (true, false) => "Скопировано",
                            (false, true) => "Copied within Office",
                            (false, false) => "Скопировано внутри Office",
                        }
                        .into();
                    }
                }
                'v' => {
                    let mut bytes = [0u8; orbita_sdk::abi::nr::VIEW_COPY_LIMIT];
                    match orbita_sdk::view::paste_text(&mut bytes) {
                        Ok(text) => page.paste(text),
                        Err(-2) => {
                            self.notice = if view.en {
                                "Clipboard exceeds 4096 bytes"
                            } else {
                                "В буфере больше 4096 байт"
                            }
                            .into()
                        }
                        Err(_) if !self.clipboard.is_empty() => page.paste(&self.clipboard),
                        Err(_) => {
                            self.notice = if view.en {
                                "Paste unavailable"
                            } else {
                                "Вставка недоступна"
                            }
                            .into()
                        }
                    }
                }
                _ => page.key(CanvasKey::Letter(c), true, shift),
            },
            Key { key, ctrl, shift } => page.key(key, ctrl, shift),
            Frame(_) => unreachable!(),
        }
        true
    }
}

#[cfg(test)]
mod tests;
