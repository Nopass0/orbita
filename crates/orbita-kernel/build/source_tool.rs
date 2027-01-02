//! Private child digests are pinned independently of the boot medium.
//! The build never embeds an executable, its package or a load plan.
use sha2::{Digest, Sha256};
use std::{env, fs, io::Read, path::{Path, PathBuf}};

#[cfg(all(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
compile_error!("select one desktop USB helper profile per build");

#[cfg(all(feature = "desktop-usb-origin", any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad")))]
compile_error!("select the private library or the helper profile separately");

// Discord 1.0.177 x64. Independent page tables, no executable bytes.
#[cfg(feature = "desktop-usb-origin")]
const ORIGIN_OWNER: Table = Table {
    bytes: 219_729_224,
    pin: "a1443b414d0a170d37f2d429bf45ad0d131055618c38def8a7aa9ba59bc9af70",
};
#[cfg(feature = "desktop-usb-origin")]
const ORIGIN_LIBRARY: Table = Table {
    bytes: 2_219_880,
    pin: "9e5151178190794ec38598a85da6d172fa293810234f45b266635b75ab66f363",
};

#[cfg(feature = "desktop-usb-origin-addon")]
const ORIGIN_ADDON: Table = Table {
    bytes: 5_745_952,
    pin: "32b2aa4185731d52c0fa4d039a90e601e6a706a4e310bfe50a4f53488944ef58",
};

#[cfg(feature = "desktop-usb-origin-reporter")]
const ORIGIN_REPORTER: Table = Table {
    bytes: 1_918_544,
    pin: "5a05c2f3da7f3e6c223eb3e525d8e2cbdd3c3feb586d1d942bd1803df3548bae",
};

// Discord 1.0.177 amd64, /usr/share/discord/updater_bootstrap.
// Source SHA-256 1fa17fe714efff36cf0d1c5334d2c4c897a73408c19df0eeb2f1164689ad740a.
#[cfg(all(not(feature = "desktop-usb-crashpad"),
          any(test, feature = "desktop-usb-tools", not(any(feature = "desktop-tcp-pages", feature = "desktop-usb-origin")))))]
const TOOL: Table = Table {
    bytes: 9_678_384,
    pin: "d7cdf777f8d45fea45c2f08c4375bb982fbdbc6cfe207cb709f2a5585fd225e3",
};

// A disk-backed browser also needs its own table. Each digest covers
// exactly one original page, with no padding on the last one.
#[cfg(feature = "desktop-usb-crashpad")]
const OWNER: Table = Table {
    bytes: 307_981_736,
    pin: "5216541750f5f87cb1b21aac5ea424be0584c82ead2e49eea960fa90ba25a9ea",
};
#[cfg(feature = "desktop-usb-crashpad")]
const TOOL: Table = Table {
    bytes: 1_724_304,
    pin: "83215fd39691b6d6730bbdd65514d920dac400c33bcc71e2cfe9daa496097315",
};

// Telegram Desktop 7.5.4. These are data digests, never executable bytes.
// The release pin in the ABI independently verifies the table on use.
#[cfg(feature = "desktop-tcp-pages")]
const CLIENT: Table = Table {
    bytes: 279_234_536,
    pin: "62e3873a6f43eb0e1610abb49bc39fe7212bfbd3f81f43d5250b8cc4e3368548",
};

struct Table {
    bytes: usize,
    pin: &'static str,
}

impl Table {
    const fn len(&self) -> usize {
        self.bytes.div_ceil(4096) * 32
    }

    fn stage(&self, out: &Path, key: &str, name: &str) {
        println!("cargo:rerun-if-env-changed={key}");
        let path = PathBuf::from(env::var_os(key).unwrap_or_else(|| panic!("missing {key}")));
        let pages = input(&path, self.len()).expect("expected an absolute, regular desktop page table");
        assert!(verified(&pages, self.len(), self.pin), "{key} does not match the pinned release");
        println!("cargo:rerun-if-changed={}", path.display());
        fs::write(out.join(name), pages).expect("stage desktop page table");
    }
}

fn verified(table: &[u8], size: usize, expected: &str) -> bool {
    table.len() == size && format!("{:x}", Sha256::digest(table)) == expected
}

// As for the system modules, never interpolate an unchecked pathname
// into a Cargo directive. Limit the read even if the file grows.
fn input(path: &Path, size: usize) -> Option<Vec<u8>> {
    if !path.is_absolute() || path.to_str()?.contains(['\r', '\n']) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() != size as u64 {
        return None;
    }
    let mut pages = Vec::with_capacity(size + 1);
    fs::File::open(path).ok()?.take((size + 1) as u64).read_to_end(&mut pages).ok()?;
    (pages.len() == size).then_some(pages)
}

pub(super) fn stage(out: &Path) {
    #[cfg(feature = "desktop-usb-origin")]
    {
        ORIGIN_OWNER.stage(out, "ORBITA_ORIGIN_OWNER_PAGES", "origin-owner-pages");
        ORIGIN_LIBRARY.stage(out, "ORBITA_ORIGIN_LIBRARY_PAGES", "origin-library-pages");
    }
    #[cfg(feature = "desktop-usb-origin-addon")]
    ORIGIN_ADDON.stage(out, "ORBITA_ORIGIN_ADDON_PAGES", "origin-addon-pages");
    #[cfg(feature = "desktop-usb-origin-reporter")]
    ORIGIN_REPORTER.stage(out, "ORBITA_ORIGIN_REPORTER_PAGES", "origin-reporter-pages");
    #[cfg(feature = "desktop-tcp-pages")]
    CLIENT.stage(out, "ORBITA_DESKTOP_CLIENT_PAGES", "desktop-client-pages");
    #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad",
              not(any(feature = "desktop-tcp-pages", feature = "desktop-usb-origin"))))]
    TOOL.stage(out, "ORBITA_DESKTOP_TOOL_PAGES", "desktop-tool-pages");
    #[cfg(feature = "desktop-usb-crashpad")]
    OWNER.stage(out, "ORBITA_DESKTOP_OWNER_PAGES", "desktop-owner-pages");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "desktop-usb-origin")]
    #[test]
    fn an_origin_library_never_reuses_parent_or_helper_pages() {
        assert_eq!((ORIGIN_OWNER.len(), ORIGIN_LIBRARY.len()), (1_716_640, 17_344));
        assert_ne!(ORIGIN_OWNER.pin, ORIGIN_LIBRARY.pin);
        for table in [ORIGIN_OWNER, ORIGIN_LIBRARY] {
            assert_ne!(table.pin, TOOL.pin);
            assert_eq!(table.pin.len(), 64);
            assert!(!verified(&vec![0; table.len()], table.len(), table.pin));
        }
    }

    #[cfg(feature = "desktop-usb-origin-reporter")]
    #[test]
    fn the_private_reporter_has_a_separate_pin_and_short_final_page() {
        let length = ORIGIN_REPORTER.len();
        assert_eq!(length, 469 * 32);
        for table in [ORIGIN_OWNER, ORIGIN_LIBRARY, ORIGIN_ADDON, TOOL] {
            assert_ne!(ORIGIN_REPORTER.pin, table.pin);
        }
        assert!(!verified(&vec![0; length], length, ORIGIN_REPORTER.pin));
    }

    #[cfg(feature = "desktop-usb-origin-addon")]
    #[test]
    fn the_private_extension_has_a_separate_pin_and_short_final_page() {
        assert_eq!(ORIGIN_ADDON.len(), 44_896);
        for table in [ORIGIN_OWNER, ORIGIN_LIBRARY, TOOL] {
            assert_ne!(ORIGIN_ADDON.pin, table.pin);
        }
        let length = ORIGIN_ADDON.len();
        assert!(!verified(&vec![0; length], length, ORIGIN_ADDON.pin));
    }

    const PAGES: usize = TOOL.len();

    #[test]
    fn exact_length_order_and_digest_are_required() {
        let mut bytes = vec![0u8; PAGES];
        bytes[0] = 1;
        let own = format!("{:x}", Sha256::digest(&bytes));
        assert!(verified(&bytes, PAGES, &own));
        assert!(!verified(&bytes, PAGES, TOOL.pin));
        bytes.swap(0, 32);
        assert!(!verified(&bytes, PAGES, &own));
        let short = &bytes[..PAGES - 1];
        assert!(!verified(short, PAGES, &format!("{:x}", Sha256::digest(short))));
    }

    #[cfg(feature = "desktop-usb-crashpad")]
    #[test]
    fn handler_and_browser_tables_are_not_interchangeable() {
        assert_eq!((TOOL.len(), OWNER.len()), (13_472, 2_406_112));
        for table in [TOOL, OWNER] {
            assert_eq!(table.pin.len(), 64);
            assert!(table.pin.bytes().all(|c| c.is_ascii_hexdigit()));
        }
        assert_ne!(TOOL.pin, OWNER.pin);
        let short = vec![0; TOOL.len()];
        let digest = format!("{:x}", Sha256::digest(&short));
        assert!(!verified(&short, OWNER.len(), &digest));
    }

    #[test]
    fn only_bounded_literal_inputs_can_reach_the_digest_check() {
        assert!(input(Path::new("relative"), PAGES).is_none());
        let root = env::temp_dir().join(format!("orbita-source-tool-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let file = root.join("pages");
        assert!(input(&root, PAGES).is_none());
        for size in [PAGES - 1, PAGES, PAGES + 1] {
            fs::write(&file, vec![0; size]).unwrap();
            assert_eq!(input(&file, PAGES).is_some(), size == PAGES);
        }
        #[cfg(unix)]
        {
            fs::write(&file, vec![0; PAGES]).unwrap();
            let alias = root.join("alias");
            std::os::unix::fs::symlink(&file, &alias).unwrap();
            assert!(input(&alias, PAGES).is_none());
            let line = root.join("pages\nsecond");
            fs::rename(&file, &line).unwrap();
            assert!(input(&line, PAGES).is_none());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
