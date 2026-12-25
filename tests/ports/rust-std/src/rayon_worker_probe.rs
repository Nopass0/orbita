//! Deterministic useful work on both identified Rayon worker threads.
use rayon::ThreadPool;

const N: usize = 8;

fn left(row: usize, k: usize) -> u64 { ((row + 1) * (k + 2)) as u64 }
fn right(k: usize, col: usize) -> u64 { ((k + 1) + (col + 3) * (k + 2)) as u64 }

/// Verify that two different worker threads compute disjoint, complete row
/// partitions and that their assembled matrix matches a serial calculation.
/// This checks the Rayon worker contract, not scheduling on physical CPUs.
pub fn verify(pool: &ThreadPool) {
    let mut jobs = pool.broadcast(|ctx| {
        let threads = ctx.num_threads();
        assert_eq!(threads, 2);
        let index = ctx.index();
        let start = N * index / threads;
        let end = N * (index + 1) / threads;
        let mut rows = Vec::with_capacity(end - start);
        for row in start..end {
            let values = std::array::from_fn(|col| {
                (0..N).map(|k| left(row, k) * right(k, col)).sum::<u64>()
            });
            rows.push((row, values));
        }
        (index, std::thread::current().id(), start, end, rows)
    });
    jobs.sort_unstable_by_key(|job| job.0);
    assert_eq!(jobs.len(), 2);
    assert_eq!((jobs[0].0, jobs[1].0), (0, 1));
    assert_ne!(jobs[0].1, jobs[1].1);
    let mut seen = [false; N];
    let mut parallel = [[0_u64; N]; N];
    for (index, _, start, end, rows) in jobs {
        assert_eq!((start, end), (index * (N / 2), (index + 1) * (N / 2)));
        assert_eq!(rows.len(), end - start);
        for (row, values) in rows {
            assert!((start..end).contains(&row));
            assert!(!seen[row]);
            seen[row] = true;
            parallel[row] = values;
        }
    }
    assert!(seen.into_iter().all(|row| row));
    let mut serial = [[0_u64; N]; N];
    for k in 0..N {
        for (row, values) in serial.iter_mut().enumerate() {
            for (col, value) in values.iter_mut().enumerate() {
                *value += left(row, k) * right(k, col);
            }
        }
    }
    assert_eq!(parallel, serial);
    println!("libraries: Rayon two worker matrix partitions passed");
}
