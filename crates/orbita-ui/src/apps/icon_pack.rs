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
    dark: Vec<Option<Tile>>,
    night: f32,
    radius: Option<f32>,
    documents: Vec<Option<Tile>>,
    dark_documents: Vec<Option<Tile>>,
    library: alloc::collections::BTreeMap<String, Tile>,
}

// Arc-backed, immutable pixels are shared by the dock, phone and launcher.
// This table is also the allow-list for the declarative shell layout.
macro_rules! tiles {
    ($($name:literal),+ $(,)?) => {
        const TILES: &[(&str, &[u8], &[u8])] = &[$((
            $name,
            include_bytes!(concat!("../../../../assets/icons/tide/ui/", $name, ".png")),
            include_bytes!(concat!("../../../../assets/icons/tide/ui/night/", $name, ".png")),
        )),+];
    };
}
tiles! {
    "appearance", "browser", "calculator", "desktop", "display", "downloads",
    "editor", "files", "monitor", "network", "orbita", "packages", "photos", "phone",
    "security", "settings", "sound", "terminal", "video",
}

fn key(kind: AppKind) -> &'static str {
    if matches!(kind, AppKind::About | AppKind::Native) {
        "orbita"
    } else {
        kind.key()
    }
}

/// One shared blend for the entire frame. A change of tint never decodes
/// another file or builds a per-size raster.
pub(crate) fn prepare(ui: &mut Ui, mode: crate::tokens::ThemeMode, radius: f32) {
    let dark = match ui.look.icon_style {
        3 => false,
        4 => true,
        _ => mode == crate::tokens::ThemeMode::Dark,
    };
    let duration = if ui.look.animations {
        crate::tokens::motion::BASE
    } else {
        0.
    };
    ui.app_icons.night = ui.anim(
        crate::ui::id("application-night-icons"),
        if dark { 1. } else { 0. },
        duration,
        crate::anim::Ease::Soft,
    );
    ui.app_icons.radius = Some(radius);
}

pub(crate) fn stock(ui: &mut Ui, name: &str, r: Rect) -> bool {
    let Some(index) = TILES.iter().position(|(k, ..)| *k == name) else {
        return false;
    };
    let icons = &ui.app_icons;
    let Some(Some(day)) = icons.stock.get(index) else {
        return false;
    };
    let night = icons.dark.get(index).and_then(Option::as_ref).unwrap_or(day);
    let radius = r.w * icons.radius.unwrap_or(0.24);
    draw_pair(&mut ui.p, r, radius, ui.theme.accent, day, night, icons.night);
    true
}

fn draw_pair(
    painter: &mut crate::gfx::Painter,
    rect: Rect,
    radius: f32,
    fallback: crate::Color,
    day: &Tile,
    night: &Tile,
    k: f32,
) {
    if k < 1. {
        painter.bitmap_card(rect, radius, fallback, || Some(day.clone()));
    }
    if k > 0. {
        if k < 1. {
            painter.push_opacity(k);
        }
        painter.bitmap_card(rect, radius, fallback, || Some(night.clone()));
        if k < 1. {
            painter.pop_opacity();
        }
    }
}

/// Recolor a system glyph in accent mode. This is also the fallback in
/// minimal SDK previews where no bundled sprites have been loaded.
pub(crate) fn accent(ui: &mut Ui, r: Rect, icon: Icon) {
    let t = ui.theme;
    let radius = r.w * ui.app_icons.radius.unwrap_or(0.24);
    let k = ui.app_icons.night;
    let base = t.accent.mix(crate::Color::rgb_hex(0x181A20), k * 0.92);
    let ink = t.on_accent.mix(t.accent_text, k);
    ui.p.rect(r, radius, Paint::Solid(base));
    ui.icon_w(icon, r.inset(r.w * 0.19), ink, 1.16);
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
            self.documents.extend(documents::ART.iter().map(|p| decode(p)));
            self.dark_documents
                .extend(documents::NIGHT.iter().map(|p| decode(p)));
        }
        if self.stock.is_empty() {
            self.stock.extend(TILES.iter().map(|(_, day, _)| decode(day)));
            self.dark.extend(TILES.iter().map(|(_, _, night)| decode(night)));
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
    if ui.look.icon_style == 2
        && let Some((_, tile)) = ui.app_icons.overrides.iter().find(|(kind, _)| *kind == app)
    {
        let radius = r.w * ui.app_icons.radius.unwrap_or(0.24);
        ui.p.bitmap_card(r, radius, ui.theme.accent, || Some(tile.clone()));
        return true;
    }
    if ui.look.icon_style == 1 {
        accent(ui, r, icon);
        return true;
    }
    stock(ui, key(app), r)
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    #[test]
    fn bundled_tiles_are_distinct_and_cover_all_apps() {
        let mut tiles = Icons::default();
        tiles.restore(crate::system::DemoSystem::boxed().as_mut());
        let mut ids = Vec::new();
        assert_eq!(tiles.stock.len(), tiles.dark.len());
        for tile in tiles.stock.iter().chain(&tiles.dark) {
            let (id, bitmap) = tile.as_ref().unwrap();
            assert!(bitmap.dimensions() == (128, 128) && !ids.contains(id));
            ids.push(*id);
        }
        for kind in AppKind::ALL {
            assert!(TILES.iter().any(|(name, ..)| *name == key(kind)));
        }
    }

    #[test]
    fn system_tiles_crossfade_together_and_keep_decoded_pixels() {
        use crate::tokens::ThemeMode::{Dark, Light};
        fn frame(ui: &mut Ui, time: f64, mode: crate::tokens::ThemeMode) -> Vec<(usize, f32)> {
            ui.begin(&crate::FrameInput {
                time,
                width: 320,
                height: 640,
                scale: 1.,
                ..Default::default()
            });
            prepare(ui, mode, 0.20);
            assert!(stock(ui, "browser", Rect::new(4., 4., 50., 50.)));
            documents::file(ui, "a.bin", false, Rect::new(60., 4., 50., 50.), ui.theme.accent);
            let f = ui.p.frame();
            assert_eq!(f.previews[0].radius, 10);
            f.previews
                .iter()
                .map(|d| (d.identity, f.instances[d.position].color0[3]))
                .collect()
        }
        let mut ui = Ui::new();
        ui.app_icons.restore(crate::system::DemoSystem::boxed().as_mut());
        ui.look.animations = true;
        let light = frame(&mut ui, 1., Light);
        let cached = ui.p.frame().previews[0].image.clone();
        assert_eq!(light.len(), 2);
        assert_eq!(frame(&mut ui, 2., Dark), light);
        let fade = frame(&mut ui, 2.12, Dark);
        assert_eq!(fade.len(), 4);
        assert!(fade[1].1 > 0. && fade[1].1 < 1.);
        assert_eq!(fade[1].1, fade[3].1);
        let dark = frame(&mut ui, 2.3, Dark);
        assert_eq!(dark.len(), 2);
        assert_ne!(light[0].0, dark[0].0);
        assert_ne!(light[1].0, dark[1].0);
        assert_eq!(fade[3].0, dark[1].0);
        ui.look.icon_style = 4;
        assert_eq!(frame(&mut ui, 3., Light), dark);
        ui.look.icon_style = 3;
        ui.look.animations = false;
        assert_eq!(frame(&mut ui, 3.01, Dark), light);
        assert!(Arc::ptr_eq(&cached, &ui.p.frame().previews[0].image));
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
