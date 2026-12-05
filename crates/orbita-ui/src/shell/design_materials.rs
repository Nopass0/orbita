//! Apply compiled stock material regions without parsing or allocating per frame.

use crate::apps::AppKind;
use crate::color::Color;
use crate::design::{Material, Sources, WindowDesign, WindowStyle};
use crate::geom::{Radii, Rect};
use crate::gfx::{Paint, Shadow};
use crate::tokens::ThemeMode;
use crate::ui::Ui;

const FILES: Sources<'static> = Sources {
    html: include_str!("../../designs/files/layout.html"),
    dark_css: include_str!("../../designs/files/dark.css"),
    light_css: include_str!("../../designs/files/light.css"),
};
const CALC: Sources<'static> = Sources {
    html: include_str!("../../designs/calculator/layout.html"),
    dark_css: include_str!("../../designs/calculator/dark.css"),
    light_css: include_str!("../../designs/calculator/light.css"),
};

/// Shared geometry for the stock Files navigation and its controls.
pub(crate) const FILES_SIDEBAR_WIDTH: f32 = 212.0;

pub(super) struct StockDesigns {
    files: Option<WindowDesign>,
    calculator: Option<WindowDesign>,
}

impl StockDesigns {
    pub(super) fn load() -> Self {
        Self {
            files: WindowDesign::compile(FILES, &["window.close", "files.up"]).ok(),
            calculator: WindowDesign::compile(CALC, &["window.close", "calculator.clear"]).ok(),
        }
    }

    pub(super) fn style(&self, kind: AppKind, theme: ThemeMode) -> Option<WindowStyle> {
        let design = match kind {
            AppKind::Files => self.files.as_ref(),
            AppKind::Calculator => self.calculator.as_ref(),
            _ => None,
        }?;
        Some(design.style(theme == ThemeMode::Light))
    }
}

// Each region owns only its outer corners. At settled opacity the stock
// Calculator's two identical regions can share one opaque primitive.
pub(super) fn paint(ui: &mut Ui, bounds: Rect, radius: f32, style: WindowStyle, shadow: Option<Shadow>) {
    if let Some(shadow) = shadow {
        ui.p.shadow(bounds, radius, shadow);
    }
    if style.sidebar.is_none() && style.titlebar == style.content {
        material(ui, bounds, Radii::all(radius), style.content);
        return;
    }
    let (bar, body) = bounds.split_top(super::WINDOW_BAR_H);
    material(ui, bar, Radii { tl: radius, tr: radius, bl: 0.0, br: 0.0 }, style.titlebar);
    if let Some(sidebar) = style.sidebar {
        let (nav, content) = body.split_left(FILES_SIDEBAR_WIDTH);
        material(ui, nav, Radii { tl: 0.0, tr: 0.0, bl: radius, br: 0.0 }, sidebar);
        material(ui, content, Radii { tl: 0.0, tr: 0.0, bl: 0.0, br: radius }, style.content);
    } else {
        material(ui, body, Radii { tl: 0.0, tr: 0.0, bl: radius, br: radius }, style.content);
    }
}

fn material(ui: &mut Ui, bounds: Rect, corners: Radii, material: Material) {
    if bounds.is_empty() {
        return;
    }
    match material {
        Material::Solid(rgb) => ui.p.rect(bounds, corners, Paint::Solid(Color::rgb_hex(rgb))),
        Material::Glass => {
            let style = ui.menu_style();
            ui.p.glass(bounds, corners, &style, &[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::Kind;
    use crate::{Desktop, FrameInput, system::DemoSystem};

    #[test]
    fn desktop_draws_only_files_navigation_as_glass_in_both_themes() {
        for (theme, rgb) in [(ThemeMode::Dark, 0x1f1f1f), (ThemeMode::Light, 0xf5f5f5)] {
            let mut desktop = Desktop::new(DemoSystem::boxed());
            desktop.settings.mode = theme;
            desktop.settings.look.animations = false;
            for kind in [AppKind::Files, AppKind::Calculator] {
                desktop.open(kind, None);
            }
            let files = desktop.windows[0].rect;
            let calc = desktop.windows[1].rect;
            let (titlebar, body) = files.split_top(super::super::WINDOW_BAR_H);
            let (nav, content) = body.split_left(FILES_SIDEBAR_WIDTH);
            let frame = desktop.frame(&FrameInput { width: 1280, height: 800, scale: 1.0, time: 20.0, ..Default::default() });
            let coords = |rect: Rect| [rect.x, rect.y, rect.w, rect.h];
            let opaque = Color::rgb_hex(rgb).to_array();
            for region in [titlebar, content, calc] {
                assert!(frame.instances.iter().any(|i| i.rect == coords(region) && i.params[0] == Kind::Rect as u32 as f32 && i.color0 == opaque), "{theme:?}: {region:?}");
            }
            assert_eq!(frame.instances.iter().filter(|i| i.rect == coords(nav) && i.params[0] == Kind::Backdrop as u32 as f32).count(), 1);
            for region in [files, titlebar, content, calc] {
                assert!(!frame.instances.iter().any(|i| i.rect == coords(region) && i.params[0] == Kind::Backdrop as u32 as f32));
            }
        }
    }
}
