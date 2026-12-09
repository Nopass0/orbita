//! Verify the example data through the actual SDK in the packaged app.

use orbita_sdk::keyboard_layout::{Layout, LayoutError};

/// Return true if both packaged layouts resolve physical keys independently
/// and a malformed pack cannot be accepted as a replacement.
pub(crate) fn verify() -> bool {
    let Ok(fr) = Layout::parse(include_bytes!(
        "../../../../docs/examples/keyboard-layouts/fr-demo.orblayout"
    )) else {
        return false;
    };
    let Ok(es) = Layout::parse(include_bytes!(
        "../../../../docs/examples/keyboard-layouts/es-demo.orblayout"
    )) else {
        return false;
    };
    let malformed = b"orbita-keyboard-layout-v1\nbad\nBad\n28\t0061\t0041";
    fr.id() == "fr-demo"
        && es.id() == "es-demo"
        && fr.text_for(0x1e, false) == Some('&')
        && es.text_for(0x1e, false) == Some('1')
        && fr.text_for(0x1f, false) == Some('é')
        && es.text_for(0x33, true) == Some('Ñ')
        && es.text_for(0xe0, true).is_none()
        && matches!(Layout::parse(malformed), Err(LayoutError::Mapping(4)))
}
