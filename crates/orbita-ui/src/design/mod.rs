//! Bounded first-stage design compiler; no file I/O in the render path.
//! Layout and both themes are committed together only after validation.

mod markup;
mod styles;

/// Byte limit for each separately supplied design source.
pub const MAX_DOCUMENT: usize = 4096;
const MAX_ACTIONS: usize = 16;
const MAX_REGISTERED_ACTIONS: usize = 64;

/// Compile-time diagnostics; callers may retain the current design.
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub enum DesignError {
    /// At least one source exceeds the document bound.
    TooLarge,
    /// The constrained markup grammar or nesting was invalid.
    Markup,
    /// A material rule or property did not match the supported CSS subset.
    Style,
    /// Required regions or styles were missing or assigned more than once.
    Regions,
    /// Action was unregistered, repeated, or exceeded the action budget.
    Action,
}

/// Pre-resolved material of one surface.
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub enum Material {
    /// Renderer-owned frosted glass, with current theme tokens.
    Glass,
    /// Opaque display RGB as `0xRRGGBB`.
    Solid(u32),
}

/// Theme snapshot with resolved regions.
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub struct WindowStyle {
    /// System chrome region.
    pub titlebar: Material,
    /// Optional navigation surface declared by the layout.
    pub sidebar: Option<Material>,
    /// Main application body.
    pub content: Material,
}

/// A region in which a design can declare a registered button.
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub enum Region {
    /// Window titlebar.
    Titlebar,
    /// Optional navigation surface.
    Sidebar,
    /// Main application body.
    Content,
}

/// Compatibility navigation width in logical pixels when no width is declared.
pub(crate) const DEFAULT_SIDEBAR_WIDTH: u16 = 212;

/// A validated layout and its immutable, pre-resolved styles.
#[derive(Debug, PartialEq, Eq)]
pub struct WindowDesign {
    declared_titlebar_controls: bool,
    declared_content_controls: bool,
    styles: [WindowStyle; 2],
    sidebar_width: Option<u16>,
    actions: [Option<(u16, Region)>; MAX_ACTIONS],
}

/// Compiler inputs. Sources are local text; network and script syntax aren't supported.
#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    /// Markup for the regions and named buttons.
    pub html: &'a str,
    /// Style rules for the dark theme.
    pub dark_css: &'a str,
    /// Style rules for the light theme.
    pub light_css: &'a str,
}

impl WindowDesign {
    /// Compiles all three inputs against action names owned by the caller.
    /// Returns no mutable resources or executable code.
    ///
    /// ```
    /// use orbita_ui::design::{Material, Sources, WindowDesign};
    /// let html = r#"<section data-orbita-design="1"><header id="titlebar"></header><main id="content"></main></section>"#;
    /// let css = "#titlebar { background-color: #1f1f1f; } #content { background-color: #1f1f1f; }";
    /// let design = WindowDesign::compile(Sources { html, dark_css: css, light_css: css }, &[]).unwrap();
    /// assert_eq!(design.style(false).content, Material::Solid(0x1f1f1f));
    /// ```
    pub fn compile(sources: Sources<'_>, registered: &[&str]) -> Result<Self, DesignError> {
        if [sources.html, sources.dark_css, sources.light_css].iter().any(|s| s.len() > MAX_DOCUMENT) {
            return Err(DesignError::TooLarge);
        }
        if registered.len() > MAX_REGISTERED_ACTIONS {
            return Err(DesignError::Action);
        }
        let layout = markup::parse(sources.html, registered)?;
        let dark = styles::parse(sources.dark_css, layout.sidebar_width.is_some())?;
        let light = styles::parse(sources.light_css, layout.sidebar_width.is_some())?;
        Ok(Self { styles: [dark, light], actions: layout.actions,
            sidebar_width: layout.sidebar_width,
            declared_titlebar_controls: layout.declared_titlebar_controls,
            declared_content_controls: layout.declared_content_controls })
    }

    /// Whether the titlebar explicitly opts into declaring all of its controls.
    /// Legacy markup without the opt-in keeps its default shell controls.
    pub(crate) fn declared_titlebar_controls(&self) -> bool {
        self.declared_titlebar_controls
    }

    /// Whether the content explicitly declares its opt-in controls.
    pub(crate) fn declared_content_controls(&self) -> bool {
        self.declared_content_controls
    }

    /// Retrieves a pre-validated dark (`false`) or light (`true`) style.
    pub fn style(&self, light: bool) -> WindowStyle {
        self.styles[usize::from(light)]
    }

    /// Returns the validated preferred navigation width in logical pixels.
    /// Returns `None` for absent navigation and `Some(0)` for explicitly
    /// hidden navigation. The renderer may reserve space for content.
    pub fn sidebar_width(&self) -> Option<u16> {
        self.sidebar_width
    }

    /// Resolves a declared button's ordinal to the caller's action index.
    /// Returns `None` for absent buttons and out-of-range ordinals.
    pub fn action(&self, ordinal: usize) -> Option<u16> {
        self.actions.get(ordinal).copied().flatten().map(|(index, _)| index)
    }

    /// Finds the declared button region for a registered action index.
    ///
    /// `index: u16` is the action's position in the caller's registration
    /// list. Returns `Some(region)` for a declared button, or `None` if the
    /// design does not declare it. This lookup does not execute the action.
    ///
    /// ```
    /// use orbita_ui::design::{Region, Sources, WindowDesign};
    /// let html = r#"<section data-orbita-design="1"><header id="titlebar"></header><main id="content"><button data-action="clear"></button></main></section>"#;
    /// let css = "#titlebar { background-color: #1f1f1f; } #content { background-color: #1f1f1f; }";
    /// let design = WindowDesign::compile(Sources { html, dark_css: css, light_css: css }, &["clear"]).unwrap();
    /// assert_eq!(design.action_region(0), Some(Region::Content));
    /// ```
    pub fn action_region(&self, index: u16) -> Option<Region> {
        self.actions.iter().flatten().find_map(|&(id, region)| (id == index).then_some(region))
    }

    /// Compiles a replacement outside frame rendering. On failure returns
    /// its diagnostic and leaves the previous design byte-for-byte intact.
    pub fn replace(&mut self, sources: Sources<'_>, registered: &[&str]) -> Result<(), DesignError> {
        let ready = Self::compile(sources, registered)?;
        *self = ready;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures(html: &'static str, dark_css: &'static str, light_css: &'static str) -> Sources<'static> {
        Sources { html, dark_css, light_css }
    }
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

    const FILES_ACTIONS: &[&str] = &["window.close", "files.up", "window.minimize", "window.maximize"];
    const CALC_ACTIONS: &[&str] = &["calculator.clear", "window.close", "window.minimize", "window.maximize", "calculator.copy"];

    #[test]
    fn sidebar_width_is_bounded_theme_independent_geometry() {
        let mut d = WindowDesign::compile(FILES, FILES_ACTIONS).unwrap();
        assert_eq!(d.sidebar_width(), Some(212));
        assert_eq!(WindowDesign::compile(CALC, CALC_ACTIONS).unwrap().sidebar_width(), None);
        for (raw, width) in [("160", 160), ("240", 240), ("280", 280)] {
            let html = FILES.html.replace(r#"nav id="sidebar""#, &alloc::format!("nav id=\"sidebar\" data-width=\"{raw}\""));
            d.replace(Sources { html: &html, ..FILES }, FILES_ACTIONS).unwrap();
            assert_eq!(d.sidebar_width(), Some(width));
            assert_eq!(d.style(false).sidebar, Some(Material::Glass));
            assert_eq!(d.style(true).sidebar, Some(Material::Glass));
        }
        for value in ["", "0", "159", "281", "220px", "21.2", "+212", "160 ", "２０８"] {
            let html = FILES.html.replace(r#"nav id="sidebar""#, &alloc::format!("nav id=\"sidebar\" data-width=\"{value}\""));
            assert_eq!(d.replace(Sources { html: &html, ..FILES }, FILES_ACTIONS), Err(DesignError::Markup));
            assert_eq!(d.sidebar_width(), Some(280)); // Keep the last-good width.
        }
        let wrong_region = FILES.html.replace(r#"main id="content""#, r#"main id="content" data-width="240""#);
        assert_eq!(d.replace(Sources { html: &wrong_region, ..FILES }, FILES_ACTIONS), Err(DesignError::Markup));
    }

    #[test]
    fn sidebar_width_accepts_editor_formatting_but_not_extra_attributes() {
        let seed = r#"nav id="sidebar""#;
        for nav in [
            "nav id=\"sidebar\"\n    data-width=\"270\"",
            "nav id=\"sidebar\"\tdata-width=\"270\"  ",
            "nav id=\"sidebar\"\r\n    data-width=\"270\"\n",
        ] {
            let html = FILES.html.replace(seed, nav);
            let design = WindowDesign::compile(Sources { html: &html, ..FILES }, FILES_ACTIONS)
                .expect("ordinary editor whitespace must preserve the layout");
            assert_eq!(design.sidebar_width(), Some(270));
        }
        for nav in [
            r#"nav id="sidebar"data-width="270""#,
            r#"nav id="sidebar" data-width="270" data-width="260""#,
            r#"nav id="sidebar" data-width=" 270""#,
            r#"nav id="sidebar" aria-label="Places""#,
        ] {
            let html = FILES.html.replace(seed, nav);
            assert_eq!(
                WindowDesign::compile(Sources { html: &html, ..FILES }, FILES_ACTIONS).err(),
                Some(DesignError::Markup)
            );
        }
    }

    #[test]
    fn layout_comments_do_not_register_controls_or_change_styles() {
        let tail = r#"<!-- <button data-action="foreign.open"></button> -->"#;
        let html = alloc::format!("<!-- author -->\n{}{tail}",
            FILES.html.replace("<header ", "<!-- region --><header "));
        let design = WindowDesign::compile(Sources { html: &html, ..FILES }, FILES_ACTIONS).unwrap();
        let stock = WindowDesign::compile(FILES, FILES_ACTIONS).unwrap();
        assert_eq!(design.sidebar_width(), stock.sidebar_width());
        for light in [false, true] {
            assert_eq!(design.style(light), stock.style(light));
        }
        for action in 0..4 {
            assert_eq!(design.action_region(action), stock.action_region(action));
        }
    }

    #[test]
    fn rejects_invalid_comment_without_replacing_the_current_layout() {
        let mut design = WindowDesign::compile(FILES, FILES_ACTIONS).unwrap();
        for html in [
            alloc::format!("<!-- incomplete {}", FILES.html),
            alloc::format!("<!-- nested <!-- comment -->{}", FILES.html),
            alloc::format!("{}<!-- incomplete", FILES.html),
            FILES.html.replace(r#"nav id="sidebar""#, r#"nav id="sidebar" <!-- invalid -->"#),
        ] {
            assert_eq!(design.replace(Sources { html: &html, ..FILES }, FILES_ACTIONS),
                       Err(DesignError::Markup));
            assert_eq!(design.sidebar_width(), Some(DEFAULT_SIDEBAR_WIDTH));
            assert_eq!(design.action_region(1), Some(Region::Sidebar));
        }
    }

    #[test]
    fn sidebar_hidden_preserves_style_and_rejects_ambiguous_attributes() {
        let old = r#"nav id="sidebar""#;
        let html = FILES.html.replace(old, r#"nav id="sidebar" hidden"#);
        let mut design = WindowDesign::compile(Sources { html: &html, ..FILES }, FILES_ACTIONS).unwrap();
        assert_eq!(design.sidebar_width(), Some(0));
        for light in [false, true] {
            assert_eq!(design.style(light).sidebar, Some(Material::Glass));
        }
        for nav in [r#"nav id="sidebar" hidden hidden"#, r#"nav id="sidebar" hidden data-width="200""#,
                    r#"nav id="sidebar" hidden="false""#] {
            let html = FILES.html.replace(old, nav);
            assert_eq!(design.replace(Sources { html: &html, ..FILES }, FILES_ACTIONS), Err(DesignError::Markup));
            assert_eq!(design.sidebar_width(), Some(0));
        }
        design.replace(FILES, FILES_ACTIONS).unwrap();
        assert_eq!(design.sidebar_width(), Some(DEFAULT_SIDEBAR_WIDTH));
    }

    #[test]
    fn resolves_the_two_stock_designs_and_actions() {
        let files = WindowDesign::compile(FILES, FILES_ACTIONS).unwrap();
        let calc = WindowDesign::compile(CALC, CALC_ACTIONS).unwrap();
        assert_eq!(files.style(false).sidebar, Some(Material::Glass));
        assert_eq!(files.style(true).sidebar, Some(Material::Glass));
        assert_eq!(files.style(false).titlebar, Material::Solid(0x1f1f1f));
        assert_eq!(files.style(true).content, Material::Solid(0xf5f5f5));
        assert!(files.declared_titlebar_controls());
        assert_eq!(files.action(0), Some(2));
        assert_eq!(files.action(1), Some(3));
        assert_eq!(files.action(3), Some(1));
        assert_eq!(calc.style(false).sidebar, None);
        assert_eq!(calc.style(true).titlebar, Material::Solid(0xf5f5f5));
        assert_eq!(calc.style(false).content, Material::Solid(0x1f1f1f));
        assert!(calc.declared_titlebar_controls());
        assert_eq!(calc.action(2), Some(1));
        assert_eq!(calc.action(3), Some(0));
        assert!(!calc.declared_content_controls());
        assert!(!files.declared_content_controls());
        assert_eq!(calc.action(16), None);
    }

    #[test]
    fn rejects_missing_bindings_and_failed_replace_keeps_both_old_themes() {
        let mut existing = WindowDesign::compile(FILES, FILES_ACTIONS).unwrap();
        let before = (existing.style(false), existing.style(true), existing.action(1), existing.declared_titlebar_controls());
        assert_eq!(existing.replace(CALC, &["window.close"]), Err(DesignError::Action));
        assert_eq!(existing.replace(fixtures(CALC.html, CALC.dark_css, "#content { unknown: x; }"), CALC_ACTIONS), Err(DesignError::Style));
        assert_eq!(before, (existing.style(false), existing.style(true), existing.action(1), existing.declared_titlebar_controls()));
        existing.replace(CALC, CALC_ACTIONS).unwrap();
        assert_eq!(existing.style(true).sidebar, None);
    }

    #[test]
    fn rejects_structural_errors_unbounded_sources_and_unsupported_syntax() {
        let allowed = CALC_ACTIONS;
        assert_eq!(WindowDesign::compile(CALC, &["window.close"; MAX_REGISTERED_ACTIONS + 1]), Err(DesignError::Action));
        for bad in [
            "<script>alert(1)</script>", "<section data-orbita-design=\"2\"></section>",
            "<section data-orbita-design=\"1\"><main id=\"content\"></section>",
            "<section data-orbita-design=\"1\"><header id=\"titlebar\" onclick=\"x\"></header></section>",
        ] {
            assert_eq!(WindowDesign::compile(fixtures(bad, CALC.dark_css, CALC.light_css), allowed), Err(DesignError::Markup));
        }
        let long = alloc::string::String::from("x").repeat(MAX_DOCUMENT + 1);
        assert_eq!(WindowDesign::compile(Sources { html: &long, ..CALC }, allowed), Err(DesignError::TooLarge));
        for css in [
            "@import 'remote.css';", "#content { background-color: #abc; }",
            "#content { background-color: #ffffff; --orbita-material: glass; }",
            "#content { background-image: url(https://example.com/a); }",
        ] {
            assert_eq!(WindowDesign::compile(fixtures(CALC.html, css, CALC.light_css), allowed), Err(DesignError::Style));
        }
        let duplicate = "#content { background-color: #ffffff; } #content { background-color: #222222; }";
        assert_eq!(WindowDesign::compile(fixtures(CALC.html, duplicate, CALC.light_css), allowed), Err(DesignError::Regions));
    }
}
