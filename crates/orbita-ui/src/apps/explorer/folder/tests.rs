//! Drive the actual Files rows, popups and input routing. Stop at the same
//! checked grant that the kernel passes to its offline window scheduler.
use super::*;
use crate::{
    FrameInput, KeyEvent, Modifiers, MouseButtons,
    shell::{Settings, Stats},
    system::{ExecOutput, ShellPort, SysInfo, WallClock},
    ui::Ui,
};
use alloc::boxed::Box;
use orbita_fs::{
    AccessRequest, BlockSize, DesktopGrant, FsCapabilities, InodePermissions, MemoryVolume,
    VolumeId,
};

const CLIENT: &str = "/home/user/viewer";
const ELF: &[u8] = include_bytes!("../../../../../orbita-compat/tests/examples/hello.elf");
const DIRECTORY: &str = "/home/user/Папка с пробелом";
const OTHER: &str = "/home/user/other";

struct Port {
    inner: ShellPort,
    grants: Vec<DesktopGrant>,
    isolated: usize,
    #[cfg(feature = "source-desktop-disk")]
    online: usize,
    refused: usize,
}

impl SystemPort for Port {
    fn pick_source_window(&mut self, path: &str) -> Option<Selection> {
        Selection::capture(&mut self.inner.fs, 1000, path)
    }
    fn pick_source_folder(&mut self, path: &str) -> Option<Folder> {
        Folder::capture(&mut self.inner.fs, 1000, path)
    }
    #[cfg(feature = "source-desktop-disk")]
    fn source_tcp_candidate(&self, path: &str) -> Option<&'static str> {
        (path == "/programs/Telegram").then_some("Telegram Desktop 7.5.4")
    }
    #[cfg(feature = "source-desktop-disk")]
    fn start_picked_source_tcp(
        &mut self, path: &str, selection: &Selection,
    ) -> Result<u32, Failure> {
        assert_eq!(path, "/programs/Telegram");
        if let Err(reason) = selection.resolve_mounted(&mut self.inner.fs, 1000, path) {
            self.refused += 1;
            return Err(reason);
        }
        self.online += 1;
        Ok(1)
    }
    fn start_picked_source(
        &mut self,
        path: &str,
        selection: &Selection,
        folder: Option<Folder>,
    ) -> Result<u32, Failure> {
        #[cfg(feature = "source-desktop-disk")]
        if selection.mounted() {
            assert!(folder.is_none());
            selection.resolve_mounted(&mut self.inner.fs, 1000, path)?;
            self.isolated += 1;
            return Ok(1);
        }
        assert_eq!(path, CLIENT);
        let fs = &mut self.inner.fs;
        let verified = selection
            .resolve(fs, 1000, path)
            .and_then(|_| folder.map(|f| f.grant(fs, 1000)).transpose());
        match verified {
            Ok(Some(grant)) => self.grants.push(grant),
            Ok(None) => self.isolated += 1,
            Err(reason) => {
                self.refused += 1;
                return Err(reason);
            }
        }
        Ok(1)
    }

    fn info(&self) -> SysInfo {
        self.inner.info()
    }
    fn exec(&mut self, _: &str) -> ExecOutput {
        panic!("no shell")
    }
    fn exec_at(&mut self, _: &mut String, _: &str) -> ExecOutput {
        panic!("no shell")
    }
    fn cwd(&self) -> String {
        self.inner.cwd()
    }
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
        self.inner.list_dir(path)
    }
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.inner.read_file(path)
    }
    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        self.inner.write_file(path, data)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.inner.remove(path)
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.inner.mkdir(path)
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        self.inner.disk_usage()
    }
    fn clock(&self) -> Option<WallClock> {
        None
    }
    fn network(&self) -> String {
        panic!("offline")
    }
}

struct Files {
    app: ExplorerApp,
    ui: Ui,
    port: Port,
    settings: Settings,
}

impl Files {
    fn new(lang: Language) -> Self {
        Self::with_blocks(lang, 8192)
    }

    fn with_blocks(lang: Language, blocks: u64) -> Self {
        let mut fs = MemoryVolume::new(
            VolumeId(7),
            BlockSize(512),
            blocks,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        );
        fs.create_dir_all(DIRECTORY).unwrap();
        fs.create_dir_all(OTHER).unwrap();
        fs.set_owner_path(OTHER, 1001, 1001).unwrap();
        fs.set_permissions_path(OTHER, InodePermissions(0o777))
            .unwrap();
        fs.create_symlink_path("/home/user/alias", DIRECTORY)
            .unwrap();
        fs.create_file_path(&format!("{DIRECTORY}/notes"), b"first")
            .unwrap();
        fs.create_file_path("/home/user/private", b"outside")
            .unwrap();
        fs.create_file_path(CLIENT, ELF).unwrap();
        fs.set_permissions_path(CLIENT, InodePermissions(0o700))
            .unwrap();
        let inner = ShellPort::new(
            fs,
            Box::new(orbita_shell::NoopShellHost),
            SysInfo::default(),
            None,
        );
        let mut port = Port {
            inner,
            grants: Vec::new(),
            isolated: 0,
            #[cfg(feature = "source-desktop-disk")]
            online: 0,
            refused: 0,
        };
        let mut app = ExplorerApp::new("/home/user", &mut port);
        app.view = View::List;
        let mut settings = Settings::default();
        settings.language = lang;
        let mut this = Self {
            app,
            ui: Ui::new(),
            port,
            settings,
        };
        this.draw(Vec2::ZERO, 0, None, true);
        this
    }

    fn draw(&mut self, at: Vec2, buttons: u8, key: Option<Key>, focused: bool) {
        self.ui.begin(&FrameInput {
            width: 1080,
            height: 720,
            scale: 1.,
            mouse: Some(at),
            buttons: MouseButtons(buttons),
            time: self.ui.now + 0.25,
            keys: key
                .into_iter()
                .flat_map(|key| [true, false].map(move |down| KeyEvent {
                    key,
                    down,
                    mods: Modifiers::default(),
                }))
                .collect(),
            ..Default::default()
        });
        self.ui.route_popup_keyboard();
        self.ui.layer(1, self.ui.screen());
        let mut requests = Vec::new();
        let mut cx = AppCx {
            ui: &mut self.ui,
            sys: &mut self.port,
            settings: &mut self.settings,
            stats: &Stats::default(),
            requests: &mut requests,
            focused,
            wid: 1,
        };
        self.app.ui(&mut cx, Rect::new(20., 32., 1040., 650.));
        self.ui.draw_popup();
        self.ui.end();
    }

    fn context(&mut self, name: &str) {
        let index = self
            .app
            .entries
            .iter()
            .position(|e| e.name == name)
            .unwrap();
        let at = Vec2::new(
            335.,
            32. + 12. + 32. + (index as f32 + 0.5) * self.ui.views.files.pitch,
        );
        self.draw(at, 0, None, true);
        self.draw(at, MouseButtons::RIGHT, None, true);
        self.draw(at, 0, None, true);
        let expected = join_path(&self.app.path, name);
        assert_eq!(self.app.context.path(), Some(&*expected));
        assert!(self.ui.popup.is_some());
    }

    fn choose(&mut self, caption: &str) {
        let popup = self.ui.popup.as_ref().unwrap();
        let row = popup
            .items
            .iter()
            .position(|it| it.label == caption)
            .unwrap();
        assert!(!popup.items[row].disabled);
        let y = popup.items[..row]
            .iter()
            .fold(24., |sum, it| sum + if it.separator { 9. } else { 36. });
        let at = Vec2::new(popup.at.x + 40., popup.at.y + y);
        self.draw(at, 0, None, true);
        self.draw(at, MouseButtons::LEFT, None, true);
        self.draw(at, 0, None, true);
        self.draw(at, 0, None, true);
        assert!(self.ui.popup.is_none());
    }

    fn select_app(&mut self) {
        self.context("viewer");
        self.choose(
            self.settings
                .language
                .text("Запустить с папкой…", "Run with folder…"),
        );
        assert!(self.app.folder.is_some() && self.port.grants.is_empty());
    }

    fn select_folder(&mut self) {
        self.select_app();
        self.context("Папка с пробелом");
        let items = &self.ui.popup.as_ref().unwrap().items;
        for field in [
            CLIENT,
            DIRECTORY,
            self.settings.language.text("удалять файлы", "delete files"),
        ] {
            assert!(
                items
                    .iter()
                    .any(|it| it.informational && it.label.contains(field)),
                "{field}"
            );
        }
        assert!(self.port.grants.is_empty());
    }
}

#[test]
fn mouse_confirmation_grants_only_the_shown_folder_once_in_both_languages() {
    for lang in [Language::Russian, Language::English] {
        let mut f = Files::new(lang);
        f.select_folder();
        f.choose(lang.text("Разрешить запись и запустить", "Allow writes and run"));
        assert!(f.app.folder.is_none());
        assert_eq!(f.port.grants.len(), 1);
        let fs = &mut f.port.inner.fs;
        let mut files = f.port.grants[0].bind(fs).unwrap();
        let fd = files
            .open(
                "/home/user/notes",
                AccessRequest::READ_WRITE,
                None,
                false,
                false,
                false,
            )
            .unwrap();
        assert_eq!(files.read(fd, 0, 5).unwrap(), b"first");
        files.write(fd, None, b"+window").unwrap();
        assert!(
            files
                .lookup("/home/user/private", AccessRequest::READ)
                .is_err()
        );
        assert!(
            files
                .lookup("/home/user/../private", AccessRequest::READ)
                .is_err()
        );
        assert_eq!(
            fs.read_file_path(&format!("{DIRECTORY}/notes")).unwrap(),
            b"first+window"
        );
        assert_eq!(fs.read_file_path("/home/user/private").unwrap(), b"outside");
        f.context("viewer");
        f.choose(lang.text("Запустить в окне", "Run in window"));
        assert_eq!(
            (f.port.isolated, f.port.grants.len(), f.port.refused),
            (1, 1, 0)
        );
    }
}

#[test]
fn foreign_folder_escape_focus_loss_and_alias_never_grant_access() {
    let mut f = Files::new(Language::English);
    f.select_app();
    f.context("other");
    assert!(
        !f.ui
            .popup
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|it| it.label == "Allow writes and run")
    );
    f.choose("Cancel selection");
    assert!(f.app.folder.is_none());
    f.select_folder();
    f.draw(Vec2::ZERO, 0, Some(Key::Escape), true);
    assert!(f.app.folder.is_none());
    f.select_folder();
    f.draw(Vec2::ZERO, 0, None, false);
    assert!(f.app.folder.is_none());
    let fs = &mut f.port.inner.fs;
    for path in [
        "/home/user",
        "/home/user/alias",
        "/home/user/other",
        "/home/user/./other",
        "/home/user/../user",
        "/home/user/missing",
        "/home/user/private",
    ] {
        assert!(Folder::capture(fs, 1000, path).is_none(), "{path}");
    }
    assert_eq!((f.port.isolated, f.port.grants.len()), (0, 0));
}

#[test]
fn identity_or_access_change_after_the_menu_aborts_without_fallback() {
    for change in 0..5 {
        let mut f = Files::new(Language::English);
        f.select_folder();
        let fs = &mut f.port.inner.fs;
        match change {
            0 => {
                fs.rename_path(DIRECTORY, "/home/user/moved").unwrap();
                fs.create_dir_all(DIRECTORY).unwrap();
            }
            1 => fs
                .set_permissions_path(DIRECTORY, InodePermissions(0o555))
                .unwrap(),
            2 => fs
                .install_version(CLIENT, alloc::sync::Arc::new(ELF.to_vec()))
                .unwrap(),
            3 => fs.select_desktop_home(1000, [0; 16], false).unwrap(),
            _ => fs.set_owner_path(DIRECTORY, 1001, 1001).unwrap(),
        }
        f.choose("Allow writes and run");
        assert!(f.app.folder.is_none());
        assert_eq!(
            (f.port.isolated, f.port.grants.len(), f.port.refused),
            (0, 0, 1)
        );
    }
}

#[cfg(feature = "source-desktop-disk")]
mod online;
