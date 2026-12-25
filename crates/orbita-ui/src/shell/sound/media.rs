//! Transfer the library's foreground into its transport and back. Keep the
//! original window id, so the active layer, dock tile and mixer stay aligned.
use crate::{
    apps::{App, AppKind, photos::Photos, video::VideoApp},
    shell::{Desktop, win_key},
};

impl Desktop {
    pub(in crate::shell) fn open_catalogue(&mut self, arg: Option<&str>) -> Option<u64> {
        for w in self.windows.iter_mut().rev().filter(|w| !w.closing) {
            if w.app.kind() != AppKind::Photos {
                continue;
            }
            let returning = w.app.player_visible()
                && self.focused == Some(w.id)
                && matches!(arg, None | Some("orbita:photos/audio"));
            let was_player = w.app.player_visible();
            if was_player {
                self.ui.focus = None;
                self.ui.fullscreen = None;
                w.app.show_catalogue(self.ui.now);
                if !matches!(&w.app, App::Video(_)) {
                    self.audio.video(win_key(w.id, 0), None);
                }
            }
            let Some(album) = w.app.photos_mut() else {
                continue;
            };
            if !returning && arg.is_some() {
                if album.saving() {
                    continue;
                }
                *album = Photos::new(arg, self.sys.as_mut());
            } else {
                album.leave_camera();
            }
            let id = w.id;
            self.set_minimized(id, false);
            self.ui.anims.mark_active();
            return Some(id);
        }
        None
    }

    /// Called only for the player's explicit Library action. Opening
    /// a file from another application still goes directly to the player.
    pub(in crate::shell) fn player_library(&mut self, source: Option<&str>) {
        if matches!(source, None | Some("orbita:photos/audio"))
            && !self
                .windows
                .iter()
                .any(|w| !w.closing && w.app.kind() == AppKind::Photos)
            && let Some(w) = self.windows.iter_mut().find(|w| {
                self.focused == Some(w.id) && !w.closing && !w.minimized && w.app.player_visible()
            })
        {
            let album = Photos::new(source, self.sys.as_mut());
            if let App::Video(v) = &mut w.app
                && v.standalone()
            {
                v.browse_in_place(album);
            } else {
                self.audio.video(win_key(w.id, 0), None);
                w.app = App::Photos(album);
            }
            self.ui.focus = None;
            self.ui.fullscreen = None;
            self.ui.anims.mark_active();
            return;
        }
        self.open(AppKind::Photos, source);
    }

    /// Only an extant row of the foreground album may supply a queue.
    /// Files and browser links still open standalone document windows.
    pub(in crate::shell) fn present_library_file(&mut self, path: &str) -> Option<u64> {
        let viewer = self.focused?;
        let album = &self
            .windows
            .iter()
            .find(|w| {
                w.id == viewer
                    && !w.closing
                    && !w.minimized
                    && w.app.photos().is_some_and(|p| p.contains_media(path))
            })?
            .app;
        if matches!(album, App::Video(v) if v.recording_matches(path)) {
            if let Some(w) = self.windows.iter_mut().find(|w| w.id == viewer)
                && let App::Video(v) = &mut w.app
            {
                v.reveal_player();
            }
        } else {
            let transport = self.preview_for(viewer, path).unwrap_or_else(|| {
                self.audio.video(win_key(viewer, 0), None);
                VideoApp::new(Some(path), self.sys.as_mut())
            });
            let window = self.windows.iter_mut().find(|w| w.id == viewer)?;
            window.app.present_media(transport, false);
        }
        self.ui.focus = None;
        self.ui.hide_keyboard = true;
        self.ui.anims.mark_active();
        Some(viewer)
    }

    /// A preview is private to the library and has no independent visible
    /// window. Adopt its existing decoder and PCM cursor in place.
    fn preview_for(&mut self, viewer: u64, path: &str) -> Option<VideoApp> {
        let index = self.windows.iter().position(|w| {
            w.id != viewer
                && !w.closing
                && w.minimized
                && matches!(&w.app, App::Video(v) if v.library_preview && v.recording_matches(path))
        })?;
        let source = self.windows.remove(index);
        let App::Video(player) = source.app else {
            return None;
        };
        let target = win_key(viewer, 0);
        self.audio.video(target, None);
        if let Some((owner, _)) = self
            .audio
            .video
            .iter_mut()
            .find(|(owner, _)| *owner == win_key(source.id, 0))
        {
            *owner = target;
        }
        Some(player)
    }
}

#[cfg(all(test, feature = "system"))]
mod tests;
