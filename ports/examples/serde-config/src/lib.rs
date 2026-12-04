//! Typed JSON configuration shared by the host tests and the Orbita binary.

#![no_std]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use serde::{Deserialize, Serialize};

/// A bundled example used when the user has supplied no configuration file.
pub const SAMPLE: &[u8] = br#"{
    "name": "Orbita",
    "enabled": true,
    "refresh_ms": 250,
    "labels": ["native", "serde"]
}"#;

/// Configuration decoded and encoded by the upstream Serde derives.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// User-visible name.
    pub name: String,
    /// Whether the service is enabled.
    pub enabled: bool,
    /// Refresh interval in milliseconds.
    pub refresh_ms: u32,
    /// Labels attached to this profile.
    pub labels: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_unicode_and_owned_values() {
        let mut config: Config = serde_json::from_slice(SAMPLE).unwrap();
        assert_eq!(config.labels, ["native", "serde"]);
        config.name = "Орбита".into();
        config.labels.push("данные".into());

        let encoded = serde_json::to_vec(&config).unwrap();
        assert_eq!(serde_json::from_slice::<Config>(&encoded).unwrap(), config);
    }

    #[test]
    fn rejects_incomplete_or_invalid_configuration() {
        assert!(serde_json::from_str::<Config>(r#"{"name":"Orbita"}"#).is_err());
        assert!(
            serde_json::from_str::<Config>(
                r#"{"name":"Orbita","enabled":true,"refresh_ms":-1,"labels":[]}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<Config>(
                r#"{"name":"Orbita","enabled":true,"refresh_ms":50,"labels":[],"extra":""}"#
            )
            .is_err()
        );
    }
}
