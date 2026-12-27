//! Live UI file selection, called by the host between frames.
use super::{App, AppKind, Desktop, Notice, Status, Window};
use crate::apps::native::NativeView;
use orbita_fs::{FsError, MemoryVolume};
use orbita_shell::design::Design;

#[cfg(feature = "test-kit")]
pub mod samples;

macro_rules! design {
    ($id:literal, $dir:literal) => {
        (
            $id,
            include_str!(concat!($dir, "/layout.html")),
            include_str!(concat!($dir, "/style.css")),
        )
    };
}

const STOCK: &[(&str, &str, &str)] = &[
    design!("shell", "../../../../assets/ui/shell"),
    design!("terminal", "../../../../assets/ui/terminal"),
    design!("browser", "../../../../assets/ui/browser"),
    design!("editor", "../../../../assets/ui/editor"),
    design!("explorer", "../../../../assets/ui/explorer"),
    design!("settings-panel", "../../../../assets/ui/settings"),
    (
        "app-read",
        include_str!("../../../../assets/ui/app-start/reading.html"),
        include_str!("../../../../assets/ui/app-start/reading.css"),
    ),
    design!("app-start", "../../../../assets/ui/app-start"),
    (
        "app-wait",
        include_str!("../../../../assets/ui/app-start/waiting.html"),
        include_str!("../../../../assets/ui/app-start/waiting.css"),
    ),
    design!("calculator", "../../../../apps/calculator/ui"),
    design!("images", "../../../../apps/images/ui"),
    design!("video", "../../../../apps/video/ui"),
    (
        "images-error",
        include_str!("../../../../apps/images/ui/error.html"),
        include_str!("../../../../apps/images/ui/error.css"),
    ),
];

/// Install defaults once at startup. The user tree is never overwritten.
pub fn install(fs: &mut MemoryVolume) -> Result<(), FsError> {
    for &(id, html, css) in STOCK {
        Design::new(id).unwrap().install(fs, html, css)?;
    }
    Ok(())
}

impl Window {
    /// Mount the scene submitted by the package. Rebind its live resources
    /// when VIEW_SHOW replaces a view, including switches to an error screen.
    pub fn publish(&mut self, view: NativeView, fs: &mut MemoryVolume) {
        self.design_watch = match self.package.as_deref() {
            Some("telegram") if view.has_label("loaded") => Design::new("app-read"),
            Some("telegram") if view.has_label("checked") => Design::new("app-start"),
            Some("telegram") if view.has_label("verified") => Design::new("app-wait"),
            Some("images") if view.has_label("photo") => Design::new("images-error"),
            Some(name @ ("calculator" | "images" | "video")) => {
                Design::new(name)
            }
            Some(id) if !STOCK.iter().any(|item| item.0 == id) => {
                // Expose a validated third-party package in its own directory.
                // The package cannot replace shell resources or a different
                // scene stored for a previous window with the same name.
                Design::new(id).filter(|watch| {
                    let (html, css) = view.original_design();
                    watch.register(fs, html, css)
                })
            }
            _ => None,
        };
        self.client = Default::default();
        self.app = App::Native(view);
    }

    fn refresh(&mut self, fs: &MemoryVolume) -> Option<bool> {
        let watch = self.design_watch.as_mut()?;
        let view = match &mut self.app {
            App::Native(view) => view,
            app => app.panel_mut()?,
        };
        let first = watch.is_new();
        watch.refresh(fs, |html, css| {
            (first && view.original_design() == (html, css)) || view.replace_design(html, css)
        })
    }
}

pub(super) fn panel(kind: AppKind) -> Option<Design> {
    match kind {
        AppKind::Editor | AppKind::Terminal | AppKind::Browser => Design::new(kind.key()),
        AppKind::Files => Design::new("explorer"),
        AppKind::About | AppKind::Monitor | AppKind::Settings => Design::new("settings-panel"),
        AppKind::Calculator => Design::new(kind.key()),
        _ => None,
    }
}

impl Desktop {
    /// Revalidate changed resources before composing. An error leaves the
    /// active design intact. Revisions are independent of the frame clock.
    pub fn refresh_designs(&mut self, shell: &mut Design, fs: &MemoryVolume) -> bool {
        let result = shell.refresh(fs, |html, css| self.replace_shell_design(html, css));
        let mut changed = result.is_some();
        let mut rejected = result == Some(false);
        for window in &mut self.windows {
            if let Some(ok) = window.refresh(fs) {
                changed = true;
                rejected |= !ok;
            }
        }
        if rejected {
            let lang = self.settings.language;
            self.notify(Notice::new(
                lang.text("Оформление", "Appearance"),
                lang.text(
                    "Ошибка HTML/CSS. Сохранён предыдущий вид.",
                    "Invalid HTML/CSS. Kept the previous design.",
                ),
                Status::Warning,
            ));
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    #[test]
    fn application_wait_view_has_separate_live_resources_from_file_checks() {
        let mut fs = MemoryVolume::new(
            VolumeId(1), BlockSize(512), 2048,
            FsCapabilities { block_size: BlockSize(512), features: &[] },
        );
        install(&mut fs).unwrap();
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let id = desktop.open_native_view("telegram", true);
        let window = desktop.windows.iter_mut().find(|w| w.id == id).unwrap();
        let icon = crate::view_updates::WindowIcon::parse(
            include_bytes!("../../../../assets/icons/tide/ui/browser.png")
        ).unwrap();
        window.publish(NativeView::reading_application("Client").unwrap(), &mut fs);
        assert_eq!(window.refresh(&fs), Some(true));
        fs.create_dir_all("/home/user/ui/apps/app-read").unwrap();
        let style = "/home/user/ui/apps/app-read/style.css";
        fs.replace_file_path(style, b"#loaded { height: 24px; }").unwrap();
        assert_eq!(window.refresh(&fs), Some(true));
        window.publish(NativeView::starting_application("Client", &icon).unwrap(), &mut fs);
        assert_eq!(window.refresh(&fs), Some(true));
        window.publish(NativeView::waiting_for_window("Client", &icon).unwrap(), &mut fs);
        assert_eq!(window.refresh(&fs), Some(true));
        fs.create_dir_all("/home/user/ui/apps/app-start").unwrap();
        fs.replace_file_path("/home/user/ui/apps/app-start/style.css", b"#checked { height: 24px; }").unwrap();
        assert_eq!(window.refresh(&fs), None);
        fs.create_dir_all("/home/user/ui/apps/app-wait").unwrap();
        let path = "/home/user/ui/apps/app-wait/style.css";
        fs.replace_file_path(path, b"#checked { height: 24px; }").unwrap();
        assert_eq!(window.refresh(&fs), Some(false));
        fs.replace_file_path(path, b"#verified { height: 24px; }").unwrap();
        assert_eq!(window.refresh(&fs), Some(true));
    }

    #[test]
    fn running_editor_and_shell_keep_the_last_valid_design() {
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            BlockSize(512),
            2048,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        );
        install(&mut fs).unwrap();
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        let editor=App::hosted(AppKind::Editor,desktop.sys.as_mut());
        let id=desktop.attach(AppKind::Editor,editor,None);
        let term=App::hosted(AppKind::Terminal,desktop.sys.as_mut());
        desktop.attach(AppKind::Terminal,term,None);
        let mut shell = Design::new("shell").unwrap();
        assert!(desktop.refresh_designs(&mut shell, &fs));
        assert!(desktop.notices.is_empty());
        assert!(!desktop.refresh_designs(&mut shell, &fs));
        fs.create_dir_all("/home/user/ui/apps/editor").unwrap();
        let path = "/home/user/ui/apps/editor/style.css";
        fs.replace_file_path(path, b"#missing {wat}").unwrap();
        assert!(desktop.refresh_designs(&mut shell, &fs));
        assert_eq!(desktop.notices.len(), 1);
        assert!(!desktop.refresh_designs(&mut shell, &fs));
        fs.replace_file_path(path, b"#save { font-size: 16px; }")
            .unwrap();
        assert!(desktop.refresh_designs(&mut shell, &fs));
        assert_eq!(desktop.notices.len(), 1);
        assert_eq!(desktop.windows[0].id, id);
        assert!(
            desktop.windows[0]
                .app
                .panel_mut()
                .unwrap()
                .has_label("save")
        );
    }
}
