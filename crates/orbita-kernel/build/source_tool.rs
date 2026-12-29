//! The private test profile accepts the page digests of one reviewed
//! upstream helper. The build never embeds the helper, the DEB or a plan.
use sha2::{Digest, Sha256};
use std::{env, fs, io::Read, path::{Path, PathBuf}};

// Discord 1.0.177 amd64, /usr/share/discord/updater_bootstrap.
// Source SHA-256 1fa17fe714efff36cf0d1c5334d2c4c897a73408c19df0eeb2f1164689ad740a.
// The digest below binds every original page and its position, with no
// padding on the final page. Never accept a hash supplied by the medium.
const PAGES: usize = 2363 * 32;
const PIN: &str = "d7cdf777f8d45fea45c2f08c4375bb982fbdbc6cfe207cb709f2a5585fd225e3";

fn verified(table: &[u8], expected: &str) -> bool {
    table.len() == PAGES && format!("{:x}", Sha256::digest(table)) == expected
}

// As for the system modules, never interpolate an unchecked pathname
// into a Cargo directive. Limit the read even if the file grows.
fn input(path: &Path) -> Option<Vec<u8>> {
    if !path.is_absolute() || path.to_str()?.contains(['\r', '\n']) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() != PAGES as u64 {
        return None;
    }
    let mut pages = Vec::with_capacity(PAGES + 1);
    fs::File::open(path).ok()?.take((PAGES + 1) as u64).read_to_end(&mut pages).ok()?;
    (pages.len() == PAGES).then_some(pages)
}

pub(super) fn stage(out: &Path) {
    const KEY: &str = "ORBITA_DESKTOP_TOOL_PAGES";
    println!("cargo:rerun-if-env-changed={KEY}");
    let path = PathBuf::from(env::var_os(KEY).expect("desktop-usb-tools requires ORBITA_DESKTOP_TOOL_PAGES"));
    let pages = input(&path).expect("expected an absolute, regular desktop tool page table");
    assert!(verified(&pages, PIN), "desktop tool page table does not match the pinned release");
    println!("cargo:rerun-if-changed={}", path.display());
    fs::write(out.join("desktop-tool-pages"), pages).expect("stage desktop tool page table");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_length_order_and_digest_are_required() {
        let mut bytes = vec![0u8; PAGES];
        bytes[0] = 1;
        let own = format!("{:x}", Sha256::digest(&bytes));
        assert!(verified(&bytes, &own));
        assert!(!verified(&bytes, PIN));
        bytes.swap(0, 32);
        assert!(!verified(&bytes, &own));
        let short = &bytes[..PAGES - 1];
        assert!(!verified(short, &format!("{:x}", Sha256::digest(short))));
    }

    #[test]
    fn only_bounded_literal_inputs_can_reach_the_digest_check() {
        assert!(input(Path::new("relative")).is_none());
        let root = env::temp_dir().join(format!("orbita-source-tool-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let file = root.join("pages");
        assert!(input(&root).is_none());
        for size in [PAGES - 1, PAGES, PAGES + 1] {
            fs::write(&file, vec![0; size]).unwrap();
            assert_eq!(input(&file).is_some(), size == PAGES);
        }
        #[cfg(unix)]
        {
            fs::write(&file, vec![0; PAGES]).unwrap();
            let alias = root.join("alias");
            std::os::unix::fs::symlink(&file, &alias).unwrap();
            assert!(input(&alias).is_none());
            let line = root.join("pages\nsecond");
            fs::rename(&file, &line).unwrap();
            assert!(input(&line).is_none());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
