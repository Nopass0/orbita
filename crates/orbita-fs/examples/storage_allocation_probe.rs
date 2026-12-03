//! Measures OrbitaFS free-space queries and small-file churn on a RAM disk.

use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};
use std::{hint::black_box, time::Instant};

/// In-memory device; the benchmark excludes physical storage latency.
struct RamDisk(Vec<[u8; SECTOR]>);

impl SectorDevice for RamDisk {
    /// Copies sector `lba` into `out`, returning false outside the disk.
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        let Some(data) = self.0.get(lba as usize) else {
            return false;
        };
        *out = *data;
        true
    }

    /// Copies `data` into sector `lba`, returning false outside the disk.
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        let Some(out) = self.0.get_mut(lba as usize) else {
            return false;
        };
        *out = *data;
        true
    }
}

/// Runs fixed workloads and checks payload and free-space accounting.
fn main() {
    let blocks = 65_536;
    let mut disk = RamDisk(vec![[0; SECTOR]; blocks]);
    OrbitaDiskFs::format(&mut disk, blocks as u32).unwrap();
    let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
    let filler = vec![0x42; 504 * 24_000];
    assert!(fs.write_file(&mut disk, "filler", &filler));
    drop(filler);
    let free = fs.free_blocks_count();

    let queries: u32 = 50_000;
    let start = Instant::now();
    let mut sum = 0u64;
    for _ in 0..queries {
        sum += u64::from(black_box(&fs).free_blocks_count());
    }
    let query_ns = start.elapsed().as_secs_f64() * 1e9 / f64::from(queries);
    assert_eq!(sum, u64::from(queries) * u64::from(free));

    let rounds: u32 = 400;
    let start = Instant::now();
    for _ in 0..rounds {
        assert!(fs.write_file(&mut disk, "scratch", b"orbita"));
        assert_eq!(
            fs.read_file(&mut disk, "scratch").as_deref(),
            Some(&b"orbita"[..])
        );
        assert!(fs.delete_file(&mut disk, "scratch"));
    }
    let round_ns = start.elapsed().as_nanos() / u128::from(rounds);
    assert_eq!(fs.free_blocks_count(), free);
    println!("RAM disk: {blocks} sectors, 24000 sectors occupied by a fixture");
    println!("free={free} query_mean_ns={query_ns:.2} small_file_cycle_mean_ns={round_ns}");
}
