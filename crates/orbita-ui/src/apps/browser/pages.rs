//! Browser-owned routes. Only an explicit address-bar input or the trusted
//! UI can select them. A site cannot load them via a URL, script or form.
use super::{Panel, Tab, TabAction, bookmarks, chrome, location, profile};
use crate::{apps::AppCx, icons::Icon, system::SystemPort};
use orbita_abi::appearance::Language;

impl Panel {
    pub(super) fn route(raw: &str) -> Option<Self> {
        let name = raw.strip_prefix("orbita:")?;
        let key = name.strip_prefix("//").unwrap_or(name);
        // Exact identifiers, with no parameters, paths or fragments.
        chrome::panel_for(key)
    }
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Bookmarks => "bookmarks",
            Self::History => "history",
            Self::Downloads => "downloads",
            Self::Settings => "settings",
            Self::Extensions => "extensions",
            Self::Page => "home",
        }
    }
    pub(super) fn address(self) -> &'static str {
        match self {
            Self::Bookmarks => "orbita:bookmarks",
            Self::History => "orbita:history",
            Self::Downloads => "orbita:downloads",
            Self::Settings => "orbita:settings",
            Self::Extensions => "orbita:extensions",
            Self::Page => location::HOME,
        }
    }
    pub(super) fn visual(self, lang: Language) -> (&'static str, Icon) {
        let (label, icon, _) = chrome::label(lang, self.key());
        (label, icon)
    }
}

impl Tab {
    pub(super) fn read_panel(&mut self, panel: Panel, sys: &mut dyn SystemPort) {
        self.panel = panel;
        self.confirm_clear = false;
        self.list_scroll = 0.;
        self.find = None;
        if self.private {
            return;
        }
        match panel {
            Panel::Bookmarks => self.bookmarks = bookmarks(sys),
            Panel::Extensions => self.set_extensions(&super::extensions::Profile::read(sys)),
            Panel::History => self.visited = profile::entries(sys, profile::VISITS),
            Panel::Downloads => self.downloads = profile::entries(sys, profile::SAVED),
            _ => {}
        }
    }

    pub(super) fn show_panel(&mut self, cx: &mut AppCx, panel: Panel) {
        cx.ui.hide_keyboard = true;
        cx.ui.focus = None;
        cx.ui.keys_taken = true;
        cx.ui.anims.mark_active();
        if panel == Panel::Page {
            if self.library_parent.is_some() {
                self.outgoing = Some(TabAction::Return);
            } else if let Some(i) = (0..self.current)
                .rev()
                .find(|&i| Panel::route(&self.history[i]).is_none())
            {
                self.move_history(i, cx.sys);
            } else {
                self.navigate(location::HOME, cx.sys);
            }
        } else if self.url() == location::HOME || Panel::route(self.url()).is_some() {
            self.navigate(panel.address(), cx.sys);
        } else {
            // Retain a running page and every field. The window consumes
            // this transition in the same frame, before the next poll.
            self.panel = panel;
            self.outgoing = Some(TabAction::Library(panel));
        }
    }

    pub(super) fn hand_over_library(&mut self, dest: &mut Tab) {
        debug_assert!(self.private == dest.private);
        dest.visited = core::mem::take(&mut self.visited);
        dest.downloads = core::mem::take(&mut self.downloads);
        dest.files = core::mem::take(&mut self.files);
        dest.bookmarks = core::mem::take(&mut self.bookmarks);
        self.owns_library = false;
        dest.owns_library = true;
        dest.apply_preferences(self.prefs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::BrowserApp;
    use crate::system::DemoSystem;

    #[test]
    fn routes_have_normal_addresses_with_history_and_cannot_be_selected_by_web_content() {
        let mut sys = DemoSystem::boxed();
        let mut app = BrowserApp::new(Some("orbita://settings"), sys.as_mut());
        let tab = &mut app.tabs[0];
        assert_eq!(tab.url(), "orbita:settings");
        assert_eq!(tab.address.text, tab.url());
        assert_eq!(tab.panel, Panel::Settings);
        for target in [
            Panel::Bookmarks,
            Panel::History,
            Panel::Downloads,
            Panel::Extensions,
        ] {
            let old = tab.panel;
            tab.navigate(target.address(), sys.as_mut());
            assert_eq!(tab.panel, target);
            assert!(tab.pending.is_none() && tab.source.is_none() && !tab.session.enabled);
            assert_eq!(tab.address.text, target.address());
            tab.move_history(tab.current - 1, sys.as_mut());
            assert_eq!(tab.panel, old);
            tab.move_history(tab.current + 1, sys.as_mut());
            assert_eq!(tab.panel, target);
            assert!(location::follow("https://page.example/", target.address()).is_err());
        }
        assert!(tab.visited.is_empty());
        for input in [
            "orbita:settings?site=https://example.org/",
            "orbita://history#old",
            "orbita:downloads/file",
            "orbita://private",
            "orbita:refresh",
        ] {
            assert!(location::typed(input).is_err(), "{input}");
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn saved_paths_require_explicit_action_and_private_lists_do_not_touch_the_normal_profile() {
        use super::super::{BOOKMARKS, PREFS};
        use alloc::string::String;
        let mut sys = DemoSystem::boxed();
        let mut tab = Tab::blank(99);
        tab.private = true;
        tab.apply_preferences(profile::Preferences::default());
        sys.write_file(BOOKMARKS, b"https://ordinary.example/")
            .unwrap();
        sys.write_file(profile::VISITS, b"https://previous.example/")
            .unwrap();
        sys.write_file(profile::SAVED, b"").unwrap();
        sys.write_file(PREFS, &[4, 125, 1, 0, 1, 1, 7]).unwrap();
        tab.navigate("/home/user/readme.md", sys.as_mut());
        assert!(
            tab.visited.is_empty() && !tab.prefs.record && !tab.prefs.regional && !tab.prefs.hints
        );
        tab.toggle_bookmark(sys.as_mut()).unwrap();
        assert_eq!(tab.bookmarks, ["/home/user/readme.md"]);
        let path = tab.save(sys.as_mut()).unwrap();
        assert_eq!(tab.downloads, [path.clone()]);
        assert!(!sys.read_file(&path).unwrap().is_empty());
        tab.remove_item(sys.as_mut(), profile::SAVED, &path)
            .unwrap();
        tab.save_preferences(
            sys.as_mut(),
            profile::Preferences {
                zoom: 150,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(tab.prefs.zoom, 150);
        assert!(!tab.prefs.record);
        tab.read_panel(Panel::History, sys.as_mut());
        assert!(tab.visited.is_empty());
        tab.read_panel(Panel::Bookmarks, sys.as_mut());
        assert_eq!(tab.bookmarks, [String::from("/home/user/readme.md")]);
        tab.clear_visits(sys.as_mut()).unwrap();
        assert_eq!(
            sys.read_file(BOOKMARKS).unwrap(),
            b"https://ordinary.example/"
        );
        assert_eq!(
            sys.read_file(profile::VISITS).unwrap(),
            b"https://previous.example/"
        );
        assert!(sys.read_file(profile::SAVED).unwrap().is_empty());
        assert_eq!(sys.read_file(PREFS).unwrap(), &[4, 125, 1, 0, 1, 1, 7]);
    }
}
