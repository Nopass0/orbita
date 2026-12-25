//! The edit state uses the same action order and current viewport as the
//! resting toolbar. Interpolate control bounds, including their hit areas.
//! A rotation never reuses an absolute position from the previous screen.
use crate::geom::Rect;

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub name: &'static str,
    pub rect: Rect,
    pub joined: bool,
    pub alpha: f32,
}

pub(super) struct Row {
    slots: [Slot; 14],
    len: usize,
    pub surface: Rect,
}

impl Row {
    pub fn normal(commands: &[&'static str], line: Rect, size: f32, max: f32) -> Self {
        let empty = Slot {
            name: "",
            rect: Rect::default(),
            joined: false,
            alpha: 1.,
        };
        let mut result = Self {
            slots: [empty; 14],
            len: commands.len(),
            surface: Rect::default(),
        };
        let buttons = (commands.len() - 1) as f32;
        let slot = ((line.w - 94.) / buttons).clamp(18., max);
        let flex = (line.w - slot * buttons).max(1.);
        let mut row = line.center_box(line.w, size);
        let center = commands
            .iter()
            .position(|&name| name == "address")
            .unwrap_or(0);
        let adjacent =
            |i: usize| i.abs_diff(center) == 1 && matches!(commands[i], "menu" | "refresh" | "go");
        let before = center > 0 && adjacent(center - 1);
        let after = center + 1 < commands.len() && adjacent(center + 1);
        result.surface = Rect::new(
            row.x + slot * (center - usize::from(before)) as f32,
            row.y,
            flex + slot * (usize::from(before) + usize::from(after)) as f32,
            row.h,
        );
        for (i, &name) in commands.iter().enumerate() {
            let (rect, rest) = row.split_left(if name == "address" { flex } else { slot });
            row = rest;
            result.slots[i] = Slot {
                name,
                rect,
                joined: adjacent(i),
                alpha: 1.,
            };
        }
        result
    }

    pub fn iter(&self) -> impl Iterator<Item = Slot> + '_ {
        self.slots[..self.len].iter().copied()
    }

    fn find(&self, name: &str) -> Option<Rect> {
        self.iter().find(|s| s.name == name).map(|s| s.rect)
    }

    pub fn touch(
        commands: &[&'static str],
        line: Rect,
        size: f32,
        max: f32,
        editing: bool,
        focus: f32,
    ) -> Self {
        let normal = Self::normal(commands, line, size, max);
        let order = if normal
            .find("menu")
            .zip(normal.find("address"))
            .is_some_and(|(menu, address)| menu.x < address.x)
        {
            ["menu", "address", "go"]
        } else {
            ["address", "menu", "go"]
        };
        let editor = Self::normal(&order, line, size, max);
        let surface = normal.surface.lerp(&editor.surface, focus);
        let (mut display, other, mix) = if editing {
            (editor, normal, 1. - focus)
        } else {
            (normal, editor, focus)
        };
        display.surface = surface;
        for slot in &mut display.slots[..display.len] {
            let mate = match slot.name {
                "go" => "refresh",
                "refresh" => "go",
                name => name,
            };
            if let Some(target) = other.find(mate) {
                slot.rect = slot.rect.lerp(&target, mix);
            } else {
                slot.alpha = (1. - mix * 1.55).clamp(0., 1.);
            }
        }
        display
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_and_rest_are_interpolated_even_after_rotation_and_custom_order() {
        for commands in [
            &["back", "menu", "address", "refresh", "tabs"][..],
            &["tabs", "address", "menu", "bookmark"][..],
            &["tabs", "menu", "address"][..],
        ] {
            for width in [320., 390., 480., 1040.] {
                let line = Rect::new(8., 12., width - 16., 60.);
                let make = |editing, focus| Row::touch(commands, line, 44., 53., editing, focus);
                let a = make(false, 0.);
                let b = make(true, 1.);
                let mid = make(true, 0.5);
                assert_eq!(b.iter().count(), 3);
                assert_eq!(mid.surface, a.surface.lerp(&b.surface, 0.5));
                let field = mid.find("address").unwrap();
                assert!(field.w >= 88. && field.x >= line.x && field.right() <= line.right());
                assert_eq!(field, make(false, 0.5).find("address").unwrap());
                assert!(b.find("go").is_some());
                assert!(a.find("go").is_none());
            }
        }
    }
}
