//! Bounded application tiles. Only explicit imports and login touch the volume.
use super::{AppKind, Ui};
use crate::{
    Rect,
    gfx::{
        Paint,
        bitmap::{BitmapWallpaper, crc32},
    },
    icons::Icon,
    system::{SystemPort, parent_path},
};
use alloc::{format, string::String, sync::Arc, vec::Vec};

pub(crate) mod documents;
pub(crate) mod library;
const MAX_BYTES: usize = 256 * 1024;
type Tile = (usize, Arc<BitmapWallpaper>);
#[derive(Default)]
pub(crate) struct Icons {
    overrides: Vec<(AppKind, Tile)>,
    stock: Vec<Option<Tile>>,
    documents: Vec<Option<Tile>>,
    library: alloc::collections::BTreeMap<String, Tile>,
}

// Arc-backed, immutable pixels are shared by the dock, phone and launcher.
// This table is also the allow-list for the declarative shell layout.
const TILES: [(&str, &[u8]); 18] = [
    (
        "appearance",
        include_bytes!("../../../../assets/icons/tide/ui/appearance.png"),
    ),
    (
        "browser",
        include_bytes!("../../../../assets/icons/tide/ui/browser.png"),
    ),
    (
        "calculator",
        include_bytes!("../../../../assets/icons/tide/ui/calculator.png"),
    ),
    (
        "desktop",
        include_bytes!("../../../../assets/icons/tide/ui/desktop.png"),
    ),
    (
        "display",
        include_bytes!("../../../../assets/icons/tide/ui/display.png"),
    ),
    (
        "downloads",
        include_bytes!("../../../../assets/icons/tide/ui/downloads.png"),
    ),
    (
        "editor",
        include_bytes!("../../../../assets/icons/tide/ui/editor.png"),
    ),
    (
        "files",
        include_bytes!("../../../../assets/icons/tide/ui/files.png"),
    ),
    (
        "monitor",
        include_bytes!("../../../../assets/icons/tide/ui/monitor.png"),
    ),
    (
        "network",
        include_bytes!("../../../../assets/icons/tide/ui/network.png"),
    ),
    (
        "orbita",
        include_bytes!("../../../../assets/icons/tide/ui/orbita.png"),
    ),
    (
        "packages",
        include_bytes!("../../../../assets/icons/tide/ui/packages.png"),
    ),
    (
        "photos",
        include_bytes!("../../../../assets/icons/tide/ui/photos.png"),
    ),
    (
        "security",
        include_bytes!("../../../../assets/icons/tide/ui/security.png"),
    ),
    (
        "settings",
        include_bytes!("../../../../assets/icons/tide/ui/settings.png"),
    ),
    (
        "sound",
        include_bytes!("../../../../assets/icons/tide/ui/sound.png"),
    ),
    (
        "terminal",
        include_bytes!("../../../../assets/icons/tide/ui/terminal.png"),
    ),
    (
        "video",
        include_bytes!("../../../../assets/icons/tide/ui/video.png"),
    ),
];

fn key(kind: AppKind) -> &'static str {
    if matches!(kind, AppKind::About | AppKind::Native) {
        "orbita"
    } else {
        kind.key()
    }
}

pub(crate) fn stock(ui: &mut Ui, name: &str, r: Rect) -> bool {
    let Some(index) = TILES.iter().position(|(k, _)| *k == name) else {
        return false;
    };
    let Some(Some(tile)) = ui.app_icons.stock.get(index) else {
        return false;
    };
    draw(&mut ui.p, r, tile.clone());
    true
}

fn draw(p: &mut crate::gfx::Painter, r: Rect, source: Tile) {
    let radius = r.w * 0.235;
    if r.w >= 32. {
        p.shadow(
            r,
            radius,
            crate::gfx::Shadow::new(
                0.,
                r.w * 0.058,
                r.w * 0.105,
                0.,
                crate::Color::hex(0x0510294C),
            ),
        );
    }
    p.bitmap_card(r, radius, crate::Color::rgb_hex(0x467BEC), || Some(source));
    if r.w >= 24. {
        p.inset_highlight(r, radius, crate::Color::hex(0xFFFFFF63));
        p.stroke_rect(r, radius, 1., crate::Color::hex(0xFFFFFF29));
    }
}

fn destination(app: AppKind) -> String {
    format!("/home/user/.orbita-icon-{}.png", app.key())
}

fn decode(raw: &[u8]) -> Option<Tile> {
    if raw.len() > MAX_BYTES || !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    for dim in raw.get(16..24)?.chunks_exact(4) {
        if !(1..=256).contains(&u32::from_be_bytes(dim.try_into().ok()?)) {
            return None;
        }
    }
    Some((crc32(raw) as usize, Arc::new(BitmapWallpaper::icon(raw)?)))
}

impl Icons {
    pub(crate) fn restore(&mut self, sys: &mut dyn SystemPort) {
        self.overrides.clear();
        self.load_library(sys);
        if self.documents.is_empty() {
            self.documents
                .extend(documents::ART.iter().map(|p| decode(p)));
        }
        if self.stock.is_empty() {
            self.stock.extend(TILES.iter().map(|(_, png)| decode(png)));
        }
        for kind in AppKind::ALL {
            if let Some(raw) = sys.read_limited(&destination(kind), MAX_BYTES) {
                if let Some(tile) = decode(&raw) {
                    self.overrides.push((kind, tile));
                }
            }
        }
    }

    pub(crate) fn install(
        &mut self,
        sys: &mut dyn SystemPort,
        kind: AppKind,
        path: &str,
    ) -> Result<(), String> {
        if path == "default" {
            if self.overrides.iter().any(|(app, _)| *app == kind) {
                sys.remove(&destination(kind))?;
                self.overrides.retain(|(app, _)| *app != kind);
            }
            return Ok(());
        }
        let (raw, tile) = if let Some(name) = path.strip_prefix('@') {
            self.resolve(sys, name)?
        } else {
            library::read(sys, path)?
        };
        sys.write_file(&destination(kind), &raw)?;
        self.overrides.retain(|(app, _)| *app != kind);
        self.overrides.push((kind, tile));
        Ok(())
    }
}

pub(crate) fn paint(ui: &mut Ui, app: AppKind, r: Rect, icon: Icon) -> bool {
    let theme = ui.theme;
    let radius = 0.235 * r.w;
    match ui.look.icon_style {
        1 => {
            ui.p.rect(
                r,
                radius,
                Paint::linear(135., theme.accent, theme.accent_hover),
            );
            ui.p.stroke_rect(r, radius, 1., theme.glass_border);
            ui.icon(icon, r.inset(r.w * 0.235), theme.on_accent);
        }
        _ => {
            if ui.look.icon_style == 2 {
                if let Some((_, source)) =
                    ui.app_icons.overrides.iter().find(|(kind, _)| *kind == app)
                {
                    let source = source.clone();
                    ui.p.bitmap_card(r, 0., theme.accent, || Some(source));
                    return true;
                }
            }
            return stock(ui, key(app), r);
        }
    }
    true
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    #[test]
    fn bundled_tiles_are_distinct_and_cover_all_apps() {
        let mut tiles = Icons::default();
        tiles.restore(crate::system::DemoSystem::boxed().as_mut());
        let mut ids = Vec::new();
        for tile in &tiles.stock {
            let (id, bitmap) = tile.as_ref().unwrap();
            assert!(bitmap.dimensions() == (128, 128) && !ids.contains(id));
            ids.push(*id);
        }
        for kind in AppKind::ALL {
            assert!(TILES.iter().any(|(name, _)| *name == key(kind)));
        }
    }

    #[test]
    fn invalid_icon_does_not_replace_installed_copy() {
        let mut sys = crate::system::DemoSystem::boxed();
        let mut icons = Icons::default();
        let path = "/home/user/one.png";
        let png = include_bytes!("../../../../assets/wallpapers/previews/alpine.png");
        sys.write_file(path, png).unwrap();
        icons.install(sys.as_mut(), AppKind::Files, path).unwrap();
        sys.write_file(path, b"bad").unwrap();
        assert!(icons.install(sys.as_mut(), AppKind::Files, path).is_err());
        let mut next = Icons::default();
        next.restore(sys.as_mut());
        assert_eq!(next.overrides.len(), 1);
        assert_eq!(next.overrides[0].0, AppKind::Files);
        assert_eq!(next.overrides[0].1.0, crc32(png) as usize);
    }
}
