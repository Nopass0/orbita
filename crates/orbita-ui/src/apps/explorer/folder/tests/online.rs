//! The same right-click and keyboard path as Files. Stop at the host
//! boundary, before any executable bytes, application or network service.
use super::*;
use alloc::sync::Arc;
use orbita_fs::{FileSource, FsError};

const PATH: &str = "/programs/Telegram";
const SIZE: usize = 279_234_536;
struct Disk;

impl FileSource for Disk {
    fn range_len(&self) -> Option<usize> {
        Some(SIZE)
    }
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("no menu payload")
    }
    fn read_at(&self, _: usize, _: &mut [u8]) -> Result<usize, FsError> {
        panic!("no header probe")
    }
}

fn mount(fs: &mut MemoryVolume, path: &str) {
    fs.install_source(path, SIZE, Arc::new(Disk)).unwrap();
    fs.set_owner_path(path, 0, 0).unwrap();
    fs.set_permissions_path(path, InodePermissions(0o555))
        .unwrap();
}

fn files(lang: Language) -> Files {
    // Deferred file sizes count against the volume quota without allocating payloads.
    let mut f = Files::with_blocks(lang, 2 << 20);
    let fs = &mut f.port.inner.fs;
    fs.create_dir_all("/programs").unwrap();
    mount(fs, PATH);
    mount(fs, "/programs/Other");
    f.app.go("/programs", &mut f.port);
    f.draw(Vec2::ZERO, 0, None, true);
    f
}

fn press(f: &mut Files, key: Key, focus: bool) {
    f.draw(Vec2::ZERO, 0, Some(key), focus);
    f.draw(Vec2::ZERO, 0, None, focus);
}

fn branch(f: &mut Files) {
    f.context("Telegram");
    let lang = f.settings.language;
    let root = &f.ui.popup.as_ref().unwrap().items;
    assert_eq!(
        root[2].label,
        lang.text("Запустить с сетью", "Run with network")
    );
    let buttons: Vec<_> = root[2]
        .children
        .iter()
        .filter(|item| !item.disabled && !item.separator)
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(
        buttons,
        [
            lang.text("Отмена", "Cancel"),
            lang.text("Разрешить один раз", "Allow once"),
        ]
    );
    for key in [Key::Home, Key::Down, Key::Down, Key::Right] {
        press(f, key, true);
    }
}

#[test]
fn exact_leaf_is_one_shot_and_regular_opens_stay_offline() {
    for lang in [Language::Russian, Language::English] {
        let mut f = files(lang);
        f.context("Other");
        assert!(
            !f.ui
                .popup
                .as_ref()
                .unwrap()
                .items
                .iter()
                .any(|it| it.label == lang.text("Запустить с сетью", "Run with network"))
        );
        press(&mut f, Key::Escape, true);
        branch(&mut f);
        press(&mut f, Key::Enter, true);
        assert!(f.ui.popup.is_none());
        assert_eq!((f.port.online, f.port.isolated), (0, 0));
        branch(&mut f);
        press(&mut f, Key::Down, true);
        press(&mut f, Key::Enter, true);
        assert_eq!((f.port.online, f.port.isolated), (1, 0));
        f.context("Telegram");
        f.choose(lang.text("Запустить в окне", "Run in window"));
        assert_eq!((f.port.online, f.port.isolated), (1, 1));
        assert!(f.port.grants.is_empty());
    }
}

#[test]
fn replacement_login_or_lost_focus_cannot_receive_a_grant() {
    for reason in 0..3 {
        let mut f = files(Language::English);
        branch(&mut f);
        press(&mut f, Key::Down, true);
        let fs = &mut f.port.inner.fs;
        match reason {
            0 => mount(fs, PATH),
            1 => fs.select_desktop_home(1000, [0; 16], false).unwrap(),
            _ => (),
        }
        press(&mut f, Key::Enter, reason != 2);
        assert_eq!(f.port.refused, usize::from(reason != 2));
        assert_eq!((f.port.online, f.port.isolated), (0, 0));
        assert!(f.port.grants.is_empty());
    }
}
