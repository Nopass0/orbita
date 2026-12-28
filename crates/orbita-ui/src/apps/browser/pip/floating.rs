//! Only the native pin in a visible, ordinary tab can raise a movie above
//! other applications. The page cannot manufacture a grant through JS or
//! keep one after switching document, source, tab, account or window.
use super::{Action, BrowserApp, Overlay, Surface, Tab};
use crate::{
    Rect,
    apps::{AppCx, video::AudioTrack},
    ui::Ui,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Owner {
    window: u64,
    slot: u64,
    epoch: u64,
}

impl Owner {
    pub(super) fn for_tab(window: u64, tab: &Tab) -> Self {
        Self {
            window,
            slot: tab.slot,
            epoch: tab.epoch,
        }
    }
}

impl BrowserApp {
    /// Check all ownership boundaries before using an already granted
    /// surface. A replacement movie at the same index cannot inherit it.
    fn floating(&self, window: u64) -> Option<Overlay> {
        let tab = self.tabs.get(self.active)?;
        let overlay = tab.resources.pip?;
        if tab.private || overlay.pin? != Owner::for_tab(window, tab) {
            return None;
        }
        tab.pip_source(overlay.key)?;
        Some(overlay)
    }

    pub(crate) fn picture_pinned(&self, window: u64) -> bool {
        self.floating(window).is_some()
    }

    /// Release a withdrawn native grant without closing the tab. The
    /// poster and position remain available inside the original window.
    pub(crate) fn revoke_picture(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(overlay) = tab.resources.pip.filter(|overlay| overlay.pin.is_some()) else {
            return;
        };
        if let Some(Surface::Movie(movie)) = tab.resources.surfaces.get_mut(&overlay.key) {
            movie.pause();
        }
        tab.resources.pip = None;
        tab.resources.hide_live();
    }

    /// Keep only the granted surface audible when its window leaves
    /// the screen. Other movies in the same tab must release their PCM
    /// and stop fetching live updates, just as in a fully hidden tab.
    pub(crate) fn keep_picture_only(&mut self, window: u64) -> bool {
        let Some(overlay) = self.floating(window) else {
            return false;
        };
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if index != self.active {
                tab.resources.freeze();
                continue;
            }
            tab.resources.hide_live();
            tab.resources.show_live(overlay.key, true);
            for (&key, surface) in &mut tab.resources.surfaces {
                if key != overlay.key
                    && let Surface::Movie(other) = surface
                {
                    other.freeze();
                }
            }
        }
        true
    }

    /// A delayed sound request from another node or an earlier seek must
    /// not gain the minimized application's exemption from silent playback.
    pub(crate) fn picture_sound(&self, window: u64, track: &AudioTrack) -> bool {
        self.floating(window).is_some_and(|overlay| {
            let tab = &self.tabs[self.active];
            matches!(tab.resources.surfaces.get(&overlay.key),
                Some(Surface::Movie(m)) if m.owns_sound(track))
        })
    }

    /// Run the placement step once, before routing pointer events to the
    /// layer below the floating movie. A live drag owns all later samples.
    pub(crate) fn place_picture(
        &mut self,
        window: u64,
        ui: &mut Ui,
        pane: Rect,
        shield: bool,
    ) -> Option<(Rect, bool)> {
        let mut overlay = self.floating(window)?;
        if pane.w < 152. || pane.h < 100. {
            self.revoke_picture();
            return None;
        }
        let tab = &mut self.tabs[self.active];
        if shield || !overlay.owns(ui, window) {
            overlay.drag = None;
            overlay.scrub.cancel();
        }
        overlay.frame(pane, tab.pip_source(overlay.key)?, ui);
        tab.resources.pip = Some(overlay);
        let grabbed = overlay.drag.is_some() || overlay.owns(ui, window);
        Some((overlay.bounds, grabbed))
    }

    /// Paint on the shell layer and route controls directly to the
    /// original decoder. Return true only for a native return gesture.
    pub(crate) fn present_picture(&mut self, cx: &mut AppCx) -> bool {
        let Some(mut overlay) = self.floating(cx.wid) else {
            return false;
        };
        let tab = &mut self.tabs[self.active];
        let Some(Surface::Movie(movie)) = tab.resources.surfaces.get_mut(&overlay.key) else {
            return false;
        };
        tab.session.now = (cx.ui.now * 1000.) as u64;
        let action = overlay.draw(cx, movie, &tab.resources.captions, tab.language, true);
        if action != Action::Keep {
            cx.ui.anims.mark_active();
        }
        match action {
            Action::Keep => {
                tab.resources.show_live(overlay.key, true);
                tab.resources.pip = Some(overlay);
                false
            }
            Action::Pin => {
                overlay.pin = None;
                overlay.drag = None;
                overlay.scrub.cancel();
                overlay.now = -1.;
                tab.resources.pip = Some(overlay);
                true
            }
            Action::Return | Action::Stop => {
                tab.resources.pip = None;
                action == Action::Return
            }
        }
    }
}
impl BrowserApp {
    /// Current floating video rectangle in shell coordinates. This does
    /// not expose the decoder, source URL, window identity or media bytes.
    pub fn picture_bounds(&self) -> Option<Rect> {
        let tab = self.tabs.get(self.active)?;
        tab.pip_node()?;
        tab.resources
            .pip
            .filter(|overlay| overlay.now >= 0.)
            .map(|overlay| overlay.bounds)
    }
}
