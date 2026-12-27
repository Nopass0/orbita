//! ORBVOL02 partitions a FAT image at optional byte boundaries supplied
//! by the builder. Identical immutable slices store just one zlib stream.
//! Index references are physical offsets, never recursive logical links.
use super::{BLOCK, SECTOR, valid, word};
use alloc::{collections::BTreeMap, vec, vec::Vec};

pub(super) const MAGIC: &[u8; 8] = b"ORBVOL02";
const HEADER: usize = 20;
const ENTRY: usize = 12;
const MAX_ENTRIES: usize = 8192;
// Retain the directory plus the last program, loader, two libc blocks and
// one other dependency. There are never more than six resident MiB.
const CACHE: usize = 6;

fn record(data: &mut [u8], at: usize, n: usize) {
    data[at..at + 4].copy_from_slice(&(n as u32).to_le_bytes());
}

/// Pack a read-only sector image using sorted interior boundaries. The
/// boundaries are hints and may be unaligned, e.g. for a repeated library
/// immediately following a variable-length file name. The complete input
/// bytes are compared before any two blocks share physical storage.
pub fn pack_shared(image: &[u8], boundaries: &[usize]) -> Option<Vec<u8>> {
    if !valid(image.len()) || boundaries.len() >= MAX_ENTRIES {
        return None;
    }
    if boundaries.is_empty() {
        return super::pack(image);
    }
    let mut previous = 0;
    let mut start = 0;
    let mut starts = Vec::new();
    for end in boundaries
        .iter()
        .copied()
        .chain(core::iter::once(image.len()))
    {
        if end <= previous || end > image.len() {
            return None;
        }
        previous = end;
        if end - start < SECTOR && end != image.len() {
            continue;
        }
        while end - start > BLOCK {
            starts.push(start);
            start += BLOCK.min(end - start - SECTOR);
        }
        starts.push(start);
        start = end;
    }
    if starts.len() > MAX_ENTRIES {
        return None;
    }
    let index_end = HEADER + starts.len() * ENTRY;
    let mut out = vec![0; index_end];
    out[..8].copy_from_slice(MAGIC);
    record(&mut out, 12, image.len());
    record(&mut out, 16, starts.len());
    starts.push(image.len());
    let mut entries = BTreeMap::new();
    for (i, range) in starts.windows(2).enumerate() {
        let bytes = &image[range[0]..range[1]];
        let (offset, size) = *entries.entry(bytes).or_insert_with(|| {
            let at = out.len();
            out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec_zlib(bytes, 8));
            (at, out.len() - at)
        });
        let at = HEADER + i * ENTRY;
        record(&mut out, at, range[0]);
        record(&mut out, at + 4, offset);
        record(&mut out, at + 8, size);
    }
    let checksum = crc32fast::hash(&out[12..index_end]);
    out[8..12].copy_from_slice(&checksum.to_le_bytes());
    Some(out)
}

#[derive(Clone, Copy)]
struct Entry {
    start: usize,
    end: usize,
    offset: usize,
    size: usize,
}

pub(super) struct View<'a> {
    encoded: &'a [u8],
    index: Vec<Entry>,
    current: usize,
    recent: Vec<(usize, Vec<u8>)>,
    buffer: [u8; SECTOR],
}

impl<'a> View<'a> {
    pub(super) fn open(encoded: &'a [u8]) -> Option<Self> {
        let bytes = word(encoded, 12)?;
        let count = word(encoded, 16)?;
        if !valid(bytes) || !(1..=MAX_ENTRIES).contains(&count) {
            return None;
        }
        let mut next = HEADER + ENTRY * count;
        if word(encoded, 8)? != crc32fast::hash(encoded.get(12..next)?) as usize
            || word(encoded, HEADER)? != 0
        {
            return None;
        }
        let mut unique = BTreeMap::new();
        let mut index = Vec::with_capacity(count);
        for i in 0..count {
            let at = HEADER + ENTRY * i;
            let start = word(encoded, at)?;
            let offset = word(encoded, at + 4)?;
            let size = word(encoded, at + 8)?;
            let last = i + 1 == count;
            let end = if last {
                bytes
            } else {
                word(encoded, at + ENTRY)?
            };
            let length = end.checked_sub(start)?;
            if !(1..=BLOCK).contains(&length)
                || (!last && length < SECTOR)
                || end > bytes
                || !(6..=length + 65536).contains(&size)
            {
                return None;
            }
            if offset == next {
                next = offset.checked_add(size).filter(|n| *n <= encoded.len())?;
                unique.insert(offset, (size, length));
            } else if unique.get(&offset) != Some(&(size, length)) {
                // Disallow references to the index, partial streams, forward
                // references and aliases with a different decoded size.
                return None;
            }
            index.push(Entry {
                start,
                end,
                offset,
                size,
            });
        }
        (next == encoded.len()).then(|| Self {
            encoded,
            index,
            current: 0,
            recent: Vec::with_capacity(CACHE),
            buffer: [0; SECTOR],
        })
    }

    fn block(&mut self, entry: Entry) -> Option<usize> {
        if let Some(i) = self
            .recent
            .iter()
            .rposition(|(offset, _)| *offset == entry.offset)
        {
            if i + 1 != self.recent.len() {
                let item = self.recent.remove(i);
                self.recent.push(item);
            }
        } else {
            let len = entry.end - entry.start;
            let input = self.encoded.get(entry.offset..entry.offset + entry.size)?;
            let block = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(input, len).ok()?;
            if block.len() != len {
                return None;
            }
            // Evict only after validating the new payload. Keep block zero
            // available for the FAT regardless of which LBA was read first.
            if self.recent.len() == CACHE {
                let evict = usize::from(self.recent[0].0 == self.index[0].offset);
                self.recent.remove(evict);
            }
            self.recent.push((entry.offset, block));
        }
        Some(self.recent.len() - 1)
    }

    pub(super) fn sector(&mut self, mut at: usize) -> Option<&[u8; SECTOR]> {
        // A logical sector can straddle two independently verified streams.
        // Never return the first part if the second part fails.
        let mut done = 0;
        while done < SECTOR {
            let cur = self.index[self.current];
            if !(cur.start..cur.end).contains(&at) {
                self.current = self.index.partition_point(|entry| entry.end <= at);
            }
            let entry = *self.index.get(self.current)?;
            let slot = self.block(entry)?;
            let from = at - entry.start;
            let n = (entry.end - at).min(SECTOR - done);
            self.buffer[done..done + n].copy_from_slice(&self.recent[slot].1[from..from + n]);
            done += n;
            at += n;
        }
        Some(&self.buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volume::{Volume, pack};

    fn reseal(buf: &mut [u8]) {
        let n = word(buf, 16).unwrap();
        let sum = crc32fast::hash(&buf[12..HEADER + n * ENTRY]);
        buf[8..12].copy_from_slice(&sum.to_le_bytes());
    }

    fn sample() -> (Vec<u8>, Vec<usize>) {
        let mut data = vec![3; 667];
        let mut cuts = Vec::new();
        // Repeated content starts at a different offset within the sector
        // and within the old 1 MiB block on every occurrence.
        let mut state = 0x38447218u32;
        let library: Vec<_> = (0..18817)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        for n in 0..15 {
            cuts.push(data.len());
            data.extend_from_slice(&library);
            cuts.push(data.len());
            data.resize(data.len() + 1337 + n * 17, n as u8);
        }
        data.resize(data.len().next_multiple_of(SECTOR), 4);
        (data, cuts)
    }

    #[test]
    fn unaligned_duplicates_are_shared_and_sectors_match_in_both_directions() {
        let (data, cuts) = sample();
        let blob = pack_shared(&data, &cuts).unwrap();
        assert_eq!(pack_shared(&data, &cuts).unwrap(), blob);
        assert!(blob.len() < 24000);
        let mut disk = Volume::open(&blob).unwrap();
        let n = data.len() / SECTOR;
        for i in (0..n).chain((0..n).rev()).chain([3, 5, 0, 1, 1]) {
            assert_eq!(
                disk.sector(i as u32).unwrap().as_slice(),
                &data[i * SECTOR..(i + 1) * SECTOR]
            );
        }
        let shared = disk.shared.as_ref().unwrap();
        assert_eq!(shared.index[1].offset, shared.index[3].offset);
        assert_ne!(
            shared.index[1].start % SECTOR,
            shared.index[3].start % SECTOR
        );
        assert_eq!(shared.recent.len(), CACHE);
        assert!(
            shared
                .recent
                .iter()
                .any(|entry| entry.0 == shared.index[0].offset)
        );
        assert!(disk.sector(n as u32).is_none());
        assert!(disk.sector(u32::MAX).is_none());
        assert_eq!(disk.sector(0).unwrap().as_slice(), &data[..SECTOR]);
    }

    #[test]
    fn oversized_blocks_tiny_gaps_and_last_partial_sector() {
        let mut data = vec![15; 3 * BLOCK + 2 * SECTOR];
        data[BLOCK + 7] = 90;
        *data.last_mut().unwrap() = 0x77;
        let blob = pack_shared(&data, &[1, 25, 117, BLOCK + 9, data.len() - 11]).unwrap();
        let mut disk = Volume::open(&blob).unwrap();
        for (i, chunk) in data.as_chunks::<SECTOR>().0.iter().enumerate() {
            assert_eq!(disk.sector(i as u32).unwrap().as_slice(), chunk);
        }
        assert!(pack_shared(&[], &[1]).is_none());
        assert!(pack_shared(&data[..513], &[1]).is_none());
        for bad in [
            &[0, 1000][..],
            &[20, 4],
            &[1, 1],
            &[data.len()],
            &[usize::MAX],
        ] {
            assert!(pack_shared(&data, bad).is_none());
        }
        assert_eq!(pack_shared(&data[..512], &[]), pack(&data[..512]));
    }

    #[test]
    fn no_partial_backrefs_forward_links_or_mismatched_plain_lengths() {
        let (data, cuts) = sample();
        let blob = pack_shared(&data, &cuts).unwrap();
        let first = word(&blob, HEADER + 4).unwrap();
        let second = word(&blob, HEADER + ENTRY + 4).unwrap();
        for (at, value) in [
            (HEADER, 1),
            (HEADER + 4, 0),
            (HEADER + 4, second),
            (HEADER + 8, 0),
            (HEADER + ENTRY, 7),
            (HEADER + ENTRY, data.len() + 1),
            (HEADER + 3 * ENTRY + 4, first),
            (HEADER + 3 * ENTRY + 4, second + 1),
            (HEADER + 3 * ENTRY + 8, 17),
            (HEADER + 4 * ENTRY, cuts[3] + 1),
        ] {
            let mut bad = blob.clone();
            record(&mut bad, at, value);
            reseal(&mut bad);
            assert!(Volume::open(&bad).is_none(), "{at} {value}");
        }
        for i in [8, 12, 16, HEADER + 4, HEADER + ENTRY + 2] {
            let mut bad = blob.clone();
            bad[i] ^= 0x80;
            assert!(Volume::open(&bad).is_none());
        }
        let mut bad = blob.clone();
        bad.push(0);
        assert!(Volume::open(&bad).is_none());
        for last in [
            0,
            1,
            8,
            HEADER,
            HEADER + ENTRY,
            first,
            second,
            blob.len() - 1,
        ] {
            assert!(Volume::open(&blob[..last]).is_none());
        }
    }

    #[test]
    fn corrupt_second_half_of_sector_cannot_mix_with_cached_metadata() {
        let (data, cuts) = sample();
        let mut blob = pack_shared(&data, &cuts).unwrap();
        let payload = word(&blob, HEADER + ENTRY + 4).unwrap();
        blob[payload] ^= 1;
        let mut disk = Volume::open(&blob).unwrap();
        assert_eq!(disk.sector(0), Some(&[3; SECTOR]));
        assert!(disk.sector(1).is_none());
        let again = (cuts[2] / SECTOR) as u32;
        assert!(disk.sector(again).is_none());
        assert_eq!(disk.sector(0), Some(&[3; SECTOR]));
    }
}
