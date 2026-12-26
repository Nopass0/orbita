//! Pending is only a range in the previous frame. Capture at departure, before
//! Painter::begin_frame recycles that storage. No app is run for a thumbnail.
use super::*;
use crate::gfx::{bitmap::BitmapWallpaper, soft::task};
use alloc::sync::Arc;
use core::ops::Range;

const KEEP: usize = 6;
#[derive(Default)]
pub(super) struct Surfaces {
    pending: Option<(u64, Range<usize>)>,
    shots: Vec<(u64, Arc<BitmapWallpaper>)>,
}

impl Surfaces {
    pub(super) fn get(&self, owner: u64) -> Option<&Arc<BitmapWallpaper>> {
        self.shots.iter().find(|t| t.0 == owner).map(|t| &t.1)
    }
    pub(super) fn remove(&mut self, owner: u64) {
        self.shots.retain(|t| t.0 != owner);
    }
    fn replace(&mut self, owner: u64, image: Arc<BitmapWallpaper>) {
        self.remove(owner);
        if self.shots.len() >= KEEP {
            self.shots.remove(0);
        }
        self.shots.push((owner, image));
    }
}

impl Tasks {
    pub(in crate::shell::phone) fn present(&mut self, owner: u64, bounds: Range<usize>) {
        // Returning to a foreground window invalidates even its previous
        // public surface. A later private tab must never reveal that copy.
        self.surfaces.remove(owner);
        self.surfaces.pending = Some((owner, bounds));
    }
}

fn public(app: &App) -> bool {
    let safe_settings = |section: &str| !matches!(section, "account" | "security" | "network" | "developer");
    match app {
        App::Browser(b) => b.allow_task_preview(),
        App::Photos(p) => !p.is_camera(),
        App::Preferences(s) => safe_settings(s.section_key()),
        App::Settings(s) => safe_settings(s.section_key()),
        App::Files(_)
        | App::FilePanel(_)
        | App::About(_)
        | App::Monitor(_)
        | App::Editor(_)
        | App::Calculator(_)
        | App::Video(_) => true,
        _ => false,
    }
}

impl Desktop {
    pub(in crate::shell) fn clear_phone_surfaces(&mut self) {
        if let Some(phone) = &mut self.phone {
            phone.tasks.surfaces = Surfaces::default();
            phone.tasks.cancel();
        }
    }

    pub(in crate::shell) fn remember_phone_surface(&mut self, input: &FrameInput) {
        use crate::input::MouseButtons;
        if self.ui.root_active() || self.sign_in_active() {
            self.clear_phone_surfaces();
            return;
        }
        let Some(phone) = self.phone.as_mut() else { return };
        let cache = &mut phone.tasks.surfaces;
        if self.settings.redact {
            *cache = Surfaces::default();
            return;
        }
        cache
            .shots
            .retain(|(id, _)| self.windows.iter().any(|w| !w.closing && w.id == *id));
        let Some((owner, range)) = cache.pending.take() else {
            return;
        };
        // A pull-down can itself lead to Recents. Capture once at the edge
        // and keep that photo while the panel holds the foreground.
        let edge = input.buttons.has(MouseButtons::LEFT)
            && !self.ui.input.buttons.has(MouseButtons::LEFT)
            && input.mouse.is_some_and(|p| p.y < TOP);
        let exiting = phone
            .start
            .is_some_and(|(at, _)| at.y >= self.ui.screen().h - BOTTOM)
            && !input.buttons.has(MouseButtons::LEFT);
        if !edge && !exiting && !self.center_open && self.focused == Some(owner) {
            return;
        }
        let Some(window) = self.windows.iter().find(|w| !w.closing && w.id == owner) else {
            return;
        };
        if public(&window.app)
            && let Some(image) = task::thumbnail(&self.ui.p, range)
        {
            cache.replace(owner, image);
        }
    }
}
