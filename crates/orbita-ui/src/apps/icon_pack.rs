//! Bounded application tiles. Only explicit imports and login touch the volume.
use super::{AppKind, Ui};
use crate::{
    Rect,
    gfx::{
        bitmap::{BitmapWallpaper, crc32},
    },
    icons::Icon,
    system::{SystemPort, parent_path},
};
use alloc::{format, string::String, sync::Arc, vec::Vec};

mod colors;
pub(crate) mod documents;
pub(crate) mod library;
const MAX_BYTES: usize = 256 * 1024;
type Tile = (usize, Arc<BitmapWallpaper>);
#[derive(Default)]
pub(crate) struct Icons {
    overrides: Vec<(AppKind, Tile)>,
    stock: Vec<Option<Tile>>,
    dark: Vec<Option<Tile>>,
    etched: Vec<Option<Tile>>,
    clear: f32,
    tint: f32,
    pub(crate) scale: Option<f32>,
    night: f32,
    pub(crate) depth: f32,
    pub(crate) parallax: f32,
    radius: Option<f32>,
    documents: Vec<Option<Tile>>,
    dark_documents: Vec<Option<Tile>>,
    library: alloc::collections::BTreeMap<String, Tile>,
}

// Arc-backed, immutable pixels are shared by the dock, phone and launcher.
// This table is also the allow-list for the declarative shell layout.
macro_rules! tiles {
    ($($name:literal),+ $(,)?) => {
        const GLASS: &[&[u8]] = &[$(
            include_bytes!(concat!("../../../../assets/icons/tide/ui/glass/", $name, ".png")),
        )+];
        const TILES: &[(&str, &[u8], &[u8])] = &[$((
            $name,
            include_bytes!(concat!("../../../../assets/icons/tide/ui/", $name, ".png")),
            include_bytes!(concat!("../../../../assets/icons/tide/ui/night/", $name, ".png")),
        )),+];
    };
}
tiles! {
    "appearance", "browser", "calculator", "camera", "desktop", "display", "downloads",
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

pub(crate) fn command<'a>(
    look: &mut crate::ui::Look,
    arg: &str,
    mut parts: impl Iterator<Item = &'a str>,
) -> Option<String> {
    let extra = parts.next();
    if parts.next().is_some() { return None; }
    if arg == "labels" {
        let value = extra?;
        look.hide_phone_labels = match value {
            "off" => true,
            "on" => false,
            _ => return None,
        };
        return Some(format!("icons labels {value}"));
    }
    if arg == "size" {
        let value = extra?.parse::<u8>().ok().filter(|v| (75..=115).contains(v))?;
        look.icon_size = value;
        return Some(format!("icons size {value}%"));
    }
    let mode = match arg {
        "auto" | "default" => 0,
        "accent" => 1,
        "custom" => 2,
        "light" => 3,
        "dark" => 4,
        "clear" | "glass" => 5,
        _ => return None,
    };
    if let Some(value) = extra {
        if !matches!(mode, 1 | 5) { return None; }
        look.icon_tone = match value {
            "auto" => 0,
            "light" => 1,
            "dark" => 2,
            _ => return None,
        };
    }
    look.icon_style = mode;
    Some(if let Some(tone) = extra { format!("icons {arg} {tone}") } else { format!("icons {arg}") })
}

/// One shared blend for the entire frame. A change of tint never decodes
/// another file or builds a per-size raster.
pub(crate) fn prepare(ui: &mut Ui, mode: crate::tokens::ThemeMode, radius: f32) {
    let dark = match ui.look.icon_style {
        3 => false,
        4 => true,
        1 | 5 if ui.look.icon_tone != 0 => ui.look.icon_tone == 2,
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
    ui.app_icons.clear = ui.anim(
        crate::ui::id("application-clear-icons"),
        if matches!(ui.look.icon_style, 1 | 5) { 1. } else { 0. },
        duration,
        crate::anim::Ease::Soft,
    );
    ui.app_icons.tint = ui.anim(
        crate::ui::id("application-tint-icons"),
        if ui.look.icon_style == 1 { 1. } else { 0. },
        duration,
        crate::anim::Ease::Soft,
    );
    ui.app_icons.scale = Some(ui.anim(
        crate::ui::id("application-size"),
        f32::from(ui.look.icon_size.clamp(75, 115)) * 0.01,
        duration,
        crate::anim::Ease::Soft,
    ));
    ui.app_icons.radius = Some(radius);
    if matches!(ui.look.icon_style, 1 | 5) {
        prepare_etched(&mut ui.app_icons);
    }
}

fn prepare_etched(icons: &mut Icons) {
    if icons.etched.is_empty() {
        // Keep transparent sublayers from the authored drawing. A luminance
        // conversion loses the holes in the dial, keys and overlapping petals.
        icons.etched.extend(GLASS.iter().map(|raw| decode(raw)));
    }
}

/// Reduce transmission over bright scenery. A continuous response avoids
/// toggling between two palettes while the dock moves or a sheet slides.
fn veil(average: f32, depth: f32, night: f32) -> [f32; 2] {
    let w = ((average - 92.) / 150.).clamp(0., 1.);
    let w = w * w * (3. - 2. * w);
    [0.96 - depth * (0.88 - 0.075 * night - 0.24 * w),
     0.98 - depth * (0.81 - 0.08 * night - 0.18 * w)]
}

/// Use one of the installed tiles in the material selector. No duplicate
/// application icon is decoded and the home screen keeps its live state.
pub(crate) fn sample(ui: &mut Ui, mode: u8, r: Rect) -> bool {
    if mode == 2 {
        let Some((_, tile)) = ui.app_icons.overrides.first() else { return false; };
        ui.p.bitmap_card(r,r.w * ui.app_icons.radius.unwrap_or(0.24),ui.theme.accent,|| Some(tile.clone()));
        return true;
    }
    if mode != 0 { prepare_etched(&mut ui.app_icons); }
    surface(ui,"browser",r,Some(mode))
}

pub(crate) fn stock(ui: &mut Ui, name: &str, r: Rect) -> bool {
    surface(ui,name,r,None)
}

fn surface(ui: &mut Ui, name: &str, r: Rect, material: Option<u8>) -> bool {
    let Some(index) = TILES.iter().position(|(k, ..)| *k == name) else {
        return false;
    };
    let icons = &ui.app_icons;
    let Some(Some(day)) = icons.stock.get(index) else {
        return false;
    };
    let night = icons.dark.get(index).and_then(Option::as_ref).unwrap_or(day);
    let r = r.snap();
    let radius = r.w * icons.radius.unwrap_or(0.24);
    let [a, b, c, d] = colors::field(name).map(crate::Color::rgb_hex);
    let k = icons.night;
    let depth = if r.w >= 20. { icons.depth } else { 0. };
    let etched = icons.etched.get(index).and_then(Option::as_ref);
    let tint = material.map_or(icons.tint, |v| if v == 1 { 1. } else { 0. });
    let clear = if etched.is_some() {
        material.map_or(icons.clear, |v| if matches!(v,1|5) { 1. } else { 0. })
    } else { 0. };
    let pearl = crate::Color::rgb_hex(0xdaeeff).mix(crate::Color::rgb_hex(0x96b4ec), k);
    let pool = crate::Color::rgb_hex(0x304c65).mix(crate::Color::rgb_hex(0x0a1638), k);
    let accent = ui.theme.accent.mix(crate::Color::rgb_hex(0x091229), 0.15 + k * 0.40);
    let first = a.mix(c, k).with_alpha(1. - depth * (0.028 + 0.105 * k));
    let last = b.mix(d, k).with_alpha(1. - depth * (0.011 + 0.073 * k));
    let mut pool = pool;
    let average = if clear > 0. && depth > 0. {
        ui.p.frame().bitmap_background.as_ref().map_or(192. - k * 128., |bitmap| {
            let light = f32::from(bitmap.label_luma(ui.screen(), r).0);
            // Pass the local hue through the shade on bright wallpaper.
            // This keeps light blue or green fields from going flat grey.
            let sample = bitmap.cover_color(ui.screen(), r.center());
            pool = pool.mix(sample.mix(crate::Color::BLACK, 0.48), (light / 310.) * (1. - k * 0.61));
            light
        })
    } else { 0. };
    let [face, foot] = veil(average, depth, k);
    let pearl = pool.mix(pearl, depth * (0.82 - (average / 255.) * 0.62));
    let accent_top = accent.mix(ui.theme.accent, 0.32).with_alpha(1. - 0.50 * depth);
    let accent_bottom = accent.mix(pool, 0.32).with_alpha(1. - 0.29 * depth);
    let top = pearl.with_alpha(face).mix(accent_top, tint);
    let bottom = pool.with_alpha(foot).mix(accent_bottom, tint);
    let top = first.mix(top, clear);
    let bottom = last.mix(bottom, clear);
    ui.p.lens(r, radius, [top, bottom], depth);
    if depth > 0.002 && r.w >= 38. {
        // An outside-only shadow shares the same footprint as the glass.
        // It cannot darken the transparent center of the tile.
        let dy = r.w * 0.041;
        let color = crate::Color::rgb_hex(0x020a27).with_alpha(depth * (0.22 + 0.06 * clear));
        ui.p.shadow(r, radius, crate::gfx::Shadow::new(0., dy, r.w * 0.091, -dy * 0.29, color));
    }
    // Day/night artwork and the clear symbol are separate foreground
    // layers. Keep them registered during a material change. Painted
    // artwork is closer to the base, so its travel is more restrained.
    let motion = if ui.look.animations {
        icons.parallax * depth * (0.64 + 0.36 * clear)
    } else { 0. };
    if clear < 1. {
        if clear > 0. { ui.p.push_opacity(1. - clear); }
        draw_pair(&mut ui.p, r, radius, ui.theme.accent, [day, night], k, motion);
        if clear > 0. { ui.p.pop_opacity(); }
    }
    if clear > 0. {
        ui.p.push_opacity(clear);
        ui.p.glass_symbol(r, radius, ui.theme.accent, motion, || etched.cloned());
        ui.p.pop_opacity();
    }
    true
}

fn draw_pair(
    painter: &mut crate::gfx::Painter,
    rect: Rect,
    radius: f32,
    fallback: crate::Color,
    [day, night]: [&Tile; 2],
    k: f32,
    motion: f32,
) {
    if k < 1. {
        painter.glass_symbol(rect, radius, fallback, motion, || Some(day.clone()));
    }
    if k > 0. {
        if k < 1. {
            painter.push_opacity(k);
        }
        painter.glass_symbol(rect, radius, fallback, motion, || Some(night.clone()));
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
    let depth = if r.w >= 20. { ui.app_icons.depth } else { 0. };
    ui.lens(r, radius, base.with_alpha(1. - depth * 0.28));
    ui.icon_w(icon, r.inset(r.w * 0.225), ink, 1.12);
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

pub(crate) fn paint(ui: &mut Ui, app: AppKind, r: Rect, _icon: Icon) -> bool {
    if ui.look.icon_style == 2
        && let Some((_, tile)) = ui.app_icons.overrides.iter().find(|(kind, _)| *kind == app)
    {
        let radius = r.w * ui.app_icons.radius.unwrap_or(0.24);
        ui.p.bitmap_card(r, radius, ui.theme.accent, || Some(tile.clone()));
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
        prepare_etched(&mut tiles);
        assert_eq!(tiles.stock.len(), tiles.dark.len());
        assert_eq!(tiles.etched.len(), tiles.dark.len());
        for tile in tiles.stock.iter().chain(&tiles.dark).chain(&tiles.etched) {
            let (id, bitmap) = tile.as_ref().unwrap();
            assert!(bitmap.dimensions() == (128, 128) && !ids.contains(id));
            ids.push(*id);
        }
        for kind in AppKind::ALL {
            assert!(TILES.iter().any(|(name, ..)| *name == key(kind)));
        }
    }

    #[test]
    fn symbols_keep_contrast_on_bright_backdrops_and_respect_glass_strength() {
        for tone in [0., 0.4, 1.] {
            let mut last = veil(0., 1., tone);
            for luma in 0..=255 {
                let v = veil(luma as f32, 1., tone);
                for i in 0..2 {
                    assert!(v[i] >= last[i] && v[i]-last[i] < 0.005);
                    assert!(v[i] > 0. && v[i] < 0.56);
                }
                last = v;
            }
            assert!(last[0] > 0.31);
            assert!(veil(255., 0., tone)[0] > 0.90);
        }
    }

    #[test]
    fn glass_symbol_tracks_local_light_without_moving_other_hit_boxes() {
        let mut ui = Ui::new();
        ui.app_icons.restore(crate::system::DemoSystem::boxed().as_mut());
        ui.app_icons.depth = 1.;
        ui.app_icons.parallax = 1.;
        ui.look.icon_style = 5;
        ui.look.animations = true;
        let spot = crate::Vec2::new(55., 41.);
        let draw = |ui: &mut Ui, tilt: Option<crate::Vec2>| {
            ui.begin(&crate::FrameInput {width: 320, height: 640, scale: 1., ..Default::default()});
            prepare(ui, crate::tokens::ThemeMode::Light, 0.24);
            ui.p.sky = tilt;
            ui.p.illumination = Some((spot, 1.));
            for x in [2., 140.] {
                assert!(stock(ui,"browser",Rect::new(x,4.,72.,72.)));
            }
            let f = ui.p.frame();
            assert_eq!(f.previews.len(), 2);
            assert_eq!(f.previews[0].card, [2,4,72,72]);
            assert!(Arc::ptr_eq(&f.previews[0].image, &f.previews[1].image));
            let delta = |idx:usize| f.instances[f.previews[idx].position].uv[0];
            [delta(0),delta(1)]
        };
        let [close,far] = draw(&mut ui,None);
        assert!(close > 0.5 && close < 3.1 && far == 0.);
        let mut painted = Ui::new();
        painted.app_icons.restore(crate::system::DemoSystem::boxed().as_mut());
        painted.app_icons.depth = 1.;
        painted.app_icons.parallax = 1.;
        painted.look.icon_style = 0;
        painted.look.animations = true;
        let [near, distant] = draw(&mut painted,None);
        assert!(near > 0.25 && near < close && distant == 0.);
        painted.app_icons.depth = 0.;
        assert_eq!(draw(&mut painted,None),[0.,0.]);
        let tilt = Some(crate::Vec2::new(-0.20,-0.98));
        assert!(draw(&mut ui,tilt)[1] > 0.);
        ui.app_icons.parallax = 0.;
        assert_eq!(draw(&mut ui,tilt), [0.,0.]);
        ui.app_icons.parallax = 1.;
        ui.look.animations = false;
        assert_eq!(draw(&mut ui,tilt), [0.,0.]);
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
    fn clear_style_material_and_mask_are_drawn_once_and_reused() {
        let mut ui = Ui::new();
        ui.app_icons.restore(crate::system::DemoSystem::boxed().as_mut());
        ui.app_icons.depth = 0.9;
        ui.look.icon_style = 5;
        ui.look.animations = false;
        let paint = |ui: &mut Ui, time| {
            ui.begin(&crate::FrameInput {
                width: 480, height: 1040, scale: 1., time, ..Default::default()
            });
            prepare(ui, crate::tokens::ThemeMode::Dark, 0.24);
            assert!(stock(ui, "settings", Rect::new(16., 120., 62., 62.)));
            let frame = ui.p.end_frame();
            assert_eq!(frame.previews.len(), 1);
            assert!(frame.instances[0].color1[3] < 0.55);
            frame.previews[0].image.clone()
        };
        let mask = paint(&mut ui, 1.);
        assert!(Arc::ptr_eq(&mask, &paint(&mut ui, 2.)));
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
