//! Metadata-only FAT16/32 indexing for one immutable read-only volume.
//! A run list cannot authenticate a mutable or substituted device.
use super::{FatDirEntry, FatError, FatKind, FatVolume, SECTOR, SectorDevice};
use FatError::{BadClusterChain as Bad, Io, UnsupportedGeometry};
use alloc::vec::Vec;

const BATCH: usize = 128; // Stay within the ordinary 64 KiB transport.

// Bound temporary metadata even if a hostile FAT32 BPB claims an
// exceptionally large number of clusters. Includes just the live links.
const MAX_LINK_BYTES: usize = 16 << 20;

// Exact BPB followed by the verified, sector-padded FAT links. Never
// retain directory listings, file bodies or Table::claim's cleared links.
#[cfg(feature = "resource-table")]
pub(super) struct VerifiedLinks(Vec<u8>);

#[cfg(feature = "resource-table")]
impl VerifiedLinks {
    pub(super) fn same_boot_sector(&self, volume: &FatVolume<'_>) -> bool {
        volume.media.cache_lba == u64::MAX
            && self.0.get(..SECTOR) == Some(volume.media.cache.as_slice())
    }
}

struct Run {
    sector: u32,
    lba: u32,
}

/// Checked logical-to-physical sector runs without file data or a device
/// borrow. Valid only on the same immutable volume as [FatVolume::map_file].
pub struct FatFileMap {
    len: usize,
    runs: Vec<Run>,
}

impl FatFileMap {
    /// Exact file length, excluding final-sector and final-cluster padding.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// The index only admits nonempty regular files.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of linear runs retained after discarding the temporary FAT.
    pub fn extents(&self) -> usize {
        self.runs.len()
    }

    /// First sector of an exact, nonempty interval in one verified run.
    /// An unaligned or fragmented interval must use the ordinary reader.
    /// The number is valid only on the same immutable device as this map.
    #[cfg(any(feature = "archive-batch", feature = "protected-file-pair"))]
    pub fn contiguous_lba(&self, offset: usize, bytes: usize) -> Result<Option<u32>, FatError> {
        let end = offset.checked_add(bytes).filter(|&n| n <= self.len).ok_or(Bad)?;
        if bytes == 0 || !offset.is_multiple_of(SECTOR) || !bytes.is_multiple_of(SECTOR) {
            return Ok(None);
        }
        let sector = u32::try_from(offset / SECTOR).map_err(|_| Bad)?;
        let next = self.runs.partition_point(|r| r.sector <= sector);
        if self.runs.get(next).is_some_and(|r| end / SECTOR > r.sector as usize) {
            return Ok(None);
        }
        let run = self.runs.get(next.checked_sub(1).ok_or(Bad)?).ok_or(Bad)?;
        let lba = run.lba.checked_add(sector - run.sector).ok_or(Bad)?;
        if !crate::diskfs::transfer_fits(lba, bytes) {
            return Err(Bad);
        }
        Ok(Some(lba))
    }

    /// Read the entire requested interval on the original immutable device.
    /// A request past EOF fails before I/O. Discard all of `dst` on error.
    /// There is no path resolution, heap allocation or metadata I/O here.
    pub fn read_at(
        &self,
        disk: &mut dyn SectorDevice,
        offset: usize,
        mut dst: &mut [u8],
    ) -> Result<usize, FatError> {
        let size = dst.len();
        let end = offset.checked_add(size).filter(|&n| n <= self.len).ok_or(Bad)?;
        if dst.is_empty() {
            return Ok(0);
        }
        let mut sector = (offset / SECTOR) as u32;
        let mut skip = offset % SECTOR;
        let mut i = self.runs.partition_point(|run| run.sector <= sector) - 1;
        let limit = end.div_ceil(SECTOR) as u32;
        while !dst.is_empty() {
            let run = &self.runs[i];
            let lba = run.lba.checked_add(sector - run.sector).ok_or(Bad)?;
            let next = self.runs.get(i + 1).map_or(limit, |r| r.sector.min(limit));
            if skip != 0 || dst.len() < SECTOR {
                let mut buf = [0u8; SECTOR];
                if !disk.read_sector(lba, &mut buf) {
                    return Err(Io);
                }
                let n = dst.len().min(SECTOR - skip);
                dst[..n].copy_from_slice(&buf[skip..skip + n]);
                dst = &mut dst[n..];
                skip = 0;
                sector += 1;
            } else {
                let n = ((next - sector) as usize).min(dst.len() / SECTOR);
                let (batch, rest) = dst.split_at_mut(n * SECTOR);
                transfer(disk, lba, batch)?;
                dst = rest;
                sector += n as u32;
            }
            if sector == next {
                i += 1;
            }
        }
        Ok(size)
    }
}

fn transfer(disk: &mut dyn SectorDevice, first: u32, dst: &mut [u8]) -> Result<(), FatError> {
    if !crate::diskfs::transfer_fits(first, dst.len()) {
        return Err(Bad);
    }
    let sectors = disk.preferred_read_sectors().clamp(1, BATCH);
    for (i, part) in dst.chunks_mut(sectors * SECTOR).enumerate() {
        if !disk.read_sectors(first + (i * sectors) as u32, part) {
            return Err(Io);
        }
    }
    Ok(())
}

impl FatVolume<'_> {
    /// Check the original directory binding and all live FAT16/32 chains,
    /// retaining only the selected file's runs. Reads metadata only and
    /// rejects shared clusters. The caller must guarantee the same immutable
    /// device version here and on every subsequent [FatFileMap::read_at].
    /// FAT32 requires ordinary mirrored geometry and at most 16 MiB of
    /// links per table. The root chain is reserved like any other directory.
    pub fn map_file(&mut self, path: &str, expected: &FatDirEntry) -> Result<FatFileMap, FatError> {
        self.map_selected(
            path, expected,
            #[cfg(feature = "resource-table")]
            None,
        )
    }

    pub(super) fn map_selected(
        &mut self, path: &str, expected: &FatDirEntry,
        #[cfg(feature = "resource-table")] snapshot: Option<&mut Option<VerifiedLinks>>,
    ) -> Result<FatFileMap, FatError> {
        if self.media.map_stride == 0
            || (self.kind() == FatKind::Fat16
                && (self.media.root_entries == 0 || !self.media.root_entries.is_multiple_of(16)))
        {
            return Err(UnsupportedGeometry);
        }
        if expected.is_dir || expected.size == 0 {
            return Err(Bad);
        }
        let mut table = Table::read(
            self,
            #[cfg(feature = "resource-table")]
            snapshot,
        )?;
        // Claim the selected chain before visiting any subdirectory. Even
        // a directory alias into this file must not read its payload.
        let mut map = FatFileMap { len: expected.size as usize, runs: Vec::new() };
        table.claim(expected, Some(&mut map))?;
        if self.kind() == FatKind::Fat32 {
            table.chain(self.media.root_cluster, None, None)?;
        }
        table.check_tree(self, path, expected)?;
        Ok(map)
    }
}

// Clearing claimed links rejects cycles and shared tails without a
// second allocation per file or cluster.
struct Table {
    links: Vec<u8>,
    width: usize,
    reserved: u32,
    data: u64,
    sectors: u32,
}

impl Table {
    fn read(
        volume: &mut FatVolume<'_>,
        #[cfg(feature = "resource-table")] snapshot: Option<&mut Option<VerifiedLinks>>,
    ) -> Result<Self, FatError> {
        let media = &mut volume.media;
        let first = u32::try_from(media.fat_start_lba).map_err(|_| Bad)?;
        let stride = media.map_stride;
        let copies = (media.root_dir_lba - media.fat_start_lba) / u64::from(stride);
        let (width, reserved) = match media.kind {
            FatKind::Fat16 => (2, 0xfff0),
            FatKind::Fat32 => (4, 0x0fff_fff0),
            FatKind::Fat12 => return Err(UnsupportedGeometry),
        };
        let bytes = (media.total_clusters as usize + 2) * width;
        if bytes > MAX_LINK_BYTES {
            return Err(UnsupportedGeometry);
        }
        let mut links = Vec::new();
        let padded = bytes.next_multiple_of(SECTOR);
        links.try_reserve_exact(padded).map_err(|_| Io)?;
        #[cfg(feature = "resource-table")]
        if let Some(saved) = snapshot.as_deref().and_then(Option::as_ref) {
            // A fresh mount retains the original BPB until its first link
            // lookup. The device owner independently checks its epoch.
            if copies < 2 || media.cache_lba != u64::MAX || media.cache.len() != SECTOR
                || saved.0.len() != padded + SECTOR || saved.0[..SECTOR] != media.cache[..]
            {
                return Err(Bad);
            }
            links.extend_from_slice(&saved.0[SECTOR..]);
        }
        if links.is_empty() {
            links.resize(padded, 0);
            transfer(volume.device, first, &mut links)?;
            if copies > 1 {
                let mut tmp = Vec::new();
                let size = padded.min(BATCH * SECTOR);
                tmp.try_reserve_exact(size).map_err(|_| Io)?;
                tmp.resize(size, 0);
                for copy in 1..copies as u32 {
                    for (i, part) in links.chunks(size).enumerate() {
                        let at = first + copy * stride + (i * size / SECTOR) as u32;
                        let buf = &mut tmp[..part.len()];
                        transfer(volume.device, at, buf)?;
                        if buf != part {
                            return Err(Bad);
                        }
                    }
                }
            }
            #[cfg(feature = "resource-table")]
            if let Some(slot) = snapshot && copies >= 2 && media.cache_lba == u64::MAX
                && media.cache.len() == SECTOR && padded + SECTOR <= 1 << 20
            {
                // This copy is optional. Allocation pressure falls back
                // to the original one-map path with no retained data.
                let mut saved = Vec::new();
                if saved.try_reserve_exact(padded + SECTOR).is_ok() {
                    saved.extend_from_slice(&media.cache);
                    saved.extend_from_slice(&links);
                    *slot = Some(VerifiedLinks(saved));
                }
            }
        }
        // Reuse the original bytes of the first directory's link sector,
        // including any trailing padding, only after comparing every copy.
        // Table::chain will clear claimed links in the temporary table.
        let cluster = if media.kind == FatKind::Fat32 { media.root_cluster } else { 0 };
        let sector = cluster as usize * width / SECTOR;
        let at = sector * SECTOR;
        media.cache.copy_from_slice(links.get(at..at + SECTOR).ok_or(Bad)?);
        media.cache_lba = media.fat_start_lba + sector as u64;
        links.truncate(bytes);
        Ok(Self { links, width, reserved, data: media.data_start_lba, sectors: media.sectors_per_cluster as u32 })
    }

    fn decode(link: &[u8]) -> u32 {
        if link.len() == 2 {
            u16::from_le_bytes([link[0], link[1]]) as u32
        } else {
            u32::from_le_bytes([link[0], link[1], link[2], link[3]]) & 0x0fff_ffff
        }
    }

    fn claim(
        &mut self, entry: &FatDirEntry, target: Option<&mut FatFileMap>,
    ) -> Result<(), FatError> {
        if entry.is_dir && entry.size != 0 {
            return Err(Bad);
        }
        if !entry.is_dir && entry.size == 0 {
            return if entry.first_cluster == 0 { Ok(()) } else { Err(Bad) };
        }
        let count = (!entry.is_dir).then_some(entry.size.div_ceil(self.sectors * SECTOR as u32));
        self.chain(entry.first_cluster, count, target)
    }

    fn chain(
        &mut self, mut cluster: u32, count: Option<u32>, mut target: Option<&mut FatFileMap>,
    ) -> Result<(), FatError> {
        let mut previous = 0;
        let mut n = 0;
        loop {
            if !(2..self.reserved).contains(&cluster) {
                return Err(Bad);
            }
            let at = cluster as usize * self.width;
            let link = self.links.get_mut(at..at + self.width).ok_or(Bad)?;
            let next = Self::decode(link);
            link.fill(0);
            if cluster != previous + 1 && let Some(map) = target.as_deref_mut() {
                let lba = self.data + u64::from((cluster - 2) * self.sectors);
                map.runs.try_reserve(1).map_err(|_| Io)?;
                map.runs.push(Run {
                    sector: n * self.sectors,
                    lba: u32::try_from(lba).map_err(|_| Bad)?,
                });
            }
            n += 1;
            if next >= self.reserved + 8 {
                return if count.is_none_or(|limit| n == limit) { Ok(()) } else { Err(Bad) };
            }
            if count == Some(n) {
                return Err(Bad);
            }
            previous = cluster;
            cluster = next;
        }
    }

    fn check_tree(
        &mut self, volume: &mut FatVolume<'_>, path: &str, selected: &FatDirEntry,
    ) -> Result<(), FatError> {
        // Bind the literal path while visiting every directory for chain
        // ownership. A claimed directory cluster is unique, so siblings
        // visited before the next path component cannot advance the lookup.
        let mut names = path.split('/').filter(|name| !name.is_empty()).peekable();
        let mut target_parent = None;
        let mut bound = false;
        let mut invalid = path.ends_with('/');
        let mut pending = Vec::<u32>::new();
        let mut found = false;
        let mut parent = None;
        loop {
            let mut status = Ok(());
            let component = if !bound && target_parent == parent { names.next() } else { None };
            let want_dir = names.peek().is_some();
            let mut matched = false;
            volume.visit_directory(parent, |e| {
                if status.is_err() {
                    return;
                }
                // Match the strict find_file policy, including duplicates
                // after a valid match and collisions of different kinds.
                if component.is_some_and(|name| e.name.eq_ignore_ascii_case(name)) {
                    if matched || e.is_dir != want_dir || (!want_dir && e != selected) {
                        invalid = true;
                    } else if want_dir {
                        target_parent = Some(e.first_cluster);
                    } else {
                        bound = true;
                    }
                    matched = true;
                }
                // Even a failed lookup must not change which chains are
                // checked or hide a corrupt entry in an unrelated directory.
                if e == selected && !found {
                    found = true;
                    return;
                }
                status = self.claim(e, None);
                if status.is_ok() && e.is_dir {
                    if pending.try_reserve(1).is_err() {
                        status = Err(Io);
                    } else {
                        pending.push(e.first_cluster);
                    }
                }
            })?;
            status?;
            let Some(next) = pending.pop() else { break };
            parent = Some(next);
        }
        if !found {
            return Err(FatError::NotFound);
        }
        // A clean, read-only volume has no unreachable allocated chain
        // which could otherwise contain a hidden link into the file.
        for link in self.links[2 * self.width..].chunks_exact(self.width) {
            let next = Self::decode(link);
            if next != 0 && next != self.reserved + 7 {
                return Err(Bad);
            }
        }
        if !bound || invalid {
            return Err(FatError::NotFound);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod fat32;
