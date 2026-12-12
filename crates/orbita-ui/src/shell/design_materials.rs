//! Apply compiled stock material regions without parsing or allocating per frame.

use alloc::{format, string::String, vec::Vec};
use crate::apps::AppKind;
use crate::color::Color;
use crate::design::{DEFAULT_SIDEBAR_WIDTH, Region, MAX_DOCUMENT, Material, Sources, WindowDesign, WindowStyle};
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

mod snapshot;
use snapshot::{MAX_SNAPSHOT, Snapshot};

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

/// Restore one validated source only when a bounded read shows a difference.
/// A failed probe must not be mistaken for absence or permission to replace.
fn restore_source(sys: &mut dyn SystemPort, path: &str, expected: &str) -> Result<bool, String> {
    if sys.read_file_prefix(path, expected.len() + 1)?.as_deref() == Some(expected.as_bytes()) {
        return Ok(false);
    }
    let (parent, _) = path.rsplit_once('/')
        .ok_or_else(|| String::from("Нет каталога файла оформления"))?;
    sys.mkdir(parent)?;
    sys.write_file(path, expected.as_bytes())?;
    Ok(true)
}

fn source<'a>(data: &'a Option<Vec<u8>>, fallback: &'a str) -> Result<&'a str, String> {
    match data {
        None => Ok(fallback),
        Some(data) => core::str::from_utf8(data)
            .map_err(|_| String::from("Файл оформления не в UTF-8")),
    }
}

/// Split `body` at the preferred navigation width while reserving 160 LP
/// for content (or all the available width in a narrower body).
/// Background paint and clickable content use this same split.
pub(crate) fn split_sidebar(body: Rect, preferred_width: u16) -> (Rect, Rect) {
    let width = crate::math::min(f32::from(preferred_width), (body.w - 160.0).max(0.0));
    body.split_left(width)
}

struct Spec {
    defaults: Sources<'static>,
    paths: [&'static str; 3],
    backup: &'static str,
    actions: &'static [&'static str],
    sidebar: bool,
    action_regions: &'static [Region],
}

const FILES_SPEC: Spec = Spec {
    defaults: FILES, paths: FILES_PATHS, backup: "/etc/orbita/ui/files.ods",
    actions: &["window.close", "files.up", "window.minimize", "window.maximize"], sidebar: true,
    action_regions: &[Region::Titlebar, Region::Sidebar, Region::Titlebar, Region::Titlebar],
};
const CALC_SPEC: Spec = Spec {
    defaults: CALC, paths: CALC_PATHS, backup: "/etc/orbita/ui/calculator.ods",
    actions: &["window.close", "calculator.clear", "window.minimize", "window.maximize", "calculator.copy"], sidebar: false,
    action_regions: &[Region::Titlebar, Region::Content, Region::Titlebar, Region::Titlebar, Region::Content],
};

impl Spec {
    fn compile(&self, sources: Sources<'_>) -> Result<WindowDesign, String> {
        let next = WindowDesign::compile(sources, self.actions)
            .map_err(|e| format!("Неверное оформление: {e:?}"))?;
        if next.style(false).sidebar.is_some() != self.sidebar {
            return Err(String::from("Оформление не соответствует структуре встроенного окна"));
        }
        for (index, &expected) in self.action_regions.iter().enumerate() {
            if next.action_region(index as u16).is_some_and(|actual| actual != expected) {
                return Err(String::from("Кнопка оформления находится не в своей области"));
            }
        }
        Ok(next)
    }

    /// Materialize missing editable files through the VFS at desktop startup.
    ///
    /// `sources` has the last validated contents or the bundled defaults.
    /// Never overwrite an existing file or a path that could not be probed.
    /// A volume failure keeps the in-memory rendering fallback available.
    fn install_missing(&self, sys: &mut dyn SystemPort, sources: Sources<'_>) {
        for (path, source) in self.paths.into_iter()
            .zip([sources.html, sources.dark_css, sources.light_css])
        {
            if !matches!(sys.read_file_prefix(path, 1), Ok(None)) {
                continue;
            }
            if let Some((folder, _)) = path.rsplit_once('/') {
                if sys.mkdir(folder).is_ok() {
                    let _ = sys.write_file(path, source.as_bytes());
                }
            }
        }
    }

    fn read_override(&self, sys: &mut dyn SystemPort, fallback: Sources<'_>)
        -> Result<Option<Snapshot>, String>
    {
        let [h, d, l] = self.paths;
        let html = read_design_file(sys, h)?;
        let dark_css = read_design_file(sys, d)?;
        let light_css = read_design_file(sys, l)?;
        if html.is_none() && dark_css.is_none() && light_css.is_none() {
            return Ok(None);
        }
        Snapshot::from_sources(Sources {
            html: source(&html, fallback.html)?,
            dark_css: source(&dark_css, fallback.dark_css)?,
            light_css: source(&light_css, fallback.light_css)?,
        })
        .map(Some)
        .ok_or_else(|| format!("Файл оформления превышает {MAX_DOCUMENT} байт"))
    }
}

struct DesignSlot {
    current: Option<WindowDesign>,
    last_good: Option<Snapshot>,
}

impl DesignSlot {
    fn load(spec: &Spec, sys: &mut dyn SystemPort) -> Self {
        let mut slot = Self { current: spec.compile(spec.defaults).ok(), last_good: None };
        if let Ok(Some(bytes)) = sys.read_file_prefix(spec.backup, MAX_SNAPSHOT + 1) {
            if let Some(snapshot) = Snapshot::decode(&bytes) {
                if let Ok(design) = spec.compile(snapshot.sources()) {
                    // A validated snapshot is the last complete editor save.
                    // Raw /system files are not synced with it; an older,
                    // syntactically valid disk copy must not override it.
                    for (path, source) in spec.paths.into_iter().zip(snapshot.parts()) {
                        let _ = restore_source(sys, path, source);
                    }
                    return Self { current: Some(design), last_good: Some(snapshot) };
                }
            }
        }
        // Explicit files remain the startup source before the first valid save.
        if let Ok(Some(candidate)) = spec.read_override(sys, spec.defaults) {
            if let Ok(compiled) = spec.compile(candidate.sources()) {
                slot.current = Some(compiled);
            }
        }
        slot
    }

    fn reload(&mut self, spec: &Spec, sys: &mut dyn SystemPort) -> Result<(), String> {
        let fallback = self.last_good.as_ref().map_or(spec.defaults, Snapshot::sources);
        let Some(snapshot) = spec.read_override(sys, fallback)? else { return Ok(()) };
        let next = spec.compile(snapshot.sources())?;
        // /etc joins the existing periodic VFS sync. No disk I/O in the painter.
        sys.mkdir("/etc/orbita/ui")?;
        sys.write_file(spec.backup, &snapshot.encode())?;
        self.last_good = Some(snapshot);
        self.current = Some(next);
        Ok(())
    }
}

/// The three existing shell button targets, not keyboard or dock commands.
#[derive(Clone, Copy)]
pub(super) enum TitleControl {
    Close = 0,
    Minimize = 2,
    Maximize = 3,
}

pub(super) struct StockDesigns {
    files: DesignSlot,
    calculator: DesignSlot,
}

impl StockDesigns {
    /// Resolve startup designs through `sys` and expose their editable files.
    /// Loading first retains validated snapshot priority over raw files.
    pub(super) fn load(sys: &mut dyn SystemPort) -> Self {
        let files = DesignSlot::load(&FILES_SPEC, sys);
        let calculator = DesignSlot::load(&CALC_SPEC, sys);
        for (spec, slot) in [(&FILES_SPEC, &files), (&CALC_SPEC, &calculator)] {
            let sources = slot.last_good.as_ref().map_or(spec.defaults, Snapshot::sources);
            spec.install_missing(sys, sources);
        }
        Self { files, calculator }
    }

    pub(super) fn reload(&mut self, kind: AppKind, sys: &mut dyn SystemPort) -> Result<(), String> {
        match kind {
            AppKind::Files => self.files.reload(&FILES_SPEC, sys),
            AppKind::Calculator => self.calculator.reload(&CALC_SPEC, sys),
            _ => Err(String::from("Нет изменяемого дизайна для этого окна")),
        }
    }

    /// Whether the pilot for `kind` supplies the standard mouse `control`.
    /// Older designs only declared Close; preserve their Minimize/Maximize.
    /// A missing pilot uses the full stock titlebar.
    pub(super) fn window_button(&self, kind: AppKind, control: TitleControl) -> bool {
        self.current_design(kind).is_none_or(|design| {
            let declared = design.action_region(control as u16) == Some(Region::Titlebar);
            declared || (!matches!(control, TitleControl::Close) && !design.declared_titlebar_controls())
        })
    }

    fn current_design(&self, kind: AppKind) -> Option<&WindowDesign> {
        match kind {
            AppKind::Files => self.files.current.as_ref(),
            AppKind::Calculator => self.calculator.current.as_ref(),
            _ => None,
        }
    }

    /// Returns whether the current Calculator layout declares the Clear button.
    ///
    /// The built-in keypad remains usable if no validated design is available.
    pub(super) fn calculator_clear_button(&self) -> bool {
        self.calculator.current.as_ref()
            .is_none_or(|design| design.action_region(1) == Some(Region::Content))
    }

    /// Explicit content declares the fixed copy slot; legacy content keeps it.
    pub(super) fn calculator_copy_button(&self) -> bool {
        self.calculator.current.as_ref().is_none_or(|design| {
            !design.declared_content_controls() || design.action_region(4) == Some(Region::Content)
        })
    }

    /// Returns whether the active Files design declares its parent button.
    pub(super) fn files_up_button(&self) -> bool {
        self.files.current.as_ref()
            .is_none_or(|design| design.action_region(1) == Some(Region::Sidebar))
    }

    /// Resolves the same logical width for painting and input in both themes.
    pub(super) fn sidebar_width(&self, kind: AppKind) -> u16 {
        self.current_design(kind).and_then(WindowDesign::sidebar_width).unwrap_or(DEFAULT_SIDEBAR_WIDTH)
    }

    pub(super) fn style(&self, kind: AppKind, theme: ThemeMode) -> Option<WindowStyle> {
        self.current_design(kind).map(|design| design.style(theme == ThemeMode::Light))
    }
}

// Each region owns only its outer corners. At settled opacity the stock
// Calculator's two identical regions can share one opaque primitive.
pub(super) fn paint(ui: &mut Ui, bounds: Rect, radius: f32, style: WindowStyle,
                    sidebar_width: u16, shadow: Option<Shadow>) {
    if let Some(shadow) = shadow {
        ui.p.shadow(bounds, radius, shadow);
    }
    if (style.sidebar.is_none() || sidebar_width == 0) && style.titlebar == style.content {
        material(ui, bounds, Radii::all(radius), style.content);
        return;
    }
    let (bar, body) = bounds.split_top(super::WINDOW_BAR_H);
    material(ui, bar, Radii { tl: radius, tr: radius, bl: 0.0, br: 0.0 }, style.titlebar);
    let (nav, content) = split_sidebar(body, sidebar_width);
    if let Some(sidebar) = style.sidebar.filter(|_| !nav.is_empty()) {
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
            let (nav, content) = split_sidebar(body, DEFAULT_SIDEBAR_WIDTH);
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
    fn saved_layout_owns_the_calculator_clear_mouse_target() {
        use crate::input::{Key, KeyEvent, Modifiers, MouseButtons};
        use crate::geom::Vec2;

        let mut sys = DemoSystem::boxed();
        sys.mkdir("/system/ui/apps/calculator").unwrap();
        let mut desktop = Desktop::new(sys);
        desktop.settings.look.animations = false;
        desktop.open(AppKind::Calculator, None);
        let window = desktop.windows[0].rect;
        let (_, body) = window.split_top(super::super::WINDOW_BAR_H);
        let content = body.inset(12.0);
        let header = (content.h * 0.24).clamp(60.0, 88.0);
        let mouse = Some(Vec2::new(content.x + 24.0, content.y + header + 24.0));
        let mut time = 20.0;
        let mut draw = |desktop: &mut Desktop, keys, text, buttons| {
            time += 0.25;
            desktop.frame(&FrameInput {
                width: 1280, height: 800, scale: 1.0, time, mouse, keys,
                text: String::from(text), buttons: MouseButtons(buttons), ..Default::default()
            });
        };
        let save = |desktop: &mut Desktop, html: &str| {
            desktop.sys.write_file(CALC_PATHS[0], html.as_bytes()).unwrap();
            desktop.stock_designs.reload(AppKind::Calculator, desktop.sys.as_mut())
        };
        let key = |key, ctrl| KeyEvent { key, down: true, mods: Modifiers { ctrl, ..Default::default() } };
        for visible in [false, true] {
            let html = if visible { String::from(CALC.html) }
                else { CALC.html.replace(r#"<button data-action="calculator.clear"></button>"#, "") };
            save(&mut desktop, &html).unwrap();
            let misplaced = html.replacen(r#"<button data-action="window.close"></button>"#, "", 1)
                .replace(r#"<main id="content">"#, r#"<main id="content"><button data-action="window.close"></button>"#);
            assert!(save(&mut desktop, &misplaced).is_err());
            assert_eq!(desktop.stock_designs.calculator_clear_button(), visible);
            draw(&mut desktop, alloc::vec![key(Key::Escape, false)], "", 0);
            draw(&mut desktop, alloc::vec![], "7", 0);
            draw(&mut desktop, alloc::vec![], "", MouseButtons::LEFT);
            draw(&mut desktop, alloc::vec![], "", 0);
            draw(&mut desktop, alloc::vec![key(Key::Char('c'), true)], "", 0);
            assert_eq!(desktop.ui.clipboard.text(), if visible { "" } else { "7" });
        }
    }

    #[test]
    #[cfg(feature = "system")]
    fn calculator_copy_slot_is_opt_in_and_shortcut_is_unchanged() {
        use crate::geom::Vec2;
        use crate::input::{Key, KeyEvent, Modifiers, MouseButtons};
        const COPY: &str = r#"<button data-action="calculator.copy"></button>"#;
        const CONTENT: &str = r#"<main id="content" data-controls="declared">"#;

        for (explicit, declared) in [(false, false), (true, false), (true, true)] {
            let mut sys = DemoSystem::boxed();
            let html = if explicit {
                let tag = if declared { format!("{CONTENT}{COPY}") } else { String::from(CONTENT) };
                CALC.html.replace(r#"<main id="content">"#, &tag)
            } else {
                String::from(CALC.html)
            };
            sys.mkdir("/system/ui/apps/calculator").unwrap();
            sys.write_file(CALC_PATHS[0], html.as_bytes()).unwrap();
            let mut desktop = Desktop::new(sys);
            desktop.settings.look.animations = false;
            desktop.open(AppKind::Calculator, None);
            let expected = !explicit || declared;
            assert_eq!(desktop.stock_designs.calculator_copy_button(), expected);
            let wrong = html.replace(COPY, "").replace("</header>", &format!("{COPY}</header>"));
            desktop.sys.write_file(CALC_PATHS[0], wrong.as_bytes()).unwrap();
            assert!(desktop.stock_designs.reload(AppKind::Calculator, desktop.sys.as_mut()).is_err());
            assert_eq!(desktop.stock_designs.calculator_copy_button(), expected);

            let (_, body) = desktop.windows[0].rect.split_top(super::super::WINDOW_BAR_H);
            let content = body.inset(12.0);
            let header = (content.h * 0.24).clamp(60.0, 88.0) + 8.0;
            let (w, h) = ((content.w - 15.0) / 4.0, (content.h - header - 20.0) / 5.0);
            let mouse = Some(Vec2::new(content.x + 1.5 * w + 5.0,
                content.y + header + 4.5 * h + 20.0));
            let draw = |desktop: &mut Desktop, time, text: &str, keys, buttons| {
                desktop.frame(&FrameInput {
                    width: 1280, height: 800, scale: 1.0, time, mouse, keys,
                    text: String::from(text), buttons: MouseButtons(buttons), ..Default::default()
                });
            };
            desktop.ui.clipboard.set_text("unchanged").unwrap();
            draw(&mut desktop, 20.0, "1/4=", alloc::vec![], 0);
            draw(&mut desktop, 21.0, "", alloc::vec![], MouseButtons::LEFT);
            draw(&mut desktop, 22.0, "", alloc::vec![], 0);
            assert_eq!(desktop.ui.clipboard.text(), if expected { "0.25" } else { "unchanged" });
            draw(&mut desktop, 23.0, "", alloc::vec![KeyEvent {
                key: Key::Char('c'), down: true, mods: Modifiers { ctrl: true, ..Default::default() }
            }], 0);
            assert_eq!(desktop.ui.clipboard.text(), "0.25");
        }
    }

    #[test]
    #[cfg(feature = "system")]
    fn files_parent_mouse_target_follows_layout_but_keyboard_remains() {
        use crate::geom::Vec2;
        use crate::input::{Key, KeyEvent, MouseButtons};

        for visible in [false, true] {
            let mut sys = DemoSystem::boxed();
            sys.mkdir("/system/ui/apps/files").unwrap();
            let html = if visible { String::from(FILES.html) }
                else { FILES.html.replace(r#"<button data-action="files.up"></button>"#, "") };
            sys.write_file(FILES_PATHS[0], html.as_bytes()).unwrap();
            let mut desktop = Desktop::new(sys);
            desktop.settings.look.animations = false;
            desktop.open(AppKind::Files, Some("/home/user"));
            let rect = desktop.windows[0].rect;
            let point = Some(Vec2::new(rect.x + 48.0, rect.y + super::super::WINDOW_BAR_H + 370.0));
            assert_eq!(desktop.stock_designs.files_up_button(), visible);
            let frame = |time, keys, buttons| FrameInput {
                width: 1280, height: 800, scale: 1.0, time, mouse: point, buttons: MouseButtons(buttons),
                keys, ..Default::default()
            };
            desktop.frame(&frame(20.0, Vec::new(), 0));
            desktop.frame(&frame(21.0, Vec::new(), MouseButtons::LEFT));
            desktop.frame(&frame(22.0, Vec::new(), 0));
            assert_eq!(desktop.windows[0].app.session_arg().as_deref(), Some(if visible { "/home" } else { "/home/user" }));
            desktop.frame(&frame(23.0, alloc::vec![KeyEvent { key: Key::Backspace, mods: Default::default(), down: true }], 0));
            assert_eq!(desktop.windows[0].app.session_arg().as_deref(), Some(if visible { "/" } else { "/home" }));
        }
    }

    #[test]
    #[cfg(feature = "system")]
    fn fresh_desktop_materializes_both_pilots_without_creating_snapshots() {
        let mut d = Desktop::new(DemoSystem::boxed());
        for spec in [&FILES_SPEC, &CALC_SPEC] {
            let sources = spec.defaults;
            for (path, source) in spec.paths.into_iter()
                .zip([sources.html, sources.dark_css, sources.light_css])
            {
                assert_eq!(d.sys.read_file(path).unwrap(), source.as_bytes(), "{path}");
            }
            assert!(d.sys.read_file_prefix(spec.backup, 1).unwrap().is_none());
        }
    }

    #[test]
    #[cfg(feature = "system")]
    fn materializing_missing_sources_preserves_existing_raw_overrides_and_directories() {
        let mut sys = DemoSystem::boxed();
        let [html, dark, light] = FILES_PATHS;
        sys.mkdir(dark).unwrap();
        let custom = FILES.html.replace(r#"<button data-action="files.up"></button>"#, "");
        sys.write_file(html, custom.as_bytes()).unwrap();
        let mut d = Desktop::new(sys);
        assert_eq!(d.sys.read_file(html).unwrap(), custom.as_bytes());
        assert!(d.sys.list_dir(dark).unwrap().is_empty());
        assert_eq!(d.sys.read_file(light).unwrap(), FILES.light_css.as_bytes());
        assert!(d.stock_designs.files_up_button()); // Invalid raw bundle falls back.
        assert!(d.sys.read_file_prefix(FILES_SPEC.backup, 1).unwrap().is_none());
    }

    #[test]
    fn sidebar_split_reserves_content_in_a_narrow_body() {
        for (window, preferred, sidebar, content) in [
            (860.0, 212, 212.0, 648.0), (860.0, 270, 270.0, 590.0),
            (360.0, 270, 200.0, 160.0), (125.0, 270, 0.0, 125.0),
            (860.0, 0, 0.0, 860.0),
        ] {
            let (left, right) = split_sidebar(Rect::new(40.0, 55.0, window, 500.0), preferred);
            assert_eq!((left.w, right.w, right.x), (sidebar, content, 40.0 + sidebar));
        }
    }

    #[test]
    #[cfg(feature = "system")]
    fn wider_sidebar_grows_actual_mouse_hit_target_without_reopening_files() {
        use crate::geom::Vec2;
        use crate::input::MouseButtons;

        let mut d = Desktop::new(DemoSystem::boxed());
        d.welcomed = true;
        d.settings.look.animations = false;
        let id = d.open(AppKind::Files, Some("/home/user"));
        let rect = d.windows[0].rect;
        let point = Vec2::new(rect.x + 244.0, rect.y + super::super::WINDOW_BAR_H + 370.0);
        let click = |d: &mut Desktop, start: f64| {
            for (dt, buttons) in [(0.0, 0), (0.2, MouseButtons::LEFT), (0.4, 0)] {
                d.frame(&FrameInput { width: 1280, height: 800, scale: 1.0, time: start + dt,
                    mouse: Some(point), buttons: MouseButtons(buttons), ..Default::default() });
            }
        };
        click(&mut d, 20.0);
        assert_eq!(d.windows[0].app.session_arg().as_deref(), Some("/home/user"));
        let html = FILES.html.replace(r#"nav id="sidebar""#, r#"nav id="sidebar" data-width="270""#);
        d.sys.write_file(FILES_PATHS[0], html.as_bytes()).unwrap();
        d.stock_designs.reload(AppKind::Files, d.sys.as_mut()).unwrap();
        assert_eq!(d.stock_designs.sidebar_width(AppKind::Files), 270);
        click(&mut d, 23.0);
        assert_eq!(d.windows.len(), 1);
        assert_eq!(d.windows[0].id, id);
        assert_eq!(d.windows[0].rect, rect);
        assert_eq!(d.windows[0].app.session_arg().as_deref(), Some("/home"));
    }

    #[test]
    #[cfg(feature = "system")]
    fn valid_restore_reenables_files_parent_in_the_same_window_after_a_rejected_save() {
        use crate::geom::Vec2;
        use crate::input::MouseButtons;

        let mut sys = DemoSystem::boxed();
        sys.mkdir("/system/ui/apps/files").unwrap();
        let mut desktop = Desktop::new(sys);
        desktop.welcomed = true;
        desktop.settings.look.animations = false;
        let id = desktop.open(AppKind::Files, Some("/home/user"));
        let original = desktop.windows[0].rect;
        let point = Vec2::new(original.x + 48.0, original.y + super::super::WINDOW_BAR_H + 370.0);
        let path = FILES_PATHS[0];
        let tag = r#"<button data-action="files.up"></button>"#;
        let hidden = FILES.html.replace(tag, "");
        let invalid = hidden.replace(r#"<main id="content">"#,
            r#"<main id="content"><button data-action="files.up"></button>"#);
        let save = |desktop: &mut Desktop, html: &str| {
            desktop.sys.write_file(path, html.as_bytes()).unwrap();
            desktop.stock_designs.reload(AppKind::Files, desktop.sys.as_mut())
        };
        let click = |desktop: &mut Desktop, time: f64| {
            for (dt, buttons) in [(0.0, 0), (0.25, MouseButtons::LEFT), (0.5, 0)] {
                desktop.frame(&FrameInput {
                    width: 1280, height: 800, scale: 1.0, time: time + dt,
                    mouse: Some(point), buttons: MouseButtons(buttons), ..Default::default()
                });
            }
        };

        assert!(desktop.stock_designs.files_up_button());
        save(&mut desktop, &hidden).unwrap();
        let previous = desktop.sys.read_file(FILES_SPEC.backup).unwrap();
        assert!(!desktop.stock_designs.files_up_button());
        click(&mut desktop, 20.0);
        assert_eq!(desktop.windows[0].app.session_arg().as_deref(), Some("/home/user"));

        assert!(save(&mut desktop, &invalid).is_err());
        assert_eq!(desktop.sys.read_file(FILES_SPEC.backup).unwrap(), previous);
        assert!(!desktop.stock_designs.files_up_button());
        click(&mut desktop, 22.0);
        assert_eq!(desktop.windows[0].app.session_arg().as_deref(), Some("/home/user"));

        save(&mut desktop, FILES.html).unwrap();
        assert_ne!(desktop.sys.read_file(FILES_SPEC.backup).unwrap(), previous);
        assert!(desktop.stock_designs.files_up_button());
        assert_eq!(desktop.windows[0].app.session_arg().as_deref(), Some("/home/user"));
        click(&mut desktop, 24.0);
        assert_eq!(desktop.windows.len(), 1);
        assert_eq!(desktop.windows[0].id, id);
        assert_eq!(desktop.focused, Some(id));
        assert_eq!(desktop.windows[0].rect, original);
        assert_eq!(desktop.windows[0].app.session_arg().as_deref(), Some("/home"));
    }

    #[test]
    fn title_close_design_controls_mouse_without_disabling_ctrl_w() {
        use crate::{geom::Vec2, input::{Key, KeyEvent, Modifiers, MouseButtons}};

        for (kind, paths, spec) in [
            (AppKind::Files, FILES_PATHS, &FILES_SPEC),
            (AppKind::Calculator, CALC_PATHS, &CALC_SPEC),
        ] {
            for maximized in [false, true] {
                for visible in [false, true] {
                    let mut desktop = Desktop::new(DemoSystem::boxed());
                    desktop.welcomed = true;
                    desktop.settings.look.animations = false;
                    let id = desktop.open(kind, None);
                    let window = desktop.windows[0].rect;
                    if maximized { desktop.toggle_maximize(id); }
                    let html = if visible { String::from(spec.defaults.html) }
                        else { spec.defaults.html.replace(r#"<button data-action="window.close"></button>"#, "") };
                    desktop.sys.mkdir(paths[0].rsplit_once('/').unwrap().0).unwrap();
                    desktop.sys.write_file(paths[0], html.as_bytes()).unwrap();
                    desktop.stock_designs.reload(kind, desktop.sys.as_mut()).unwrap();
                    let mouse = Some(if maximized { Vec2::new(1247.0, 20.0) }
                                     else { Vec2::new(window.right() - 26.0, window.y + 23.0) });
                    for (time, buttons) in [(10.0, 0), (11.0, MouseButtons::LEFT), (12.0, 0)] {
                        desktop.frame(&FrameInput {
                            width: 1280, height: 800, scale: 1.0, time, mouse,
                            buttons: MouseButtons(buttons), ..Default::default()
                        });
                    }
                    let closed = |d: &Desktop| d.windows.iter().all(|w| w.id != id || w.closing);
                    assert_eq!(closed(&desktop), visible, "{kind:?}, maximized={maximized}");
                    if !visible {
                        desktop.frame(&FrameInput {
                            width: 1280, height: 800, scale: 1.0, time: 13.0, mouse,
                            keys: alloc::vec![KeyEvent { key: Key::Char('w'), down: true,
                                mods: Modifiers { ctrl: true, ..Default::default() } }],
                            ..Default::default()
                        });
                        assert!(closed(&desktop));
                    }
                }
            }
        }
        assert!(Desktop::new(DemoSystem::boxed()).stock_designs.window_button(AppKind::Terminal, TitleControl::Close));
    }

    #[test]
    fn declared_minimize_and_maximize_control_only_their_mouse_targets() {
        use crate::{geom::Vec2, input::{Key, KeyEvent, MouseButtons}};

        for (kind, spec) in [(AppKind::Calculator, &CALC_SPEC), (AppKind::Files, &FILES_SPEC)] {
            for (control, name, normal_offset, max_x) in [
                (TitleControl::Minimize, "window.minimize", 102.0, 1167.0),
                (TitleControl::Maximize, "window.maximize", 64.0, 1207.0),
            ] {
                for maximized in [false, true] {
                    for visible in [false, true] {
                        let mut desktop = Desktop::new(DemoSystem::boxed());
                        desktop.welcomed = true;
                        desktop.settings.look.animations = false;
                        let id = desktop.open(kind, None);
                        let window = desktop.windows[0].rect;
                        if maximized { desktop.toggle_maximize(id); }

                        let tag = format!(r#"<button data-action="{name}"></button>"#);
                        let html = if visible { String::from(spec.defaults.html) }
                            else { spec.defaults.html.replace(&tag, "") };
                        let path = spec.paths[0];
                        desktop.sys.mkdir(path.rsplit_once('/').unwrap().0).unwrap();
                        desktop.sys.write_file(path, html.as_bytes()).unwrap();
                        desktop.stock_designs.reload(kind, desktop.sys.as_mut()).unwrap();
                        let wrong = html.replace(r#"<main id="content">"#, &format!(r#"<main id="content">{tag}"#));
                        desktop.sys.write_file(path, wrong.as_bytes()).unwrap();
                        assert!(desktop.stock_designs.reload(kind, desktop.sys.as_mut()).is_err());
                        assert_eq!(desktop.stock_designs.window_button(kind, control), visible);

                        let point = if maximized { Vec2::new(max_x, 20.0) }
                            else { Vec2::new(window.right() - normal_offset, window.y + 23.0) };
                        for (time, buttons) in [(10.0, 0), (11.0, MouseButtons::LEFT), (12.0, 0)] {
                            desktop.frame(&FrameInput {
                                width: 1280, height: 800, scale: 1.0, time,
                                mouse: Some(point), buttons: MouseButtons(buttons), ..Default::default()
                            });
                        }
                        let active = desktop.windows.iter().find(|w| w.id == id).unwrap();
                        assert_eq!(active.minimized, visible && matches!(control, TitleControl::Minimize));
                        assert_eq!(active.maximized, maximized ^ (visible && matches!(control, TitleControl::Maximize)));
                        assert!(!active.closing);
                        if !visible {
                            desktop.frame(&FrameInput { width: 1280, height: 800, scale: 1.0, time: 13.0,
                                keys: alloc::vec![KeyEvent { key: Key::F(11), down: true, mods: Default::default() }],
                                ..Default::default() });
                            assert_ne!(desktop.windows.iter().find(|w| w.id == id).unwrap().maximized, maximized);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn legacy_titlebar_keeps_minimize_and_maximize_when_snapshot_is_loaded() {
        for (kind, spec) in [(AppKind::Calculator, &CALC_SPEC), (AppKind::Files, &FILES_SPEC)] {
            let mut sys = DemoSystem::boxed();
            let old_html = spec.defaults.html.replace(r#" data-controls="declared""#, "")
                .replace(r#"<button data-action="window.close"></button>"#, "")
                .replace(r#"<button data-action="window.minimize"></button>"#, "")
                .replace(r#"<button data-action="window.maximize"></button>"#, "");
            let old = Snapshot::from_sources(Sources { html: &old_html, ..spec.defaults }).unwrap();
            sys.mkdir("/etc/orbita/ui").unwrap();
            sys.write_file(spec.backup, &old.encode()).unwrap();
            let desktop = Desktop::new(sys);
            for control in [TitleControl::Minimize, TitleControl::Maximize] {
                assert!(desktop.stock_designs.window_button(kind, control));
                assert!(desktop.stock_designs.window_button(AppKind::Terminal, control));
            }
            assert!(!desktop.stock_designs.window_button(kind, TitleControl::Close));
        }
    }

    #[test]
    fn snapshot_restoration_skips_exact_sources_but_keeps_recovery_for_missing_or_different_files() {
        let mut sys = DemoSystem::boxed();
        let path = CALC_PATHS[1];

        assert!(restore_source(sys.as_mut(), path, CALC.dark_css).unwrap());
        assert!(!restore_source(sys.as_mut(), path, CALC.dark_css).unwrap());
        let mut with_extra_byte = CALC.dark_css.as_bytes().to_vec();
        with_extra_byte.push(b' ');
        sys.write_file(path, &with_extra_byte).unwrap();
        assert!(restore_source(sys.as_mut(), path, CALC.dark_css).unwrap());
        assert_eq!(sys.read_file(path).unwrap(), CALC.dark_css.as_bytes());

        sys.remove(path).unwrap();
        sys.mkdir(path).unwrap();
        assert!(restore_source(sys.as_mut(), path, CALC.dark_css).is_err());
        assert!(sys.list_dir(path).unwrap().is_empty());
    }

    #[test]
    fn reboot_prefers_the_last_saved_snapshot_to_an_old_valid_raw_design() {
        let saved = "#titlebar { background-color: #102030; } #content { background-color: #102030; }";
        let mut sys = DemoSystem::boxed();
        sys.mkdir("/system/ui/apps/calculator").unwrap();
        sys.mkdir("/etc/orbita/ui").unwrap();
        // Model two independently persisted files: an old valid disk copy
        // under /system and the newer complete save under /etc.
        sys.write_file(CALC_PATHS[1], CALC.dark_css.as_bytes()).unwrap();
        let snapshot = Snapshot::from_sources(Sources { dark_css: saved, ..CALC }).unwrap();
        sys.write_file(CALC_SPEC.backup, &snapshot.encode()).unwrap();

        let mut desktop = Desktop::new(sys);
        let style = desktop.stock_designs.style(AppKind::Calculator, ThemeMode::Dark).unwrap();
        assert_eq!(style.content, Material::Solid(0x102030));
        assert_eq!(desktop.sys.read_file(CALC_PATHS[1]).unwrap(), saved.as_bytes());

        // Subsequent editor saves can still replace the restored triplet.
        desktop.sys.write_file(CALC_PATHS[1], CALC.dark_css.as_bytes()).unwrap();
        desktop.stock_designs.reload(AppKind::Calculator, desktop.sys.as_mut()).unwrap();
        let restarted = Desktop::new(desktop.sys);
        let style = restarted.stock_designs.style(AppKind::Calculator, ThemeMode::Dark).unwrap();
        assert_eq!(style.content, Material::Solid(0x1f1f1f));
    }

    #[test]
    fn startup_ignores_semantically_invalid_files_snapshot_without_overwriting_sources() {
        let prefix = FILES.dark_css.split_once("#content").unwrap().0;
        let valid = alloc::format!("{prefix} #content {{ background-color: #214563; }}");
        let invalid = alloc::format!("{valid} /* unfinished");
        let valid_sources = Sources { dark_css: &valid, ..FILES };
        let invalid_sources = Sources { dark_css: &invalid, ..FILES };
        assert!(FILES_SPEC.compile(valid_sources).is_ok());
        assert!(FILES_SPEC.compile(invalid_sources).is_err());
        let backup = Snapshot::from_sources(invalid_sources).unwrap().encode();
        assert!(Snapshot::decode(&backup).is_some());

        let mut sys = DemoSystem::boxed();
        sys.mkdir("/system/ui/apps/files").unwrap();
        sys.mkdir("/etc/orbita/ui").unwrap();
        sys.write_file(FILES_PATHS[1], valid.as_bytes()).unwrap();
        sys.write_file(FILES_SPEC.backup, &backup).unwrap();
        for _ in 0..2 {
            let mut desktop = Desktop::new(sys);
            let style = desktop.stock_designs.style(AppKind::Files, ThemeMode::Dark).unwrap();
            assert_eq!(style.content, Material::Solid(0x214563));
            assert_eq!(style.sidebar, Some(Material::Glass));
            assert_eq!(desktop.sys.read_file(FILES_PATHS[1]).unwrap(), valid.as_bytes());
            assert_eq!(desktop.sys.read_file(FILES_SPEC.backup).unwrap(), backup);
            sys = desktop.sys;
        }
    }

    #[test]
    fn another_apps_snapshot_cannot_replace_the_calculator_sources_at_startup() {
        let raw = "#titlebar { background-color: #102030; } #content { background-color: #102030; }";
        let mut sys = DemoSystem::boxed();
        sys.mkdir("/system/ui/apps/calculator").unwrap();
        sys.mkdir("/etc/orbita/ui").unwrap();
        sys.write_file(CALC_PATHS[1], raw.as_bytes()).unwrap();
        let foreign = Snapshot::from_sources(FILES).unwrap().encode();
        sys.write_file(CALC_SPEC.backup, &foreign).unwrap();

        let mut desktop = Desktop::new(sys);
        let calc = desktop.stock_designs.style(AppKind::Calculator, ThemeMode::Dark).unwrap();
        let files = desktop.stock_designs.style(AppKind::Files, ThemeMode::Dark).unwrap();
        assert_eq!(calc.content, Material::Solid(0x102030));
        assert_eq!(calc.sidebar, None);
        assert_eq!(files.sidebar, Some(Material::Glass));
        assert_eq!(desktop.sys.read_file(CALC_PATHS[0]).unwrap(), CALC.html.as_bytes());
        assert_eq!(desktop.sys.read_file(CALC_PATHS[1]).unwrap(), raw.as_bytes());
        assert_eq!(desktop.sys.read_file(CALC_SPEC.backup).unwrap(), foreign);
    }

    #[test]
    fn failed_snapshot_write_keeps_the_open_calculator_on_its_last_good_design() {
        let previous = "#titlebar { background-color: #102030; } #content { background-color: #102030; }";
        let candidate = "#titlebar { background-color: #392a10; } #content { background-color: #392a10; }";
        let mut sys = DemoSystem::boxed();
        sys.mkdir("/system/ui/apps/calculator").unwrap();
        sys.mkdir(CALC_SPEC.backup).unwrap();
        sys.write_file(CALC_PATHS[1], previous.as_bytes()).unwrap();

        let mut desktop = Desktop::new(sys);
        let id = desktop.open(AppKind::Calculator, None);
        let old = desktop.stock_designs.style(AppKind::Calculator, ThemeMode::Dark).unwrap();
        assert_eq!(old.content, Material::Solid(0x102030));
        assert_eq!(desktop.focused, Some(id));
        desktop.sys.write_file(CALC_PATHS[1], candidate.as_bytes()).unwrap();
        assert!(desktop.stock_designs.reload(AppKind::Calculator, desktop.sys.as_mut()).is_err());
        assert_eq!(desktop.stock_designs.style(AppKind::Calculator, ThemeMode::Dark), Some(old));
        assert_eq!(desktop.focused, Some(id));
        assert!(desktop.windows.iter().any(|w| w.id == id));
        assert_eq!(desktop.sys.read_file(CALC_PATHS[1]).unwrap(), candidate.as_bytes());
        assert!(desktop.sys.list_dir(CALC_SPEC.backup).unwrap().is_empty());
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
        let mut rebooted = Desktop::new(desktop.sys);
        assert_eq!(rebooted.stock_designs.style(AppKind::Calculator, mode).unwrap().content, Material::Solid(0x102030));
        rebooted.sys.remove(path).unwrap();
        let mut restored = Desktop::new(rebooted.sys);
        assert_eq!(restored.sys.read_file(path).unwrap(), valid.as_bytes());
        assert_eq!(restored.stock_designs.style(AppKind::Calculator, mode).unwrap().content, Material::Solid(0x102030));
        restored.sys.remove(path).unwrap();
        restored.sys.write_file(CALC_SPEC.backup, b"bad snapshot").unwrap();
        let fallback = Desktop::new(restored.sys);
        assert_eq!(fallback.stock_designs.style(AppKind::Calculator, mode).unwrap().content, Material::Solid(0x1f1f1f));
    }
}
