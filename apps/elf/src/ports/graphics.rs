//! Private userland defaults for the Debian graphics profile. Debian's
//! post-install scripts are intentionally never executed in Orbita.
use crate::store::Store;
use sha2::{Digest, Sha256};

const MOZILLA: &str = "/usr/share/ca-certificates/mozilla/";
const CERTS: &str = "/etc/ssl/certs/ca-certificates.crt";
// Sorted by package path, one LF after each PEM object. The source package
// is also pinned in ports.lock. Never add arbitrary overlay files as roots.
const CA_SHA256: &str = "e9c7b63ee2623386e9b0a3ee32f499d01a8ea23dc83b8383ddff9f8e749543b7";
const FONT_CONFIG: &[u8] = br#"<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>/usr/share/fonts</dir>
  <cachedir>/tmp/fontconfig</cachedir>
  <alias><family>sans-serif</family><prefer><family>DejaVu Sans</family></prefer></alias>
  <alias><family>serif</family><prefer><family>DejaVu Serif</family></prefer></alias>
  <alias><family>monospace</family><prefer><family>DejaVu Sans Mono</family></prefer></alias>
</fontconfig>
"#;

fn certificates(tree: &mut Store, digest: &str) -> Result<(), String> {
    let mut pem = Vec::new();
    for (path, data) in &tree.files {
        if let Some(name) = path.strip_prefix(MOZILLA)
            && !name.contains('/')
            && name.ends_with(".crt")
        {
            let cert = data.trim_ascii();
            if cert.len() > 16 * 1024
                || pem.len() + cert.len() > 1 << 20
                || !cert.starts_with(b"-----BEGIN CERTIFICATE-----\n")
                || !cert.ends_with(b"\n-----END CERTIFICATE-----")
            {
                return Err(format!("invalid CA certificate in {path}"));
            }
            pem.extend_from_slice(cert);
            pem.push(b'\n');
        }
    }
    if pem.is_empty() || format!("{:x}", Sha256::digest(&pem)) != digest {
        return Err("unexpected CA bundle in graphics profile".into());
    }
    tree.insert(CERTS, pem);
    tree.links.insert("/etc/ssl/cert.pem".into(), CERTS.into());
    Ok(())
}

/// Use only the bundled, architecture-independent fonts in the private
/// filesystem. No host paths or writable system cache are inherited.
pub(super) fn fontconfig(tree: &mut Store) {
    tree.insert("/etc/fonts/fonts.conf", FONT_CONFIG.to_vec());
    tree.mkdir_all("/tmp/fontconfig");
}

pub(super) fn debian_trust(tree: &mut Store) -> Result<(), String> {
    certificates(tree, CA_SHA256)
}

pub(super) fn prepare(tree: &mut Store) -> Result<(), String> {
    if tree
        .files
        .contains_key("/usr/share/glvnd/egl_vendor.d/50_mesa.json")
    {
        debian_trust(tree)?;
        fontconfig(tree);
    }
    Ok(())
}

const PLUGINS: &[&str] = &[
    "adder",
    "alpha",
    "app",
    "audioconvert",
    "audiomixer",
    "audioparsers",
    "audiorate",
    "audioresample",
    "autodetect",
    "coreelements",
    "deinterlace",
    "isomp4",
    "matroska",
    "ogg",
    "opus",
    "ossaudio",
    "pbtypes",
    "playback",
    "rawparse",
    "typefindfunctions",
    "videobox",
    "videoconvertscale",
    "videocrop",
    "videofilter",
    "videorate",
    "volume",
    "vorbis",
    "vpx",
    "wavparse",
];
const DEBIAN_PLUGINS: &str = "/usr/lib/x86_64-linux-gnu/gstreamer-1.0";
const MEDIA_PLUGINS: &str = "/usr/lib/orbita/gstreamer-1.0";

/// Register only plugins with a complete verified dependency set. Linking
/// their existing byte buffers keeps the overlay independent of the host.
pub(super) fn media(tree: &mut Store) -> Result<(), String> {
    let mut verified = Vec::with_capacity(PLUGINS.len());
    for plugin in PLUGINS {
        let name = format!("libgst{plugin}.so");
        let data = tree
            .files
            .get(&format!("{DEBIAN_PLUGINS}/{name}"))
            .filter(|data| data.starts_with(b"\x7fELF"))
            .ok_or_else(|| format!("missing media plugin {name}"))?;
        verified.push((format!("{MEDIA_PLUGINS}/{name}"), data.clone()));
    }
    tree.mkdir_all(MEDIA_PLUGINS);
    tree.files.extend(verified);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_plugins_require_a_complete_set_and_share_the_library_bytes() {
        let mut fs = Store::new();
        assert!(media(&mut fs).is_err());
        for name in PLUGINS {
            fs.insert(
                &format!("{DEBIAN_PLUGINS}/libgst{name}.so"),
                b"\x7fELF".to_vec(),
            );
        }
        fs.insert(
            &format!("{DEBIAN_PLUGINS}/libgstextra.so"),
            b"\x7fELF".to_vec(),
        );
        let entry = format!("{DEBIAN_PLUGINS}/libgstvpx.so");
        fs.insert(&entry, b"broken".to_vec());
        assert!(media(&mut fs).is_err());
        assert!(!fs.dirs.contains(MEDIA_PLUGINS));
        fs.insert(&entry, b"\x7fELF".to_vec());
        media(&mut fs).unwrap();
        assert!(
            !fs.files
                .contains_key(&format!("{MEDIA_PLUGINS}/libgstextra.so"))
        );
        assert!(std::rc::Rc::ptr_eq(
            &fs.files[&entry],
            &fs.files[&format!("{MEDIA_PLUGINS}/libgstvpx.so")]
        ));
    }

    #[test]
    fn ca_bundle_is_stable_and_rejects_extra_or_replaced_trust_roots() {
        let mut fs = Store::new();
        let one = b"-----BEGIN CERTIFICATE-----\nAQ==\n-----END CERTIFICATE-----\n";
        let two = b"-----BEGIN CERTIFICATE-----\nAg==\n-----END CERTIFICATE-----\n";
        let expected = [one.as_slice(), two.as_slice()].concat();
        let digest = format!("{:x}", Sha256::digest(&expected));
        fs.insert(&format!("{MOZILLA}b.crt"), two.to_vec());
        fs.insert(&format!("{MOZILLA}a.crt"), one.to_vec());
        fs.insert(&format!("{MOZILLA}other/test.crt"), b"ignored".to_vec());
        fs.insert("/home/ca.crt", one.to_vec());
        certificates(&mut fs, &digest).unwrap();
        assert_eq!(fs.file(CERTS).unwrap().as_slice(), expected);
        assert_eq!(fs.file("/etc/ssl/cert.pem").unwrap().as_slice(), expected);
        fs.insert(&format!("{MOZILLA}c.crt"), one.to_vec());
        assert!(certificates(&mut fs, &digest).is_err());
        fs.insert(&format!("{MOZILLA}b.crt"), b"truncated".to_vec());
        assert!(certificates(&mut fs, &digest).is_err());
        assert_eq!(fs.file(CERTS).unwrap().as_slice(), expected);
    }

    #[test]
    fn mesa_profile_requires_the_pinned_ca_bundle() {
        let mut fs = Store::new();
        prepare(&mut fs).unwrap();
        assert!(fs.file(CERTS).is_err());
        fs.insert("/usr/share/glvnd/egl_vendor.d/50_mesa.json", vec![]);
        assert!(prepare(&mut fs).is_err());
        assert!(fs.file("/etc/fonts/fonts.conf").is_err());
    }
}
