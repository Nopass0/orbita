//! Home shortcuts and real desktop files. The icon hit boxes, selection,
//! and previews are rebuilt together, only after a filesystem change.
use super::{DesktopIcon, SystemPort, Ui, skin::DesktopFiles};
use crate::apps::explorer::{file_icon, image_path, previews::Previews};
use crate::system::{DirEntry, join_path};
use alloc::{format, string::String, vec::Vec};

const HOME: &str = "/home/user";
pub(super) const FOLDER: &str = "/home/user/Рабочий стол";
#[cfg(feature = "test-kit")]
const KIT_FAVORITES: [&str; 4] = ["Lab", "Проекты", "Документы", "Загрузки"];
const FAVORITES: [&str; 5] = ["Проекты", "Документы", "readme.md", "hello.sh", "Загрузки"];

#[derive(PartialEq, Eq)]
struct Photo {
    index: usize,
    path: String,
    stamp: Option<(u64, u64)>,
}

#[derive(Default)]
pub(super) struct Directory {
    revision: Option<(Option<u64>, DesktopFiles)>,
    photos: Vec<Photo>,
    pub(super) previews: Previews,
}

impl Directory {
    pub(super) fn refresh(
        &mut self,
        sys: &mut dyn SystemPort,
        icons: &mut Vec<DesktopIcon>,
        mode: DesktopFiles,
    ) {
        let mut next = Vec::new();
        let mut photos = Vec::new();
        let selected_paths: alloc::collections::BTreeSet<_> = icons
            .iter()
            .filter(|item| item.selected)
            .map(|item| item.path.as_str())
            .collect();
        let mut add = |sys: &dyn SystemPort, dir: &str, e: &DirEntry| {
            let path = join_path(dir, &e.name);
            if !e.is_dir && e.size <= crate::gfx::bitmap::photos::MAX_FILE as u64 && image_path(&e.name) && photos.len() < 32 {
                photos.push(Photo {
                    index: next.len(),
                    stamp: sys.file_stamp(&path),
                    path: path.clone(),
                });
            }
            let selected = selected_paths.contains(path.as_str());
            next.push(DesktopIcon {
                name: e.name.clone(),
                icon: file_icon(&e.name, e.is_dir),
                path,
                is_dir: e.is_dir,
                selected,
            });
        };
        if mode == DesktopFiles::All {
            if let Ok(home) = sys.list_dir(HOME) {
                let favorites = &FAVORITES[..];
                // A profile without the kit (e.g. a read-only home where
                // seeding failed) must keep its ordinary document shortcuts.
                #[cfg(feature = "test-kit")]
                let favorites = if home.iter().any(|e| e.is_dir && e.name == "Lab") {
                    &KIT_FAVORITES[..]
                } else {
                    favorites
                };
                for &name in favorites {
                    if let Some(entry) = home.iter().find(|e| e.name == name) {
                        add(sys, HOME, entry);
                    }
                }
                for entry in home
                    .iter()
                    .filter(|e| !e.is_dir && image_path(&e.name))
                    .take(8)
                {
                    add(sys, HOME, entry);
                }
            }
        }
        if mode != DesktopFiles::Hidden
            && let Ok(files) = sys.list_dir(FOLDER)
        {
            for entry in &files {
                add(sys, FOLDER, entry);
            }
        }
        if self.photos != photos {
            self.previews = Previews::default();
            self.photos = photos;
        }
        *icons = next;
        self.revision = Some((sys.fs_revision(), mode));
    }

    pub(super) fn tick(
        &mut self,
        sys: &mut dyn SystemPort,
        ui: &mut Ui,
        icons: &mut Vec<DesktopIcon>,
        mode: DesktopFiles,
    ) {
        let busy = ui.input.buttons.0 != 0
            || ui.left_released()
            || ui.input.wheel.y != 0.
            || !ui.input.keys.is_empty()
            || !ui.input.text.is_empty()
            || ui.popup.is_some();
        if self.revision != Some((sys.fs_revision(), mode)) {
            if busy {
                ui.anims.mark_active();
                return;
            }
            self.refresh(sys, icons, mode);
        }
        if self.previews.awaiting(ui) {
            return;
        }
        if let Some(photo) = self.photos.iter().find(|p| self.previews.needs(p.index)) {
            ui.anims.mark_active();
            if !busy {
                self.previews.prepare(sys, photo.index, &photo.path);
            }
        }
    }

    pub(super) fn create_folder(
        &mut self,
        sys: &mut dyn SystemPort,
        base: &str,
    ) -> Result<String, String> {
        sys.mkdir(FOLDER)?;
        let files = sys.list_dir(FOLDER)?;
        let mut name = String::from(base);
        let mut number = 2;
        while files.iter().any(|e| e.name == name) {
            name = format!("{base} {number}");
            number += 1;
        }
        let path = join_path(FOLDER, &name);
        sys.mkdir(&path)?;
        self.revision = None;
        Ok(path)
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::FrameInput;
    use crate::system::DemoSystem;

    #[test]
    fn created_folders_follow_the_real_directory_after_reload_and_hide() {
        let mut sys = DemoSystem::boxed();
        let mut dir = Directory::default();
        let mut icons = Vec::new();
        let sys = sys.as_mut();
        let one = dir.create_folder(sys, "Новая папка").unwrap();
        let two = dir.create_folder(sys, "Новая папка").unwrap();
        assert_eq!(one, "/home/user/Рабочий стол/Новая папка");
        assert_eq!(two, "/home/user/Рабочий стол/Новая папка 2");
        dir.refresh(sys, &mut icons, DesktopFiles::Folder);
        assert_eq!(icons.len(), 2);
        icons[1].selected = true;
        sys.remove(&one).unwrap();
        dir.refresh(sys, &mut icons, DesktopFiles::Folder);
        assert_eq!(icons.len(), 1);
        assert!(icons[0].selected && icons[0].path == two);
        dir.refresh(sys, &mut icons, DesktopFiles::Hidden);
        assert!(icons.is_empty());
        dir.refresh(sys, &mut icons, DesktopFiles::All);
        assert!(icons.iter().any(|i| i.path == two));
        sys.remove("/home/user/hello.sh").unwrap();
        dir.refresh(sys, &mut icons, DesktopFiles::All);
        assert!(!icons.iter().any(|i| i.name == "hello.sh"));
    }

    #[test]
    fn overwrite_refreshes_the_thumbnail_even_when_the_name_did_not_change() {
        let mut desktop = crate::Desktop::new(DemoSystem::boxed());
        let path = "/home/user/a.png";
        desktop
            .sys
            .write_file(
                path,
                include_bytes!("../../../../assets/wallpapers/previews/alpine.png"),
            )
            .unwrap();
        let mut input = FrameInput {
            width: 1280,
            height: 800,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        desktop.frame(&input);
        let index = desktop.icons.iter().position(|i| i.path == path).unwrap();
        assert!(desktop.desktop_files.previews.get(index).is_some());
        desktop.sys.write_file(path, b"not a PNG").unwrap();
        input.time += 0.1;
        desktop.frame(&input);
        assert!(desktop.desktop_files.previews.get(index).is_none());
        assert!(!desktop.desktop_files.previews.needs(index));
    }
}
