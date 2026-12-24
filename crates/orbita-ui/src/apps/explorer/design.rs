//! Files layout contract and responsive breakpoints.
use super::super::layout::{Document, Order, Style, Surface};
use alloc::string::String;
use orbita_abi::shell_actions as sdk;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Design {
    pub(super) places: Order<6>,
    pub(super) tags: Order<8>,
    pub(super) nav: Order<3>,
    pub(super) tools: Order<8>,
    pub(super) phone: Order<5>,
    pub(in crate::apps) surface: Surface,
    pub(crate) bar: f32,
    pub(super) sidebar: f32,
    pub(in crate::apps) opacity: f32,
    pub(super) step: f32,
    pub(super) inspector: bool,
    pub(super) details: f32,
    pub(super) tile_w: f32,
    pub(super) tile_h: f32,
    pub(super) gap: f32,
    pub(super) radius: f32,
    pub(super) fill: f32,
    pub(super) pitch: f32,
    pub(super) phone_w: f32,
    pub(super) touch: f32,
    pub(super) status: bool,
}

impl Design {
    pub(crate) fn parse(html: &str, css: &str) -> Result<Self, String> {
        let mut doc = Document::read(html)?;
        let mut style = Style::read(css)?;
        let out = Self {
            places: doc.nav("files-places", sdk::FILES_PLACES, &["home"])?,
            tags: doc.nav("files-tags", sdk::FILES_TAGS, &[])?,
            nav: doc.nav("files-nav", sdk::FILES_NAV, &["places"])?,
            tools: doc.nav("files-tools", sdk::FILES_TOOLS, &["location"])?,
            phone: doc.nav(
                "files-phone",
                sdk::FILES_PHONE,
                &["places", "location", "options"],
            )?,
            surface: style.surface()?,
            bar: style.px("--toolbar-width", 380, 960)?,
            sidebar: style.px("--sidebar-width", 176, 312)?,
            opacity: style.percent("--sidebar-opacity", 65, 100)?,
            step: style.px("--sidebar-step", 32, 60)?,
            inspector: style.choice("--inspector", &["auto", "hide"])? == 0,
            details: style.px("--inspector-width", 198, 320)?,
            tile_w: style.px("--tile-width", 86, 196)?,
            tile_h: style.px("--tile-height", 98, 176)?,
            gap: style.px("--tile-gap", 4, 26)?,
            radius: style.px("--tile-radius", 0, 36)?,
            fill: style.percent("--tile-fill", 0, 24)?,
            pitch: style.px("--row-height", 32, 72)?,
            phone_w: style.px("--phone-tile-width", 82, 178)?,
            touch: style.px("--touch-height", 44, 64)?,
            status: style.choice("--status", &["show", "hide"])? == 0,
        };
        doc.end()?;
        style.end()?;
        Ok(out)
    }

    pub(super) fn short_tools(self, width: f32, touch: bool) -> bool {
        touch || width < (self.tools.iter().len() - 1) as f32 * 32. + 130.
    }

    pub(crate) fn compact(self, width: f32, touch: bool) -> bool {
        touch || width < self.sidebar + 378.
    }

    pub(in crate::apps) fn side(self, width: f32, touch: bool, browsing: bool) -> f32 {
        if self.compact(width, touch) {
            if browsing { width } else { 0. }
        } else {
            self.sidebar
        }
    }

    pub(super) fn inspector_width(self, width: f32, height: f32) -> f32 {
        if self.inspector && width - self.details >= 400. && height >= 340. {
            self.details
        } else {
            0.
        }
    }

    pub(super) fn grid(self, width: f32, compact: bool) -> Grid {
        let gap = if compact { self.gap.min(10.) } else { self.gap };
        let preferred = if compact { self.phone_w } else { self.tile_w };
        let cols = (((width + gap) / (preferred + gap)) as usize).max(1);
        let cell = ((width + gap) / cols as f32 - gap).max(1.);
        Grid {
            columns: cols,
            tile: cell,
            pitch: cell + gap,
            row: self.tile_h + gap,
            height: self.tile_h,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Grid {
    pub columns: usize,
    pub tile: f32,
    pub pitch: f32,
    pub row: f32,
    pub height: f32,
}

impl Grid {
    /// Fit the last row if doing so preserves the two labels and at least
    /// 44 pixels of artwork. Keep a long directory at its designed density.
    pub(super) fn fit(mut self, available: f32, items: usize) -> Self {
        let rows = items.div_ceil(self.columns);
        if rows < 2 {
            return self;
        }
        let step = crate::math::floor(available / rows as f32);
        if step < self.row && step >= self.row * 0.84 && step >= 102. {
            let gap = (self.row - self.height).min((step - 98.).max(4.));
            self.row = step;
            self.height = step - gap;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = include_str!("../../../../../assets/apps/files/v1/layout.html");
    const CSS: &str = include_str!("../../../../../assets/apps/files/v1/style.css");

    #[test]
    fn defaults_adapt_to_inspector_and_three_phone_columns() {
        let d = Design::parse(HTML, CSS).unwrap();
        assert_eq!(d.side(360., true, false), 0.);
        assert_eq!(d.side(360., true, true), 360.);
        assert_eq!(d.side(860., false, false), 212.);
        assert_eq!(d.inspector_width(648., 482.), 232.);
        assert_eq!(d.inspector_width(648., 253.), 0.);
        assert_eq!(d.grid(332., true).columns, 3);
        assert_eq!(d.grid(376., false).columns, 3);
        for width in 100..1600 {
            let w = width as f32;
            let g = d.grid(w, w < 480.);
            assert!(g.columns != 0 && g.tile > 0.);
            assert!((g.pitch * (g.columns - 1) as f32 + g.tile - w).abs() < 0.001);
        }
    }

    #[test]
    fn modest_overflow_fits_the_final_labels_without_compressing_long_directories() {
        let d = Design::parse(HTML, CSS).unwrap();
        let grid = d.grid(376., false);
        let fitted = grid.fit(438., 12);
        assert!(fitted.row * 4. <= 438. && fitted.height >= 98. && fitted.height < fitted.row);
        assert_eq!(grid.fit(438., 13).row, grid.row);
        assert_eq!(grid.fit(438., 0).row, grid.row);
        assert_eq!(grid.fit(120., 8).row, grid.row);
    }

    #[test]
    fn identity_survives_reordering_and_unregistered_actions_are_rejected() {
        let html = HTML
            .replace("downloads", "temp")
            .replace("projects", "downloads")
            .replace("temp", "projects");
        let d = Design::parse(&html, &CSS.replace("212px", "196px")).unwrap();
        assert_eq!(d.places.iter().nth(1), Some(2));
        assert_eq!(d.sidebar, 196.);
        for bad in ["", "downloads", "shell", "../escape", "terminal"] {
            assert!(Design::parse(&HTML.replace("home", bad), CSS).is_err());
        }
        for bad in ["-1px", "313px", "8.5px", "20%", "url(file)"] {
            assert!(Design::parse(HTML, &CSS.replace("212px", bad)).is_err());
        }
        assert!(
            Design::parse(
                &HTML.replace("<button data-action=\"location\"></button>", ""),
                CSS
            )
            .is_err()
        );
    }
}
