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

const MAX_BYTES: usize = 256 * 1024;
type Tile = (usize, Arc<BitmapWallpaper>);
#[derive(Default)]
pub(crate) struct Icons(Vec<(AppKind, Tile)>);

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
    Some((
        crc32(raw) as usize,
        Arc::new(BitmapWallpaper::picture(raw)?),
    ))
}

impl Icons {
    pub(crate) fn restore(&mut self, sys: &mut dyn SystemPort) {
        for kind in AppKind::ALL {
            if let Ok(raw) = sys.read_file(&destination(kind)) {
                if let Some(tile) = decode(&raw) {
                    self.0.push((kind, tile));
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
        let invalid = "Нужен PNG до 256×256 и 256 КиБ в домашней папке";
        if !path.starts_with("/home/user/")
            || path.split('/').any(|p| p == "..")
            || !sys.list_dir(&parent_path(path))?.iter().any(|e| {
                !e.is_dir
                    && e.size <= MAX_BYTES as u64
                    && Some(e.name.as_str()) == path.rsplit('/').next()
            })
        {
            return Err(invalid.into());
        }
        let raw = sys.read_file(path)?;
        let tile = decode(&raw).ok_or_else(|| String::from(invalid))?;
        sys.write_file(&destination(kind), &raw)?;
        self.0.retain(|(app, _)| *app != kind);
        self.0.push((kind, tile));
        Ok(())
    }
}

pub(crate) fn paint(ui: &mut Ui, app: AppKind, r: Rect, icon: Icon) -> bool {
    let theme = ui.theme;
    let radius = 0.29 * r.w;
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
        2 => {
            let Some((_, tile)) = ui.app_icons.0.iter().find(|(key, _)| *key == app) else {
                return false;
            };
            let source = tile.clone();
            ui.p.bitmap_card(r, radius, theme.surface_raised, || Some(source));
        }
        _ => return false,
    }
    true
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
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
        assert_eq!(next.0.len(), 1);
        assert_eq!(next.0[0].0, AppKind::Files);
        assert_eq!(next.0[0].1.0, crc32(png) as usize);
    }
}
