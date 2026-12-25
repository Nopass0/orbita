//! Shared material for command bars above the on-screen keyboard.
//! The bars group related commands but retain their original hit targets.
//! A row ends the previous layer once, irrespective of the group count.
use super::*;

impl Ui {
    pub(crate) fn accessory_depth(&self, requested: f32) -> f32 {
        if self.touch && self.controls.liquid {
            requested * self.app_icons.depth * self.controls.transmission
        } else {
            0.
        }
    }

    pub(crate) fn accessory_group(&mut self, bounds: Rect, paper: Color, depth: f32) {
        if depth <= 0.002 || bounds.w < 22. || bounds.h < 24. {
            return;
        }
        let face = bounds.inset_xy(2., 2.);
        let radius = face.h.min(face.w) * 0.5;
        // A light return from the opposite edge makes the keys legible
        // over a dark document while retaining the application's tint.
        let base = paper.mix(
            self.theme.ink,
            if paper.luma() < 0.50 { 0.11 } else { 0.065 },
        );
        let upper = base.mix(Color::WHITE, 0.09).with_alpha(1. - depth * 0.33);
        let lower = base
            .mix(self.theme.accent, 0.045)
            .with_alpha(1. - depth * 0.12);
        self.p.lens(face, radius, [upper, lower], depth);
        self.p.shadow(
            face,
            radius,
            Shadow::new(
                0.,
                2.,
                6.,
                -1.,
                Color::rgb_hex(0x050d21).with_alpha(0.16 * depth),
            ),
        );
    }

    /// Animate the glyph independently of its hit box. No animation track
    /// is necessary for a static layout or a reduced motion preference.
    pub(crate) fn accessory_contact(&mut self, key: u64, slot: Rect, down: bool) -> f32 {
        if !self.look.animations {
            return if down { 1. } else { 0. };
        }
        let level = self.anim(
            id2(key, 0xffe3),
            if down { 1. } else { 0. },
            self.controls.duration * if down { 0.24 } else { 0.92 },
            if down { Ease::Out } else { Ease::Settle },
        );
        // Narrow landscape rows and reordered layouts use the same easing.
        if slot.w < 12. { 0. } else { level }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adjacent_glass_controls_share_capture_and_can_be_disabled() {
        let mut ui = Ui::new();
        ui.touch = true;
        ui.controls.liquid = true;
        ui.app_icons.depth = 0.8;
        let amount = ui.accessory_depth(0.92);
        assert!(amount > 0.);
        ui.p.begin_frame(480, 1040, 1., Color::BLACK);
        ui.p.fresh_lenses();
        for (x, width) in [(8., 144.), (320., 150.)] {
            ui.accessory_group(Rect::new(x, 890., width, 48.), Color::WHITE, amount);
        }
        let frame = ui.p.end_frame();
        assert_eq!(frame.batches.iter().filter(|b| b.capture != 0).count(), 1);
        ui.touch = false;
        assert_eq!(ui.accessory_depth(1.), 0.);
        ui.touch = true;
        ui.controls.liquid = false;
        assert_eq!(ui.accessory_depth(1.), 0.);
        ui.controls.liquid = true;
        ui.app_icons.depth = 0.;
        assert_eq!(ui.accessory_depth(1.), 0.);
    }
}
