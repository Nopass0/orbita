//! Explicit, origin-bound reading styles. A package is data, never code.
//! A document cannot enumerate, install, enable or remove profiles.
mod package;
#[cfg(test)]
mod tests;
mod view;

use super::{DOWNLOADS, Media, Tab, worker::Work};
use crate::system::SystemPort;
use alloc::{boxed::Box, format, string::String, sync::Arc, vec::Vec};
use orbita_web::Address;
use package::{Addon, Error, ZIP_LIMIT};

const STORE: &str = "/home/user/.orbita-reader-styles";
const LIMIT: usize = 128 * 1024;
const COUNT: usize = 8;
const MATCHED: usize = 32 * 1024;

type Tuple = (String, String, String, String, bool);

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Profile {
    list: Arc<Vec<Addon>>,
    unavailable: bool,
}

enum Change {
    Install(Addon),
    Set(usize, bool),
    Remove(usize),
}

fn safe_candidate(name: &str) -> bool {
    name.len() <= 128
        && name.to_ascii_lowercase().ends_with(".zip")
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | '+' | '(' | ')'))
}

fn candidates(sys: &mut dyn SystemPort) -> Result<Vec<String>, Error> {
    let mut files: Vec<_> = sys
        .list_dir(DOWNLOADS)
        .map_err(|_| Error::Storage)?
        .into_iter()
        .filter(|f| {
            !f.is_dir && f.size > 0 && f.size <= ZIP_LIMIT as u64 && safe_candidate(&f.name)
        })
        .map(|f| f.name)
        .take(64)
        .collect();
    files.sort_unstable();
    files.dedup();
    Ok(files)
}

fn inspect(sys: &mut dyn SystemPort, name: &str) -> Result<Work<Result<Addon, Error>>, Error> {
    if !safe_candidate(name) {
        return Err(Error::Package);
    }
    let bytes = sys
        .read_optional(&format!("{DOWNLOADS}/{name}"), ZIP_LIMIT)
        .map_err(|_| Error::Storage)?
        .ok_or(Error::Storage)?;
    Ok(Work::new(move |_| Addon::read(&bytes)))
}

impl Profile {
    pub(super) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.list, &other.list)
    }
    fn duplicate(list: &[Addon], candidate: &Addon) -> bool {
        list.iter()
            .any(|e| e.origin == candidate.origin && e.name.eq_ignore_ascii_case(&candidate.name))
    }

    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > LIMIT {
            return Err(Error::Full);
        }
        let (version, raw): (u8, Vec<Tuple>) =
            serde_json::from_slice(bytes).map_err(|_| Error::Storage)?;
        if version != 1 || raw.len() > COUNT {
            return Err(Error::Storage);
        }
        let mut list = Vec::with_capacity(raw.len());
        for (name, version, origin, css, enabled) in raw {
            let item = Addon {
                name,
                version,
                origin,
                css,
                enabled,
            };
            if !item.valid() || Self::duplicate(&list, &item) {
                return Err(Error::Storage);
            }
            list.push(item);
        }
        Self::check(&list)?;
        Ok(Self {
            list: Arc::new(list),
            unavailable: false,
        })
    }

    fn check(list: &[Addon]) -> Result<(), Error> {
        if list.len() > COUNT
            || list.iter().any(|a| {
                list.iter()
                    .filter(|b| a.origin == b.origin)
                    .map(|b| b.css.len())
                    .sum::<usize>()
                    > MATCHED
            })
        {
            return Err(Error::Full);
        }
        Ok(())
    }

    pub(super) fn read(sys: &mut dyn SystemPort) -> Self {
        let result = match sys.read_optional(STORE, LIMIT) {
            Ok(Some(bytes)) => Self::decode(&bytes),
            Ok(None) => Ok(Self::default()),
            Err(_) => Err(Error::Storage),
        };
        result.unwrap_or_else(|_| Self {
            unavailable: true,
            ..Default::default()
        })
    }

    fn update(&self, sys: &mut dyn SystemPort, change: Change) -> Result<Self, Error> {
        if self.unavailable {
            return Err(Error::Storage);
        }
        let mut list = self.list.as_ref().clone();
        match change {
            Change::Install(item) => {
                if !item.valid() {
                    return Err(Error::Manifest);
                }
                if Self::duplicate(&list, &item) {
                    return Err(Error::Duplicate);
                }
                list.push(item);
            }
            Change::Set(i, enabled) => list.get_mut(i).ok_or(Error::Changed)?.enabled = enabled,
            Change::Remove(i) => {
                if i >= list.len() {
                    return Err(Error::Changed);
                }
                list.remove(i);
            }
        }
        Self::check(&list)?;
        let rows: Vec<_> = list
            .iter()
            .map(|i| (&i.name, &i.version, &i.origin, &i.css, i.enabled))
            .collect();
        let bytes = serde_json::to_vec(&(1u8, rows)).map_err(|_| Error::Storage)?;
        if bytes.len() > LIMIT {
            return Err(Error::Full);
        }
        if &Self::read(sys) != self {
            return Err(Error::Changed);
        }
        sys.write_file(STORE, &bytes).map_err(|_| Error::Storage)?;
        Ok(Self {
            list: Arc::new(list),
            unavailable: false,
        })
    }

    pub(super) fn style(&self, url: &str) -> Option<Arc<str>> {
        if self.list.is_empty() {
            return None;
        }
        let page = Address::parse(url)?;
        if !page.secure() {
            return None;
        }
        let mut raw = String::new();
        for item in self.list.iter().filter(|a| a.applies(&page)) {
            raw.push_str(&item.css);
            raw.push('\n');
        }
        if raw.is_empty() {
            None
        } else {
            Some(raw.into())
        }
    }
}

#[derive(Default)]
pub(super) struct Manager {
    picking: Option<Vec<String>>,
    work: Option<Work<Result<Addon, Error>>>,
    review: Option<Addon>,
    removing: Option<usize>,
}

impl Tab {
    pub(super) fn set_extensions(&mut self, profile: &Profile) {
        if self.private || Arc::ptr_eq(&self.extensions.list, &profile.list) {
            return;
        }
        if self.extensions != *profile {
            self.manager = None;
            if self.source.as_ref().is_some_and(|s| s.kind == Media::Html) {
                let next = profile.style(self.url());
                if next != self.document.user_style {
                    self.document.user_style = next;
                    self.document.restyle(self.prefs.css);
                    self.layout = Default::default();
                }
            }
        }
        self.extensions = profile.clone();
    }
    fn edit_extensions(&mut self, sys: &mut dyn SystemPort, change: Change) -> Result<(), Error> {
        if self.private {
            return Err(Error::Permission);
        }
        let updated = self.extensions.update(sys, change)?;
        self.set_extensions(&updated);
        Ok(())
    }
    fn manager_mut(&mut self) -> &mut Manager {
        self.manager
            .get_or_insert_with(|| Box::new(Manager::default()))
    }
}
