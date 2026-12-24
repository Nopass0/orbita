//! A stable snapshot of a folder. Filenames are data, never shell commands.
use super::collections::Collections;
use crate::{
    apps::{explorer::image_path, video},
    gfx::bitmap::photos::Task,
    shell::Wallpaper,
    system::{SystemPort, join_path, parent_path},
};
use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

const VIDEOS: &str = "/home/user/Видео";
pub(super) const PICTURES: &str = "/home/user/Изображения";
const PLACES: [&str; 6] = [
    PICTURES,
    VIDEOS,
    "/home/user/Музыка",
    "/home/user/Рабочий стол",
    "/home/user/Загрузки",
    "/home/user",
];
const MAX_FILES: usize = 1024;
const STARS: &str = "/home/user/.orbita-photo-stars";
const STAR_SIZE: usize = 16 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    All,
    Photos,
    Videos,
    Audio,
    Stars,
    Album(String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Sort {
    #[default]
    Folder,
    Name,
    VideosFirst,
}

fn video_file(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| video::extension(ext))
}

pub(super) struct Entry {
    pub path: String,
    pub stock: Option<Wallpaper>,
}

impl Entry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }

    pub fn audio(&self) -> bool {
        self.stock.is_none()
            && self
                .path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| video::audio_extension(ext))
    }

    /// The native transport opens all moving pictures and recordings.
    pub fn movie(&self) -> bool {
        self.stock.is_none() && video_file(&self.path)
    }

    pub fn task(&self, small: bool) -> Task {
        if self.movie() {
            Task::Poster(self.path.clone())
        } else if let Some(preset) = self.stock {
            Task::Included {
                bytes: preset.source().unwrap_or_default(),
                small,
            }
        } else if !small
            && self.path.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("gif") || ext.eq_ignore_ascii_case("webp")
            })
        {
            Task::Motion(self.path.clone())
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
    // The viewer and slideshow always traverse pictures, even when the
    // visible grid also contains movies.
    pub visible: Vec<usize>,
    pub grid: Vec<usize>,
    pub counts: [usize; 3],
    pub audio_count: usize,
    pub catalog: Collections,
    pub scope: Scope,
    pub sort: Sort,
    pub query: String,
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
        if !e.is_dir
            && !e.name.starts_with('.')
            && !e.name.contains('/')
            && (image_path(&e.name) || video_file(&e.name))
        {
            items.push(Entry {
                path: join_path(dir, &e.name),
                stock: None,
            });
        }
    }
    items[base..].sort_by_cached_key(|a| a.name().to_lowercase());
}

fn read_stars(sys: &mut dyn SystemPort) -> Option<BTreeSet<String>> {
    let Some(data) = sys.read_optional(STARS, STAR_SIZE).ok()? else {
        return Some(BTreeSet::new());
    };
    let text = core::str::from_utf8(&data)
        .ok()?
        .strip_prefix("photos-v1\n")?;
    let mut favorites = BTreeSet::new();
    for path in text.lines() {
        if path.is_empty()
            || path.len() > 512
            || path.contains(char::is_control)
            || !favorites.insert(String::from(path))
            || favorites.len() > MAX_FILES
        {
            return None;
        }
    }
    Some(favorites)
}

impl Album {
    pub fn new(sys: &mut dyn SystemPort, arg: Option<&str>) -> (Self, bool) {
        let catalog = Collections::load(sys);
        let favorites = read_stars(sys).unwrap_or_default();
        let mut entries = Vec::new();
        let path = arg.filter(|v| !v.is_empty()).map(|v| {
            if v.starts_with('/') || v.starts_with("orbita:photos/") {
                String::from(v)
            } else {
                join_path(&sys.cwd(), v)
            }
        });
        let file = path.as_deref().filter(|v| image_path(v) || video_file(v));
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
            // A user-created collection may reference a nested folder.
            // Include its regular files in the root library without a
            // recursive directory walk or loading their contents.
            for path in favorites.iter().chain(catalog.entries.values().flatten()) {
                if entries.len() >= MAX_FILES {
                    break;
                }
                if path.starts_with("/home/user/")
                    && super::collections::path_ok(path)
                    && !entries.iter().any(|item| item.path == *path)
                    && sys.file_stamp(path).is_some()
                {
                    entries.push(Entry {
                        path: path.clone(),
                        stock: None,
                    });
                }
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
        let scope = match path.as_deref() {
            Some("orbita:photos/videos") => Scope::Videos,
            Some("orbita:photos/audio") => Scope::Audio,
            Some("orbita:photos/starred") => Scope::Stars,
            Some("orbita:photos/pictures") => Scope::Photos,
            _ => Scope::All,
        };
        let mut album = Self {
            entries,
            visible: Vec::new(),
            grid: Vec::new(),
            counts: [0; 3],
            audio_count: 0,
            index,
            folder,
            filtered: false,
            favorites,
            query: String::new(),
            scope,
            sort: Sort::Folder,
            catalog,
        };
        album.rebuild();
        (album, file.is_none_or(video_file))
    }

    pub fn rebuild(&mut self) {
        self.filtered = self.scope == Scope::Stars;
        let album = if let Scope::Album(name) = &self.scope {
            self.catalog.entries.get(name)
        } else {
            None
        };
        self.grid.clear();
        self.counts = [0; 3];
        self.audio_count = 0;
        let query = self.query.trim().to_lowercase();
        for (id, e) in self.entries.iter().enumerate() {
            if e.audio() {
                self.audio_count += 1;
            } else {
                self.counts[usize::from(e.movie())] += 1;
            }
            self.counts[2] += usize::from(self.starred(id));
            let matched = match self.scope {
                Scope::All => true,
                Scope::Photos => !e.movie(),
                Scope::Videos => e.movie() && !e.audio(),
                Scope::Audio => e.audio(),
                Scope::Stars => self.starred(id),
                Scope::Album(_) => album.is_some_and(|set| set.contains(&e.path)),
            };
            if matched && (query.is_empty() || e.name().to_lowercase().contains(&query)) {
                self.grid.push(id);
            }
        }
        match self.sort {
            Sort::Folder => {}
            Sort::Name => self
                .grid
                .sort_by_cached_key(|&i| self.entries[i].name().to_lowercase()),
            Sort::VideosFirst => self.grid.sort_by_key(|&i| {
                let e = &self.entries[i];
                !e.movie() || e.audio()
            }),
        }
        self.visible.clear();
        self.visible.extend(
            self.grid
                .iter()
                .copied()
                .filter(|i| !self.entries[*i].movie()),
        );
        if !self.grid.contains(&self.index) {
            self.index = self.grid.first().copied().unwrap_or(0);
        }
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
        self.rebuild();
        Some(index)
    }

    pub fn position(&self) -> Option<usize> {
        self.visible.iter().position(|&i| i == self.index)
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
        self.scope = if on { Scope::Stars } else { Scope::All };
        self.rebuild();
    }

    pub fn toggle(&mut self, sys: &mut dyn SystemPort) -> Option<()> {
        let path = &self.selected()?.path;
        if path.len() > 512 || path.contains(char::is_control) {
            return None;
        }
        // Keep stars added in a different window since this view opened.
        let mut next = read_stars(sys)?;
        if !next.remove(path) {
            next.insert(path.clone());
        }
        self.store_stars(sys, next)
    }

    /// Add the whole selection in one write. A duplicate keeps its star.
    pub(super) fn star_many(&mut self, sys: &mut dyn SystemPort, paths: &[String]) -> Option<()> {
        if paths.is_empty()
            || paths
                .iter()
                .any(|p| p.is_empty() || p.len() > 512 || p.contains(char::is_control))
        {
            return None;
        }
        let mut next = read_stars(sys)?;
        next.extend(paths.iter().cloned());
        self.store_stars(sys, next)
    }

    fn store_stars(&mut self, sys: &mut dyn SystemPort, next: BTreeSet<String>) -> Option<()> {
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
        self.rebuild();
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
    let original = entry.name().rsplit_once('.').map_or("Photo", |p| p.0);
    save_unique(sys, dir, original, "png", bytes)
}

pub(in crate::apps) fn save_exposure(
    sys: &mut dyn SystemPort,
    adjusted: bool,
    bytes: &[u8],
) -> Option<String> {
    let ext = if adjusted { "png" } else { "jpg" };
    save_unique(sys, PICTURES.into(), "IMG", ext, bytes)
}

pub(in crate::apps) fn save_clip(sys: &mut dyn SystemPort, bytes: &[u8]) -> Option<String> {
    save_unique(sys, VIDEOS.into(), "VID", "avi", bytes)
}

fn save_unique(
    sys: &mut dyn SystemPort,
    dir: String,
    original: &str,
    ext: &str,
    bytes: &[u8],
) -> Option<String> {
    let list = sys
        .list_dir(&dir)
        .or_else(|error| {
            if dir != PICTURES && dir != VIDEOS {
                return Err(error);
            }
            sys.mkdir(&dir)?;
            sys.list_dir(&dir)
        })
        .ok()?;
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
        if !extension.eq_ignore_ascii_case(ext) {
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
        let candidate = format!("{name}-{index}.{ext}");
        let path = join_path(&dir, &candidate);
        if sys.read_optional(&path, 0).ok()?.is_some() {
            continue;
        }
        sys.write_file(&path, bytes).ok()?;
        return Some(path);
    }
    None
}
