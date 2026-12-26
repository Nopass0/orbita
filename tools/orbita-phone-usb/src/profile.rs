//! Device-specific, signed, data-only RAM boot contract. No executable flags.
use crate::{
    Error, Result,
    discover::{probe::Facts, safe_id},
};
use p256::{
    ecdsa::{Signature, VerifyingKey, signature::Verifier},
    pkcs8::DecodePublicKey,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

mod image;

const SIZE_LIMIT: usize = 128 * 1024 * 1024;
const INVALID: Error =
    Error("Профиль не подходит для проверенной временной загрузки Orbita ARM64.");
const INVALID_SIGNATURE: Error =
    Error("Не удалось подтвердить издателя профиля. Проверьте ключ, его отпечаток и подпись.");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    schema: u8,
    target: String,
    product: String,
    variant: String,
    hw_revision: String,
    bootloader: String,
    secure: String,
    soc: String,
    drivers: Drivers,
    header_version: u8,
    image_bytes: usize,
    image_sha256: String,
    storage: String,
    fastboot_boot_tested: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Drivers {
    board: String,
    display: String,
    input: String,
    power: String,
    reset: String,
    usb: String,
}

impl Profile {
    fn validate(&self) -> Result<()> {
        let d = &self.drivers;
        if self.schema != 1
            || self.target != "orbita-aarch64"
            || !self.fastboot_boot_tested
            || self.storage != "ram-only"
            || !matches!(self.secure.as_str(), "yes" | "no")
            || !(4096..=SIZE_LIMIT).contains(&self.image_bytes)
            || self.header_version > 4
            || !digest(&self.image_sha256)
        {
            return Err(INVALID);
        }
        for s in [
            &self.product,
            &self.variant,
            &self.hw_revision,
            &self.bootloader,
            &self.soc,
            &d.board,
            &d.display,
            &d.input,
            &d.power,
            &d.reset,
            &d.usb,
        ] {
            let lower = s.to_ascii_lowercase();
            if !safe_id(s)
                || matches!(
                    lower.as_str(),
                    "unknown"
                        | "none"
                        | "any"
                        | "generic"
                        | "virt"
                        | "default"
                        | "null"
                        | "unavailable"
                )
                || [
                    "qemu",
                    "emulator",
                    "simulator",
                    "goldfish",
                    "ranchu",
                    "virtio",
                ]
                .iter()
                .any(|p| lower.contains(p))
            {
                return Err(INVALID);
            }
        }
        Ok(())
    }

    fn marker(&self) -> Vec<u8> {
        format!(
            "ORBITA-PHONE-RAM-V1\0{}\0{}\0{}\0{}\0",
            self.product, self.variant, self.hw_revision, self.drivers.board
        )
        .into_bytes()
    }
}

pub(crate) struct Inputs {
    pub(crate) key: PathBuf,
    pub(crate) pin: String,
    pub(crate) signature: PathBuf,
    pub(crate) profile: PathBuf,
    pub(crate) image: PathBuf,
}

#[derive(Serialize)]
pub(crate) struct Review<'a> {
    pub(crate) product: &'a str,
    pub(crate) board: &'a str,
    pub(crate) soc: &'a str,
    pub(crate) header_version: u8,
    pub(crate) image_bytes: usize,
    pub(crate) image_sha256: &'a str,
    pub(crate) publisher_sha256: &'a str,
}

pub(crate) struct Package {
    profile: Profile,
    pin: String,
    bytes: Vec<u8>,
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(crate) fn file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let err = Error("Нужен обычный файл подходящего размера, без символических ссылок.");
    let meta = fs::symlink_metadata(path).map_err(|_| err)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > limit as u64 {
        return Err(err);
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    let f = fs::File::open(path).map_err(|_| err)?;
    if !f.metadata().map_err(|_| err)?.is_file() {
        return Err(err);
    }
    f.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| err)?;
    if data.len() != meta.len() as usize {
        return Err(err);
    }
    Ok(data)
}

pub(crate) fn fingerprint(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Package {
    pub(crate) fn load(input: &Inputs) -> Result<Self> {
        let key = file(&input.key, 4096)?;
        let signature = file(&input.signature, 256)?;
        let body = file(&input.profile, 8192)?;
        let profile = Self::verify(&key, &input.pin, &signature, &body)?;
        let bytes = file(&input.image, profile.image_bytes)?;
        Self::assemble(profile, input.pin.clone(), bytes)
    }

    fn verify(key: &[u8], pin: &str, signature: &[u8], body: &[u8]) -> Result<Profile> {
        if !digest(pin) || pin != fingerprint(key) {
            return Err(INVALID_SIGNATURE);
        }
        let key = VerifyingKey::from_public_key_der(key).map_err(|_| INVALID_SIGNATURE)?;
        let signature = Signature::from_der(signature).map_err(|_| INVALID_SIGNATURE)?;
        key.verify(body, &signature)
            .map_err(|_| INVALID_SIGNATURE)?;
        let profile: Profile = serde_json::from_slice(body).map_err(|_| INVALID)?;
        profile.validate()?;
        Ok(profile)
    }

    fn assemble(profile: Profile, pin: String, bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() != profile.image_bytes || profile.image_sha256 != fingerprint(&bytes) {
            return Err(Error(
                "Размер или SHA-256 образа не совпал с подписанным профилем.",
            ));
        }
        image::check(&bytes, &profile)?;
        Ok(Self {
            profile,
            pin,
            bytes,
        })
    }

    pub(crate) fn review(&self) -> Review<'_> {
        let p = &self.profile;
        Review {
            product: &p.product,
            board: &p.drivers.board,
            soc: &p.soc,
            header_version: p.header_version,
            image_bytes: p.image_bytes,
            image_sha256: &p.image_sha256,
            publisher_sha256: &self.pin,
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn compare(&self, facts: &Facts) -> Vec<&'static str> {
        let p = &self.profile;
        let mut issues = Vec::new();
        for (key, expected, message) in [
            ("product", &p.product, "Не совпадает код устройства."),
            ("variant", &p.variant, "Не совпадает вариант устройства."),
            ("hw-revision", &p.hw_revision, "Не совпадает ревизия платы."),
            (
                "version-bootloader",
                &p.bootloader,
                "Не совпадает версия загрузчика.",
            ),
            (
                "secure",
                &p.secure,
                "Не совпадает политика проверки подписей.",
            ),
        ] {
            if facts.get(key) != Some(expected.as_str()) {
                issues.push(message);
            }
        }
        if !matches!(facts.max_download(), Some(n) if n>=p.image_bytes as u64) {
            issues.push("Не хватает лимита Fastboot или его размер неизвестен.");
        }
        issues
    }
}

#[cfg(test)]
pub(crate) mod tests;
