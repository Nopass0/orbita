//! Live sRGB controls shared by the desktop inspector and the phone sheet.
use super::*;
use crate::tokens::AccentChoice;

impl Ui {
    pub(crate) fn spectrum(&mut self, key: Id, area: Rect, choice: &mut AccentChoice) {
        let theme = Theme::for_mode(self.theme.mode);
        let (mut hue, mut saturation) = choice.coordinates(&theme);
        for row in 0..2 {
            let hit = id2(key, row + 1);
            let slot = Rect::new(
                area.x,
                area.y + area.h * 0.5 * row as f32,
                area.w,
                area.h * 0.5,
            );
            let plate = slot.center_box(area.w, 26.).snap();
            let track = plate.inset_xy(13., 2.);
            let mut value = if row == 0 {
                hue as f32 / 360.
            } else {
                saturation as f32 / 100.
            };
            let (response, changed) = self.slider_value(hit, track, &mut value);
            if changed {
                if row == 0 {
                    hue = (value * 360. + 0.5) as u16;
                } else {
                    saturation = (value * 100. + 0.5) as u8;
                }
                *choice = AccentChoice::Spectrum { hue, saturation };
            }
            let color = |degree, s| {
                AccentChoice::Spectrum {
                    hue: degree,
                    saturation: s,
                }
                .swatch(&theme)
            };
            let sample = |degree| color(degree, 100);
            // Use integer seams, including on small phones. Preserve both red endpoints.
            let count = if row == 0 { 6 } else { 1 };
            for i in 0..count {
                let a = libm::roundf(plate.w * i as f32 / count as f32);
                let b = libm::roundf(plate.w * (i + 1) as f32 / count as f32);
                let cell = Rect::new(plate.x + a, plate.y, b - a, plate.h);
                let l = if i == 0 { 13. } else { 0. };
                let r = if i + 1 == count { 13. } else { 0. };
                let paint = if row == 0 {
                    Paint::linear(90., sample(i * 60), sample((i + 1) * 60))
                } else {
                    Paint::linear(90., Color::WHITE, sample(hue))
                };
                self.p.rect(
                    cell,
                    Radii {
                        tl: l,
                        bl: l,
                        tr: r,
                        br: r,
                    },
                    paint,
                );
            }
            self.p.stroke_rect(plate, 13., 1., Color::WHITE.fade(0.24));
            let press = self.hover_t(hit, response.down);
            let size = 24. + 7. * press;
            let thumb = Rect::new(
                track.x + track.w * value - size * 0.5,
                track.center().y - size * 0.5,
                size,
                size,
            );
            self.p.shadow(
                thumb,
                size * 0.5,
                Shadow::new(0., 1.5, 5., 0., Color::hex(0x07112a99)),
            );
            let fill = if row == 0 {
                sample(hue)
            } else {
                color(hue, saturation)
            };
            self.p.rect_ex(
                thumb,
                (size * 0.5).into(),
                Paint::Solid(fill),
                3.,
                Color::WHITE,
            );
        }
    }
}
