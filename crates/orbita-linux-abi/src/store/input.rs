//! Bound all reads, including skipped content, before allocating file data.
use super::Content;
use alloc::{string::String, vec::Vec};

/// A sequential source for importing a confined filesystem. For example,
/// the kernel can supply a reader that checks each block before use.
pub trait Source {
    /// Return the number of bytes initialized, or zero at end of input.
    /// A failed integrity check must never yield a partial success.
    fn consume(&mut self, dst: &mut [u8]) -> Result<usize, String>;

    #[cfg(not(feature = "tools"))]
    /// Optionally consume exactly one complete entry as a shared slice.
    /// Returning None must leave the cursor untouched.
    fn view(&mut self, _length: usize) -> Result<Option<Content>, String> {
        Ok(None)
    }
}

#[cfg(feature = "tools")]
impl<R: std::io::Read> Source for R {
    fn consume(&mut self, dst: &mut [u8]) -> Result<usize, String> {
        loop {
            match self.read(dst) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                other => return other.map_err(|e| e.to_string()),
            }
        }
    }
}

#[cfg(not(feature = "tools"))]
impl Source for &[u8] {
    fn consume(&mut self, dst: &mut [u8]) -> Result<usize, String> {
        let n = dst.len().min(self.len());
        let (head, rest) = self.split_at(n);
        dst[..n].copy_from_slice(head);
        *self = rest;
        Ok(n)
    }
}

pub(super) struct Limited<R> {
    inner: R,
    pub remaining: u64,
}

impl<R: Source> Limited<R> {
    pub fn new(inner: R, remaining: u64) -> Self {
        Self { inner, remaining }
    }
    pub fn read(&mut self, dst: &mut [u8]) -> Result<usize, String> {
        let max = self.remaining.min(dst.len() as u64) as usize;
        if max == 0 {
            return Ok(0);
        }
        let count = self.inner.consume(&mut dst[..max])?;
        if count > max {
            return Err("invalid source byte count".into());
        }
        self.remaining -= count as u64;
        Ok(count)
    }
    #[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
    pub fn skip<T>(
        &mut self,
        bytes: usize,
        advance: impl FnOnce(&mut R) -> Result<T, String>,
    ) -> Result<T, String> {
        if bytes as u64 > self.remaining {
            return Err("oversized archive extent".into());
        }
        let result = advance(&mut self.inner)?;
        self.remaining -= bytes as u64;
        Ok(result)
    }

    pub fn entry(&mut self, size: usize) -> Result<Content, String> {
        if size as u64 > self.remaining {
            return Err("oversized entry".into());
        }
        #[cfg(not(feature = "tools"))]
        if let Some(view) = self.inner.view(size)? {
            if view.len() != size {
                return Err("unexpected entry length".into());
            }
            self.remaining -= size as u64;
            return Ok(view);
        }
        let mut data = Vec::new();
        data.try_reserve_exact(size)
            .map_err(|_| "not enough memory to unpack")?;
        data.resize(size, 0);
        self.read_exact(&mut data)?;
        Ok(data.into())
    }
    pub fn read_exact(&mut self, mut dst: &mut [u8]) -> Result<(), String> {
        while !dst.is_empty() {
            let n = self.read(dst)?;
            if n == 0 {
                return Err("incomplete tar record".into());
            }
            dst = &mut dst[n..];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_and_limited_reads_do_not_advance_the_next_record() {
        let mut bounded = Limited::new(&b"abcde"[..], 3);
        let mut data = [99; 5];
        assert!(bounded.read_exact(&mut data).is_err());
        assert_eq!(&data, b"abccc");
        assert_eq!(bounded.inner, b"de");
        assert_eq!(bounded.remaining, 0);
        let mut early = Limited::new(&b"xy"[..], 9);
        assert!(early.read_exact(&mut data).is_err());
        assert_eq!(early.remaining, 7);
    }

    #[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
    #[test]
    fn skipped_extents_respect_both_the_source_and_archive_budgets() {
        let mut input = Limited::new(&b"12345"[..], 3);
        assert!(
            input
                .skip::<()>(4, |_| panic!("advanced too early"))
                .is_err()
        );
        assert!(input.skip::<()>(2, |_| Err("short".into())).is_err());
        assert_eq!(input.remaining, 3);
        input
            .skip(2, |src| {
                *src = &src[2..];
                Ok(())
            })
            .unwrap();
        assert_eq!(input.remaining, 1);
        assert_eq!(input.inner, b"345");
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn an_invalid_source_count_never_wraps_the_byte_budget() {
        struct Invalid;
        impl Source for Invalid {
            fn consume(&mut self, _: &mut [u8]) -> Result<usize, String> {
                Ok(usize::MAX)
            }
        }
        let mut input = Limited::new(Invalid, 10);
        assert!(input.read(&mut [0]).is_err());
        assert_eq!(input.remaining, 10);
    }
}
