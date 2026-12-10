//! Adapter from shared validated IDs to an owning SDK registry.

use super::{OwnedLayout, OwnedRegistry, OwnedRegistryError};
use orbita_abi::keyboard_layout::installed::InstalledIndex;

/// Why an installed layout index could not be resolved as a whole.
#[derive(Debug, Eq, PartialEq)]
pub enum ResolveIndexError<E> {
    /// The caller could not load the pack at this zero-based list position.
    Load {
        /// Zero-based index in the ordered installation list.
        position: usize,
        /// Error returned by the caller's bounded loader.
        source: E,
    },
    /// The pack's internal ID differs from the requested ID.
    Identity {
        /// Zero-based index of the pack with a different internal ID.
        position: usize,
    },
    /// A validated pack could not be added or selected.
    Registry(OwnedRegistryError),
}

/// Load each pack with `load`, in order, and return a new registry.
///
/// The callback receives only syntactically validated IDs, not paths.
/// It must read from its own trusted directory with bounded I/O; this
/// function handles identity matching and atomic replacement by returning
/// a complete value. The caller's existing registry is never mutated.
/// A zero selection in the index retains the caller's built-in fallback.
///
/// # Errors
/// A load error or mismatched ID drops the partially constructed
/// registry. Capacity/allocation/selection failures are also reported.
pub fn resolve<E>(
    index: &InstalledIndex<'_>,
    mut load: impl FnMut(&str) -> Result<OwnedLayout, E>,
) -> Result<OwnedRegistry, ResolveIndexError<E>> {
    let mut registry = OwnedRegistry::new();
    for (position, expected) in index.ids().iter().enumerate() {
        let pack =
            load(expected).map_err(|source| ResolveIndexError::Load { position, source })?;
        if pack.id() != *expected {
            return Err(ResolveIndexError::Identity { position });
        }
        registry
            .register(pack)
            .map_err(ResolveIndexError::Registry)?;
    }
    if let Some(selected) = index.selected() {
        registry
            .select(selected)
            .map_err(ResolveIndexError::Registry)?;
    }
    Ok(registry)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn pack(id: &str) -> Result<OwnedLayout, &'static str> {
        match id {
            "fr" => OwnedLayout::parse(b"orbita-keyboard-layout-v1\nfr\nFrench\n04\t0071\t0051\n"),
            "es" => OwnedLayout::parse(b"orbita-keyboard-layout-v1\nes\nSpanish\n04\t0061\t0041\n"),
            _ => return Err("missing"),
        }
        .map_err(|_| "malformed")
    }

    #[test]
    fn resolver_retains_order_selection_and_built_in_fallback() {
        for choice in [Some("fr"), None] {
            let index = InstalledIndex::new(&["es", "fr"], choice).unwrap();
            let result = resolve(&index, pack).unwrap();
            assert!(result.entries().map(OwnedLayout::id).eq(["es", "fr"]));
            assert_eq!(result.active().map(OwnedLayout::id), choice);
        }
    }

    #[test]
    fn resolver_rejects_missing_or_mislabeled_pack_without_replacing_old_registry() {
        let existing = InstalledIndex::new(&["fr"], Some("fr")).unwrap();
        let mut old = resolve(&existing, pack).unwrap();
        let update = InstalledIndex::new(&["es", "fr"], Some("es")).unwrap();
        let failed = resolve(&update, |id| if id == "fr" { Err("missing") } else { pack(id) });
        match failed {
            Ok(registry) => {
                old = registry;
                panic!(
                    "partial update unexpectedly succeeded with {} records",
                    old.entries().len()
                )
            }
            Err(error) => assert_eq!(
                error,
                ResolveIndexError::Load {
                    position: 1,
                    source: "missing"
                }
            ),
        }
        assert_eq!(old.active().unwrap().id(), "fr");
        let mislabeled = resolve(&update, |_| pack("es"));
        assert!(matches!(
            mislabeled,
            Err(ResolveIndexError::Identity { position: 1 })
        ));
        assert_eq!(old.active().unwrap().id(), "fr");
    }

}
