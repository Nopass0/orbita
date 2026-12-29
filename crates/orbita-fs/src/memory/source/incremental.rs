//! Publish a complete verified source to the same weak cache used by load().
//! An unfinished read owns the device state. No volume lock crosses a step.
use super::{Arc, Box, CheckedSource, FsError, Vec};

/// A single cancellable attempt to acquire a complete immutable version.
/// Dropping the reader releases any unpublished storage.
pub trait FileRead: Send {
    /// Process at most `max_bytes` more file bytes. A device may require
    /// whole sectors. Return `None` while incomplete, only the full, checked
    /// file on completion. Success with data and failure are both terminal.
    fn step(&mut self, max_bytes: usize) -> Result<Option<Arc<Vec<u8>>>, FsError>;
}

enum State {
    Cached(Arc<Vec<u8>>),
    Reading(Box<dyn FileRead>),
    Finished,
}

struct Read {
    handle: Arc<CheckedSource>,
    state: State,
}

pub(super) fn open(handle: Arc<CheckedSource>) -> Result<Option<Box<dyn FileRead>>, FsError> {
    handle.ensure_live()?;
    let cached = handle.cache.lock().upgrade();
    let state = if let Some(file) = cached {
        State::Cached(file)
    } else if let Some(reader) = handle.source.clone().begin()? {
        State::Reading(reader)
    } else {
        return Ok(None);
    };
    Ok(Some(Box::new(Read { handle, state })))
}

impl FileRead for Read {
    fn step(&mut self, max_bytes: usize) -> Result<Option<Arc<Vec<u8>>>, FsError> {
        let state = core::mem::replace(&mut self.state, State::Finished);
        if max_bytes == 0 {
            return Err(FsError::Corrupted);
        }
        self.handle.ensure_live()?;
        match state {
            State::Finished => Err(FsError::Corrupted),
            State::Cached(file) => Ok(Some(file)),
            State::Reading(mut read) => {
                // Another cold reader may have published a complete version
                // while we yielded. Drop the unfinished transfer in that case.
                if let Some(file) = self.handle.cache.lock().upgrade() {
                    return Ok(Some(file));
                }
                match read.step(max_bytes)? {
                    Some(data) => self.handle.publish(data).map(Some),
                    None => {
                        self.state = State::Reading(read);
                        Ok(None)
                    }
                }
            }
        }
    }
}
