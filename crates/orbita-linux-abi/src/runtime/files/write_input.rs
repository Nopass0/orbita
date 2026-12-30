//! A process buffer can go straight into a file's new tail. Existing bytes,
//! snapshots and external handles still need the entire input in advance.
use super::{Bytes, Cow, Rc, Result};
use crate::memory::Memory;
use alloc::vec::Vec;

pub(super) enum Input<'a> {
    Process(u64, usize),
    Ready(Cow<'a, [u8]>),
}

impl<'a> Input<'a> {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Process(_, len) => *len,
            Self::Ready(bytes) => bytes.len(),
        }
    }

    pub(super) fn bytes(self, vm: &Memory) -> Result<Cow<'a, [u8]>> {
        match self {
            Self::Process(at, len) => Ok(Cow::Owned(vm.read(at, len)?)),
            Self::Ready(bytes) => Ok(bytes),
        }
    }

    pub(super) fn prepare(self, vm: &Memory, file: &Bytes, start: usize) -> Result<Self> {
        let single = Rc::strong_count(file) == 1 && Rc::weak_count(file) == 0;
        #[cfg(not(feature = "tools"))]
        let single = single && file.is_private();
        if single && start >= file.len() {
            return Ok(self);
        }
        // Do not detach sealed snapshots, retire a Weak mapping identity,
        // or overwrite any existing data before the complete copy succeeds.
        Ok(Self::Ready(self.bytes(vm)?))
    }

    pub(super) fn commit(self, vm: &Memory, bytes: &mut Vec<u8>, start: usize, end: usize) -> Result<()> {
        debug_assert_eq!(end - start, self.len());
        debug_assert!(bytes.capacity() >= end);
        let prior = bytes.len();
        if prior < end {
            bytes.resize(end, 0);
        }
        match self {
            Self::Ready(data) => bytes[start..end].copy_from_slice(&data),
            Self::Process(at, _) => {
                debug_assert!(start >= prior);
                if let Err(error) = vm.copy_out(at, &mut bytes[start..end]) {
                    bytes.truncate(prior);
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn only_a_private_tail_avoids_an_intermediate_buffer() {
        let mut vm = Memory::default();
        let p = vm.allocate(4096, 4096, 3).unwrap();
        let file: Bytes = Rc::new(vec![3; 8].into());
        let prepare = |start| Input::Process(p, 4096).prepare(&vm, &file, start).unwrap();
        assert!(matches!(prepare(8), Input::Process(_, 4096)));
        assert!(matches!(prepare(7), Input::Ready(Cow::Owned(_))));
        let alias = file.clone();
        assert!(matches!(prepare(8), Input::Ready(Cow::Owned(_))));
        drop(alias);
        let weak = Rc::downgrade(&file);
        assert!(matches!(prepare(8), Input::Ready(Cow::Owned(_))));
        drop(weak);
        assert!(matches!(prepare(9), Input::Process(_, 4096)));
    }

    #[test]
    fn copy_error_after_reservation_retracts_the_entire_tail() {
        let vm = Memory::default();
        let mut file = Vec::with_capacity(256);
        file.extend_from_slice(b"seed");
        let source = Input::Process(1, 64);
        assert_eq!(source.commit(&vm, &mut file, 128, 192), Err(14));
        assert_eq!(file, b"seed");
    }
}
