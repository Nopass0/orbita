//! App-local directory metadata. Names never become paths in the guest VFS.
use super::*;
use alloc::collections::BTreeMap;

pub(crate) const MAX_FILE: usize = 16 * 1024;
pub(crate) const MAX_TREE: usize = 64 * 1024;
pub(crate) const MAX_NODES: usize = 32;
pub(crate) type Tree = BTreeMap<String, Node>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    Directory,
    File(Arc<Vec<u8>>),
}

pub(crate) fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 192
        && name.split('/').count() <= 6
        && name.split('/').all(preferences::key)
}

pub(super) fn parent(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(p, _)| p)
}

pub(super) fn descendant(parent: &str, name: &str) -> bool {
    name.strip_prefix(parent)
        .is_some_and(|tail| tail.starts_with('/'))
}

pub(super) fn directory(t: &Tree, path: &str) -> bool {
    path.is_empty() || t.get(path) == Some(&Node::Directory)
}

/// Check all parent links and compute the exact serialized section size.
pub(crate) fn size(t: &Tree) -> Result<usize> {
    if t.len() > MAX_NODES {
        return Err(Error::Limit);
    }
    let mut total = 1;
    for (path, entry) in t {
        if !valid(path) || !directory(t, parent(path)) {
            return Err(Error::Storage);
        }
        total += 2 + path.len();
        if let Node::File(data) = entry {
            if data.len() > MAX_FILE {
                return Err(Error::Limit);
            }
            total += 2 + data.len();
        }
    }
    if total > MAX_TREE {
        return Err(Error::Limit);
    }
    Ok(total)
}

pub(super) fn mkdir(t: &mut Tree, path: &str, recursive: bool) -> bool {
    if path.is_empty() || t.contains_key(path) {
        return false;
    }
    let mut work = t.clone();
    for end in path
        .match_indices('/')
        .map(|(end, _)| end)
        .chain([path.len()])
    {
        let p = &path[..end];
        match work.get(p) {
            Some(Node::Directory) => continue,
            Some(Node::File(_)) => return false,
            None if !recursive && end != path.len() => return false,
            None => work.insert(String::from(p), Node::Directory),
        };
    }
    if size(&work).is_err() {
        return false;
    }
    *t = work;
    true
}

pub(super) fn delete(t: &mut Tree, path: &str) -> bool {
    !path.is_empty() && !t.keys().any(|p| parent(p) == path) && t.remove(path).is_some()
}
