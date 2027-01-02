//! Bounded application tiles. Only explicit imports and login touch the volume.
use super::{AppKind, Ui};
use crate::{
    Rect,
    gfx::bitmap::{BitmapWallpaper, IconFilter, crc32},
    icons::Icon,
    system::{SystemPort, parent_path},
};
use alloc::{format, string::String, sync::Arc, vec::Vec};

mod colors;
pub(crate) mod documents;
pub(crate) mod library;
pub(crate) use library::Target;
const MAX_BYTES: usize = 256 * 1024;
pub(crate) type Tile = (usize, Arc<BitmapWallpaper>);
#[derive(Default)]
pub(crate) struct Icons {
    overrides: Vec<(Target, Tile)>,
    filter: IconFilter,
    stock: Vec<Option<Tile>>,
    dark: Vec<Option<Tile>>,
    etched: Vec<Option<Tile>>,
    clear: f32,
    tint: f32,
    pub(crate) scale: Option<f32>,
    night: f32,
    pub(crate) depth: f32,
    pub(crate) parallax: f32,
    pub(crate) press: f32,
    pub(crate) custom_glass: f32,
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
    "appearance", "browser", "calculator", "camera", "contacts", "desktop", "display", "downloads",
    "editor", "files", "monitor", "network", "orbita", "packages", "photos", "phone",
    "security", "settings", "sound", "terminal", "video", "paint", "office",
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
    [0.96 - depth * (0.88 - 0.075 * night - 0.465 * w),
     0.98 - depth * (0.81 - 0.08 * night - 0.435 * w)]
}

/// Use one of the installed tiles in the material selector. No duplicate
/// application icon is decoded and the home screen keeps its live state.
pub(crate) fn sample(ui: &mut Ui, mode: u8, r: Rect) -> bool {
    if mode == 2 {
        let Some((_, tile)) = ui.app_icons.overrides.iter().find(|(key, _)| matches!(key, Target::App(_))) else { return false; };
        custom(ui, r, tile.clone());
        return true;
    }
    if mode != 0 { prepare_etched(&mut ui.app_icons); }
    surface(ui, "browser", r, Some(mode), None)
}

pub(crate) fn stock(ui: &mut Ui, name: &str, r: Rect) -> bool {
    surface(ui, name, r, None, None)
}

/// Draw an alternate named shortcut, using the unpressed size for filtering.
pub(crate) fn shortcut(ui: &mut Ui, name: &str, r: Rect, rest: f32) -> bool {
    surface(ui, name, r, None, Some(rest))
}

/// A short contact compresses a tile. Release returns it to the very same
/// cell with a damped overshoot. Keep the label and the interaction rect
/// independent of the visible tile throughout, including on custom icons.
pub(crate) fn pressed(ui: &mut Ui, key: u64, tile: Rect, held: bool) -> Rect {
    if !ui.look.animations || ui.app_icons.press <= 0. {
        return tile;
    }
    let pressure = ui.anim(
        crate::ui::id2(key, 0x1c07),
        if held { 1. } else { 0. },
        if held { 0.104 } else { 0.34 },
        if held { crate::anim::Ease::Out } else { crate::anim::Ease::Settle },
    ) * ui.app_icons.press;
    if pressure.abs() < 0.001 { return tile; }
    let delta = ui.mouse.sub(tile.center());
    let side = tile.w.min(tile.h);
    let reach = (1. - delta.length() / side.max(1.)).max(0.);
    let offset = delta.scale(reach * 0.22 * pressure);
    tile.inset(side * 0.042 * pressure).translate(offset)
}

// Round the extent once in physical pixels, then center it. Rounding the
// four edges independently made a square become e.g. 58 x 59 during hover.
fn align(p: &crate::gfx::Painter, r: Rect) -> Rect {
    let dev = p.map_rect(r);
    if dev.w < 1. || dev.h < 1. {
        return r;
    }
    let w = crate::math::round(dev.w);
    let h = crate::math::round(dev.h);
    let dx = crate::math::round(dev.x + (dev.w - w) * 0.5) - dev.x;
    let dy = crate::math::round(dev.y + (dev.h - h) * 0.5) - dev.y;
    let inverse = r.w / dev.w;
    Rect::new(r.x + dx * inverse, r.y + dy * inverse, w * inverse, h * inverse)
}

fn surface(
    ui: &mut Ui, name: &str, r: Rect, material: Option<u8>, sampling_width: Option<f32>,
) -> bool {
    let Some(index) = TILES.iter().position(|(k, ..)| *k == name) else {
        return false;
    };
    let screen = ui.screen();
    let icons = &mut ui.app_icons;
    let Some(Some(day)) = icons.stock.get(index) else {
        return false;
    };
    let night = icons.dark.get(index).and_then(Option::as_ref).unwrap_or(day);
    let r = align(&ui.p, r);
    let side = ui.p.map_rect(Rect { w: sampling_width.unwrap_or(r.w), ..r }).w;
    let radius = r.w * icons.radius.unwrap_or(0.24);
    let [a, b, c, d] = colors::field(name).map(crate::Color::rgb_hex);
    let k = icons.night;
    let depth = icons.depth * crate::math::smoothstep(20., 30., r.w);
    let etched = icons.etched.get(index).and_then(Option::as_ref);
    let tint = material.map_or(icons.tint, |v| if v == 1 { 1. } else { 0. });
    let clear = if etched.is_some() {
        material.map_or(icons.clear, |v| if matches!(v,1|5) { 1. } else { 0. })
    } else { 0. };
    let pearl = crate::Color::rgb_hex(0xe6f6ff).mix(crate::Color::rgb_hex(0xafcfff), k);
    let pool = crate::Color::rgb_hex(0x193d78).mix(crate::Color::rgb_hex(0x030d2e), k);
    let accent = ui.theme.accent.mix(crate::Color::rgb_hex(0x091229), 0.10 + k * 0.39);
    let first = a.mix(c, k).with_alpha(1. - depth * (0.043 + 0.14 * k));
    let last = b.mix(d, k).with_alpha(1. - depth * (0.018 + 0.092 * k));
    let mut pool = pool;
    let average = if clear > 0. && depth > 0. {
        ui.p.frame().bitmap_background.as_ref().map_or(226. - k * 156., |bitmap| {
            let light = f32::from(bitmap.label_luma(screen, r).0);
            // Pass the local hue through the shade on bright wallpaper.
            // This keeps light blue or green fields from going flat grey.
            let sample = bitmap.cover_color(screen, r.center());
            pool = pool.mix(sample.mix(crate::Color::BLACK, 0.63), (light / 470.) * (1. - k * 0.61));
            light
        })
    } else { 0. };
    let [face, foot] = veil(average, depth, k);
    let pearl = pool.mix(pearl, depth * (0.91 - (average / 255.) * 0.70));
    let accent_top = accent.mix(ui.theme.accent, 0.52).with_alpha(1. - 0.39 * depth);
    let accent_bottom = accent.mix(pool, 0.22).with_alpha(1. - 0.23 * depth);
    let top = pearl.with_alpha(face).mix(accent_top, tint);
    let bottom = pool.with_alpha(foot).mix(accent_bottom, tint);
    let top = first.mix(top, clear);
    let bottom = last.mix(bottom, clear);
    ui.p.icon_lens(r, radius, [top, bottom], depth, clear);
    // A small tile moves through 38 px while the dock magnifies. Fade its
    // outside shadow in gradually instead of switching it on in one frame.
    let shadow = depth * crate::math::smoothstep(30., 46., r.w);
    if shadow > 0.002 {
        // An outside-only shadow shares the same footprint as the glass.
        // It cannot darken the transparent center of the tile.
        let dy = r.w * 0.034;
        let color = crate::Color::rgb_hex(0x020a27).with_alpha(shadow * (0.17 + 0.026 * clear));
        ui.p.shadow(r, radius, crate::gfx::Shadow::new(0., dy, r.w * 0.10, -dy * 0.24, color));
    }
    // Day/night artwork and the clear symbol are separate foreground
    // layers. Keep them registered during a material change. Painted
    // artwork is closer to the base, so its travel is more restrained.
    let motion = if ui.look.animations {
        icons.parallax * depth * (0.64 + 0.36 * clear)
    } else { 0. };
    if clear < 1. {
        if clear > 0. { ui.p.push_opacity(1. - clear); }
        draw_pair(&mut ui.p, &mut icons.filter, side, r, radius, ui.theme.accent, [day, night], k, motion);
        if clear > 0. { ui.p.pop_opacity(); }
    }
    if clear > 0. {
        ui.p.push_opacity(clear);
        ui.p.glass_symbol(r, radius, ui.theme.accent, motion, || {
            etched.map(|tile| sampled_tile(&mut icons.filter, tile, side))
        });
        ui.p.pop_opacity();
    }
    true
}

/// A 42 px tile can be a magnified 34 px dock item or a normal 42 px
/// shortcut. VirGL caches final-size sprites by content key and destination
/// geometry. Distinguish the reduced sources even at identical destinations.
fn sampled_tile(filter: &mut IconFilter, tile: &Tile, side: f32) -> Tile {
    let image = filter.sample(&tile.1, side);
    let level = if Arc::ptr_eq(&image, &tile.1) {
        0
    } else {
        match image.dimensions().0 {
            64 => 1,
            32 => 2,
            16 => 3,
            _ => 0,
        }
    };
    (tile.0 ^ (level << (usize::BITS - 2)), image)
}

fn draw_pair(
    painter: &mut crate::gfx::Painter,
    filter: &mut IconFilter,
    side: f32,
    rect: Rect,
    radius: f32,
    fallback: crate::Color,
    [day, night]: [&Tile; 2],
    k: f32,
    motion: f32,
) {
    if k < 1. {
        painter.glass_symbol(rect, radius, fallback, motion, || {
            Some(sampled_tile(filter, day, side))
        });
    }
    if k > 0. {
        if k < 1. {
            painter.push_opacity(k);
        }
        painter.glass_symbol(rect, radius, fallback, motion, || {
            Some(sampled_tile(filter, night, side))
        });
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
    let depth = ui.app_icons.depth * crate::math::smoothstep(20., 30., r.w);
    let fill = base.with_alpha(1. - depth * 0.28);
    let lit = fill.mix(crate::Color::WHITE.with_alpha(fill.a), 0.09 * depth);
    ui.p.icon_lens(r, radius, [lit, fill], depth, 0.);
    ui.icon_w(icon, r.inset(r.w * 0.225), ink, 1.12);
}

/// The neutral package mark is already part of the shell's stock set.
/// Share only these built-in pixels. Imported replacements, night tiles
/// and application-provided icons never enter this cell.
pub(crate) fn package_mark() -> Option<Tile> {
    static MARK: spin::Once<Option<Tile>> = spin::Once::new();
    MARK.call_once(|| {
        let (_, png, _) = TILES.iter().find(|(name, _, _)| *name == "packages")?;
        decode(png)
    }).clone()
}

fn day_tile((name, day, _): &(&str, &[u8], &[u8])) -> Option<Tile> {
    if *name == "packages" {
        package_mark()
    } else {
        decode(day)
    }
}

pub(crate) fn decode(raw: &[u8]) -> Option<Tile> {
    android(raw, None)
}

pub(crate) fn android_package(package: &orbita_apk::Package) -> Option<Tile> {
    android_artwork(
        package.icon(),
        package.vector_icon(),
        package.icon_background(),
    )
}

pub(crate) fn android_artwork(
    png: Option<&[u8]>,
    vector: Option<&[u8]>,
    background: Option<u32>,
) -> Option<Tile> {
    use crate::gfx::bitmap::svg;
    match (png, vector, background) {
        (Some(png), None, color) => android(png, color),
        (None, Some(data), None) if data.len() <= 16 * 1024 => {
            // Rasterize once per reviewed or installed snapshot. The same
            // immutable pixels feed the launcher, dock and notifications.
            let image = svg::render(
                data,
                svg::Options {
                    size: Some((96, 96)),
                    pixels: 96 * 96,
                    ..Default::default()
                },
            )?;
            Some(((crc32(data) ^ 0x5645_4354) as usize, Arc::new(image)))
        }
        _ => None,
    }
}

pub(crate) fn android(raw: &[u8], background: Option<u32>) -> Option<Tile> {
    if raw.len() > MAX_BYTES || !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    for dim in raw.get(16..24)?.chunks_exact(4) {
        if !(1..=256).contains(&u32::from_be_bytes(dim.try_into().ok()?)) {
            return None;
        }
    }
    let image = BitmapWallpaper::icon(raw)?;
    let key = crc32(raw);
    if let Some(color) = background {
        let tile = image.adaptive_icon(color)?;
        Some(((key ^ color.rotate_left(13)) as usize, Arc::new(tile)))
    } else {
        Some((key as usize, Arc::new(image)))
    }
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
            self.stock.extend(TILES.iter().map(day_tile));
            self.dark.extend(TILES.iter().map(|(_, _, night)| decode(night)));
        }
        for kind in Target::all() {
            if let Some(raw) = sys.read_limited(&kind.destination(), MAX_BYTES) {
                if let Some(tile) = decode(&raw) {
                    self.overrides.push((kind, tile));
                }
            }
        }
    }

    pub(crate) fn install(
        &mut self,
        sys: &mut dyn SystemPort,
        target: impl Into<Target>,
        path: &str,
    ) -> Result<(), String> {
        let kind = target.into();
        if path == "default" {
            if self.overrides.iter().any(|(app, _)| *app == kind) {
                sys.remove(&kind.destination())?;
                self.overrides.retain(|(app, _)| *app != kind);
            }
            return Ok(());
        }
        let (raw, tile) = if let Some(name) = path.strip_prefix('@') {
            self.resolve(sys, name)?
        } else {
            library::read(sys, path)?
        };
        sys.write_file(&kind.destination(), &raw)?;
        self.overrides.retain(|(app, _)| *app != kind);
        self.overrides.push((kind, tile));
        Ok(())
    }
}

/// Frame an imported image without painting over its colors. Transparent
/// pixels let the wallpaper through. An opaque image still leaves a thin
/// strip of refracting glass. Keep older skins and small favicons pixel-exact.
pub(crate) fn custom(ui: &mut Ui, r: Rect, tile: Tile) {
    let icons = &ui.app_icons;
    let radius = r.w * icons.radius.unwrap_or(0.24);
    let amount = icons.custom_glass * icons.depth * crate::math::smoothstep(20., 30., r.w);
    if amount <= 0.002 || r.w.min(r.h) < 20. {
        ui.p.bitmap_card(r, radius, ui.theme.accent, || Some(tile));
        return;
    }
    let k = icons.night;
    let ice = crate::Color::rgb_hex(0xf2fbff).mix(crate::Color::rgb_hex(0x86baff), k);
    let shadow = crate::Color::rgb_hex(0x1e4e92).mix(crate::Color::rgb_hex(0x030d2e), k);
    ui.p.icon_lens(r, radius, [
        ice.with_alpha(amount * (0.31 - 0.14 * k)),
        shadow.with_alpha(amount * (0.29 + 0.13 * k)),
    ], amount, 1.);
    let margin = amount * (r.w * 0.037).min(3.5);
    let drift = if ui.look.animations { amount * icons.parallax * 0.50 } else { 0. };
    ui.p.glass_symbol(r.inset(margin), (radius - margin).max(0.), ui.theme.accent, drift, || Some(tile));
}

/// Retain one sampling level through a hover, a press, or a drag. A short
/// motion may otherwise cross a mip boundary twice in under 200 ms.
pub(crate) fn animated(ui: &mut Ui, kind: AppKind, r: Rect, reference: f32) {
    if !paint_at(ui, kind, r, Some(reference)) {
        accent(ui, r, kind.glyph());
    }
}

pub(crate) fn paint(ui: &mut Ui, app: AppKind, r: Rect, _icon: Icon) -> bool {
    paint_at(ui, app, r, None)
}

fn paint_at(ui: &mut Ui, app: AppKind, r: Rect, reference: Option<f32>) -> bool {
    if ui.look.icon_style == 2
        && let Some(tile) = ui.app_icons.assigned(Target::App(app))
    {
        custom(ui, r, tile.clone());
        return true;
    }
    surface(ui, key(app), r, None, reference)
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    #[test]
    fn dock_spring_keeps_square_device_bounds_and_one_filter_level() {
        let mut ui = Ui::new();
        ui.app_icons.restore(crate::system::DemoSystem::boxed().as_mut());
        for (rest, scale, expected) in [(34., 1., 32), (46., 1., 64), (46., 1.5, 64), (46., 2., 128)] {
            let mut first = None;
            for step in 0..=16 {
                ui.begin(&crate::FrameInput {
                    width: 720, height: 480, scale, ..Default::default()
                });
                let side = rest * (1. + step as f32 / 58.);
                let r = Rect::new(104. - side * 0.5, 116.4 - side, side, side);
                animated(&mut ui, AppKind::Browser, r, rest);
                let tile = &ui.p.end_frame().previews[0];
                let [x, _, w, h] = tile.card;
                assert_eq!(w, h);
                assert!((x as f32 + w as f32 / 2. - 104. * scale).abs() <= 0.5);
                assert_eq!(tile.image.dimensions(), (expected, expected));
                let stored = first.get_or_insert_with(|| tile.image.clone());
                assert!(Arc::ptr_eq(stored, &tile.image));
            }
        }
    }

    #[test]
    fn same_destination_different_mip_levels_get_different_atlas_keys() {
        let mut ui = Ui::new();
        ui.app_icons.restore(crate::system::DemoSystem::boxed().as_mut());
        for style in [0, 4, 5] {
            ui.look.animations = false;
            ui.look.icon_style = style;
            ui.begin(&crate::FrameInput {
                width: 480, height: 1040, scale: 1., ..Default::default()
            });
            prepare(&mut ui, crate::tokens::ThemeMode::Light, 0.24);
            let r = Rect::new(24., 80., 42., 42.);
            for side in [34., 42., 34.] {
                animated(&mut ui, AppKind::Browser, r, side);
            }
            let previews = &ui.p.end_frame().previews;
            assert_eq!(previews[0].card, previews[1].card);
            assert_eq!(previews[0].radius, previews[1].radius);
            assert_eq!(previews[0].image.dimensions(), (32, 32));
            assert_eq!(previews[1].image.dimensions(), (64, 64));
            assert_ne!(previews[0].identity, previews[1].identity);
            assert_eq!(previews[0].identity, previews[2].identity);
            assert!(Arc::ptr_eq(&previews[0].image, &previews[2].image));
        }
    }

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
    fn contact_shifts_only_the_picture_and_settles_without_a_permanent_offset() {
        let tile = Rect::new(12., 32., 80., 80.);
        let mut ui = Ui::new();
        ui.app_icons.press = 1.;
        ui.look.animations = true;
        ui.mouse = crate::Vec2::new(75., 68.);
        assert_eq!(pressed(&mut ui, 51, tile, false), tile);
        ui.now = 0.1;
        assert_eq!(pressed(&mut ui, 51, tile, true), tile);
        ui.now = 0.24;
        let face = pressed(&mut ui, 51, tile, true);
        assert!(face.center().x > tile.center().x && face.center().y < tile.center().y);
        assert!(face.w > 72. && face.w < tile.w);
        assert_eq!(pressed(&mut ui, 52, tile, false), tile);
        assert_eq!(pressed(&mut ui, 51, tile, false), face);
        ui.now = 0.38;
        assert!(pressed(&mut ui, 51, tile, false).w > tile.w);
        ui.now = 0.6;
        assert_eq!(pressed(&mut ui, 51, tile, false), tile);
        ui.look.animations = false;
        assert_eq!(pressed(&mut ui, 53, tile, true), tile);
        ui.look.animations = true;
        ui.app_icons.press = 0.;
        assert_eq!(pressed(&mut ui, 53, tile, true), tile);
    }

    #[test]
    fn symbols_keep_contrast_on_bright_backdrops_and_respect_glass_strength() {
        for tone in [0., 0.4, 1.] {
            let mut last = veil(0., 1., tone);
            for luma in 0..=255 {
                let v = veil(luma as f32, 1., tone);
                for i in 0..2 {
                    assert!(v[i] >= last[i] && v[i]-last[i] < 0.005);
                    assert!(v[i] > 0. && v[i] < 0.70);
                }
                last = v;
            }
            assert!(last[0] > 0.54);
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
    fn custom_glass_leaves_imported_art_intact_and_respects_motion_and_skin() {
        let mut ui = Ui::new();
        ui.look.icon_style = 2;
        ui.look.animations = true;
        ui.app_icons.depth = 1.;
        ui.app_icons.parallax = 1.;
        let original = decode(GLASS[1]).unwrap();
        ui.app_icons.overrides.push((Target::App(AppKind::Browser), original.clone()));
        let draw = |ui: &mut Ui, sample_only: bool, side: f32| {
            ui.begin(&crate::FrameInput { width: 320, height: 640, scale: 1., ..Default::default() });
            ui.p.illumination = Some((crate::Vec2::new(55., 41.), 1.));
            let r = Rect::new(2., 4., side, side);
            if sample_only {
                assert!(sample(ui, 2, r));
            } else {
                assert!(paint(ui, AppKind::Browser, r, Icon::IGlobe));
            }
            let f = ui.p.end_frame();
            assert_eq!(f.previews.len(), 1);
            let tile = &f.previews[0];
            assert!(Arc::ptr_eq(&tile.image, &original.1));
            (tile.card, f.instances[tile.position].uv[0], f.instances.len())
        };
        let plain = draw(&mut ui, false, 72.);
        assert_eq!(plain, ([2, 4, 72, 72], 0., 1));
        ui.app_icons.custom_glass = 0.9;
        let glass = draw(&mut ui, false, 72.);
        assert_eq!(glass, draw(&mut ui, true, 72.));
        assert!(glass.0[2] < 72 && glass.1 > 0. && glass.2 == 2);
        ui.look.animations = false;
        assert_eq!(draw(&mut ui, false, 72.), (glass.0, 0., glass.2));
        assert_eq!(draw(&mut ui, false, 18.), ([2, 4, 18, 18], 0., 1));
        ui.app_icons.depth = 0.;
        assert_eq!(draw(&mut ui, false, 72.), plain);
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
        assert_eq!(next.overrides[0].0, Target::App(AppKind::Files));
        assert_eq!(next.overrides[0].1.0, crc32(png) as usize);
    }
}
