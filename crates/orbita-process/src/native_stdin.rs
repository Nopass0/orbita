//! Owned byte-preserving finite stdin; independent of the interactive console.

use alloc::vec::Vec;
use core::num::{NonZeroU32, NonZeroUsize};

/// Maximum owned input for one native invocation (64 KiB, inclusive).
pub const MAX_FINITE_STDIN: usize = 64 * 1024;

/// Result of a read against a finite stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadStep {
    /// The caller asked for zero bytes; the cursor did not move.
    EmptyRequest,
    /// The exact number of bytes copied, strictly positive.
    Data(NonZeroUsize),
    /// A nonempty read was requested when no bytes remained.
    End,
}

/// Failure to create a finite input source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputError {
    /// Construction would exceed the per-launch byte budget.
    TooLarge,
}

/// One owned byte stream and its read position.
///
/// The buffer never falls through to interactive terminal input. An empty
/// stream reaches the end on its first nonempty read. This model does not
/// open devices or files, grant rights, or define the guest ABI error code.
pub struct FiniteStdin {
    bytes: Vec<u8>,
    cursor: usize,
}

impl FiniteStdin {
    /// Move existing bytes into a new stream; lengths over the cap fail.
    ///
    /// A caller reading a file should enforce the same cap before allocation.
    pub fn new(bytes: Vec<u8>) -> Result<Self, InputError> {
        if bytes.len() > MAX_FINITE_STDIN {
            return Err(InputError::TooLarge);
        }
        Ok(Self { bytes, cursor: 0 })
    }

    /// Count remaining bytes without consuming input.
    pub fn pending(&self) -> usize {
        self.bytes.len() - self.cursor
    }

    /// Copy up to output capacity, advancing by precisely the bytes copied.
    ///
    /// Unused output bytes are left untouched. A zero-capacity request does
    /// not move the cursor, including at EOF. No text decoding is performed.
    ///
    ///     use orbita_process::native_stdin::{FiniteStdin, ReadStep};
    ///     let mut input = FiniteStdin::new(b"ok".to_vec()).unwrap();
    ///     let mut target = [0; 4];
    ///     assert!(matches!(input.read_into(&mut target), ReadStep::Data(n) if n.get() == 2));
    ///     assert_eq!(&target, b"ok\0\0");
    ///     assert_eq!(input.read_into(&mut target), ReadStep::End);
    pub fn read_into(&mut self, out: &mut [u8]) -> ReadStep {
        self.take_with(out.len(), |bytes| out[..bytes.len()].copy_from_slice(bytes))
    }

    /// Borrow one nonempty chunk of up to `capacity` bytes to a synchronous
    /// consumer. Zero capacity and EOF do not invoke the consumer.
    /// The cursor advances only after the consumer returns.
    pub fn take_with(&mut self, capacity: usize, consume: impl FnOnce(&[u8])) -> ReadStep {
        if capacity == 0 {
            return ReadStep::EmptyRequest;
        }
        let Some(count) = NonZeroUsize::new(capacity.min(self.pending())) else {
            return ReadStep::End;
        };
        let end = self.cursor + count.get();
        consume(&self.bytes[self.cursor..end]);
        self.cursor = end;
        ReadStep::Data(count)
    }
}

/// One finite source owned by a specific native process invocation.
///
/// The owner is assigned by the launcher, never supplied by an application.
/// A caller should store this for at most the lifetime of the execution
/// guard; this type neither installs a guest descriptor nor defines an ABI.
pub struct LaunchStdin {
    owner: NonZeroU32,
    source: FiniteStdin,
}

/// Route before accessing guest memory or falling back to the terminal.
pub enum Route<'a> {
    /// No finite source or explicit EOF policy; use the interactive console.
    Console,
    /// Explicitly closed input, or a process without access to this source.
    Closed,
    /// Only the owning invocation can read this stream.
    Finite(&'a mut FiniteStdin),
}

impl LaunchStdin {
    /// Attach one source to the nonzero process identity chosen by the launcher.
    pub fn new(owner: NonZeroU32, source: FiniteStdin) -> Self {
        Self { owner, source }
    }

    /// Route to a source without consuming bytes.
    ///
    /// Legacy explicit null input takes precedence. A child or an unknown
    /// caller does not inherit the finite source or consume terminal input
    /// during a finite launch. When no finite launch is active, the legacy
    /// interactive path is unchanged. A replacement image with the same
    /// owner can keep the stream; a different process does not inherit it.
    pub fn route(
        active: Option<&mut Self>,
        current: Option<NonZeroU32>,
        null_stdin: bool,
    ) -> Route<'_> {
        if null_stdin {
            return Route::Closed;
        }
        match active {
            Some(input) if current == Some(input.owner) => Route::Finite(&mut input.source),
            Some(_) => Route::Closed,
            None => Route::Console,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn only_the_launch_owner_can_consume_finite_input() {
        let owner = NonZeroU32::new(3);
        let child = NonZeroU32::new(4);
        let mut active = LaunchStdin::new(owner.unwrap(), FiniteStdin::new(vec![0x80, 0]).unwrap());
        assert!(matches!(LaunchStdin::route(None, owner, false), Route::Console));
        for (caller, null) in [(child, false), (None, false), (owner, true)] {
            assert!(matches!(LaunchStdin::route(Some(&mut active), caller, null), Route::Closed));
        }
        let Route::Finite(stream) = LaunchStdin::route(Some(&mut active), owner, false) else {
            panic!("owner lost its stream");
        };
        assert_eq!(stream.pending(), 2);
        let mut first = [0x44; 1];
        assert_eq!(stream.read_into(&mut first), ReadStep::Data(NonZeroUsize::new(1).unwrap()));
        assert_eq!(first, [0x80]);
        assert!(matches!(LaunchStdin::route(Some(&mut active), child, false), Route::Closed));
        let Route::Finite(stream) = LaunchStdin::route(Some(&mut active), owner, false) else {
            panic!("resumed owner lost its stream");
        };
        assert_eq!(stream.pending(), 1);
        assert_eq!(stream.read_into(&mut first), ReadStep::Data(NonZeroUsize::new(1).unwrap()));
        assert_eq!(first, [0]);
        assert_eq!(stream.read_into(&mut first), ReadStep::End);

        // Once the first invocation is torn down, a new process can attach
        // its own empty stream; EOF still does not fall back to the console.
        let mut active = LaunchStdin::new(child.unwrap(), FiniteStdin::new(Vec::new()).unwrap());
        assert!(matches!(LaunchStdin::route(Some(&mut active), owner, false), Route::Closed));
        let Route::Finite(stream) = LaunchStdin::route(Some(&mut active), child, false) else {
            panic!("new owner lost its stream");
        };
        assert_eq!(stream.read_into(&mut first), ReadStep::End);
        assert!(matches!(LaunchStdin::route(None, child, true), Route::Closed));
    }


    #[test]
    fn binary_reads_keep_all_bytes_and_the_unused_tail() {
        let mut input = FiniteStdin::new(vec![0x80, b'\r', b'\n', 0, 0xff]).unwrap();
        assert_eq!(input.read_into(&mut []), ReadStep::EmptyRequest);
        assert_eq!(input.pending(), 5);
        let mut first = [0; 2];
        assert!(matches!(input.read_into(&mut first), ReadStep::Data(n) if n.get() == 2));
        assert_eq!(first, [0x80, b'\r']);
        assert_eq!(input.pending(), 3);
        let mut last = [7; 5];
        assert!(matches!(input.read_into(&mut last), ReadStep::Data(n) if n.get() == 3));
        assert_eq!(last, [b'\n', 0, 0xff, 7, 7]);
        assert_eq!(input.pending(), 0);
        assert_eq!(input.read_into(&mut []), ReadStep::EmptyRequest);
        assert_eq!(input.read_into(&mut last), ReadStep::End);
        assert_eq!(input.read_into(&mut last), ReadStep::End);
        assert_eq!(last, [b'\n', 0, 0xff, 7, 7]);
    }

    #[test]
    fn empty_stream_does_not_change_another_invocation() {
        let mut empty = FiniteStdin::new(Vec::new()).unwrap();
        let mut other = FiniteStdin::new(vec![b'x']).unwrap();
        let mut byte = [0xc7];
        assert_eq!(empty.read_into(&mut byte), ReadStep::End);
        assert_eq!(byte, [0xc7]);
        assert_eq!(other.pending(), 1);
        assert_eq!(other.read_into(&mut byte), ReadStep::Data(NonZeroUsize::MIN));
        assert_eq!(byte, [b'x']);
        assert_eq!(other.read_into(&mut byte), ReadStep::End);
    }

    #[test]
    fn maximum_is_inclusive_and_oversize_input_is_not_truncated() {
        let all = vec![0x5d; MAX_FINITE_STDIN];
        let mut input = FiniteStdin::new(all.clone()).unwrap();
        let mut out = vec![0; MAX_FINITE_STDIN + 1];
        assert!(matches!(input.read_into(&mut out), ReadStep::Data(n) if n.get() == MAX_FINITE_STDIN));
        assert_eq!(&out[..MAX_FINITE_STDIN], all);
        assert_eq!(out[MAX_FINITE_STDIN], 0);
        assert!(matches!(FiniteStdin::new(out), Err(InputError::TooLarge)));
    }
}
