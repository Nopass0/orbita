//! Immutable names for `Set<File>`. An Activity may retain a set between
//! events, but all handles, including listing slots, expire at event end.
//! A key is usable only for comparisons. It cannot be opened as a File.
use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Root {
    Source,
    Data,
    Files,
    Cache,
}

#[derive(Clone)]
pub(in crate::activity) struct FileKey {
    root: Root,
    name: Arc<str>,
}

impl Handles {
    // The owning package is fixed by the Activity. Each valid path has a
    // unique pair of root and relative name, independent of object identity.
    fn member_name(&self, v: Value) -> Result<(Root, &str)> {
        if self.is_source(v) {
            return Ok((Root::Source, ""));
        }
        if self.is_data(v) {
            return Ok((Root::Data, ""));
        }
        let path = self.file(v)?;
        let root = if path.cache { Root::Cache } else { Root::Files };
        Ok((root, &path.name))
    }

    // Allocate only on successful first insertion. Snapshots share the
    // immutable text and never keep a reference into the handle table.
    pub(in crate::activity) fn retain_name(&self, v: Value) -> Result<FileKey> {
        let (root, name) = self.member_name(v)?;
        Ok(FileKey {
            root,
            name: Arc::from(name),
        })
    }
}

impl Budget {
    pub(in crate::activity) fn file_member(
        &mut self,
        files: &[FileKey],
        v: Value,
    ) -> Result<Option<usize>> {
        let (root, name) = self.files.member_name(v)?;
        // The caller charges for scanning the set. Bound this additional
        // work by the private path limit and the number of equal-length keys.
        let mut bytes = name.len() + 1;
        let found = files.iter().position(|key| {
            if key.root != root || key.name.len() != name.len() {
                return false;
            }
            bytes += name.len();
            key.name.as_ref() == name
        });
        self.charge(bytes)?;
        Ok(found)
    }
}
