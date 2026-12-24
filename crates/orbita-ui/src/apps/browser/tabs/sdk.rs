//! Process-bound compatibility for the separately installed browser.
//! Only a launch record can attach an endpoint. A URL, CSS rule or reply
//! cannot turn a native reader tab into a workspace.
use super::{BrowserApp, SystemPort, Tab, Ui};
use crate::{
    Color,
    apps::{native::NativeView, sdk_browser, workspace::Endpoint},
    gfx::bitmap::BitmapWallpaper,
};
use alloc::{boxed::Box, string::String, sync::Arc};

const PREFERENCE: &str = "/home/user/.browser-engine";

fn web_url(url: &str) -> bool {
    !url.contains(char::is_control) && orbita_web::Address::parse(url).is_some()
}

impl BrowserApp {
    /// Decide at a trusted launch boundary whether the SDK package is needed.
    /// Ordinary URLs use the built-in engine unless a user selected Servo.
    pub fn wants_workspace(arg: Option<&str>, sys: &mut dyn SystemPort) -> bool {
        let value = arg.unwrap_or("");
        if let Some(url) = value.strip_prefix("servo:") {
            return web_url(url);
        }
        if !matches!(
            value,
            "" | "orbita:home" | "orbita:history" | "orbita:bookmarks"
        ) && !web_url(value)
        {
            return false;
        }
        matches!(
            sys.read_optional(PREFERENCE, 32).ok().flatten().as_deref(),
            Some(b"servo" | b"servo-media")
        )
    }

    pub(in crate::apps) fn connect(arg: Option<&str>) -> Self {
        let mut app = Self::with_tab(Tab::blank(0));
        app.sdk = Some(Box::new(sdk_browser::BrowserApp::connect(arg)));
        app
    }

    /// True only when the desktop launched or attached a separate process.
    pub fn is_workspace(&self) -> bool {
        self.sdk.is_some()
    }

    pub(in crate::apps) fn endpoint_mut(&mut self) -> Option<&mut Endpoint> {
        self.sdk.as_deref_mut()?.remote.as_mut()
    }

    /// The SDK scene can be edited independently of the native browser UI.
    pub fn panel_mut(&mut self) -> Option<&mut NativeView> {
        let remote = self.sdk.as_deref_mut()?;
        Some(&mut remote.panel)
    }

    /// Resolve the workspace or native browser background using the current theme.
    pub fn tinted_bg(&self, ui: &Ui) -> Option<Color> {
        self.sdk
            .as_deref()
            .and_then(|app| app.panel.background(&ui.theme))
            .or_else(|| Some(ui.views.browser.surface.color(ui.theme)))
    }

    /// A reply's bitmap stays staged until its own document is published.
    pub fn present_frame(&mut self, image: Arc<BitmapWallpaper>) -> bool {
        self.sdk
            .as_deref_mut()
            .is_some_and(|app| app.present_frame(image))
    }

    /// Preserve the last committed SDK address. Native tabs retain the
    /// browser's local history policy and never export pending input.
    pub fn session_arg(&self) -> Option<String> {
        self.sdk.as_deref()?.session_arg()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::NullSystem;
    use alloc::vec;

    #[test]
    fn launcher_only_selects_explicit_http_servo_addresses_by_default() {
        let mut sys = NullSystem;
        for arg in [
            None,
            Some("https://example.org/"),
            Some("orbita:home"),
            Some("servo:file:///home/user/doc"),
            Some("servo:/home/user/doc"),
            Some("servo:https://example.org/\nopen editor"),
            Some("--engine servo"),
        ] {
            assert!(!BrowserApp::wants_workspace(arg, &mut sys), "{arg:?}");
        }
        assert!(BrowserApp::wants_workspace(
            Some("servo:https://example.org/"),
            &mut sys
        ));
    }

    #[test]
    fn mailbox_and_frames_are_confined_to_the_explicit_workspace() {
        let mut sys = NullSystem;
        let picture = Arc::new(BitmapWallpaper::from_rgb24(2, 1, &[0; 6]).unwrap());
        let mut native = BrowserApp::new(None, &mut sys);
        assert!(!native.is_workspace());
        assert!(native.panel_mut().is_none() && native.endpoint_mut().is_none());
        assert!(!native.present_frame(picture.clone()));
        assert!(native.session_arg().is_none());
        let mut remote = BrowserApp::connect(Some("servo:https://example.org/"));
        assert!(remote.is_workspace() && remote.panel_mut().is_some());
        assert_eq!(
            remote.endpoint_mut().unwrap().take().unwrap(),
            b"open\nservo:https://example.org/"
        );
        assert!(remote.present_frame(picture.clone()));
        assert!(!remote.present_frame(picture.clone()));
        assert!(remote.transfers().next().is_none());
        assert!(!remote.poll(&mut sys));
        assert!(remote.session_arg().is_none());
        assert!(native.tabs.len() == 1 && native.transfers().next().is_none());
        remote.endpoint_mut().unwrap().reply(vec![]);
        drop(remote);
        assert_eq!(Arc::strong_count(&picture), 1);
    }
}
