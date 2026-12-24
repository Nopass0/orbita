//! Floating destinations for touch and desktop. A single pointer owns
//! the row. The floating lens previews a destination without navigating
//! until the contact ends inside the bar.
use super::*;

/// One destination in a floating navigation bar. A row can contain
/// labelled icons, just icons, or only text.
#[derive(Clone, Copy)]
pub struct Segment<'a> {
    label: &'a str,
    icon: Option<Icon>,
    icon_size: f32,
}

impl<'a> Segment<'a> {
    /// The caption also serves as a desktop tooltip in icon-only layouts.
    pub const fn new(label: &'a str, icon: Option<Icon>) -> Self {
        Self {
            label,
            icon,
            icon_size: 24.,
        }
    }

    /// Preferred artwork size in logical pixels. The hit area is unchanged.
    pub fn with_icon_size(mut self, side: f32) -> Self {
        self.icon_size = side.clamp(10., 36.);
        self
    }
}

struct Motion {
    position: f32,
    lift: f32,
    stretch: f32,
    pressed: bool,
    hovered: Option<usize>,
    changed: Option<usize>,
}

impl Ui {
    /// Draw a floating bar with a movable glass highlight. Returns the
    /// newly selected index on release or keyboard selection. No state
    /// change is reported for a canceled press or the current destination.
    pub fn liquid_segments(
        &mut self,
        key: Id,
        r: Rect,
        items: &[Segment<'_>],
        selected: usize,
    ) -> Option<usize> {
        let fill = self.theme.surface_base.with_alpha(0.79);
        self.liquid_segments_over(key, r, items, selected, fill)
    }

    /// A navigation bar using the supplied surface tint. The system
    /// controls opacity, refraction and reduced motion.
    pub fn liquid_segments_over(
        &mut self,
        key: Id,
        r: Rect,
        items: &[Segment<'_>],
        selected: usize,
        fill: Color,
    ) -> Option<usize> {
        let n = items.len();
        if n == 0
            || !r.w.is_finite()
            || !r.h.is_finite()
            || r.w < n as f32 * 9. + 10.
            || r.h < 18.
            || r.intersect(&self.screen()).is_empty()
        {
            return None;
        }
        let pad = (r.h * 0.068).clamp(2., 5.);
        let row = r.inset(pad);
        let width = row.w / n as f32;
        let motion = self.track_destinations(key, r, row, n, selected);
        let t = self.theme;
        let dark = t.mode == ThemeMode::Dark;
        let radius = r.h * 0.5;
        let optics = self.controls.liquid && self.look.blur > 0.001 && self.app_icons.depth > 0.002;
        let amount = if optics {
            (self.controls.transmission * self.app_icons.depth).clamp(0., 1.)
        } else {
            0.
        };
        let lens = amount * motion.lift;
        let white = Color::WHITE;
        self.p
            .shadow(r, radius, Shadow::new(0., 3., 13., 0., t.shadow.fade(0.16)));
        if optics && fill.a < 1. {
            self.lens(r, radius, fill);
        } else {
            self.p.rect_ex(
                r,
                Radii::all(radius),
                Paint::Solid(fill.with_alpha(1.)),
                1.,
                t.stroke_subtle,
            );
        }
        let thumb = motion.bounds(row, width);
        let cap = thumb.h * 0.5;
        let neutral = if dark {
            white.fade(0.14)
        } else {
            Color::BLACK.fade(0.085)
        };
        // Only the raised lens needs a second optical plane. Resting bars
        // share one backdrop with adjacent buttons and keep text sharp.
        if motion.lift > 0.01 {
            self.p.shadow(
                thumb,
                cap,
                Shadow::new(
                    0.,
                    2. + motion.lift * 2.,
                    9. + 4. * motion.lift,
                    0.,
                    Color::BLACK.fade(motion.lift * if dark { 0.25 } else { 0.145 }),
                ),
            );
        }
        self.p
            .rect(thumb, cap, Paint::Solid(neutral.fade(1. - lens.min(1.))));
        if lens > 0.015 {
            self.p.fresh_lenses();
            // The captured plane is filtered by the compositor. Keep type
            // in a separate, sharp focal plane. Move magnification and
            // lateral distortion continuously with the optical centre.
            let body = if dark { 0.54 } else { 0.67 };
            let top = fill.mix(white, if dark { 0.24 } else { 0.62 });
            self.p.lens(
                thumb,
                cap,
                [top.with_alpha(body * lens), fill.with_alpha(0.48 * lens)],
                lens,
            );
            self.p.stroke_rect(thumb, cap, 0.8, white.fade(0.26 * lens));
            self.p.fresh_lenses();
        }
        for (i, item) in items.iter().enumerate() {
            let slot = Rect::new(row.x + width * i as f32, row.y, width, row.h);
            let proximity = (1. - (i as f32 - motion.position).abs()).clamp(0., 1.);
            let active = (proximity * 1.6).min(1.);
            let hover = !self.touch && motion.hovered == Some(i) && !motion.pressed;
            let ink = t
                .ink
                .fade(if hover { 1. } else { 0.94 })
                .mix(t.accent_text.mix(t.ink, lens * if dark { 0.58 } else { 0.18 }), active);
            let lift = proximity * motion.lift;
            if hover && active == 0. {
                self.p.rect(
                    slot.inset(1.),
                    slot.h * 0.5,
                    Paint::Solid(t.ink.fade(0.045)),
                );
            }
            let towards = (motion.position - i as f32).clamp(-1., 1.);
            let offset = towards * lift * width.min(96.) * 0.18;
            let shifted = slot.translate(Vec2::new(offset, 0.));
            let compact = item.paint(self, shifted, ink, lift, active);
            if hover && compact && !item.label.is_empty() {
                self.show_tooltip(item.label, slot);
            }
        }
        if !self.touch && self.focus == Some(key) && !motion.pressed && !self.keys_taken {
            self.focus_ring(r, radius, 1.);
        }
        motion.changed
    }

    fn track_destinations(
        &mut self,
        key: Id,
        r: Rect,
        row: Rect,
        n: usize,
        selected: usize,
    ) -> Motion {
        let last = n - 1;
        let old = selected.min(last);
        let width = row.w / n as f32;
        let at = |x: f32| (((x - row.x) / width).max(0.) as usize).min(last);
        let hit = self.interact(key, r);
        if hit.pressed {
            self.control_origin = Some((key, self.mouse));
            if !self.touch {
                self.focus = Some(key);
            }
        } else if self.left_pressed() && self.focus == Some(key) {
            self.focus = None;
        }
        if hit.hovered || hit.down {
            self.cursor = CursorKind::Hand;
        }
        let mut next = old;
        let keyboard = self.focus == Some(key)
            && !self.keys_taken
            && self.popup.is_none()
            && !self.input.mods.ctrl
            && !self.input.mods.alt
            && !self.input.mods.logo;
        let canceled = self.input.pressed(Key::Escape) || self.panning();
        if canceled && self.active == Some(key) {
            self.active = None;
            self.control_origin = None;
        }
        if keyboard && !hit.down {
            if self.input.pressed(Key::Escape) {
                self.focus = None;
            } else if self.input.pressed(Key::Left) {
                next = old.saturating_sub(1);
            } else if self.input.pressed(Key::Right) {
                next = (old + 1).min(last);
            } else if self.input.pressed(Key::Home) {
                next = 0;
            } else if self.input.pressed(Key::End) {
                next = last;
            }
            if next != old {
                self.keys_taken = true;
            }
        }
        let origin = self
            .control_origin
            .filter(|&(owner, _)| owner == key && self.active == Some(key));
        let from = origin.map_or(self.mouse, |(_, start)| start);
        let delta = self.mouse.sub(from);
        let direct = delta.x.abs() > 4. && delta.x.abs() > delta.y.abs() * 0.66;
        let pressed = hit.down
            && self.active == Some(key)
            && r.inset_xy(-row.h * 0.5, -row.h * 0.5).contains(self.mouse);
        let dragging = pressed && direct;
        if hit.clicked && origin.is_some() && !canceled {
            next = at(self.mouse.x);
        }
        let turning = next != old;
        let target = if dragging {
            // The carrier follows the pointer at input rate. A small
            // elastic extension at the ends never selects another item.
            let x = (self.mouse.x - row.x) / width - 0.5;
            let bound = x.clamp(0., last as f32);
            bound + (x - bound).clamp(-0.5, 0.5) * 0.22
        } else if pressed {
            at(from.x) as f32
        } else {
            next as f32
        };
        let animated = self.controls.liquid && self.look.animations;
        let time = if animated {
            self.controls.duration * 0.625
        } else {
            0.
        };
        let position = self
            .anim(
                id2(key, 0x9b20),
                target,
                if dragging { 0. } else { time },
                Ease::Settle,
            )
            .clamp(-0.11, last as f32 + 0.11);
        let stretch = if animated {
            (target - position).abs().min(1.)
        } else {
            0.
        };
        let raise_id = id2(key, 0x9b21);
        if turning && animated && time > 0. {
            let now = self.anims.get(raise_id, self.now).unwrap_or(0.);
            self.anims
                .start(raise_id, now.max(0.75), 0., time, Ease::Soft, self.now);
        }
        let lift = self
            .anim(
                raise_id,
                if pressed && animated { 1. } else { 0. },
                if pressed { time * 0.60 } else { time },
                Ease::Soft,
            )
            .clamp(0., 1.);
        Motion {
            position,
            lift: lift.max(stretch * 0.72),
            stretch,
            pressed,
            hovered: hit.hovered.then(|| at(self.mouse.x)),
            changed: turning.then_some(next),
        }
    }
}

impl Motion {
    fn bounds(&self, row: Rect, pitch: f32) -> Rect {
        let center = row.x + (self.position + 0.5) * pitch;
        let h = row.h * (1. + self.lift * 0.27);
        let extension = (pitch * 0.16).min(row.h * 0.24);
        let w = pitch + extension * (self.lift + 0.62 * self.stretch);
        Rect::new(center - w * 0.5, row.center().y - h * 0.5, w, h)
    }
}

impl Segment<'_> {
    fn paint(&self, ui: &mut Ui, slot: Rect, ink: Color, lift: f32, active: f32) -> bool {
        let has_icon = self.icon.is_some();
        let stacked = has_icon && !self.label.is_empty() && slot.h >= 42. && slot.w >= 42.;
        let gap = 4.;
        let mut font = if stacked {
            tokens::TextStyle {
                size: 11.,
                line: 14.,
                tracking: -0.06,
                ..text::LABEL_SM
            }
        } else {
            text::LABEL_13
        };
        let label_width = ui.p.measure(&font, self.label);
        let preferred = if stacked {
            self.icon_size.min(slot.h * 0.5)
        } else {
            self.icon_size.min(19.).min(slot.h - 3.)
        };
        let inline = has_icon
            && !self.label.is_empty()
            && !stacked
            && slot.w >= label_width + preferred + gap + 15.;
        let compact = has_icon && !stacked && !inline;
        let center = slot.center();
        if lift > 0.001 {
            ui.p.push_transform(center, 1. + 0.124 * lift, Vec2::new(0., -0.35 * lift));
        }
        let content = if stacked {
            slot.center_box(slot.w, (preferred + 16.).min(slot.h))
        } else {
            slot
        };
        let mut caption = content;
        if let Some(icon) = self.icon {
            let figure = if stacked {
                let (art, text) = content.split_top(preferred);
                caption = text;
                art
            } else if inline {
                let (art, text) = content
                    .center_box(label_width + preferred + gap, slot.h)
                    .split_left(preferred + gap);
                caption = text;
                art.split_left(preferred).0
            } else {
                content
            };
            let side = preferred.min(figure.w - 1.).max(1.);
            ui.icon_w(
                icon,
                figure.center_box(side, side),
                ink,
                1.07 + active * 0.095,
            );
        }
        if !compact && !self.label.is_empty() {
            if !inline {
                caption = caption.inset_xy(2., 0.);
                font.size *= (caption.w / label_width.max(1.)).clamp(0.86, 1.);
            }
            ui.p.text_in(caption, &font, self.label, ink, 0.5);
        }
        if lift > 0.001 {
            ui.p.pop_transform();
        }
        compact
    }
}

#[cfg(test)]
mod tests;
