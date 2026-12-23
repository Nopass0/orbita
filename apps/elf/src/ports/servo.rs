//! Decode the independent, pinned archives of a single Servo installation.
//! Only owned byte buffers cross the worker boundary. Each decoder uses its
//! normal size and dictionary limits, and publication follows catalog order.
use super::{Artifact, Store, finish_root, load_profiles, packages};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

struct Job {
    pin: Artifact,
    data: Option<Vec<u8>>,
}

// Store uses Rc for open files. The archive reader creates exactly one
// owner for each regular file, so these moves never clone file contents.
struct Layer {
    files: Vec<(String, Vec<u8>)>,
    links: BTreeMap<String, String>,
    dirs: BTreeSet<String>,
}

impl Layer {
    fn take(store: Store) -> Result<Self, String> {
        let mut files = Vec::with_capacity(store.files.len());
        for (path, data) in store.files {
            files.push((
                path,
                Rc::try_unwrap(data).map_err(|_| "shared decoded file")?,
            ));
        }
        Ok(Self {
            files,
            links: store.links,
            dirs: store.dirs,
        })
    }

    fn publish(self, target: &mut Store) {
        target.dirs.extend(self.dirs);
        for (path, link) in self.links {
            target.files.remove(&path);
            target.links.insert(path, link);
        }
        for (path, data) in self.files {
            target.insert(&path, data);
        }
    }
}

#[derive(Default)]
struct Measurements {
    verify: Duration,
    decode: Duration,
}

fn unpack(tree: &mut Store, jobs: Vec<Job>) -> Result<Measurements, String> {
    let mut time = Measurements::default();
    for Job { pin, data } in jobs {
        let start = Instant::now();
        if let Some(data) = data {
            if data.len() as u64 != pin.bytes || format!("{:x}", Sha256::digest(&data)) != pin.sha {
                return Err(format!("{}: fixture checksum mismatch", pin.id));
            }
            time.verify += start.elapsed();
            let decode = Instant::now();
            pin.unpack(tree, data.as_slice())?;
            time.decode += decode.elapsed();
        } else {
            let file = pin
                .validate(&pin.file())
                .map_err(|e| format!("{}: {e}, install required profiles first", pin.id))?;
            time.verify += start.elapsed();
            let decode = Instant::now();
            pin.unpack(tree, file)?;
            time.decode += decode.elapsed();
        }
    }
    Ok(time)
}

// Use a single split and one extra thread. A Debian XZ member is more
// expensive per compressed byte than Servo's gzip tar. Keep the two layers
// contiguous so file/link replacement follows exactly the serial path.
fn boundary(pins: &[Artifact]) -> usize {
    let weight = |p: &Artifact| p.bytes * if p.url.ends_with(".deb") { 4 } else { 1 };
    let total = pins.iter().map(weight).sum::<u64>();
    let mut left = 0;
    (1..pins.len())
        .min_by_key(|&i| {
            left += weight(&pins[i - 1]);
            total.abs_diff(left * 2)
        })
        .unwrap_or(pins.len())
}

fn decode(
    tree: &mut Store,
    mut jobs: Vec<Job>,
    split: usize,
    parallel: bool,
) -> Result<(usize, Measurements), String> {
    if split == 0 || split >= jobs.len() {
        return unpack(tree, jobs).map(|time| (1, time));
    }
    let mut rest = jobs.split_off(split);
    // Borrow the second batch only after the worker actually starts. If
    // thread creation fails (one-core system, memory pressure), the entire
    // batch is still available on the caller's stack. Always join on error.
    let (mut measured, completed) = thread::scope(|scope| {
        let handle = parallel
            .then(|| {
                thread::Builder::new()
                    .name("servo-unpack".into())
                    .stack_size(512 << 10)
                    .spawn_scoped(scope, || -> Result<_, String> {
                        let mut local = Store::default();
                        let time = unpack(&mut local, std::mem::take(&mut rest))?;
                        Ok((Layer::take(local)?, time))
                    })
                    .ok()
            })
            .flatten();
        let first = unpack(tree, jobs);
        let second = match handle {
            Some(worker) => Some(worker.join().map_err(|_| "Servo archive worker failed")??),
            None => None,
        };
        Ok::<_, String>((first?, second))
    })?;
    let (workers, second) = if let Some((layer, time)) = completed {
        layer.publish(tree);
        (2, time)
    } else {
        (1, unpack(tree, rest)?)
    };
    measured.verify += second.verify;
    measured.decode += second.decode;
    Ok((workers, measured))
}

pub(super) fn load(tree: &mut Store, profile: &str, fixture: bool) -> Result<(), String> {
    let start = Instant::now();
    let pins: Vec<_> = packages(profile).collect();
    if fixture
        && pins.iter().any(|pin| {
            let key = format!("/archives/{}", pin.id);
            tree.files
                .get(&key)
                .is_some_and(|data| Rc::strong_count(data) != 1)
        })
    {
        return load_profiles(tree, &[profile], true);
    }
    let split = boundary(&pins);
    let mut jobs = Vec::with_capacity(pins.len());
    for pin in pins {
        let data = if fixture {
            let name = format!("/archives/{}", pin.id);
            let file = tree
                .files
                .remove(&name)
                .ok_or_else(|| format!("missing {name}"))?;
            Some(Rc::try_unwrap(file).map_err(|_| "shared fixture file")?)
        } else {
            None
        };
        jobs.push(Job { pin, data });
    }
    let (workers, measured) = decode(tree, jobs, split, true)?;
    if fixture {
        println!(
            "elf: servo archives workers={workers} ms={} verify_sum_ms={} unpack_sum_ms={}",
            start.elapsed().as_millis(),
            measured.verify.as_millis(),
            measured.decode.as_millis(),
        );
    }
    finish_root(tree, profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::{io::Write, sync::OnceLock};

    fn example(index: usize) -> Job {
        static HASHES: [OnceLock<String>; 2] = [const { OnceLock::new() }; 2];
        let mut tar = vec![0u8; 1024];
        tar[..10].copy_from_slice(b"etc/config");
        tar[124..135].copy_from_slice(b"00000000001");
        tar[148..156].fill(b' ');
        tar[156] = b'0';
        let sum: u64 = tar[..512].iter().map(|&b| u64::from(b)).sum();
        tar[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
        tar[512] = index as u8;
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&tar).unwrap();
        let data = enc.finish().unwrap();
        let sha = HASHES[index].get_or_init(|| format!("{:x}", Sha256::digest(&data)));
        Job {
            pin: Artifact {
                id: "fixture",
                groups: "servo",
                bytes: data.len() as u64,
                sha,
                url: "https://example.org/fixture.tar.gz",
            },
            data: Some(data),
        }
    }

    #[test]
    fn parallel_and_unavailable_worker_keep_catalog_order_and_identical_contents() {
        for parallel in [false, true] {
            let mut store = Store::new();
            let jobs = vec![example(0), example(1)];
            let (workers, _) = decode(&mut store, jobs, 1, parallel).unwrap();
            assert_eq!(workers, if parallel { 2 } else { 1 });
            assert_eq!(store.file("/etc/config").unwrap().as_slice(), [1]);
            assert!(store.file("/etc/passwd").is_ok());
        }
        for name in ["servo", "servo-media"] {
            let pins: Vec<_> = packages(name).collect();
            let split = boundary(&pins);
            assert!(split > 0 && split < pins.len());
        }
    }

    #[test]
    fn both_halves_reject_bad_size_and_digest_and_missing_archive() {
        for index in 0..2 {
            for bad_size in [true, false] {
                let mut jobs = vec![example(0), example(1)];
                let data = jobs[index].data.as_mut().unwrap();
                if bad_size {
                    data.pop();
                } else {
                    data[3] ^= 1;
                }
                let result = decode(&mut Store::new(), jobs, 1, true);
                assert!(matches!(result, Err(error) if error.contains("checksum mismatch")));
            }
        }
        assert!(
            load(&mut Store::new(), "servo", true)
                .unwrap_err()
                .contains("missing /archives/")
        );
    }

    #[test]
    fn moved_layer_replaces_files_and_links_without_copying_file_data() {
        let mut root = Store::new();
        root.insert("/old", vec![7]);
        root.links.insert("/new".into(), "/old".into());
        let mut later = Store::default();
        later.links.insert("/old".into(), "/new".into());
        later.insert("/new", vec![8, 9]);
        let data = later.files["/new"].as_ptr();
        Layer::take(later).unwrap().publish(&mut root);
        assert!(!root.files.contains_key("/old"));
        assert!(!root.links.contains_key("/new"));
        assert_eq!(root.file("/old").unwrap().as_ptr(), data);
        assert_eq!(root.file("/new").unwrap().as_slice(), [8, 9]);
    }
}
