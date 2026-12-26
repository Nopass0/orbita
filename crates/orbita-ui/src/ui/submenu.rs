//! A single secondary menu. Keep the original owner and indices throughout
//! hover, touch and keyboard navigation. No hit tests against hidden rows.
use super::*;

pub(super) struct Branch {
    pub parent: usize,
    selected: Option<usize>,
    scroll: f32,
    reveal: bool,
    pub compact: bool,
    width: Option<f32>,
}

pub(super) fn initial(rows: &[MenuItem]) -> Option<usize> {
    rows.iter()
        .position(|it| it.checked && !it.separator && !it.disabled)
        .or_else(|| rows.iter().position(|it| !it.separator && !it.disabled))
}

fn height(it: &MenuItem, row_h: f32) -> f32 {
    if it.separator { 9. } else { row_h }
}

fn placement(screen: Rect, root: Rect, top: f32, w: f32, h: f32, row_h: f32) -> (Rect, bool) {
    let bounds = screen.inset(8.);
    let width = w.min(bounds.w).max(0.);
    let compact = root.right() + 5. + width > bounds.right() && root.x - 5. - width < bounds.x;
    let width = if compact {
        root.w.max(width).min(bounds.w)
    } else {
        width
    };
    let height = (h + 12. + if compact { row_h } else { 0. })
        .min(408.)
        .min(bounds.h)
        .max(0.);
    let x = if compact {
        root.x
    } else if root.right() + width + 5. <= bounds.right() {
        root.right() + 5.
    } else {
        root.x - width - 5.
    };
    let y = if compact { root.y } else { top - 6. };
    (
        Rect::new(
            x.clamp(bounds.x, (bounds.right() - width).max(bounds.x)),
            y.clamp(bounds.y, (bounds.bottom() - height).max(bounds.y)),
            width,
            height,
        ),
        compact,
    )
}

impl Ui {
    pub(super) fn paint_menu_panel(&mut self, panel: Rect, branch: bool) {
        let mut style = self.menu_style();
        let shadows = self.menu_shadow();
        if branch {
            // An explicit opaque surface and reduced transparency take priority.
            if self.look.glass > 0 && self.look.blur > 0. && self.popup_surface.opacity < 1. {
                style.fill.a = self.popup_surface.branch_opacity;
                style.blur = blur::MD * self.look.blur;
            }
            self.sheet(panel, self.popup_surface.radius, &style, &shadows);
        } else {
            self.p
                .glass(panel, self.popup_surface.radius, &style, &shadows);
        }
    }

    pub(super) fn open_branch(&mut self, owner: Id, parent: usize, row: Option<usize>) {
        self.branch_delay = None;
        self.popup_pointer = self.mouse;
        self.popup_keyboard_row = Some(parent);
        let key = id2(owner, 0x3050 + parent as u64);
        self.anims.remove(id2(id2(key, 1), 0x5c));
        self.anims
            .start(key, 0., 1., motion::FAST, Ease::Out, self.now);
        self.branch = Some(Branch {
            parent,
            selected: row,
            scroll: 0.,
            reveal: row.is_some(),
            compact: false,
            width: None,
        });
        self.anims.mark_active();
    }

    fn back_to_root(&mut self) {
        if let Some(branch) = self.branch.take() {
            self.popup_keyboard_row = Some(branch.parent);
            self.popup_pointer = self.mouse;
            self.popup_reveal = true;
            self.branch_delay = None;
            self.anims.mark_active();
        }
    }

    pub(super) fn route_child_keys(&mut self) {
        let Some(popup) = self.popup.as_ref() else {
            return;
        };
        let Some(branch) = self.branch.as_mut() else {
            return;
        };
        let owner = popup.owner;
        let Some(parent) = popup.items.get(branch.parent) else {
            self.back_to_root();
            return;
        };
        let rows = &parent.children;
        let n = rows.len();
        let mut back = false;
        let mut chosen = None;
        let mut completion = None;
        for (i, ev) in self.input.keys.iter().enumerate().filter(|(_, ev)| ev.down) {
            if ev.mods.alt || ev.mods.ctrl || ev.mods.logo {
                continue;
            }
            let ok = |idx: usize| rows.get(idx).is_some_and(|x| !x.disabled && !x.separator);
            let next = match ev.key {
                Key::Left | Key::Escape => {
                    back = true;
                    completion = Some((i, ev.key));
                    break;
                }
                Key::Enter => {
                    if let Some(idx) = branch.selected.filter(|i| ok(*i)) {
                        chosen = Some((owner, branch.parent, Some(idx)));
                        completion = Some((i, ev.key));
                    }
                    break;
                }
                Key::Down | Key::Up => {
                    let down = ev.key == Key::Down;
                    let row = branch
                        .selected
                        .unwrap_or(if down { n.saturating_sub(1) } else { 0 });
                    (1..=n)
                        .map(|step| {
                            if down {
                                (row + step) % n
                            } else {
                                (row + n - step) % n
                            }
                        })
                        .find(|&i| ok(i))
                }
                Key::End | Key::PageDown => (0..n).rev().find(|&i| ok(i)),
                Key::Home | Key::PageUp => (0..n).find(|&i| ok(i)),
                _ => None,
            };
            if let Some(row) = next {
                branch.selected = Some(row);
                branch.reveal = true;
                self.popup_pointer = self.mouse;
                self.anims.mark_active();
            }
        }
        if let Some((index, key)) = completion {
            if !self.input.keys[index + 1..]
                .iter()
                .any(|ev| ev.key == key && !ev.down)
            {
                self.popup_consumed_until_release |= Self::popup_completion_bit(key);
            }
        }
        self.input.keys.clear();
        self.input.text.clear();
        self.keys_taken = true;
        if back {
            self.back_to_root();
        } else if chosen.is_some() {
            self.popup_result = chosen;
            self.popup = None;
            self.branch = None;
            self.popup_keyboard_row = None;
        }
    }

    pub(super) fn choose_branch(
        &mut self,
        popup: &Popup,
        hover: Option<usize>,
        choice: &mut Option<usize>,
        moved: bool,
    ) {
        if let Some(parent) = *choice {
            if !popup.items[parent].children.is_empty() {
                *choice = None;
                self.open_branch(popup.owner, parent, None);
            } else {
                self.branch = None;
            }
            return;
        }
        // A short grace period lets a pointer travel diagonally to a flyout.
        // A stationary cursor underneath a new menu must not open a command.
        let Some(row) = hover.filter(|_| !self.touch) else {
            self.branch_delay = None;
            return;
        };
        if self.branch.as_ref().is_some_and(|b| b.parent == row) {
            self.branch_delay = None;
            return;
        }
        let expandable = !popup.items[row].children.is_empty();
        if !expandable && self.branch.is_none() {
            return;
        }
        if self.branch_delay.is_none_or(|(old, _)| old != row) {
            if !moved {
                return;
            }
            self.branch_delay = Some((
                row,
                self.now + if self.branch.is_none() { 0.105 } else { 0.215 },
            ));
        }
        if self
            .branch_delay
            .is_some_and(|(_, until)| self.now >= until)
        {
            if expandable {
                self.open_branch(popup.owner, row, None);
            } else {
                self.back_to_root();
                self.popup_keyboard_row = Some(row);
            }
        } else {
            self.anims.mark_active();
        }
    }

    /// Return whether the owner menu remains live.
    pub(super) fn draw_branch(
        &mut self,
        popup: &Popup,
        screen: Rect,
        root: Rect,
        row_h: f32,
        offset: f32,
    ) -> bool {
        let Some(mut branch) = self.branch.take() else {
            return true;
        };
        let Some(item) = popup.items.get(branch.parent) else {
            return true;
        };
        let top = root.y + 6. - offset
            + popup.items[..branch.parent]
                .iter()
                .map(|it| height(it, row_h))
                .sum::<f32>();
        if !branch.compact && (top + row_h <= root.y + 6. || top >= root.bottom() - 6.) {
            return true;
        }
        let w = *branch.width.get_or_insert_with(|| {
            item.children
                .iter()
                .map(|it| self.p.measure(&text::BODY_MD, &it.label) + 92.)
                .fold(190_f32, f32::max)
                .min(340.)
        });
        let h: f32 = item.children.iter().map(|it| height(it, row_h)).sum();
        let (r, compact) = placement(screen, root, top, w, h, row_h);
        branch.compact = compact;
        if (self.left_pressed() || self.right_pressed())
            && !r.contains(self.mouse)
            && (compact || !root.contains(self.mouse))
        {
            self.popup_keyboard_row = None;
            return false;
        }
        let key = id2(popup.owner, 0x3050 + branch.parent as u64);
        let k = if self.look.animations {
            self.anims.get(key, self.now).unwrap_or(1.)
        } else {
            1.
        };
        if k < 1. {
            self.anims.mark_active();
        }
        self.layer(LAYER_POPUP, r);
        let dx = if r.x < root.x { 6. } else { -6. };
        self.p.push_opacity(k);
        self.p
            .push_transform(r.center(), 0.985 + 0.015 * k, Vec2::new(dx * (1. - k), 0.));
        self.paint_menu_panel(r, true);
        let mut view = r.inset(6.);
        let mut back = false;
        if compact {
            let row = Rect { h: row_h, ..view };
            let hit = self.interact(id2(key, 2), row);
            self.icon(
                Icon::IChevL,
                Rect::new(row.x + 9., row.center().y - 9., 18., 18.),
                self.theme.accent_text,
            );
            self.p.text_in(
                Rect::new(row.x + 36., row.y, (row.w - 44.).max(1.), row.h),
                &text::LABEL_MD,
                &item.label,
                self.theme.accent_text,
                0.,
            );
            self.p.rect(
                Rect::new(view.x + 8., row.bottom() - 1., (view.w - 16.).max(1.), 1.),
                0.,
                Paint::Solid(self.theme.stroke_subtle),
            );
            back = hit.clicked;
            view.y += row_h;
            view.h = (view.h - row_h).max(1.);
        }
        if core::mem::take(&mut branch.reveal)
            && let Some(index) = branch.selected
        {
            let top: f32 = item.children[..index]
                .iter()
                .map(|it| height(it, row_h))
                .sum();
            branch.scroll = branch.scroll.min(top).max(top + row_h - view.h).max(0.);
        }
        let mut y = view.y - self.scroll(id2(key, 1), view, h, &mut branch.scroll);
        let mut choice = None;
        let moved = core::mem::replace(&mut self.popup_pointer, self.mouse) != self.mouse;
        self.push_clip(view, 0.);
        for (i, child) in item.children.iter().enumerate() {
            let row = Rect::new(
                view.x,
                y + 1.,
                (view.w - if h > view.h { 10. } else { 0. }).max(1.),
                row_h - 2.,
            );
            y += height(child, row_h);
            if y < view.y || row.y > view.bottom() {
                continue;
            }
            if child.separator {
                self.p.rect(
                    Rect::new(row.x + 8., row.y + 3., (row.w - 16.).max(0.), 1.),
                    0.,
                    Paint::Solid(self.theme.stroke_subtle),
                );
                continue;
            }
            if !child.disabled
                && self.hovering(row)
                && (moved || self.left_pressed() || branch.selected.is_none())
            {
                branch.selected = Some(i);
            }
            self.push_clip(row, 0.);
            if self.menu_row(
                id2(key, 0x500 + i as u64),
                row,
                child,
                0.,
                branch.selected.map(|selected| selected == i),
                true,
            ) {
                choice = Some(i);
            }
            self.pop_clip();
        }
        self.pop_clip();
        self.p.pop_transform();
        self.p.pop_opacity();
        if let Some(index) = choice {
            self.popup_result = Some((popup.owner, branch.parent, Some(index)));
            self.popup_keyboard_row = None;
            self.anims.mark_active();
            false
        } else {
            self.branch = Some(branch);
            if back {
                self.back_to_root();
            }
            true
        }
    }
}
