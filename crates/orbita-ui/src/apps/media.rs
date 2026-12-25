//! A library and its transport share the same window, view state, focus
//! owner, and mixer channel. Direct file links can still use a standalone
//! player. The saved catalogue never holds a second decoder.
use super::{App, photos::Photos, video::VideoApp};
use alloc::boxed::Box;

pub(super) struct Catalogue {
    pub(super) library: Box<Photos>,
    pub(super) visible: bool,
}

impl App {
    /// The current photo surface, including the camera and an album
    /// displayed above its background audio transport.
    pub(crate) fn photos(&self) -> Option<&Photos> {
        match self {
            App::Photos(p) => Some(p),
            App::Video(v) => v
                .catalogue
                .as_ref()
                .filter(|c| c.visible)
                .map(|c| c.library.as_ref()),
            _ => None,
        }
    }

    pub(crate) fn photos_mut(&mut self) -> Option<&mut Photos> {
        match self {
            App::Photos(p) => Some(p),
            App::Video(v) => v
                .catalogue
                .as_mut()
                .filter(|c| c.visible)
                .map(|c| c.library.as_mut()),
            _ => None,
        }
    }

    /// True only while a player owns the visible surface. The transport
    /// remains usable from the notification centre while browsing.
    pub(crate) fn player_visible(&self) -> bool {
        matches!(self, App::Video(_)) && self.photos().is_none()
    }

    /// Overlay a player on the current album. When replacing a recording,
    /// move the existing album out first so its caches and filter survive.
    pub(crate) fn present_media(&mut self, mut transport: VideoApp, preview: bool) {
        let library = match self {
            App::Video(old) => old.catalogue.take().map(|mut c| {
                c.library.prepare_player();
                c.library
            }),
            App::Photos(_) => None,
            _ => return,
        };
        transport.library_preview = false;
        let old = core::mem::replace(self, App::Video(transport));
        let library = match old {
            App::Photos(mut album) => {
                album.prepare_player();
                Some(Box::new(album))
            }
            _ => library,
        };
        if let App::Video(video) = self {
            video.catalogue = library.map(|library| Catalogue {
                library,
                visible: preview,
            });
        }
    }

    /// Discard the movie immediately on return. Only a verified audio
    /// recording can continue playing underneath the library.
    pub(crate) fn show_catalogue(&mut self, now: f64) -> bool {
        let App::Video(video) = self else {
            return false;
        };
        let Some(mut catalogue) = video.catalogue.take() else {
            return false;
        };
        catalogue.library.player_return(now);
        if catalogue.visible || video.ready_recording() {
            catalogue.visible = true;
            video.catalogue = Some(catalogue);
        } else {
            video.cancel_open();
            video.suspend(true);
            *self = App::Photos(*catalogue.library);
        }
        true
    }
}

impl VideoApp {
    /// A user who enters the catalogue from a directly opened recording
    /// keeps the original repeat setting, queue and live PCM cursor.
    pub(crate) fn browse_in_place(&mut self, album: Photos) {
        self.library_preview = false;
        self.catalogue = Some(Catalogue {
            library: Box::new(album),
            visible: true,
        });
    }

    pub(crate) fn reveal_player(&mut self) {
        self.library_preview = false;
        if let Some(catalogue) = &mut self.catalogue {
            catalogue.visible = false;
        }
    }
}
