//! Exercise app-local appearance choices against the real OS snapshot.

use orbita_sdk::sys::fs;
use orbita_sdk::sys::appearance::{self, Appearance, Language, Overrides, Snapshot, Theme, Watch};

/// Verify that the guest kernel supplies a real snapshot and that an override
/// affects only the local tracker. Returns false on any contract mismatch.
pub(crate) fn verify(system: Snapshot) -> bool {
    // The settings record is owned by the kernel, not copied into the
    // shell filesystem alongside ordinary /etc files.
    if fs::read_into("/etc/orbita-appearance.dat", &mut [0; 8]) != Err(fs::FsError::NotFound) {
        return false;
    }
    let mut local = Watch::new(Appearance::default());
    let mut inherited = Watch::new(Appearance::default());
    local.observe(Some(system));
    inherited.observe(Some(system));

    let opposite = match system.appearance.theme {
        Theme::Dark => Theme::Light,
        Theme::Light => Theme::Dark,
    };
    let expected = Appearance { theme: opposite, language: system.appearance.language };
    let override_applied = local.set_overrides(Overrides {
        theme: Some(opposite),
        language: None,
    }) == Some(expected);

    let forced_language = match system.appearance.language {
        Language::Russian => Language::English,
        Language::English => Language::Russian,
    };
    let forced = Appearance { theme: opposite, language: forced_language };
    let language_applied = local.set_overrides(Overrides {
        theme: Some(opposite),
        language: Some(forced_language),
    }) == Some(forced);

    let inherited_unchanged = inherited.poll().is_none()
        && inherited.effective() == system.appearance
        && inherited.revision() == Some(system.revision)
        && appearance::snapshot() == Some(system);

    let clear_restores_system = local.set_overrides(Overrides::default()) == Some(system.appearance);
    override_applied && language_applied && inherited_unchanged && clear_restores_system
}
