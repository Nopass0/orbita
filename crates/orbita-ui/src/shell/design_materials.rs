//! Apply compiled stock material regions without parsing or allocating per frame.

use alloc::{format, string::String, vec::Vec};
use crate::apps::AppKind;
use crate::color::Color;
use crate::design::{MAX_DOCUMENT, Material, Sources, WindowDesign, WindowStyle};
use crate::geom::{Radii, Rect};
use crate::gfx::{Paint, Shadow};
use crate::system::SystemPort;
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

const FILES_PATHS: [&str; 3] = [
    "/system/ui/apps/files/layout.html",
    "/system/ui/apps/files/dark.css",
    "/system/ui/apps/files/light.css",
];
const CALC_PATHS: [&str; 3] = [
    "/system/ui/apps/calculator/layout.html",
    "/system/ui/apps/calculator/dark.css",
    "/system/ui/apps/calculator/light.css",
];
const PILOTS: [AppKind; 2] = [AppKind::Files, AppKind::Calculator];

/// Returns the pilot application for one exact system design path.
pub(crate) fn saved_target(path: &str) -> Option<AppKind> {
    if FILES_PATHS.contains(&path) {
        Some(AppKind::Files)
    } else if CALC_PATHS.contains(&path) {
        Some(AppKind::Calculator)
    } else {
        None
    }
}

/// Reads at most one byte beyond the upper limit to distinguish oversized files.
pub(crate) fn read_design_file(sys: &mut dyn SystemPort, path: &str) -> Result<Option<Vec<u8>>, String> {
    let bytes = sys.read_file_prefix(path, MAX_DOCUMENT + 1)?;
    if bytes.as_ref().is_some_and(|data| data.len() > MAX_DOCUMENT) {
        return Err(format!("Файл оформления превышает {MAX_DOCUMENT} байт"));
    }
    Ok(bytes)
}

fn source<'a>(data: &'a Option<Vec<u8>>, fallback: &'static str) -> Result<&'a str, String> {
    match data {
        None => Ok(fallback),
        Some(data) => core::str::from_utf8(data)
            .map_err(|_| String::from("Файл оформления не в UTF-8")),
    }
}

/// Shared geometry for the stock Files navigation and its controls.
pub(crate) const FILES_SIDEBAR_WIDTH: f32 = 212.0;

pub(super) struct StockDesigns {
    files: Option<WindowDesign>,
    calculator: Option<WindowDesign>,
}

impl StockDesigns {
    pub(super) fn load(sys: &mut dyn SystemPort) -> Self {
        let mut designs = Self {
            files: WindowDesign::compile(FILES, &["window.close", "files.up"]).ok(),
            calculator: WindowDesign::compile(CALC, &["window.close", "calculator.clear"]).ok(),
        };
        for kind in PILOTS {
            // A broken override must not prevent the desktop from opening.
            let _ = designs.reload(kind, sys);
        }
        designs
    }

    pub(super) fn reload(&mut self, kind: AppKind, sys: &mut dyn SystemPort) -> Result<(), String> {
        let (slot, stock, paths, actions, sidebar) = match kind {
            AppKind::Files => (&mut self.files, FILES, FILES_PATHS, ["window.close", "files.up"], true),
            AppKind::Calculator => (&mut self.calculator, CALC, CALC_PATHS, ["window.close", "calculator.clear"], false),
            _ => return Err(String::from("Нет изменяемого дизайна для этого окна")),
        };
        let read = |sys: &mut dyn SystemPort, path| read_design_file(sys, path);
        let html = read(sys, paths[0])?;
        let dark_css = read(sys, paths[1])?;
        let light_css = read(sys, paths[2])?;
        let sources = Sources {
            html: source(&html, stock.html)?,
            dark_css: source(&dark_css, stock.dark_css)?,
            light_css: source(&light_css, stock.light_css)?,
        };
        let next = WindowDesign::compile(sources, &actions)
            .map_err(|e| format!("Неверное оформление: {e:?}"))?;
        if next.style(false).sidebar.is_some() != sidebar {
            return Err(String::from("Оформление не соответствует структуре встроенного окна"));
        }
        *slot = Some(next);
        Ok(())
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

    #[test]
    #[cfg(feature = "system")]
    fn saves_into_running_desktop_and_rejects_invalid_design_atomically() {
        use crate::input::{Key, KeyEvent, Modifiers};

        let mut sys = DemoSystem::boxed();
        sys.mkdir("/system/ui/apps/calculator").unwrap();
        let path = CALC_PATHS[1];
        let valid = "#titlebar { background-color: #102030; } #content { background-color: #102030; }";
        sys.write_file(path, CALC.dark_css.as_bytes()).unwrap();
        let mut desktop = Desktop::new(sys);
        desktop.settings.look.animations = false;
        let calculator = desktop.open(AppKind::Calculator, None);
        let editor = desktop.open(AppKind::Editor, Some(path));
        let mode = ThemeMode::Dark;
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        let save = |desktop: &mut Desktop, text: &str, now| {
            let frame = FrameInput {
                width: 1280, height: 800, scale: 1.0, time: now, mods: ctrl,
                keys: alloc::vec![
                    KeyEvent { key: Key::Char('a'), mods: ctrl, down: true },
                    KeyEvent { key: Key::Char('s'), mods: ctrl, down: true },
                ],
                text: String::from(text), ..Default::default()
            };
            desktop.frame(&frame);
        };
        save(&mut desktop, valid, 20.0);
        assert_eq!(desktop.stock_designs.style(AppKind::Calculator, mode).unwrap().content, Material::Solid(0x102030));
        assert_eq!(desktop.focused, Some(editor));
        assert_eq!(desktop.windows.len(), 2);
        assert!(desktop.windows.iter().any(|w| w.id == calculator));
        assert_eq!(desktop.sys.read_file(path).unwrap(), valid.as_bytes());

        let invalid = "#content { background-color: #884422; }";
        save(&mut desktop, invalid, 21.0);
        assert_eq!(desktop.stock_designs.style(AppKind::Calculator, mode).unwrap().content, Material::Solid(0x102030));
        assert_eq!(desktop.focused, Some(editor));
        assert_eq!(desktop.sys.read_file(path).unwrap(), invalid.as_bytes());
        assert!(desktop.notices.iter().any(|n| n.status == crate::shell::Status::Warning));
        assert_eq!(saved_target("/home/user/dark.css"), None);

        desktop.sys.write_file(path, &alloc::vec![b' '; MAX_DOCUMENT + 1]).unwrap();
        assert!(read_design_file(desktop.sys.as_mut(), path).is_err());
        assert!(desktop.stock_designs.reload(AppKind::Calculator, desktop.sys.as_mut()).is_err());
        assert_eq!(desktop.stock_designs.style(AppKind::Calculator, mode).unwrap().content, Material::Solid(0x102030));
        let rebooted = Desktop::new(desktop.sys);
        assert_eq!(rebooted.stock_designs.style(AppKind::Calculator, mode).unwrap().content, Material::Solid(0x1f1f1f));
    }
}
