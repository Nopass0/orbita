//! File-based shortcuts share the native launcher and its input handling.
//! Re-check one cached item when its immutable source version changes.
use super::*;
use crate::{
    gfx::bitmap::photos::{Output, Task},
    system::{ThumbnailRequest, ThumbnailTicket},
};
use alloc::boxed::Box;
use core::task::Poll;
use orbita_compat::Platform;

pub(super) struct IconJob {
    task: Task,
    ticket: Option<Box<dyn ThumbnailTicket<Output>>>,
    attempts: u8,
}

impl IconJob {
    fn poll(&mut self, sys: &mut dyn SystemPort) -> Poll<Option<icon_pack::Tile>> {
        // A busy or lost worker must never keep the launcher animating.
        self.attempts = self.attempts.saturating_add(1);
        if self.attempts > 120 {
            return Poll::Ready(None);
        }
        let result = if let Some(ticket) = &mut self.ticket {
            core::task::ready!(ticket.poll())
        } else {
            match sys.photo(self.task.clone()) {
                ThumbnailRequest::Busy => return Poll::Pending,
                ThumbnailRequest::Pending(ticket) => {
                    self.ticket = Some(ticket);
                    return Poll::Pending;
                }
                ThumbnailRequest::Ready(reply) => reply,
            }
        };
        Poll::Ready(match result {
            Some(Output::Card(icon)) => Some(icon),
            _ => None,
        })
    }
}

pub(super) fn poll_icon(sys: &mut dyn SystemPort, slot: &mut Slot) {
    if let Some(tile) = &mut slot.tile
        && let Some(job) = &mut tile.loading
        && let Poll::Ready(icon) = job.poll(sys)
    {
        if sys.file_stamp(&slot.path) == Some(slot.stamp) {
            tile.icon = icon;
            tile.loading = None;
        } else {
            slot.tile = None;
        }
    }
}

pub(super) fn read(sys: &mut dyn SystemPort, path: &str, stamp: Stamp) -> Option<AppTile> {
    let program = sys.compat_review(path).ok()?;
    let change = program.portable.as_ref()?;
    if !change.removing() || change.target() != path || sys.file_stamp(path) != Some(stamp) {
        return None;
    }
    let name = program.task.name();
    let platform = program.info.platform;
    let words = match platform {
        Platform::Linux => "linux orbimg линукс",
        Platform::Windows if program.info.orbimg => "windows win orbimg виндовс",
        Platform::Windows if program.info.bits == 32 => "windows win pe32 виндовс",
        Platform::Windows => "windows win pe32+ виндовс",
    };
    Some(AppTile {
        title: String::from(name.rsplit_once('.')?.0),
        search: format!("{} {words}", name.to_lowercase()),
        icon: None,
        platform: Some(platform),
        loading: (platform == Platform::Windows).then(|| {
            Box::new(IconJob {
                task: Task::PortableIcon(program.task),
                ticket: None,
                attempts: 0,
            })
        }),
    })
}

pub(super) fn artwork(ui: &mut Ui, rect: Rect, platform: Platform, icon: Option<&icon_pack::Tile>) {
    let (glyph, source) = match platform {
        Platform::Linux => (Icon::ITerminal, "LNX"),
        Platform::Windows => (Icon::IDisplay, "WIN"),
    };
    if let Some(tile) = icon {
        icon_pack::custom(ui, rect, tile.clone());
    } else {
        icon_pack::accent(ui, rect, glyph);
    }
    badge(ui, rect, source);
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::system::DemoSystem;

    const LINUX: &[u8] = include_bytes!("../../../../../assets/test-kit/hello.orbimg");
    const WINDOWS: &[u8] = include_bytes!("../../../../orbita-compat/tests/examples/hello.exe");
    const FIRST: usize = chrome::LAUNCH.len();

    fn add(d: &mut Desktop, source: &str, bytes: &[u8]) -> String {
        d.sys.write_file(source, bytes).unwrap();
        let review = d.sys.compat_review(source).unwrap();
        let change = review.portable.unwrap();
        d.sys.compat_apply(&change).unwrap();
        String::from(change.target())
    }

    fn results(d: &mut Desktop, query: &str) -> Vec<usize> {
        let mut entries = [0; CAPACITY];
        let mut n = 0;
        d.android_menu.append(&mut entries, &mut n, query);
        entries[..n].to_vec()
    }

    #[test]
    fn format_search_skips_legacy_binaries_without_removing_them() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let installed = add(&mut d, "/home/user/hello", LINUX);
        let legacy = installed.replace(".orbimg", ".elf");
        assert!(installed.ends_with("/hello.orbimg"));
        let original = include_bytes!("../../../../orbita-compat/tests/examples/hello.elf");
        d.sys.write_file(&legacy, original).unwrap();
        // Only the converted entry reaches the menu. A single refresh
        // resolves it, with no second file or icon job left to schedule.
        assert!(!d.android_menu.refresh(d.sys.as_mut(), "en", [true, true]));
        assert_eq!(results(&mut d, ""), [FIRST]);
        assert!(results(&mut d, "hello.elf").is_empty());
        assert!(!d.android_menu.refresh(d.sys.as_mut(), "en", [true, true]));
        assert!(results(&mut d, "elf64").is_empty());
        assert_eq!(d.sys.read_file(&legacy).unwrap(), original.as_slice());
        assert_eq!(results(&mut d, "hello.orbimg"), [FIRST]);
        assert_eq!(results(&mut d, "linux"), [FIRST]);
    }

    #[test]
    fn one_review_per_refresh_and_stable_keys_until_the_selected_file_changes() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let linux = add(&mut d, "/home/user/alpha.orbimg", LINUX);
        assert!(linux.ends_with("/alpha.orbimg"));
        let windows = add(&mut d, "/home/user/hello.exe", WINDOWS);
        assert!(d.android_menu.refresh(d.sys.as_mut(), "en", [true, true]));
        assert_eq!(results(&mut d, ""), [FIRST]);
        assert!(!d.android_menu.refresh(d.sys.as_mut(), "en", [true, true]));
        for query in ["linux", "alpha.orbimg", "orbimg", "линукс alpha"] {
            assert_eq!(results(&mut d, query), [FIRST]);
        }
        for query in ["hello.exe", "win", "windows hello", "виндовс", "pe32+"] {
            assert_eq!(results(&mut d, query), [FIRST + 1]);
        }
        let old = d.android_menu.key(id("item"), FIRST);
        d.sys.write_file("/home/user/note", b"change").unwrap();
        assert!(!d.android_menu.refresh(d.sys.as_mut(), "en", [true, true]));
        assert_eq!(old, d.android_menu.key(id("item"), FIRST));
        assert!(d.windows.is_empty());
        d.sys.write_file(&linux, WINDOWS).unwrap();
        assert!(d.open_android_review(FIRST).is_none());
        d.prepare_android_menu();
        assert!(results(&mut d, "linux").is_empty());
        assert_eq!(results(&mut d, "windows"), [FIRST]);
        let task = d.sys.compat_review(&windows).unwrap();
        d.sys
            .compat_apply(task.portable.as_deref().unwrap())
            .unwrap();
        d.prepare_android_menu();
        assert!(results(&mut d, "").is_empty());
        assert!(d.windows.is_empty());
    }

    #[test]
    fn hiding_one_profile_source_never_hides_the_other_or_reorders_apks() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        let words = include_bytes!("../../../../orbita-apk/tests/words/Words.apk");
        d.sys
            .android_apply(
                orbita_apk::Operation::Install,
                &orbita_apk::Package::inspect(words.to_vec()).unwrap(),
            )
            .unwrap();
        add(&mut d, "/home/user/first.exe", WINDOWS);
        d.prepare_android_menu();
        d.prepare_android_menu();
        assert_eq!(results(&mut d, "android"), [FIRST]);
        assert_eq!(results(&mut d, "win"), [FIRST + 1]);
        d.skin.style.launcher_apks = false;
        d.prepare_android_menu();
        assert_eq!(results(&mut d, "win"), [FIRST]);
        assert!(results(&mut d, "apk").is_empty());
        d.skin.style.launcher_portable = false;
        d.prepare_android_menu();
        assert!(results(&mut d, "").is_empty());
        d.skin.style.launcher_apks = true;
        d.prepare_android_menu();
        assert_eq!(results(&mut d, "android"), [FIRST]);
        assert!(results(&mut d, "win").is_empty());
    }

    #[test]
    fn a_missing_resource_or_stale_queued_icon_never_replaces_a_current_tile() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let path = add(&mut d, "/home/user/no-icon.exe", WINDOWS);
        d.prepare_android_menu();
        let item = d.android_menu.slot(FIRST).unwrap().tile.as_ref().unwrap();
        assert!(item.icon.is_none() && item.loading.is_none());
        let stamp = d.sys.file_stamp(&path).unwrap();
        let mut slot = Slot {
            package: None,
            tile: read(d.sys.as_mut(), &path, stamp),
            path: path.clone(),
            stamp,
            resolved: true,
        };
        assert!(slot.tile.as_ref().unwrap().loading.is_some());
        d.sys.write_file(&path, b"changed while loading").unwrap();
        poll_icon(d.sys.as_mut(), &mut slot);
        assert!(slot.tile.is_none());
    }

    /// Supply the same original file used by scripts/qemu-compat-window.py.
    /// This test parses the image only. It never runs the application.
    #[test]
    #[ignore = "requires original W64DevKit 2.12.1 launcher via ORBITA_W64DEVKIT"]
    fn w64devkit_keeps_its_embedded_icon_until_the_installed_version_changes() {
        extern crate std;
        use alloc::sync::Arc;
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let path = std::env::var_os("ORBITA_W64DEVKIT").unwrap();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_file() && meta.len() == 39056);
        let mut data = Vec::new();
        std::fs::File::open(&path)
            .unwrap()
            .take(39057)
            .read_to_end(&mut data)
            .unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(&data)),
            "056290d0b3959dd7e3240f8524f18b5a530afca21ee75cd9d411c01fbceac0e2"
        );
        let mut d = Desktop::new(DemoSystem::boxed());
        let copy = add(&mut d, "/home/user/w64devkit.exe", &data);
        d.prepare_android_menu();
        let icon = |d: &Desktop| {
            let tile = d.android_menu.slot(FIRST)?.tile.as_ref()?;
            tile.icon.as_ref().map(|(_, image)| Arc::clone(image))
        };
        let image = icon(&d).expect("no embedded icon");
        assert_eq!(image.dimensions(), (256, 256));
        d.sys.write_file("/home/user/unrelated", b"edit").unwrap();
        d.prepare_android_menu();
        assert!(Arc::ptr_eq(&image, &icon(&d).unwrap()));
        d.sys.write_file(&copy, WINDOWS).unwrap();
        d.prepare_android_menu();
        assert!(icon(&d).is_none());
        assert!(d.windows.is_empty());
    }

    #[test]
    fn desktop_search_and_enter_open_a_review_only() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let path = add(&mut d, "/home/user/console.exe", WINDOWS);
        let mut frame = FrameInput {
            width: 1024,
            height: 700,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        d.frame(&frame);
        d.toggle_launcher();
        frame.time += 0.4;
        d.frame(&frame);
        frame.text = "Windows console".into();
        frame.time += 0.4;
        d.frame(&frame);
        assert!(d.windows.is_empty());
        frame.text.clear();
        frame.keys.push(crate::input::KeyEvent {
            key: Key::Enter,
            down: true,
            mods: Default::default(),
        });
        frame.time += 0.4;
        d.frame(&frame);
        assert!(!d.launcher.open);
        assert_eq!(d.windows.len(), 1);
        assert!(matches!(d.windows[0].app, App::Packages(_)));
        assert_eq!(d.sys.read_file(&path).unwrap(), WINDOWS);
        assert_eq!(d.sys.compat_catalog().unwrap(), ["console.exe"]);
    }
}
