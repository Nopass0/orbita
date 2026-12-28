//! Persistent Live profile in a preallocated FAT32 file. The firmware supplies
//! the partition bounds and a copy of its file marker. FAT, GPT and directory
//! sectors are never modified. A bank is published only after its data flush.
extern crate alloc;
use alloc::{vec, vec::Vec};
mod snapshot;
mod stream;
pub use snapshot::Snapshot;
use snapshot::{BLOCK, WrittenBlock};
pub use stream::SnapshotSource;
use stream::Stream;

/// Sector length required by this format.
pub const SECTOR: usize = 512;
/// Maximum amount of user data per bank.
pub const MAX_STATE: usize = 512 * 1024 * 1024;
const MARKER: &[u8; 16] = b"ORBITA-PERSIST-1";
const MAGIC: &[u8; 8] = b"ORBSNAP1";
type Sector = [u8; SECTOR];
type Result<T> = core::result::Result<T, &'static str>;

/// Exact, checked operations on the selected USB transport.
pub trait Device {
    /// Number of addressable logical sectors.
    fn sectors(&self) -> u32;
    /// Read whole sectors into a transfer of at most 64 KiB.
    fn read(&mut self, lba: u32, dst: &mut [u8]) -> Result<()>;
    /// Submit a write for a previously validated range. Finish with [Self::poll_complete].
    fn write(&mut self, lba: u32, src: &[u8]) -> Result<()>;
    /// Submit a cache barrier. Finish with [Self::poll_complete].
    fn flush(&mut self) -> Result<()>;
    /// Consume the status for the submitted operation, or return false while pending.
    fn poll_complete(&mut self) -> Result<bool>;
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn u16_at(b: &[u8], i: usize) -> u32 {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap()) as u32
}
fn next(value: u32) -> u32 {
    value & 0x0fff_ffff
}

/// A fixed per-installation identifier, a file size and its complement.
pub fn valid_marker(b: &Sector) -> bool {
    let n = u32_at(b, 32);
    &b[..16] == MARKER
        && b[16..32] != [0; 16]
        && (4 * 1024 * 1024..=2 * MAX_STATE as u32).contains(&n)
        && n.is_multiple_of(1024 * 1024)
        && u32_at(b, 36) == !n
        && b[40..].iter().all(|&v| v == 0)
}

/// Validated extent and last committed generation. The underlying writable
/// device is intentionally private.
pub struct Store<D> {
    dev: D,
    first: u32,
    marker: Sector,
    bank: u32,
    generation: u64,
    current: usize,
    pending: Option<Pending>,
    failed: bool,
    cached: [Vec<Option<WrittenBlock>>; 2],
    reused: usize,
}
#[derive(Clone, Copy)]
enum Stage {
    Data,
    FlushData,
    Header,
    FlushHeader,
    Verify,
}

struct Pending {
    stage: Stage,
    waiting: bool,
    snapshot: Snapshot,
    staging: Vec<u8>,
    crc: u32,
    at: usize,
    header: Sector,
    slot: usize,
}
const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut v = n as u32;
        let mut bit = 0;
        while bit < 8 {
            v = (v >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(v & 1));
            bit += 1;
        }
        table[n] = v;
        n += 1;
    }
    table
}

fn update_crc(previous: u32, bytes: &[u8]) -> u32 {
    static TABLE: [u32; 256] = crc_table();
    !bytes.iter().fold(!previous, |v, &x| {
        (v >> 8) ^ TABLE[((v as u8) ^ x) as usize]
    })
}

pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    update_crc(0, bytes)
}

impl<D: Device> Store<D> {
    /// Mount only the prepared, contiguous ORBITA.DAT file. Reject inconsistent
    /// geometry, ambiguous names and broken chains before the first write.
    pub fn mount(mut dev: D, start: u32, sectors: u32, marker: Sector) -> Result<Self> {
        if !valid_marker(&marker)
            || start == 0
            || start.checked_add(sectors).is_none_or(|s| s > dev.sectors())
        {
            return Err("USB bounds");
        }
        let mut b = [0; SECTOR];
        dev.read(start, &mut b)?;
        let spc = b[13] as u32;
        let fat = u32_at(&b, 36);
        let rsv = u16_at(&b, 14);
        let root = u32_at(&b, 44);
        let total = u32_at(&b, 32);
        if u16_at(&b, 11) != 512
            || b[16] != 2
            || rsv == 0
            || fat == 0
            || !spc.is_power_of_two()
            || spc > 128
            || u16_at(&b, 17) != 0
            || u16_at(&b, 22) != 0
            || b[510..] != [85, 170]
            || total > sectors
            || fat > total / 2
        {
            return Err("USB FAT32 geometry");
        }
        let data = rsv
            .checked_add(2 * fat)
            .filter(|n| *n < total)
            .ok_or("USB FAT overflow")?;
        let count = (total - data) / spc;
        if !(65525..=0x0fff_fff0).contains(&count)
            || count + 2 > fat.saturating_mul(128)
            || root < 2
            || root >= count + 2
        {
            return Err("USB cluster bounds");
        }
        let base = start + data;
        let mut found = None;
        // A freshly prepared volume has one root cluster. Do not follow
        // arbitrary directory links on an external volume.
        for s in 0..spc {
            dev.read(base + (root - 2) * spc + s, &mut b)?;
            for e in b.as_chunks::<32>().0 {
                if &e[..11] == b"ORBITA  DAT" {
                    if found.is_some() || e[11] & 0x19 != 0 || u32_at(e, 28) != u32_at(&marker, 32)
                    {
                        return Err("USB file attributes");
                    }
                    found = Some((u16_at(e, 20) << 16) | u16_at(e, 26));
                }
            }
        }
        let first = found.ok_or("missing ORBITA.DAT")?;
        let length = u32_at(&marker, 32) / 512;
        let end = first
            .checked_add(length.div_ceil(spc))
            .ok_or("invalid extent")?;
        if first < 2 || end > count + 2 || (first..end).contains(&root) {
            return Err("USB file bounds");
        }
        for off in [start + rsv, start + rsv + fat] {
            dev.read(off + root / 128, &mut b)?;
            if next(u32_at(&b, root as usize % 128 * 4)) < 0x0fff_fff8 {
                return Err("expanded USB root");
            }
            let mut buffer = vec![0; 32768];
            let mut s = first / 128;
            while s < end.div_ceil(128) {
                let n = (end.div_ceil(128) - s).min(64);
                dev.read(off + s, &mut buffer[..n as usize * 512])?;
                for i in (s * 128).max(first)..((s + n) * 128).min(end) {
                    let v = next(u32_at(&buffer, ((i - s * 128) * 4) as usize));
                    if (i + 1 == end && v < 0x0fff_fff8) || (i + 1 != end && v != i + 1) {
                        return Err("fragmented or damaged ORBITA.DAT");
                    }
                }
                s += n;
            }
        }
        let first = base + (first - 2) * spc;
        dev.read(first, &mut b)?;
        if b != marker {
            return Err("different USB installation");
        }
        Ok(Self {
            dev,
            first,
            marker,
            bank: (length - 1) / 2,
            generation: 0,
            current: 1,
            pending: None,
            failed: false,
            cached: [Vec::new(), Vec::new()],
            reused: 0,
        })
    }
    fn sector(&self, slot: usize) -> u32 {
        self.first + 1 + (slot as u32) * self.bank
    }
    /// Maximum byte length of one snapshot.
    pub fn limit(&self) -> usize {
        (self.bank as usize - 1) * SECTOR
    }
    /// Last committed generation, zero for a freshly prepared medium.
    pub fn revision(&self) -> u64 {
        self.generation
    }
    /// True while a new bank is being filled.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Restore the newest intact bank. Both corrupt is not a blank disk.
    pub fn load(&mut self) -> Result<Option<Vec<u8>>> {
        self.load_checked(Some)
    }

    /// Validate application-level records before accepting the new generation.
    /// A rejecting callback must leave the working state unchanged.
    pub fn load_checked<T>(
        &mut self,
        mut decode: impl FnMut(Vec<u8>) -> Option<T>,
    ) -> Result<Option<T>> {
        self.load_stream(|source| {
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(source.remaining())
                .map_err(|_| "USB state out of memory")?;
            bytes.resize(source.remaining(), 0);
            source.read_into(&mut bytes)?;
            if source.finish().is_err() {
                return Ok(None);
            }
            Ok(decode(bytes))
        })
    }

    /// Read through a bounded buffer instead of duplicating the entire state.
    /// Return Ok(None) for invalid records, Err for resource failures. A rejected
    /// generation must never have changed the working tree. Confirm the source
    /// with [SnapshotSource::finish] before publishing the decoded result.
    pub fn load_stream<T>(
        &mut self,
        mut decode: impl FnMut(&mut dyn SnapshotSource) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        if self.busy() || self.failed {
            return Err("USB unavailable");
        }
        // Loading can fail on malformed records, I/O or memory pressure.
        // Keep this mount read-only until a valid bank or blank volume is known.
        self.failed = true;
        self.cached = [Vec::new(), Vec::new()];
        let mut heads = [[0; SECTOR]; 2];
        for (i, h) in heads.iter_mut().enumerate() {
            self.dev.read(self.sector(i), h)?;
        }
        let seq = |b: &Sector| u64::from_le_bytes(b[8..16].try_into().unwrap());
        let newer = usize::from(seq(&heads[1]) > seq(&heads[0]));
        for i in [newer, 1 - newer] {
            let h = &heads[i];
            let n = u32_at(h, 16) as usize;
            if &h[..8] != MAGIC
                || seq(h) == 0
                || n == 0
                || n > self.limit()
                || h[24..40] != self.marker[16..32]
                || crc32(&h[..40]) != u32_at(h, 40)
            {
                continue;
            }
            let first = self.sector(i) + 1;
            let mut source = Stream::open(&mut self.dev, first, n, u32_at(h, 20))?;
            let state = decode(&mut source)?;
            if let Some(reason) = source.io_error {
                return Err(reason);
            }
            let Some(state) = state else { continue };
            if source.finish().is_err() {
                continue;
            }
            self.cached[i] = source.cached;
            self.current = i;
            self.generation = seq(h);
            self.failed = false;
            return Ok(Some(state));
        }
        if heads != [[0; SECTOR]; 2] {
            return Err("no intact USB snapshot");
        }
        self.failed = false;
        Ok(None)
    }
    /// Queue a snapshot. On a transport error this mount permanently refuses writes.
    pub fn begin(&mut self, bytes: Vec<u8>) -> Result<()> {
        self.begin_snapshot(Snapshot::flat(bytes)?)
    }

    /// Quantity of identical file data reused in the current or last write.
    pub fn reused_bytes(&self) -> usize {
        self.reused
    }

    /// Queue immutable file references and encoded metadata. Allocation and
    /// capacity checks complete before the first command changes a bank.
    pub fn begin_snapshot(&mut self, snapshot: Snapshot) -> Result<()> {
        if self.failed || self.busy() {
            return Err("USB unavailable");
        }
        if snapshot.is_empty() || snapshot.len() > self.limit() {
            return Err("USB snapshot too large");
        }
        let mut header = [0; SECTOR];
        header[..8].copy_from_slice(MAGIC);
        header[8..16].copy_from_slice(
            &self
                .generation
                .checked_add(1)
                .ok_or("snapshot counter exhausted")?
                .to_le_bytes(),
        );
        header[16..20].copy_from_slice(&(snapshot.len() as u32).to_le_bytes());
        header[24..40].copy_from_slice(&self.marker[16..32]);
        let mut staging = Vec::new();
        let len = if snapshot.len() >= 2 * BLOCK {
            2 * BLOCK
        } else {
            snapshot.len().min(BLOCK).next_multiple_of(SECTOR)
        };
        staging
            .try_reserve_exact(len)
            .map_err(|_| "USB snapshot allocation")?;
        staging.resize(len, 0);
        let cached = &mut self.cached[1 - self.current];
        let blocks = snapshot.len().div_ceil(BLOCK);
        cached
            .try_reserve_exact(blocks.saturating_sub(cached.len()))
            .map_err(|_| "USB snapshot allocation")?;
        cached.resize_with(blocks, || None);
        self.reused = 0;
        self.pending = Some(Pending {
            stage: Stage::Data,
            waiting: false,
            snapshot,
            staging,
            crc: 0,
            at: 0,
            header,
            slot: 1 - self.current,
        });
        Ok(())
    }
    /// Submit up to 64 KiB per call, followed by a separate commit step.
    /// Returns true once the header and data are both on the device.
    pub fn step(&mut self) -> Result<bool> {
        if self.failed {
            return Err("USB failed");
        }
        let Some(mut p) = self.pending.take() else {
            return Ok(true);
        };
        let start = self.sector(p.slot);
        self.failed = true;
        if p.at == 0 {
            let mut b = [0; SECTOR];
            self.dev.read(self.first, &mut b)?;
            if b != self.marker {
                return Err("USB identity changed");
            }
        }
        // Submit each command just once. Poll its status on subsequent ticks
        // before advancing, even when the device takes seconds to drain.
        let done = loop {
            if p.waiting {
                if !self.dev.poll_complete()? {
                    break false;
                }
                p.waiting = false;
                if matches!(p.stage, Stage::Data | Stage::FlushData) {
                    break false;
                }
            }
            p.stage = match p.stage {
                Stage::Data => {
                    let len = p.snapshot.len();
                    let first = p.at;
                    let mut send = 0;
                    // Coalesce two adjacent dirty 32 KiB blocks into one
                    // BOT command. Never overwrite an already valid block.
                    loop {
                        let size = (len - p.at).min(BLOCK).next_multiple_of(SECTOR);
                        let block = &mut p.staging[send..send + size];
                        let cached = &mut self.cached[p.slot][p.at / BLOCK];
                        let reused = p.snapshot.fill(p.at, block, &mut p.crc, cached);
                        p.at += size;
                        if reused {
                            self.reused += size;
                            break;
                        }
                        send += size;
                        if p.at >= len || send >= p.staging.len() {
                            break;
                        }
                    }
                    if send != 0 {
                        self.dev
                            .write(start + 1 + (first / SECTOR) as u32, &p.staging[..send])?;
                    }
                    if p.at >= len {
                        p.header[20..24].copy_from_slice(&p.crc.to_le_bytes());
                        let crc = crc32(&p.header[..40]);
                        p.header[40..44].copy_from_slice(&crc.to_le_bytes());
                        p.stage = Stage::FlushData;
                    }
                    // Keep long runs of cached data bounded per tick. A skipped
                    // block has no outstanding status to poll.
                    if send == 0 {
                        if p.at.is_multiple_of(BLOCK * 64) {
                            break false;
                        }
                        continue;
                    }
                    p.stage
                }
                Stage::FlushData => {
                    self.dev.flush()?;
                    Stage::Header
                }
                Stage::Header => {
                    self.dev.write(start, &p.header)?;
                    Stage::FlushHeader
                }
                Stage::FlushHeader => {
                    self.dev.flush()?;
                    Stage::Verify
                }
                Stage::Verify => {
                    let mut b = [0; SECTOR];
                    self.dev.read(start, &mut b)?;
                    if b != p.header {
                        return Err("USB verification failed");
                    }
                    self.current = p.slot;
                    self.generation += 1;
                    break true;
                }
            };
            p.waiting = true;
        };
        if !done {
            self.pending = Some(p);
        }
        self.failed = false;
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    const START: u32 = 2048;
    const FAT: u32 = START + 32;
    const FAT_SECTORS: u32 = 600;
    const DATA: u32 = FAT + 2 * FAT_SECTORS;
    const FIRST: u32 = DATA + 2;
    const SIZE: u32 = 4 * 1024 * 1024;

    #[derive(Default)]
    struct Sparse {
        sectors: BTreeMap<u32, Sector>,
        writes: Vec<u32>,
        sizes: Vec<usize>,
        flushed: usize,
        refuse_flush: bool,
        delay: usize,
    }
    impl Device for Sparse {
        fn sectors(&self) -> u32 {
            100000
        }
        fn read(&mut self, lba: u32, dst: &mut [u8]) -> Result<()> {
            assert!(dst.len() <= 65536);
            for (i, s) in dst.chunks_mut(512).enumerate() {
                s.copy_from_slice(self.sectors.get(&(lba + i as u32)).unwrap_or(&[0; 512]));
            }
            Ok(())
        }
        fn write(&mut self, lba: u32, src: &[u8]) -> Result<()> {
            assert!(src.len() <= 65536);
            self.sizes.push(src.len());
            for (i, s) in src.chunks(512).enumerate() {
                let l = lba + i as u32;
                assert!(
                    l > FIRST && l < FIRST + SIZE / 512,
                    "write outside ORBITA.DAT"
                );
                self.writes.push(l);
                self.sectors.insert(l, s.try_into().unwrap());
            }
            Ok(())
        }
        fn poll_complete(&mut self) -> Result<bool> {
            if self.delay == 0 {
                return Ok(true);
            }
            self.delay -= 1;
            Ok(false)
        }
        fn flush(&mut self) -> Result<()> {
            self.flushed += 1;
            if self.refuse_flush {
                Err("power lost")
            } else {
                Ok(())
            }
        }
    }
    fn marker() -> Sector {
        let mut m = [0u8; 512];
        m[..16].copy_from_slice(MARKER);
        m[16] = 3;
        m[32..36].copy_from_slice(&SIZE.to_le_bytes());
        m[36..40].copy_from_slice(&(!SIZE).to_le_bytes());
        m
    }
    fn disk() -> Sparse {
        let mut d = Sparse::default();
        let mut b = [0; 512];
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 1;
        b[14] = 32;
        b[16] = 2;
        b[32..36].copy_from_slice(&70000u32.to_le_bytes());
        b[36..40].copy_from_slice(&FAT_SECTORS.to_le_bytes());
        b[44] = 2;
        b[510..].copy_from_slice(&[85, 170]);
        d.sectors.insert(START, b);
        let mut root = [0; 512];
        root[..11].copy_from_slice(b"ORBITA  DAT");
        root[26] = 4;
        root[28..32].copy_from_slice(&SIZE.to_le_bytes());
        d.sectors.insert(DATA, root);
        for off in [FAT, FAT + FAT_SECTORS] {
            for c in 2..(4 + SIZE / 512) {
                let b = d.sectors.entry(off + c / 128).or_insert([0; 512]);
                let i = (c % 128 * 4) as usize;
                let v = if c <= 3 || c == 3 + SIZE / 512 {
                    0x0fff_ffff
                } else {
                    c + 1
                };
                b[i..i + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        d.sectors.insert(FIRST, marker());
        d
    }
    fn mount(d: Sparse) -> Store<Sparse> {
        Store::mount(d, START, 70000, marker()).unwrap()
    }
    fn save(s: &mut Store<Sparse>, v: u8) {
        s.begin(vec![v; 40000]).unwrap();
        assert!(!s.step().unwrap());
        assert!(!s.step().unwrap());
        assert!(s.step().unwrap());
    }
    #[test]
    fn slow_status_cannot_duplicate_or_publish_an_unconfirmed_header() {
        let mut s = mount(disk());
        s.begin(vec![5; 100]).unwrap();
        s.dev.delay = 2;
        for _ in 0..3 {
            assert!(!s.step().unwrap());
            assert_eq!((s.dev.writes.len(), s.dev.flushed), (1, 0));
        }
        s.dev.delay = 2;
        for _ in 0..2 {
            assert!(!s.step().unwrap());
            assert_eq!((s.dev.writes.len(), s.dev.flushed), (1, 1));
            assert_eq!(s.revision(), 0);
        }
        assert!(s.step().unwrap());
        assert_eq!(s.revision(), 1);
        assert_eq!((s.dev.writes.len(), s.dev.flushed), (2, 2));
        assert_eq!(mount(s.dev).load().unwrap().unwrap(), vec![5; 100]);
    }
    #[test]
    fn invalid_record_with_valid_crc_uses_previous_bank() {
        let mut s = mount(disk());
        save(&mut s, 4);
        save(&mut s, 5);
        let mut s = mount(s.dev);
        assert_eq!(
            s.load_checked(|bytes| (bytes[0] == 4).then_some(bytes[0]))
                .unwrap(),
            Some(4)
        );
        assert_eq!(s.revision(), 1);
    }
    #[test]
    fn publication_alternates_with_two_barriers_and_falls_back_on_corruption() {
        let mut s = mount(disk());
        assert!(s.load().unwrap().is_none());
        save(&mut s, 11);
        save(&mut s, 22);
        assert_eq!(s.dev.flushed, 4);
        let mut s = mount(s.dev);
        assert_eq!(s.load().unwrap().unwrap(), vec![22; 40000]);
        let newest = s.sector(s.current) + 1;
        s.dev.sectors.get_mut(&newest).unwrap()[1] ^= 1;
        let mut s = mount(s.dev);
        assert_eq!(s.load().unwrap().unwrap(), vec![11; 40000]);
        assert_eq!(s.revision(), 1);
    }
    #[test]
    fn first_flush_failure_keeps_last_commit_and_poisoned_transport_cannot_write() {
        let mut s = mount(disk());
        save(&mut s, 1);
        s.begin(vec![2; 100]).unwrap();
        s.step().unwrap();
        s.dev.refuse_flush = true;
        assert!(s.step().is_err());
        assert!(s.begin(vec![3]).is_err());
        let mut s = mount(s.dev);
        assert_eq!(s.load().unwrap().unwrap(), vec![1; 40000]);
    }
    #[test]
    fn rejects_fat_mismatch_hostile_geometry_and_wrong_installation() {
        for (sector, offset) in [
            (START, 11),
            (START, 36),
            (START, 510),
            (DATA, 26),
            (FAT, 16),
            (FAT + FAT_SECTORS, 16),
            (FIRST, 16),
        ] {
            let mut d = disk();
            d.sectors.get_mut(&sector).unwrap()[offset] ^= 1;
            assert!(Store::mount(d, START, 70000, marker()).is_err());
        }
        assert!(Store::mount(disk(), u32::MAX, 70000, marker()).is_err());
        let mut s = mount(disk());
        s.dev.sectors.get_mut(&FIRST).unwrap()[16] ^= 1;
        s.begin(vec![1]).unwrap();
        assert!(s.step().is_err());
        assert!(s.dev.writes.is_empty());
    }
    #[test]
    fn original_and_expanded_marker_sizes_share_the_same_wire_format() {
        for mib in [4u32, 128, 129, 256, 1024, 1025, 2048] {
            let mut m = marker();
            let size = mib * 1024 * 1024;
            m[32..36].copy_from_slice(&size.to_le_bytes());
            m[36..40].copy_from_slice(&(!size).to_le_bytes());
            assert_eq!(valid_marker(&m), mib <= 1024);
            m[36] ^= 1;
            assert!(!valid_marker(&m));
        }
    }

    #[test]
    fn allocation_failure_does_not_select_or_overwrite_an_older_bank() {
        let mut s = mount(disk());
        save(&mut s, 3);
        save(&mut s, 4);
        let mut s = mount(s.dev);
        let mut calls = 0;
        let result = s.load_stream::<()>(|_| {
            calls += 1;
            Err("USB state out of memory")
        });
        assert_eq!(result, Err("USB state out of memory"));
        assert_eq!(calls, 1);
        assert!(s.begin(vec![0; 512]).is_err());
        let mut s = mount(s.dev);
        assert_eq!(s.load().unwrap().unwrap(), vec![4; 40000]);
    }

    #[test]
    fn missing_factory_resource_protects_an_intact_bank_but_bad_crc_still_falls_back() {
        use crate::{BlockSize, FsCapabilities, MemoryVolume, Profile, VolumeId};
        let volume = || {
            MemoryVolume::new(
                VolumeId(1),
                BlockSize(512),
                2048,
                FsCapabilities {
                    block_size: BlockSize(512),
                    features: &[],
                },
            )
        };
        let mut store = mount(disk());
        let mut old = volume();
        let first = Profile::capture(&old)
            .encode(&old, &[1], store.limit())
            .unwrap();
        old.create_file_path("/a-factory", &[7; 8192]).unwrap();
        let factory = Profile::capture(&old);
        // The missing reference comes before a second transport buffer.
        old.create_file_path("/z-private", &vec![9; 70000]).unwrap();
        let latest = factory.encode(&old, &[2], store.limit()).unwrap();
        for bytes in [first, latest.clone()] {
            store.begin(bytes).unwrap();
            while !store.step().unwrap() {}
        }
        let body = store.sector(store.current) + 1;
        let mut media = store.dev;
        media.writes.clear();
        media.flushed = 0;
        let mut store = mount(media);
        let mut fs = volume();
        fs.create_file_path("/present", b"initial").unwrap();
        let profile = Profile::capture(&fs);
        let decode = |bytes: &[u8]| bytes.first().copied();
        let result = store.load_stream(|source| {
            profile.restore_bank(&mut fs, source, decode, |_| panic!("unexpected fallback"))
        });
        assert_eq!(result, Err("missing Live resource"));
        assert_eq!(fs.read_file_path("/present").unwrap(), b"initial");
        assert!(store.begin(vec![3]).is_err());
        assert!(store.dev.writes.is_empty());
        assert_eq!(store.dev.flushed, 0);
        let mut check = mount(store.dev);
        assert_eq!(check.load().unwrap(), Some(latest));

        let mut media = check.dev;
        media.sectors.get_mut(&(body + 128)).unwrap()[0] ^= 1;
        let mut store = mount(media);
        let mut rejected = Vec::new();
        let result = store.load_stream(|source| {
            profile.restore_bank(&mut fs, source, decode, |e| rejected.push(e))
        });
        assert_eq!(result, Ok(Some(1)));
        assert_eq!(store.revision(), 1);
        assert_eq!(rejected, ["USB checksum mismatch"]);
    }

    #[test]
    fn a_verified_restore_primes_only_the_bank_that_was_read() {
        let mut s = mount(disk());
        s.begin(vec![0x2a; 3 * BLOCK]).unwrap();
        while !s.step().unwrap() {}
        let mut s = mount(s.dev);
        let data = s
            .load_stream(|reader| reader.read_file(reader.remaining()).map(Some))
            .unwrap()
            .unwrap();
        for expected in [0, 3 * BLOCK] {
            let mut snap = Snapshot::default();
            snap.share(&data).unwrap();
            s.begin_snapshot(snap).unwrap();
            while !s.step().unwrap() {}
            assert_eq!(s.reused_bytes(), expected);
        }
        assert_eq!(s.load().unwrap().unwrap(), *data);
    }

    #[test]
    fn adjacent_dirty_blocks_share_one_command_and_an_odd_tail_is_padded() {
        let mut store = mount(disk());
        let body = vec![0x4a; BLOCK * 4 + 1];
        store.begin(body.clone()).unwrap();
        while !store.step().unwrap() {}
        assert_eq!(store.dev.sizes, [65536, 65536, 512, 512]);
        assert_eq!(store.load().unwrap().unwrap(), body);
    }

    #[test]
    fn warm_banks_reuse_only_unchanged_file_blocks_and_keep_both_barriers() {
        use alloc::sync::Arc;
        let mut s = mount(disk());
        let mut file = Arc::new(vec![0x56; BLOCK * 5 + 31]);
        for generation in 1..=4u8 {
            if generation == 4 {
                Arc::make_mut(&mut file)[BLOCK] ^= 1;
            }
            let mut snapshot = Snapshot::default();
            snapshot.extend(&[generation; 81]).unwrap();
            snapshot.share(&file).unwrap();
            snapshot.extend(b"tail").unwrap();
            s.dev.writes.clear();
            s.begin_snapshot(snapshot).unwrap();
            while !s.step().unwrap() {}
            assert_eq!(s.revision(), u64::from(generation));
            let reused = if generation == 3 { 4 * BLOCK } else { 0 };
            assert_eq!(s.reused_bytes(), reused);
            assert_eq!(s.dev.flushed, generation as usize * 2);
            assert_eq!(
                s.dev.writes.len(),
                (81 + file.len() + 4).div_ceil(SECTOR) + 1 - reused / SECTOR
            );
        }
        let mut s = mount(s.dev);
        let bytes = s.load().unwrap().unwrap();
        assert_eq!(&bytes[..81], &[4; 81]);
        assert_eq!(&bytes[81..81 + file.len()], file.as_slice());
        assert_eq!(&bytes[81 + file.len()..], b"tail");
    }

    #[test]
    fn full_disk_cannot_overwrite_either_existing_bank() {
        let mut s = mount(disk());
        assert!(s.begin(vec![1; s.limit() + 1]).is_err());
        assert!(s.dev.writes.is_empty());
        s.dev.sectors.insert(FIRST + 1, [0xff; 512]);
        assert!(s.load().is_err());
    }
}
