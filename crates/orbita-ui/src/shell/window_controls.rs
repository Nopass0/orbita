//! Shared window chrome: opaque glyph backplates without extra blur.

use crate::{
    color::Color,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    anim::Ease,
    tokens::ThemeMode,
    ui::{Id, Resp, Ui, id2},
};

/// Computes opaque background and glyph colors for a window control.
///
/// `mode: ThemeMode` selects dark/light semantics, `close: bool` selects
/// the destructive hover treatment, and `response: Resp` carries mouse state.
/// Returns `(background, glyph)` in sRGB. For example, a resting Close uses
/// the same palette as a resting Maximize; a held Close uses a deeper red.
fn colors(mode: ThemeMode, close: bool, response: Resp) -> (Color, Color) {
    let (bg, fg) = if close && (response.hovered || response.down) {
        (if response.down { 0x841c30 } else { 0xa5243a }, 0xffffff)
    } else {
        match mode {
            ThemeMode::Dark => (
                if response.down { 0x495768 } else if response.hovered { 0x3d4957 } else { 0x27303b },
                0xf5f7fa,
            ),
            ThemeMode::Light => (
                if response.down { 0xc1cfe0 } else if response.hovered { 0xd6e2ef } else { 0xeaf1f8 },
                0x17283b,
            ),
        }
    };
    (Color::rgb_hex(bg), Color::rgb_hex(fg))
}

/// Draws and tracks a minimize, maximize/restore, or close button.
///
/// `ui: &mut Ui` supplies the active theme and input layer; `id: Id` and
/// `bounds: Rect` retain the caller's identity and hit target. `glyph: Icon`
/// is centered in that target. Returns the ordinary interaction response:
/// for example, the caller may close its window only when `clicked` is true.
pub(super) fn button(ui: &mut Ui, style: super::design::ControlStyle, id: Id, bounds: Rect, glyph: Icon) -> Resp {
    let response = ui.interact(id, bounds);
    let close = glyph == Icon::IClose;
    let (base, ink) = colors(ui.theme.mode, close, Resp { hovered: true, down: false, ..response });
    let (pressed, _) = colors(ui.theme.mode, close, Resp { down: true, ..response });
    let hover = ui.anim(id2(id, 0x40), if response.hovered || response.down { 1. } else { 0. },
        style.duration, Ease::Soft);
    let press = ui.anim(id2(id, 0x41), if response.down { 1. } else { 0. }, style.duration, Ease::Out);
    let inset = (style.pressed - style.padding) * press;
    if hover > 0.001 {
        ui.p.rect(bounds.inset(style.padding + inset), style.radius, Paint::Solid(base.mix(pressed, press).fade(hover)));
    }
    let glyph_size = 16. - inset;
    ui.icon(glyph, bounds.center_box(glyph_size, glyph_size), ui.theme.ink_muted.mix(ink, hover));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Desktop, FrameInput, apps::AppKind, geom::Vec2, input::MouseButtons, system::DemoSystem};

    fn luminance(color: Color) -> f32 {
        let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { libm::powf((v + 0.055) / 1.055, 2.4) };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    #[test]
    fn title_control_glyphs_keep_contrast_across_themes_and_pointer_states() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for close in [false, true] {
                for response in [
                    Resp::default(),
                    Resp { hovered: true, ..Default::default() },
                    Resp { hovered: true, down: true, ..Default::default() },
                    Resp { down: true, ..Default::default() },
                ] {
                    let (bg, fg) = colors(mode, close, response);
                    assert_eq!((bg.a, fg.a), (1.0, 1.0));
                    let (a, b) = (luminance(bg), luminance(fg));
                    assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn existing_titlebar_hit_target_closes_the_window() {
        let mut desktop = Desktop::new(DemoSystem::boxed());
        desktop.welcomed = true; // Keep the startup toast out of the tested hit target.
        desktop.settings.look.animations = false;
        desktop.open(AppKind::Files, None);
        let w = desktop.windows[0].rect;
        let mouse = Some(Vec2::new(w.right() - 26.0, w.y + 23.0));
        for (time, buttons) in [(10.0, 0), (11.0, MouseButtons::LEFT), (12.0, 0)] {
            desktop.frame(&FrameInput {
                width: 1280, height: 800, scale: 1.0, time, mouse,
                buttons: MouseButtons(buttons), ..Default::default()
            });
        }
        assert!(desktop.windows.iter().all(|w| w.closing));
    }
}
