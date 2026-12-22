//! Verify subresource integrity on the received, decompressed bytes before
//! decoding UTF-8 or populating the script and stylesheet cache.
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use sha2::{Digest, Sha256, Sha384, Sha512};

#[derive(Default)]
pub(crate) struct Integrity {
    width: usize,
    digests: Vec<Vec<u8>>,
}

impl Integrity {
    /// Absent metadata is distinct from malformed or unsupported metadata.
    /// If algorithms are mixed, only the strongest supported one may match.
    pub(crate) fn parse(attr: Option<&str>) -> Option<Self> {
        let mut policy = Self::default();
        let Some(attr) = attr else {
            return Some(policy);
        };
        if attr.len() > 2048 {
            return None;
        }
        for item in attr.split_ascii_whitespace() {
            let Some((kind, encoded)) = item.split_once('-') else {
                continue;
            };
            let width = match kind {
                "sha256" => 32,
                "sha384" => 48,
                "sha512" => 64,
                _ => continue,
            };
            if width < policy.width {
                continue;
            }
            let encoded = encoded.replace('-', "+").replace('_', "/");
            let Ok(bytes) = STANDARD
                .decode(&encoded)
                .or_else(|_| STANDARD_NO_PAD.decode(&encoded))
            else {
                continue;
            };
            if bytes.len() != width {
                continue;
            }
            if width > policy.width {
                policy.width = width;
                policy.digests.clear();
            }
            policy.digests.push(bytes);
        }
        (policy.width > 0).then_some(policy)
    }

    pub(crate) fn verifies(&self, bytes: &[u8]) -> bool {
        let value = match self.width {
            0 => return true,
            32 => Sha256::digest(bytes).to_vec(),
            48 => Sha384::digest(bytes).to_vec(),
            64 => Sha512::digest(bytes).to_vec(),
            _ => return false,
        };
        self.digests.contains(&value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strongest_digest_controls_the_result_before_bom_stripping() {
        let bytes = b"\xef\xbb\xbfexport default true";
        let ok = format!("sha256-{}", STANDARD.encode(Sha256::digest(bytes)));
        let good = format!("sha512-{}", STANDARD.encode(Sha512::digest(bytes)));
        let wrong = format!("sha512-{}", STANDARD.encode(Sha512::digest(&bytes[3..])));
        let check = |s: &str| Integrity::parse(Some(s)).is_some_and(|p| p.verifies(bytes));
        assert!(check(&ok));
        assert!(check(&format!("{good} {wrong}")));
        assert!(!check(&format!("{ok} {wrong}")));
        for malformed in ["", "abc", "sha384-AAAA", "md5-AAAA", "sha256-????"] {
            assert!(!check(malformed));
        }
    }
}
