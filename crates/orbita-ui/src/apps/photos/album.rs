//! A stable snapshot of a folder. Filenames are data, never shell commands.
use crate::{
    apps::explorer::image_path,
    gfx::bitmap::photos::Task,
    shell::Wallpaper,
    system::{SystemPort, join_path, parent_path},
};
use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

pub(super) const PICTURES: &str = "/home/user/Изображения";
const PLACES: [&str; 4] = [
    PICTURES,
    "/home/user/Рабочий стол",
    "/home/user/Загрузки",
    "/home/user",
];
const MAX_FILES: usize = 1024;
const STARS: &str = "/home/user/.orbita-photo-stars";
const STAR_SIZE: usize = 16 * 1024;

pub(super) struct Entry {
    pub path: String,
    pub stock: Option<Wallpaper>,
}

impl Entry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }

    pub fn task(&self, small: bool) -> Task {
        if let Some(preset) = self.stock {
            let bytes = if small {
                preset.preview_png()
            } else {
                preset.source()
            };
            Task::Included {
                bytes: bytes.unwrap_or_default(),
                small,
            }
        } else {
            Task::Open {
                path: self.path.clone(),
                small,
            }
        }
    }
}

pub(super) struct Album {
    pub entries: Vec<Entry>,
    pub visible: Vec<usize>,
    pub index: usize,
    pub filtered: bool,
    pub folder: Option<String>,
    favorites: BTreeSet<String>,
}

fn read_folder(sys: &mut dyn SystemPort, dir: &str, items: &mut Vec<Entry>) {
    let Ok(list) = sys.list_dir(dir) else { return };
    let base = items.len();
    for e in list {
        if items.len() >= MAX_FILES {
            break;
        }
        if !e.is_dir && !e.name.starts_with('.') && !e.name.contains('/') && image_path(&e.name) {
            items.push(Entry {
                path: join_path(dir, &e.name),
                stock: None,
            });
        }
    }
    items[base..].sort_by_cached_key(|a| a.name().to_lowercase());
}

fn read_stars(sys: &mut dyn SystemPort) -> BTreeSet<String> {
    let data = sys.read_limited(STARS, STAR_SIZE).unwrap_or_default();
    let text = core::str::from_utf8(&data).unwrap_or_default();
    text.strip_prefix("photos-v1\n")
        .unwrap_or_default()
        .lines()
        .filter(|s| s.len() <= 512 && !s.contains(char::is_control))
        .take(MAX_FILES)
        .map(String::from)
        .collect()
}

impl Album {
    pub fn new(sys: &mut dyn SystemPort, arg: Option<&str>) -> (Self, bool) {
        let mut entries = Vec::new();
        let path = arg.filter(|v| !v.is_empty()).map(|v| {
            if v.starts_with('/') || v.starts_with("orbita:photos/") {
                String::from(v)
            } else {
                join_path(&sys.cwd(), v)
            }
        });
        let file = path.as_deref().filter(|v| image_path(v));
        let folder = path
            .as_deref()
            .filter(|v| !v.starts_with("orbita:photos/"))
            .map(|v| {
                if file.is_some() {
                    parent_path(v)
                } else {
                    String::from(v)
                }
            });
        if let Some(dir) = folder.as_deref() {
            read_folder(sys, dir, &mut entries);
        } else {
            for dir in PLACES {
                read_folder(sys, dir, &mut entries);
            }
            for preset in Wallpaper::ALL {
                if let Some(data) = preset.source() {
                    let extension = if data.starts_with(&[255, 216]) {
                        "jpg"
                    } else {
                        "png"
                    };
                    entries.push(Entry {
                        path: format!("orbita:photos/{}.{}", preset.key(), extension),
                        stock: Some(preset),
                    });
                }
            }
        }
        let index = if let Some(selected) = file {
            entries
                .iter()
                .position(|e| e.path == selected)
                .unwrap_or_else(|| {
                    entries.push(Entry {
                        path: String::from(selected),
                        stock: None,
                    });
                    entries.len() - 1
                })
        } else {
            0
        };
        let visible = (0..entries.len()).collect();
        (
            Self {
                entries,
                visible,
                index,
                folder,
                filtered: false,
                favorites: read_stars(sys),
            },
            file.is_none(),
        )
    }

    pub fn add_copy(&mut self, path: &str) -> Option<usize> {
        if self.entries.len() >= MAX_FILES
            || self
                .folder
                .as_ref()
                .is_some_and(|dir| parent_path(path) != *dir)
        {
            return None;
        }
        let index = self.entries.len();
        if self.entries.iter().any(|e| e.path == path) {
            return None;
        }
        self.entries.push(Entry {
            path: path.into(),
            stock: None,
        });
        if !self.filtered {
            self.visible.push(index);
        }
        Some(index)
    }

    pub fn position(&self) -> Option<usize> {
        self.visible.binary_search(&self.index).ok()
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.entries.get(self.index)
    }

    pub fn step(&self, diff: isize) -> Option<usize> {
        let pos = self.position()?;
        let next = (pos as isize + diff).rem_euclid(self.visible.len() as isize);
        self.visible.get(next as usize).copied()
    }

    pub fn starred(&self, k: usize) -> bool {
        self.entries
            .get(k)
            .is_some_and(|e| self.favorites.contains(&e.path))
    }

    pub fn filter(&mut self, on: bool) {
        self.filtered = on;
        self.visible.clear();
        for i in 0..self.entries.len() {
            if !on || self.starred(i) {
                self.visible.push(i);
            }
        }
        if self.position().is_none() {
            self.index = self.visible.first().copied().unwrap_or(0);
        }
    }

    pub fn toggle(&mut self, sys: &mut dyn SystemPort) -> Option<()> {
        let path = &self.selected()?.path;
        if path.len() > 512 || path.contains(char::is_control) {
            return None;
        }
        let mut next = self.favorites.clone();
        if !next.remove(path) {
            next.insert(path.clone());
        }
        let mut text = String::from("photos-v1\n");
        for p in &next {
            text.push_str(p);
            text.push('\n');
        }
        if text.len() > STAR_SIZE || next.len() > MAX_FILES {
            return None;
        }
        sys.write_file(STARS, text.as_bytes()).ok()?;
        self.favorites = next;
        self.filter(self.filtered);
        Some(())
    }
}

/// Export exclusively to a fresh regular file. A failed lookup is never
/// interpreted as permission to replace an existing image.
pub(super) fn save_copy(sys: &mut dyn SystemPort, entry: &Entry, bytes: &[u8]) -> Option<String> {
    let dir = if entry.stock.is_some() || !entry.path.starts_with("/home/user/") {
        String::from(PICTURES)
    } else {
        parent_path(&entry.path)
    };
    let list = sys
        .list_dir(&dir)
        .or_else(|error| {
            if dir != PICTURES {
                return Err(error);
            }
            sys.mkdir(PICTURES)?;
            sys.list_dir(PICTURES)
        })
        .ok()?;
    let original = entry.name().rsplit_once('.').map_or("Photo", |p| p.0);
    let mut name = String::new();
    for c in original.chars() {
        if c.is_control() || c == '/' || name.len() + c.len_utf8() > 34 {
            break;
        }
        name.push(c);
    }
    if name.is_empty() || name.starts_with('.') {
        name = String::from("Photo");
    }
    let mut taken = [false; 1000];
    for item in list {
        let Some((stem, extension)) = item.name.rsplit_once('.') else {
            continue;
        };
        if !extension.eq_ignore_ascii_case("png") {
            continue;
        }
        let Some((prefix, suffix)) = stem.rsplit_once('-') else {
            continue;
        };
        if prefix.eq_ignore_ascii_case(&name)
            && let Ok(index) = suffix.parse::<usize>()
            && let Some(slot) = taken.get_mut(index)
        {
            *slot = true;
        }
    }
    for (index, used) in taken.into_iter().enumerate().skip(1) {
        if used {
            continue;
        }
        let candidate = format!("{name}-{index}.png");
        let path = join_path(&dir, &candidate);
        if sys.read_optional(&path, 0).ok()?.is_some() {
            continue;
        }
        sys.write_file(&path, bytes).ok()?;
        return Some(path);
    }
    None
}
