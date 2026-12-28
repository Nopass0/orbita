//! Keep the medium and name selected at submission, including across a
//! rename or replacement. No mutable volume reference escapes to a job.
use super::{Arc, MemoryVolume, String, Vec, command};
use alloc::boxed::Box;
use orbita_fs::{FileRead, FileSource, FsError};

const FILE: &str = "bg: window image not found";
const IMAGE: &str = "bg: expected a Wayland ORBIMG v5";
const NAME: &str = "bg: reserved or mismatched window name";
const READ: &str = "bg: cannot read window image";

enum Body {
    Pinned(Arc<Vec<u8>>),
    Disk(Arc<dyn FileSource>),
}

/// Literal file selected for an offline desktop job. A short name must
/// match the embedded program even if the actual read is deferred.
pub struct WindowSource<'a> {
    body: Body,
    expected: Option<&'a str>,
}

/// Cancellable read of an offline window. Only the complete checked file
/// may be handed to the executable loader, which validates each member.
pub struct WindowRead {
    inner: Box<dyn FileRead>,
    expected: Option<String>,
}

fn check(data: Arc<Vec<u8>>, expected: Option<&str>) -> Result<Arc<Vec<u8>>, &'static str> {
    let dir = command::Directory::read(&data).map_err(|_| IMAGE)?;
    let name = dir.program.name;
    if expected.is_some_and(|n| n != name) || !command::delivery_name(name)
        || name.eq_ignore_ascii_case("telegram")
    {
        return Err(NAME);
    }
    Ok(data)
}

impl<'a> WindowSource<'a> {
    pub(super) fn select(
        fs: &MemoryVolume, path: &str, expected: Option<&'a str>,
    ) -> Result<Self, &'static str> {
        let meta = fs.metadata_literal_file(path).map_err(|_| FILE)?;
        if meta.size_bytes > command::MAX_BYTES as u64 {
            return Err(IMAGE);
        }
        let body = match fs.file_source(path) {
            Ok(source) => Body::Disk(source),
            Err(FsError::Unsupported) => Body::Pinned(fs.file_version(path).map_err(|_| FILE)?),
            Err(_) => return Err(FILE),
        };
        Ok(Self { body, expected })
    }

    /// Load synchronously on a host without a desktop pump or when a
    /// medium cannot deliver this version in bounded steps.
    pub fn load(self) -> Result<Arc<Vec<u8>>, &'static str> {
        let data = match self.body {
            Body::Pinned(data) => data,
            Body::Disk(source) => source.load().map_err(|_| READ)?,
        };
        check(data, self.expected)
    }

    /// Select the stepped path without transferring the file body.
    /// An error is terminal. Only `None` permits a synchronous fallback.
    pub fn begin(&self) -> Result<Option<WindowRead>, &'static str> {
        match &self.body {
            Body::Pinned(_) => Ok(None),
            Body::Disk(source) => Ok(source.clone().begin().map_err(|_| READ)?.map(|inner| {
                WindowRead { inner, expected: self.expected.map(String::from) }
            })),
        }
    }
}

impl WindowRead {
    /// Read the next portion. Recheck the name and directory before
    /// exposing the result, with the same rules as [WindowSource::load].
    pub fn step(&mut self, max_bytes: usize) -> Result<Option<Arc<Vec<u8>>>, &'static str> {
        self.inner.step(max_bytes).map_err(|_| READ)?
            .map(|data| check(data, self.expected.as_deref())).transpose()
    }
}

#[cfg(test)]
mod tests;
