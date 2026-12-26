//! Desktop window materials. Keep the web viewport, previews and document
//! surfaces opaque. Only the app's native controls and the navigation rail
//! may sample the desktop behind them.
use super::{App, Color, Look, Paint, Rect, ThemeMode, Ui, skin, window_shadow};
use crate::gfx::GlassStyle;

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub bounds: Rect,
    pub title: f32,
    pub tab_room: f32,
    pub radius: f32,
    pub focus: f32,
    pub maximized: bool,
    pub grain: Option<f32>,
}

/// A zero glass setting, disabled blur or an explicit 100% fill always
/// selects the cheap, fully opaque path. Light surfaces need a little more
/// tint to keep dark glyphs legible over dark windows and wallpapers.
fn opacity(design: f32, mode: ThemeMode, look: Look) -> f32 {
    let amount = (look.glass.min(100) as f32 / 100.) * look.blur.clamp(0., 1.);
    let contrast = if mode == ThemeMode::Light { 0.81 } else { 1. };
    1. - (1. - design) * amount * contrast
}

impl Frame {
    pub(super) fn paint(self, ui: &mut Ui, app: &App, skin: skin::Style) {
        let t = ui.theme;
        let r = self.bounds;
        let rad = self.radius;
        let shadow = window_shadow(t.mode, self.focus);
        let mut style = ui.layer_style();
        style.border = t.stroke_subtle.mix(t.stroke_default, self.focus);
        style.saturate = 1.04 + 0.12 * self.focus;
        if let Some(grain) = self.grain {
            style.noise = grain;
        }
        ui.window_glass = false;
        let Some((paper, sidebar, tint)) = app.material(ui, r.w) else {
            let base = t
                .surface_raised
                .mix(t.surface_base, 0.69 + self.focus * 0.31);
            if self.maximized {
                ui.p.rect(r, 0., Paint::Solid(base));
            } else {
                let alpha = opacity(skin.window_opacity, t.mode, ui.look);
                style.fill = base.with_alpha(alpha);
                if alpha == 1. {
                    style.blur = 0.;
                }
                ui.p.glass(r, rad, &style, &[shadow]);
            }
            return;
        };
        if !self.maximized {
            ui.p.shadow(r, rad, shadow);
        }

        let mut title = self.title;
        let mut solid = skin.window_opacity >= 1.;
        if let App::Browser(browser) = app {
            let body = r.split_top(title).1;
            match browser.toolbar_underlay(ui, body, self.tab_room, title > 0.) {
                Some(h) => title += h,
                None => solid = true,
            }
        }
        let header_alpha = if solid {
            1.
        } else {
            opacity(skin.header_opacity, t.mode, ui.look)
        };
        let rail_alpha = if solid {
            1.
        } else {
            opacity(tint, t.mode, ui.look)
        };
        let has_header = title > 0. && header_alpha < 1.;
        let has_rail = sidebar > 0. && rail_alpha < 1.;
        if !has_header && !has_rail {
            ui.p.rect(r, rad, Paint::Solid(paper));
        } else {
            // The tab strip and toolbar use the same snapshot. Extending
            // the capture to the full window would also resample the page
            // whenever a tab moves or a download makes progress.
            ui.push_clip(r, rad);
            let (header, body) = r.split_top(title.min(r.h));
            let (rail, content) = body.split_left(sidebar.min(body.w));
            if has_header {
                ui.window_glass = true;
                band(ui, header, paper.with_alpha(header_alpha), style);
            } else if header.h > 0. {
                ui.p.rect(header, 0., Paint::Solid(paper));
            }
            if has_rail {
                band(ui, rail, t.surface_base.with_alpha(rail_alpha), style);
            } else if sidebar > 0. {
                ui.p.rect(rail, 0., Paint::Solid(t.surface_base));
            }
            ui.p.rect(content, 0., Paint::Solid(paper));
            ui.pop_clip();
        }
        if !self.maximized {
            ui.p.stroke_rect(r, rad, 1., style.border);
            if has_header {
                ui.p.inset_highlight(r, rad, style.highlight.fade(0.53));
            }
        }
    }
}

fn band(ui: &mut Ui, rect: Rect, fill: Color, mut style: GlassStyle) {
    style.fill = fill;
    style.highlight = Color::TRANSPARENT;
    style.border = Color::TRANSPARENT;
    style.noise *= 0.46;
    ui.p.glass(rect, 0., &style, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_strength_is_continuous_and_obeys_solid_overrides() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let mut previous = 1.;
            for strength in 0..=100 {
                let look = Look {
                    glass: strength,
                    ..Look::default()
                };
                let a = opacity(0.54, mode, look);
                assert!((0.54..=previous).contains(&a));
                assert_eq!(a == 1., strength == 0);
                assert_eq!(opacity(1., mode, look), 1.);
                assert_eq!(opacity(0.54, mode, Look { blur: 0., ..look }), 1.);
                previous = a;
            }
            assert!(previous < 0.65);
        }
    }
}
