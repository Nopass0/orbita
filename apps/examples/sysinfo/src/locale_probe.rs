//! Exercise the SDK's plain-text catalog reader in the packaged sysinfo app.

use orbita_sdk::localization::Catalog;

/// Return true if this package can read its German strings independently of OS settings.
pub(crate) fn verify() -> bool {
    let Ok(pack) = Catalog::parse(include_bytes!("../locales/de-DE.orblang")) else {
        return false;
    };
    pack.locale() == "de-DE"
        && pack.get("menu.open") == Some("Öffnen")
        && pack.get("menu.missing").is_none()
        && Catalog::parse(b"orbita-language-v1\nde-DE\nmenu.open=\n").is_err()
}
