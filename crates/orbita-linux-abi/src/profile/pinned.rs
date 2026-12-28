//! An immutable launch source, minted only after verifying the entire
//! volume and resolving the exact primary member in the mounted snapshot.
use super::{Arc, COMMAND, PRIMARY, Store, Telegram, Vec};
use crate::{image::Image, memory::PAGE};
use core::ops::Range;

/// A pinned owner of complete, immutable RX pages in the primary image.
/// No reference to the store or to a mutable volume escapes the loader.
pub struct PinnedRx {
    volume: Arc<Vec<u8>>,
    start: usize,
    text: Range<usize>,
    entry: usize,
    base: Option<u64>,
    next: Option<u64>,
}

impl Telegram {
    /// Bind the resolved executable to this exact allocation and extent.
    /// Misalignment, a changed file or an unsuitable plan keeps the normal
    /// private image path. This operation does not grant access to a process.
    pub fn pinned_rx(&self, fs: &Store) -> Option<PinnedRx> {
        let file = fs.files.get(COMMAND)?;
        self.icon(fs)?;
        let start = self.first.checked_add(PRIMARY)?;
        let end = start.checked_add(file.len())?;
        if !file.belongs_to(&self.volume, start..end)
            || !(file.as_ptr() as usize).is_multiple_of(PAGE as usize)
        {
            return None;
        }
        let (text, entry) = Image::parse(file).ok()?.primary_text()?;
        Some(PinnedRx {
            volume: self.volume.clone(),
            start,
            text,
            entry,
            base: None,
            next: Some(0),
        })
    }
}

impl PinnedRx {
    // Match a kernel slice against the allocation held by this descriptor.
    fn offset(&self, src: &[u8]) -> Option<usize> {
        let text = self.volume.get(self.start..self.start + self.text.end)?;
        let offset = (src.as_ptr() as usize).checked_sub(text.as_ptr() as usize)?;
        let bytes = text.get(offset..offset.checked_add(src.len())?)?;
        (!src.is_empty() && core::ptr::eq(bytes, src)).then_some(offset)
    }

    // A batch containing the entry page or program header stays private.
    fn eligible(&self, src: &[u8]) -> bool {
        let Some(offset) = self.offset(src) else {
            return false;
        };
        let range = offset..offset + src.len();
        self.text.contains(&offset)
            && !range.contains(&self.entry)
            && offset.is_multiple_of(PAGE as usize)
            && src.len().is_multiple_of(PAGE as usize)
    }

    /// Observe each consecutive, single-table commit of the first program
    /// in a stopped direct root. Bind the first request at offset zero to
    /// its relocation bias. A gap, new owner, short file tail or other
    /// protection permanently ends borrowing for this installation.
    pub fn admits(&mut self, at: u64, len: u64, prot: u32, bytes: &[u8]) -> bool {
        use crate::context::{HIGH, MAP_BASE, MAP_CHUNK};
        let Some(expected) = self.next.take() else {
            return false;
        };
        if prot != 5
            || at < MAP_BASE
            || !at.is_multiple_of(PAGE)
            || !at.checked_add(len).is_some_and(|end| end <= HIGH)
            || len != MAP_CHUNK - at % MAP_CHUNK
            || len != bytes.len() as u64
            || self.offset(bytes) != Some(expected as usize)
            || self
                .base
                .is_some_and(|base| base.checked_add(expected) != Some(at))
        {
            return false;
        }
        self.base.get_or_insert(at);
        self.next = expected.checked_add(len);
        len == MAP_CHUNK && self.eligible(bytes)
    }

    /// Covered physical interval on a verified kernel identity mapping.
    /// This larger bounding range is for guarding mutations only.
    pub fn bounds(&self) -> Range<u64> {
        let base = self.volume.as_ptr() as u64 + self.start as u64;
        base + self.text.start as u64..base + self.text.end as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::TelegramReader;
    use alloc::{rc::Rc, vec};

    #[test]
    fn only_exact_aligned_interior_batches_of_the_held_owner_are_eligible() {
        let n = PAGE as usize;
        let volume = Arc::new(vec![5; 9 * n]);
        let start = (volume.as_ptr() as usize).wrapping_neg() % n;
        let source = PinnedRx {
            volume: volume.clone(),
            start,
            text: n..7 * n,
            entry: 3 * n,
            base: None,
            next: Some(0),
        };
        let bytes = &volume[start..];
        assert_eq!(source.offset(&bytes[..n]), Some(0));
        assert!(source.eligible(&bytes[n..3 * n]));
        assert!(source.eligible(&bytes[4 * n..7 * n]));
        for range in [
            0..n,
            n + 1..2 * n + 1,
            n..n,
            n..2 * n - 1,
            2 * n..4 * n,
            6 * n..8 * n,
        ] {
            assert!(!source.eligible(&bytes[range]));
        }
        let clone = bytes.to_vec();
        assert!(source.offset(&clone[n..2 * n]).is_none());
        assert_eq!(source.bounds().end - source.bounds().start, 6 * PAGE);
    }

    #[test]
    fn only_the_first_consecutive_load_can_borrow_after_the_header() {
        use crate::context::{MAP_BASE, MAP_CHUNK};
        let chunk = MAP_CHUNK as usize;
        let volume = Arc::new(vec![11; 5 * chunk + PAGE as usize]);
        let start = (volume.as_ptr() as usize).wrapping_neg() % PAGE as usize;
        let bytes = &volume[start..];
        let begin = || PinnedRx {
            volume: volume.clone(),
            start,
            text: PAGE as usize..5 * chunk,
            entry: 2 * chunk,
            base: None,
            next: Some(0),
        };
        let first = &bytes[..chunk];
        let second = &bytes[chunk..2 * chunk];
        let at = MAP_BASE + MAP_CHUNK;
        let mut source = begin();
        assert!(!source.admits(MAP_BASE, MAP_CHUNK, 5, first));
        assert!(source.admits(at, MAP_CHUNK, 5, second));
        assert!(!source.admits(at + MAP_CHUNK, MAP_CHUNK, 5, &bytes[2 * chunk..3 * chunk]));
        assert!(source.admits(
            at + 2 * MAP_CHUNK,
            MAP_CHUNK,
            5,
            &bytes[3 * chunk..4 * chunk]
        ));
        for (addr, n, rights, src) in [
            (at + PAGE, MAP_CHUNK, 5, second),
            (at + MAP_CHUNK, MAP_CHUNK, 5, second),
            (at, MAP_CHUNK, 1, second),
            (at, MAP_CHUNK, 3, second),
            (at, MAP_CHUNK - PAGE, 5, second),
            (at, MAP_CHUNK, 5, first),
            (at, MAP_CHUNK, 5, &bytes[2 * chunk..3 * chunk]),
            (at, MAP_CHUNK, 5, &second[..chunk - 1]),
        ] {
            let mut source = begin();
            assert!(!source.admits(MAP_BASE, MAP_CHUNK, 5, first));
            assert!(!source.admits(addr, n, rights, src));
            assert!(!source.admits(at, MAP_CHUNK, 5, second));
        }
    }

    #[test]
    #[ignore = "requires the pinned ORBITA_TELEGRAM_READY volume"]
    fn pinned_desktop_text_uses_the_fully_checked_primary_allocation() {
        use std::io::Read;
        let mut file =
            std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_READY").unwrap()).unwrap();
        let size = Telegram::volume_len().unwrap();
        assert_eq!(size, file.metadata().unwrap().len());
        let mut reader = TelegramReader::with_block_reads().align_primary();
        let mut image = loop {
            let left = (size - reader.bytes_read()) as usize;
            let next = reader
                .push(|dst| {
                    let n = left.min(dst.len());
                    file.read_exact(&mut dst[..n]).unwrap();
                    dst[n..].fill(0xa5);
                    Ok(())
                })
                .unwrap();
            if let Some(image) = next {
                break image;
            }
        };
        let unverified = image.clone();
        assert!(image.mount().is_err());
        while !image.check_block().unwrap() {}
        let mut fs = image.mount().unwrap();
        assert_eq!(Telegram::inventory(&fs), Ok((4, 384)));
        assert!(unverified.pinned_rx(&fs).is_none());
        let mut pinned = image.pinned_rx(&fs).unwrap();
        let primary = fs.code_file(COMMAND, false).unwrap();
        let chunk = crate::context::MAP_CHUNK as usize;
        // Use the initial relocation bias and the same table boundary
        // as Memory::commit_image, including its short first request.
        let mut vm = crate::memory::Memory::default();
        let (loaded, reused) = Image::parse(&primary)
            .unwrap()
            .load_program(&primary, &mut vm, core::iter::empty())
            .unwrap();
        assert_eq!(reused, 0);
        let base = loaded.base;
        let mut cursor = 0;
        let mut bytes = 0;
        while cursor < pinned.text.end {
            let at = base + cursor as u64;
            let n = (chunk - at as usize % chunk).min(pinned.text.end - cursor);
            let src = &primary[cursor..cursor + n];
            if pinned.admits(at, n as u64, 5, src) {
                assert_eq!(src.len(), chunk);
                assert_eq!(vm.read(at, n).unwrap(), src);
                assert!(vm.write(at, &[0]).is_err());
                assert!((src.as_ptr() as usize).is_multiple_of(PAGE as usize));
                assert!(!(cursor..cursor + n).contains(&pinned.entry));
                bytes += n;
            }
            cursor += n;
        }
        assert_eq!(bytes, 77 * chunk);
        drop(vm);
        assert!(
            pinned
                .offset(fs.file("/lib64/ld-linux-x86-64.so.2").unwrap().as_slice())
                .is_none()
        );
        fs.files.insert(COMMAND.into(), Rc::new(Vec::new().into()));
        assert!(image.pinned_rx(&fs).is_none());
        drop(fs);
        drop(image);
        assert!(pinned.eligible(&primary[chunk..2 * chunk]));
        std::println!(
            "disk_bytes={size} eligible_batches={} eligible_bytes={bytes}",
            bytes / chunk
        );
    }
}
