use super::*;
use crate::discover::{mock::Mock, probe::read, scan};
use p256::{
    PublicKey,
    ecdsa::{SigningKey, signature::Signer},
    elliptic_curve::rand_core::OsRng,
    pkcs8::EncodePublicKey,
};
use serde_json::{Value, json};

fn word(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn fixture(version: u8) -> (Value, Vec<u8>) {
    let mut image = vec![0; 8192];
    image[..8].copy_from_slice(b"ANDROID!");
    word(&mut image, 8, 4096);
    word(&mut image, 40, version as u32);
    match version {
        0..=2 => {
            word(&mut image, 36, 4096);
            if version > 0 {
                word(&mut image, 1644, if version == 1 { 1648 } else { 1660 });
            }
        }
        3 | 4 => word(&mut image, 20, if version == 3 { 1580 } else { 1584 }),
        _ => unreachable!(),
    }
    let kernel = &mut image[4096..];
    word(kernel, 16, 4096);
    kernel[56..60].copy_from_slice(b"ARM\x64");
    let tag = b"ORBITA-PHONE-RAM-V1\0mock-arm\0lab\0\x32\0mock-board\0";
    kernel[64..64 + tag.len()].copy_from_slice(tag);
    let data = json!({
        "schema":1,"target":"orbita-aarch64","product":"mock-arm","variant":"lab",
        "hw_revision":"2","bootloader":"lab-21","soc":"mock-soc","secure":"yes",
        "drivers":{"board":"mock-board","display":"screen","input":"touch","power":"battery","reset":"reset","usb":"usbc"},
        "storage":"ram-only","fastboot_boot_tested":true,"header_version":version,
        "image_bytes":image.len(),"image_sha256":fingerprint(&image),
    });
    (data, image)
}

fn sign(body: &[u8]) -> (Vec<u8>, String, Vec<u8>) {
    let key = SigningKey::random(&mut OsRng);
    let signature: Signature = key.sign(body);
    let pubkey = PublicKey::from(key.verifying_key())
        .to_public_key_der()
        .unwrap();
    let bytes = pubkey.as_bytes().to_vec();
    let digest = fingerprint(&bytes);
    (bytes, digest, signature.to_der().as_bytes().to_vec())
}

fn verify(data: &Value) -> Result<(Profile, String)> {
    let body = serde_json::to_vec(data).unwrap();
    let (key, pin, sig) = sign(&body);
    Ok((Package::verify(&key, &pin, &sig, &body)?, pin))
}

pub(crate) fn demo() -> Package {
    let (data, image) = fixture(3);
    let (p, pin) = verify(&data).unwrap();
    Package::assemble(p, pin, image).unwrap()
}

#[test]
fn all_header_versions_accept_only_the_declared_components() {
    for version in 0..=4 {
        let (data, mut image) = fixture(version);
        let (p, _) = verify(&data).unwrap();
        image::check(&image, &p).unwrap();
        for end in [0, 40, 64, 1581, 1634, 4069, image.len() - 1] {
            assert!(image::check(&image[..end], &p).is_err());
        }
        image.push(0);
        assert!(image::check(&image, &p).is_err());
        image.pop();
        word(&mut image, 8, u32::MAX);
        assert!(image::check(&image, &p).is_err());
    }
}

#[test]
fn image_must_contain_exact_arm64_board_marker_and_no_virt_signature() {
    let (data, mut image) = fixture(4);
    let (p, _) = verify(&data).unwrap();
    for offset in [0, 20, 24, 40, 4096 + 56, 4096 + 64, 4096 + 96] {
        image[offset] ^= 1;
        assert!(image::check(&image, &p).is_err(), "{offset}");
        image[offset] ^= 1;
    }
    image[4999..5015].copy_from_slice(b"linux,dummy-virt");
    assert!(image::check(&image, &p).is_err());
    assert!(image::check(&image[4096..], &p).is_err());
    assert!(image::check(b"MZ\x00\x00", &p).is_err());
}

#[test]
fn trust_pin_signature_and_exact_image_bytes_all_matter() {
    let (data, mut bytes) = fixture(2);
    let mut body = serde_json::to_vec(&data).unwrap();
    let (key, pin, mut sig) = sign(&body);
    let p = Package::verify(&key, &pin, &sig, &body).unwrap();
    bytes[8188] ^= 1;
    assert!(Package::assemble(p, pin.clone(), bytes).is_err());
    assert!(Package::verify(&key, &"f".repeat(64), &sig, &body).is_err());
    body.push(b' ');
    assert!(Package::verify(&key, &pin, &sig, &body).is_err());
    body.pop();
    sig[8] ^= 1;
    assert!(Package::verify(&key, &pin, &sig, &body).is_err());
    assert!(Package::verify(&key, &pin, &[], &body).is_err());
}

#[test]
fn signed_but_unsafe_incomplete_or_ambiguous_profiles_are_refused() {
    let (data, _) = fixture(3);
    for (key, bad) in [
        ("target", json!("x86_64")),
        ("product", json!("*")),
        ("variant", json!("unknown")),
        ("hw_revision", json!("any")),
        ("soc", json!("virt")),
        ("storage", json!("persist")),
        ("fastboot_boot_tested", json!(false)),
        ("drivers", json!({"board":"demo"})),
        ("args", json!(["flash"])),
        ("schema", json!(2)),
        ("image_bytes", json!(134217729)),
    ] {
        let mut value = data.clone();
        value[key] = bad;
        assert!(verify(&value).is_err(), "{key}");
    }
    let mut value = data;
    value["drivers"]["usb"] = json!("VirtIO");
    assert!(verify(&value).is_err());
}

#[test]
fn product_variant_hardware_revision_loader_and_secure_policy_are_exact() {
    let sdk = Mock::Loader;
    let facts = read(&sdk, &scan(&sdk).devices[0]).unwrap();
    let package = demo();
    assert!(package.compare(&facts).is_empty());
    assert!(!package.compare(&Facts::default()).is_empty());
    for key in ["product", "variant", "hw_revision", "bootloader", "secure"] {
        let (mut body, _) = fixture(2);
        body[key] = if key == "secure" {
            json!("no")
        } else {
            json!("mismatch")
        };
        let (profile, pin) = verify(&body).unwrap();
        let p = Package {
            profile,
            pin,
            bytes: vec![],
        };
        assert_eq!(p.compare(&facts).len(), 1, "{key}");
    }
}
