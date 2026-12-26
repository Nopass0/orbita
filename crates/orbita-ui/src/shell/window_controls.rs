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

impl super::Desktop {
    /// Whether a title bar owns the current pointer capture. Its absolute
    /// position is also applied on release. File drags, resize handles and
    /// application controls are deliberately excluded.
    pub fn dragging_window(&self) -> bool {
        self.ui.active.is_some_and(|active|
            self.windows.iter().any(|w| !w.closing && active == id2(super::win_key(w.id, 10), 4)))
    }
}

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

/// Visual feedback has separate tracks for approach and pressure. The
/// caller always hit-tests the original rectangle and handles clicks now,
/// including when a transition is reversed, disabled or still in progress.
pub(super) struct Motion {
    pub hover: f32,
    pub press: f32,
}

pub(super) fn motion(ui: &mut Ui, key: Id, resp: Resp, selected: bool, duration: f32) -> Motion {
    let on = selected || resp.hovered || resp.down;
    let hover = ui.anim(id2(key, 0x40), if on { 1. } else { 0. }, duration, Ease::Out);
    let contact = if resp.down { (duration * 0.5).min(0.08) } else { duration };
    let press = ui.anim(id2(key, 0x41), if resp.down { 1. } else { 0. }, contact, Ease::Out);
    Motion { hover, press }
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
    let Motion { hover, press } = motion(ui, id, response, false, style.duration);
    let inset = (style.pressed - style.padding) * press;
    let fill = base.mix(pressed, press);
    if hover > 0.001 {
        ui.p.rect(bounds.inset(style.padding + inset), style.radius, Paint::Solid(fill.fade(hover)));
    }
    let glyph_size = 16. + hover - inset;
    let mut ink = ui.theme.ink_muted.mix(ink, hover);
    if close && hover > 0. && hover < 1. && ui.theme.mode == ThemeMode::Light {
        ink = crate::tokens::on_surface(ink, ui.theme.surface_base.mix(fill, hover));
    }
    ui.icon(glyph, bounds.center_box(glyph_size, glyph_size), ink);
    response
}

/// One action per registered button, with independent hover and press states.
pub(super) fn group(ui: &mut Ui, style: super::design::ControlStyle, base: Id, actions: &[usize], slot: Rect, dots: bool, maximized: bool) -> Option<usize> {
    let mut clicked = None;
    for (i,&action) in actions.iter().enumerate() {
        let key = crate::ui::id2(base, action as u64 + 1);
        let r = Rect::new(slot.x + slot.w * i as f32, slot.y, slot.w - 2., slot.h);
        let (symbol,color) = match action {
            0 => (Icon::IMinus,0xffbd38),
            1 => (if maximized { Icon::IRestore } else { Icon::IMax },0x32c862),
            _ => (Icon::IClose,0xff625a),
        };
        let resp = if dots {
            let resp = ui.interact(key,r);
            let Motion { hover, press } = motion(ui, key, resp, false, style.duration);
            let side = 14. + hover * 2. - press * 4.;
            let fill = Color::rgb_hex(color).mix(Color::BLACK, press * 0.12);
            ui.p.rect(r.center_box(side, side), side * 0.5, Paint::Solid(fill));
            if hover > 0.001 {
                let glyph = 11. - press;
                ui.icon(symbol, r.center_box(glyph, glyph), Color::BLACK.fade(0.74 * hover));
            }
            resp
        } else {
            button(ui,style,key,r,symbol)
        };
        if resp.clicked { clicked = Some(action); }
    }
    clicked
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
    fn title_capture_applies_a_final_delta_on_release_but_controls_never_count_as_motion() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.welcomed = true;
        d.settings.look.animations = false;
        d.open(AppKind::Files, None);
        let rect = d.windows[0].rect;
        for (i, (x, buttons, dragging)) in [
            (96., 0, false), (96., MouseButtons::LEFT, true), (112., 0, false),
            (rect.w - 10., MouseButtons::LEFT, false),
        ].into_iter().enumerate() {
            d.frame(&FrameInput {
                width: 1280, height: 800, scale: 1., time: 10. + i as f64,
                mouse: Some(Vec2::new(rect.x + x, rect.y + 23.)),
                buttons: MouseButtons(buttons), ..Default::default()
            });
            assert_eq!(d.dragging_window(), dragging);
        }
        assert_eq!(d.windows[0].rect.x, rect.x + 16.);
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

#[cfg(test)]
mod placement;
