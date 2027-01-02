//! java.net.URI resolves references as URI components, before any percent
//! decoding. The resulting text never authorizes opening or reading a path.
use super::{Component::*, ordering::same_authority, parser::Uri};
use alloc::string::String;

/// Preserve Java reference identity for unchanged values and absolute
/// references, including when the corresponding DEX registers are compared.
pub(super) enum Selection {
    Base,
    Other,
    New(Uri),
}

impl Uri {
    pub(super) fn normalize(&self) -> Option<Selection> {
        let Some(path) = self.raw(Path) else {
            return Some(Selection::Base);
        };
        let value = normal(path);
        if value == path {
            return Some(Selection::Base);
        }
        Self::compose(
            self.raw(Scheme),
            Some(self),
            &value,
            self.raw(Query),
            self.raw(Fragment),
        )
        .map(Selection::New)
    }

    pub(super) fn resolve(&self, other: &Uri) -> Option<Selection> {
        if self.opaque() || other.absolute() {
            return Some(Selection::Other);
        }
        let base = self.raw(Path)?;
        let reference = other.raw(Path)?;
        let scheme = self.raw(Scheme);
        let fragment = other.raw(Fragment);
        let query = other.raw(Query);
        if other.raw(Authority).is_some() {
            return Self::compose(scheme, Some(other), reference, query, fragment)
                .map(Selection::New);
        }
        if reference.is_empty() && query.is_none() && fragment.is_some() {
            if self.raw(Fragment) == fragment {
                return Some(Selection::Base);
            }
            return Self::compose(scheme, Some(self), base, self.raw(Query), fragment)
                .map(Selection::New);
        }
        if reference.starts_with('/') {
            return Self::compose(scheme, Some(self), reference, query, fragment)
                .map(Selection::New);
        }
        // Java retains the directory, even for query-only references.
        // Absolute paths and references with their own authority skip this
        // merge and keep any "." or ".." segments until normalize().
        let mut merged = String::new();
        if let Some(pos) = base.rfind('/') {
            merged.push_str(&base[..=pos]);
        } else if self.absolute() && !reference.is_empty() {
            merged.push('/');
        }
        merged.push_str(reference);
        Self::compose(scheme, Some(self), &normal(&merged), query, fragment).map(Selection::New)
    }

    pub(super) fn relativize(&self, other: &Uri) -> Option<Selection> {
        if self.opaque()
            || other.opaque()
            || !self
                .raw(Scheme)
                .unwrap_or("")
                .eq_ignore_ascii_case(other.raw(Scheme).unwrap_or(""))
            || !same_authority(self.raw(Authority), other.raw(Authority))
        {
            return Some(Selection::Other);
        }
        let mut base = normal(self.raw(Path)?);
        let target = normal(other.raw(Path)?);
        if base != target && !base.ends_with('/') {
            base.push('/');
        }
        let Some(suffix) = target.strip_prefix(&base) else {
            return Some(Selection::Other);
        };
        Self::compose(None, None, suffix, other.raw(Query), other.raw(Fragment)).map(Selection::New)
    }
}

fn normal(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut out = String::with_capacity(path.len());
    if absolute {
        out.push('/');
    }
    let mut directory = false;
    for part in path.split('/') {
        if part.is_empty() {
            continue;
        }
        if part == "." {
            directory = true;
            continue;
        }
        if part == ".." {
            // A segment scanned here is either popped immediately or
            // the constant-size ".." marker. Total work stays linear.
            let previous = out.rsplit('/').next().unwrap_or("");
            if !previous.is_empty() && previous != ".." {
                out.truncate(out.len() - previous.len());
                if out.len() > 1 && out.ends_with('/') {
                    out.pop();
                }
                directory = true;
                continue;
            }
        }
        if !out.is_empty() && !out.ends_with('/') {
            out.push('/');
        }
        out.push_str(part);
        directory = false;
    }
    if (directory || path.ends_with('/')) && !out.is_empty() && !out.ends_with('/') {
        out.push('/');
    }
    // If removing earlier segments exposed ':', keep a relative path
    // relative instead of changing it into an apparent scheme.
    if !absolute
        && out != path
        && out.split('/').next().is_some_and(|part| part.contains(':'))
        && !path
            .split('/')
            .next()
            .is_some_and(|part| part.contains(':'))
    {
        out.insert_str(0, "./");
    }
    out
}
