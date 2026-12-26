//! Session-local, typed access to capture devices. Only the trusted dialog
//! may issue a grant. The preference gates requests, never grants access.
use crate::{apps::AppCx, shell::Settings};
use alloc::string::String;
use orbita_web::Address;

/// Persistent opt-outs for untrusted applications. Epochs stay in memory.
/// A stop followed by a restart must not restore an older live grant.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPolicy {
    blocked: u8,
    camera_epoch: u64,
    microphone_epoch: u64,
}

impl MediaPolicy {
    const CAMERA: u8 = 1;
    const MICROPHONE: u8 = 2;

    pub(crate) fn flags(self) -> u8 {
        self.blocked
    }

    pub(crate) fn restore(&mut self, blocked: u8) {
        let changed = self.blocked ^ blocked;
        if changed & Self::CAMERA != 0 {
            self.camera_epoch = self.camera_epoch.wrapping_add(1);
        }
        if changed & Self::MICROPHONE != 0 {
            self.microphone_epoch = self.microphone_epoch.wrapping_add(1);
        }
        self.blocked = blocked;
    }

    fn set(&mut self, device: u8, allow: bool) {
        self.restore(if allow {
            self.blocked & !device
        } else {
            self.blocked | device
        });
    }
}

impl Settings {
    /// Allow trusted UI to ask for camera consent. This alone never starts capture.
    pub fn camera_allowed(&self) -> bool {
        self.media_policy.blocked & MediaPolicy::CAMERA == 0
    }

    /// Allow trusted UI to ask for microphone consent.
    pub fn microphone_allowed(&self) -> bool {
        self.media_policy.blocked & MediaPolicy::MICROPHONE == 0
    }

    /// Turning this off invalidates all camera grants of the current session.
    pub fn allow_camera_requests(&mut self, allow: bool) {
        self.media_policy.set(MediaPolicy::CAMERA, allow);
    }

    /// Turning this off invalidates future use of current microphone grants.
    pub fn allow_microphone_requests(&mut self, allow: bool) {
        self.media_policy.set(MediaPolicy::MICROPHONE, allow);
    }
}

enum Principal {
    Package(String, [u8; 32]),
    Document(Address, u64),
}

/// A non-serializable consent for one focused window and one principal.
/// The UI must drop this and in-flight frames on blur, close, navigation,
/// profile switch, replacement, cancellation or revocation.
pub struct CameraGrant {
    window: u64,
    epoch: u64,
    principal: Principal,
}

impl CameraGrant {
    fn issue(cx: &AppCx<'_>, principal: Principal) -> Option<Self> {
        (cx.focused && cx.settings.camera_allowed()).then_some(Self {
            window: cx.wid,
            epoch: cx.settings.media_policy.camera_epoch,
            principal,
        })
    }

    fn current(&self, cx: &AppCx<'_>) -> bool {
        cx.focused
            && cx.wid == self.window
            && cx.settings.camera_allowed()
            && self.epoch == cx.settings.media_policy.camera_epoch
    }

    /// Bind a user-approved action to a verified APK package and its signer.
    pub fn for_apk(cx: &AppCx<'_>, package: &str, signer: &[u8; 32]) -> Option<Self> {
        if package.is_empty() || package.len() > 255 {
            return None;
        }
        Self::issue(cx, Principal::Package(package.into(), *signer))
    }

    /// Check the actual installed package at capture and again at delivery.
    pub fn valid_apk(&self, cx: &AppCx<'_>, package: &str, signer: &[u8; 32]) -> bool {
        self.current(cx)
            && matches!(&self.principal, Principal::Package(name, cert)
                if name == package && cert == signer)
    }

    /// Bind a user-approved request to a secure origin and a fresh document
    /// identifier. Neither the page nor an embedded application supplies it.
    pub fn for_site(cx: &AppCx<'_>, url: &str, document: u64) -> Option<Self> {
        let page = Address::parse(url)?;
        if !page.secure() || document == 0 {
            return None;
        }
        Self::issue(cx, Principal::Document(page.resolve("/")?, document))
    }

    /// Navigation to another document requires fresh consent even on the same host.
    pub fn valid_site(&self, cx: &AppCx<'_>, url: &str, document: u64) -> bool {
        self.current(cx)
            && matches!(&self.principal, Principal::Document(origin, key)
                if *key == document && Address::parse(url).is_some_and(|page| origin.same_origin(&page)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::profile;

    #[test]
    fn device_opt_outs_do_not_restore_any_session_or_modify_icon_choices() {
        let mut original = Settings::default();
        for flags in 0..=7 {
            original.look.hide_phone_labels = flags & 1 != 0;
            original.allow_camera_requests(flags & 2 == 0);
            original.allow_microphone_requests(flags & 4 == 0);
            let record = profile::encode(&original);
            assert_eq!(
                record[4],
                match flags {
                    0 => 6,
                    1 => 7,
                    _ => 8,
                }
            );
            assert_eq!(record[67], flags);
            let mut next = Settings::default();
            assert!(profile::restore(&mut next, &record));
            assert_eq!(next.look.hide_phone_labels, flags & 1 != 0);
            assert_eq!(next.camera_allowed(), flags & 2 == 0);
            assert_eq!(next.microphone_allowed(), flags & 4 == 0);
            assert_eq!(profile::encode(&next), record);
            let mut bad = record;
            bad[67] ^= 2;
            assert!(!profile::restore(&mut next, &bad));
            assert_eq!(profile::encode(&next), record);
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn site_camera_is_bound_to_the_focused_https_document_and_distinct_from_apk() {
        use crate::{shell::Stats, system::ShellPort, ui::Ui};
        use alloc::vec::Vec;
        let mut sys = ShellPort::demo("VM", "CPU");
        let mut cx = AppCx {
            ui: &mut Ui::new(),
            sys: &mut sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: true,
            wid: 5,
        };
        let url = "https://example.org/page";
        for other in [
            "http://example.org/",
            "file:///home/user/video",
            "orbita:home",
            "data:text/plain,hi",
        ] {
            assert!(CameraGrant::for_site(&cx, other, 1).is_none());
        }
        assert!(CameraGrant::for_site(&cx, url, 0).is_none());
        let g = CameraGrant::for_site(&cx, url, 4).unwrap();
        assert!(g.valid_site(&cx, "https://example.org/next#section", 4));
        assert!(!g.valid_site(&cx, "https://example.org:444/", 4));
        assert!(!g.valid_site(&cx, "https://other.example.org/", 4));
        assert!(!g.valid_site(&cx, url, 5));
        assert!(!g.valid_apk(&cx, "example.org", &[0; 32]));
        cx.wid = 6;
        assert!(!g.valid_site(&cx, url, 4));
        cx.wid = 5;
        cx.focused = false;
        assert!(!g.valid_site(&cx, url, 4));
        assert!(CameraGrant::for_site(&cx, url, 4).is_none());
        cx.focused = true;
        cx.settings.allow_microphone_requests(false);
        assert!(g.valid_site(&cx, url, 4));
        cx.settings.allow_camera_requests(false);
        assert!(!g.valid_site(&cx, url, 4));
        assert!(CameraGrant::for_site(&cx, url, 4).is_none());
        cx.settings.allow_camera_requests(true);
        assert!(!g.valid_site(&cx, url, 4));
        assert!(CameraGrant::for_site(&cx, url, 4).is_some());
    }
}
