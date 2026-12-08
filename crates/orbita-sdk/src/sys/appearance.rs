//! Read the same appearance preferences as the Orbita desktop.

pub use orbita_abi::appearance::{Appearance, Language, Snapshot, Theme};

/// Fetch the current theme and preferred UI language, with no allocation.
/// Compare `revision` on later calls to see whether preferences changed.
/// Returns `None` on kernels that predate this SDK service or an invalid reply.
///
/// This example runs in an Orbita application, not as a host doctest.
///
/// ```ignore
/// if let Some(current) = orbita_sdk::sys::appearance::snapshot() {
///     assert!(!current.appearance.language.key().is_empty());
/// }
/// ```
pub fn snapshot() -> Option<Snapshot> {
    Snapshot::decode(crate::abi::call(crate::abi::nr::APPEARANCE_SNAPSHOT, 0, 0, 0, 0))
}

/// Per-application choices. `None` inherits the corresponding system setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    /// Optional theme for this application only.
    pub theme: Option<Theme>,
    /// Optional language for this application only.
    pub language: Option<Language>,
}

/// Tracks the appearance that this application actually presents.
///
/// The tracker can be polled from an event loop without allocating or changing
/// the system settings. An invalid reply leaves the last good values intact.
/// The application owns its overrides and decides whether to persist them.
///
/// In a native Orbita application (the SDK supplies a guest panic handler):
///
/// ```ignore
/// use orbita_sdk::sys::appearance::{Appearance, Overrides, Theme, Watch};
/// let mut watch = Watch::new(Appearance::default());
/// let dark = Overrides { theme: Some(Theme::Dark), language: None };
/// assert!(watch.set_overrides(dark).is_none()); // Already displaying dark.
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watch {
    system: Appearance,
    revision: Option<u32>,
    overrides: Overrides,
}

impl Watch {
    /// Create an independent tracker with a deterministic older-kernel fallback.
    pub const fn new(fallback: Appearance) -> Self {
        Self {
            system: fallback,
            revision: None,
            overrides: Overrides { theme: None, language: None },
        }
    }

    /// Return the effective values, combining the latest system and local choices.
    pub fn effective(&self) -> Appearance {
        Appearance {
            theme: self.overrides.theme.unwrap_or(self.system.theme),
            language: self.overrides.language.unwrap_or(self.system.language),
        }
    }

    /// Return the last accepted revision for diagnostics, or no revision yet.
    pub const fn revision(&self) -> Option<u32> {
        self.revision
    }

    /// Poll the OS once. Return a new appearance only if what the UI should
    /// display changed. Do not reset editing, focus or layout on `None`.
    pub fn poll(&mut self) -> Option<Appearance> {
        self.observe(snapshot())
    }

    /// Feed one fresh reply to the tracker. A wrapped revision is valid; the
    /// revision is not a timestamp. Use head-of-loop replies, not queued ones.
    ///
    /// Returns the new effective appearance only when either visible field
    /// changed. This separate method lets an event loop share one syscall reply.
    pub fn observe(&mut self, reply: Option<Snapshot>) -> Option<Appearance> {
        let reply = reply?;
        let before = self.effective();
        self.system = reply.appearance;
        self.revision = Some(reply.revision);
        self.changed_after(before)
    }

    /// Set or clear this application's overrides. Does not call the kernel or
    /// write to disk. A cleared field immediately inherits the newest value.
    pub fn set_overrides(&mut self, overrides: Overrides) -> Option<Appearance> {
        let before = self.effective();
        self.overrides = overrides;
        self.changed_after(before)
    }

    /// Return the effective value only if the previous UI state is now stale.
    fn changed_after(&self, before: Appearance) -> Option<Appearance> {
        let after = self.effective();
        (before != after).then_some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK_RU: Appearance = Appearance { theme: Theme::Dark, language: Language::Russian };
    const LIGHT_EN: Appearance = Appearance { theme: Theme::Light, language: Language::English };

    /// Replay a snapshot with the supplied appearance and boot generation.
    fn reply(appearance: Appearance, revision: u32) -> Option<Snapshot> {
        Some(Snapshot { appearance, revision })
    }

    #[test]
    fn accepts_wrapped_generation_without_redrawing_duplicates() {
        let mut watch = Watch::new(DARK_RU);
        assert_eq!(watch.revision(), None);
        assert_eq!(watch.observe(reply(DARK_RU, u32::MAX)), None);
        assert_eq!(watch.revision(), Some(u32::MAX));
        assert_eq!(watch.observe(reply(LIGHT_EN, 0)), Some(LIGHT_EN));
        assert_eq!(watch.observe(reply(LIGHT_EN, 0)), None);
        assert_eq!(watch.revision(), Some(0));
    }

    #[test]
    fn a_masked_change_still_updates_the_inherited_system_value() {
        let mut watch = Watch::new(DARK_RU);
        let override_both = Overrides { theme: Some(Theme::Dark), language: Some(Language::Russian) };
        assert_eq!(watch.set_overrides(override_both), None);
        assert_eq!(watch.observe(reply(LIGHT_EN, 2)), None);
        assert_eq!(watch.observe(None), None);
        assert_eq!(watch.revision(), Some(2));
        assert_eq!(watch.set_overrides(Overrides::default()), Some(LIGHT_EN));
    }

    #[test]
    fn independent_trackers_do_not_leak_overrides_or_cross_partial_fields() {
        let mut first = Watch::new(DARK_RU);
        let mut second = Watch::new(DARK_RU);
        first.set_overrides(Overrides { theme: Some(Theme::Dark), language: None });
        assert_eq!(first.observe(reply(LIGHT_EN, 7)), Some(Appearance {
            theme: Theme::Dark, language: Language::English
        }));
        assert_eq!(second.observe(reply(LIGHT_EN, 7)), Some(LIGHT_EN));
        assert_eq!(first.set_overrides(Overrides::default()), Some(LIGHT_EN));
    }
}
