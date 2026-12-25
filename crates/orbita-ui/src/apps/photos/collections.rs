//! User-created collections refer to paths. A change writes only the
//! catalogue, never the image, movie, folder or any existing sidecar.
use crate::system::SystemPort;
use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};

pub(super) const STORE: &str = "/home/user/.orbita-media-albums";
const MAGIC: &str = "media-albums-v1\n";
const MAX_BYTES: usize = 32 * 1024;
const MAX_ALBUMS: usize = 32;

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Collections {
    pub entries: BTreeMap<String, BTreeSet<String>>,
    protected: Option<Issue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Name,
    Path,
    Duplicate,
    Capacity,
    Invalid,
    Changed,
    Storage,
}

impl Issue {
    pub(super) fn message(self, l: orbita_abi::appearance::Language) -> &'static str {
        match self {
            Self::Name => l.text(
                "Введите название до 40 символов",
                "Enter a name up to 40 characters",
            ),
            Self::Duplicate => l.text("Имя уже занято", "This name is already used"),
            Self::Path => l.text(
                "Выберите файл в домашней папке",
                "Choose a file in your home folder",
            ),
            Self::Capacity => l.text("Нет места для новых записей", "The album list is full"),
            Self::Invalid => l.text(
                "Проверьте файл .orbita-media-albums",
                "Check .orbita-media-albums",
            ),
            Self::Changed => l.text(
                "Список изменился. Обновите медиатеку",
                "Albums changed. Refresh the library",
            ),
            Self::Storage => l.text("Не удалось записать альбом", "Unable to save album"),
        }
    }
}

fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name.chars().count() <= 40
        && name.trim() == name
        && !name.contains(char::is_control)
        && !name.contains('/')
}
pub(super) fn path_ok(path: &str) -> bool {
    if path.len() > 512 || path.contains(char::is_control) {
        return false;
    }
    let tail = path
        .strip_prefix("/home/user/")
        .or_else(|| path.strip_prefix("orbita:photos/"));
    tail.is_some_and(|name| {
        name.split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.'))
    }) && (crate::apps::explorer::image_path(path)
        || path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| crate::apps::video::extension(ext)))
}

impl Collections {
    pub(super) fn load(sys: &mut dyn SystemPort) -> Self {
        match sys.read_optional(STORE, MAX_BYTES) {
            Ok(None) => Self::default(),
            Ok(Some(data)) => {
                if let Some(c) = Self::parse(&data) {
                    c
                } else {
                    Self::damaged(Issue::Invalid)
                }
            }
            Err(_) => Self::damaged(Issue::Storage),
        }
    }

    fn damaged(issue: Issue) -> Self {
        Self {
            protected: Some(issue),
            ..Default::default()
        }
    }

    fn parse(data: &[u8]) -> Option<Self> {
        if data.len() > MAX_BYTES || !data.ends_with(b"\n") {
            return None;
        }
        let mut catalog = Self::default();
        let mut current = None;
        for row in core::str::from_utf8(data)
            .ok()?
            .strip_prefix(MAGIC)?
            .lines()
        {
            if let Some(name) = row.strip_prefix('+') {
                if !name_ok(name) || catalog.occupied(name) || catalog.entries.len() >= MAX_ALBUMS {
                    return None;
                }
                catalog.entries.insert(name.into(), BTreeSet::new());
                current = Some(name);
            } else {
                if !path_ok(row) || !catalog.entries.get_mut(current?)?.insert(row.into()) {
                    return None;
                }
            }
        }
        Some(catalog)
    }

    fn encode(&self) -> Result<Vec<u8>, Issue> {
        if let Some(issue) = self.protected {
            return Err(issue);
        }
        let mut out = String::from(MAGIC);
        for (name, items) in &self.entries {
            out.push('+');
            out.push_str(name);
            out.push('\n');
            for p in items {
                out.push_str(p);
                out.push('\n');
            }
            if out.len() > MAX_BYTES {
                return Err(Issue::Capacity);
            }
        }
        Ok(out.into_bytes())
    }

    fn occupied(&self, name: &str) -> bool {
        let folded = name.to_lowercase();
        self.entries.keys().any(|n| n.to_lowercase() == folded)
    }

    fn update(
        &mut self,
        sys: &mut dyn SystemPort,
        change: impl FnOnce(&mut Self) -> Result<(), Issue>,
    ) -> Result<(), Issue> {
        if let Some(issue) = self.protected {
            return Err(issue);
        }
        let mut next = self.clone();
        change(&mut next)?;
        let bytes = next.encode()?;
        // Catalogues can be opened in the editor. Never silently replace
        // a concurrent edit or the contents of a damaged store.
        let current = Self::load(sys);
        if let Some(issue) = current.protected {
            return Err(issue);
        }
        if current != *self {
            return Err(Issue::Changed);
        }
        sys.write_file(STORE, &bytes).map_err(|_| Issue::Storage)?;
        *self = next;
        Ok(())
    }

    pub(super) fn create(
        &mut self,
        sys: &mut dyn SystemPort,
        name: &str,
        first: Option<&str>,
    ) -> Result<(), Issue> {
        self.insert(
            sys,
            name,
            first.into_iter().map(String::from).collect(),
            true,
        )
    }

    /// Validate and commit as a single catalogue update. Adding the same
    /// path twice never removes a previous membership.
    pub(super) fn insert(
        &mut self,
        sys: &mut dyn SystemPort,
        name: &str,
        paths: Vec<String>,
        create: bool,
    ) -> Result<(), Issue> {
        let name = name.trim();
        if !name_ok(name) {
            return Err(Issue::Name);
        }
        if paths.iter().any(|p| !path_ok(p)) {
            return Err(Issue::Path);
        }
        if create {
            if self.occupied(name) {
                return Err(Issue::Duplicate);
            }
            if self.entries.len() >= MAX_ALBUMS {
                return Err(Issue::Capacity);
            }
        }
        self.update(sys, |n| {
            if create {
                n.entries.insert(name.into(), paths.into_iter().collect());
            } else {
                n.entries.get_mut(name).ok_or(Issue::Name)?.extend(paths);
            }
            Ok(())
        })
    }

    pub(super) fn toggle(
        &mut self,
        sys: &mut dyn SystemPort,
        album: &str,
        path: &str,
    ) -> Result<(), Issue> {
        if !path_ok(path) {
            return Err(Issue::Path);
        }
        self.update(sys, |n| {
            let items = n.entries.get_mut(album).ok_or(Issue::Name)?;
            if !items.remove(path) {
                items.insert(path.into());
            }
            Ok(())
        })
    }

    pub(super) fn remove(&mut self, sys: &mut dyn SystemPort, name: &str) -> Result<(), Issue> {
        self.update(sys, |n| {
            n.entries.remove(name).map(|_| ()).ok_or(Issue::Name)
        })
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    #[test]
    fn membership_is_persistent_and_removal_keeps_the_file() {
        let mut sys = crate::system::DemoSystem::boxed();
        let mut c = Collections::load(sys.as_mut());
        let clip = "/home/user/Кот; шёл.mp4";
        sys.write_file(clip, b"movie").unwrap();
        c.create(sys.as_mut(), "  Семья ", Some(clip)).unwrap();
        c.toggle(sys.as_mut(), "Семья", "orbita:photos/alpine.png")
            .unwrap();
        assert_eq!(c.entries["Семья"].len(), 2);
        assert_eq!(c.create(sys.as_mut(), "семЬЯ", None), Err(Issue::Duplicate));
        assert_eq!(c, Collections::load(sys.as_mut()));
        c.toggle(sys.as_mut(), "Семья", clip).unwrap();
        assert_eq!(c.entries["Семья"].len(), 1);
        c.remove(sys.as_mut(), "Семья").unwrap();
        assert_eq!(c, Collections::load(sys.as_mut()));
        assert_eq!(sys.read_file(clip).unwrap(), b"movie");
    }
    #[test]
    fn rejected_updates_do_not_replace_an_existing_catalogue() {
        let mut sys = crate::system::DemoSystem::boxed();
        sys.write_file(STORE, b"unknown-format\n").unwrap();
        let mut c = Collections::load(sys.as_mut());
        assert_eq!(c.create(sys.as_mut(), "Trip", None), Err(Issue::Invalid));
        assert_eq!(sys.read_file(STORE).unwrap(), b"unknown-format\n");
        for bad in [
            "/home/user/.hidden.mp4",
            "/home/user/../trap.jpg",
            "/etc/screen.png",
            "x.gif",
            "/home/user/file.exe",
        ] {
            assert_eq!(
                Collections::default().create(sys.as_mut(), "Trip", Some(bad)),
                Err(Issue::Path)
            );
        }
        let mut untouched = Collections::default();
        assert_eq!(
            untouched.create(&mut crate::system::NullSystem, "Trip", None),
            Err(Issue::Storage)
        );
        assert!(untouched.entries.is_empty());
    }
}
