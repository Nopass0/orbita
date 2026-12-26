//! Exercise upstream library code using the same workload on a host and Orbita.
use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc};
use clap::{Arg, Command, value_parser};
use itertools::Itertools;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[path = "../rayon_worker_probe.rs"]
mod rayon_worker_probe;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Report {
    timestamp: DateTime<Utc>,
    samples: Vec<u64>,
}

fn parse_count(value: &str) -> Result<u32, clap::Error> {
    let args = Command::new("orbita-report")
        .arg(
            Arg::new("samples")
                .long("samples")
                .required(true)
                .value_parser(value_parser!(u32).range(1..=4096)),
        )
        .try_get_matches_from(["orbita-report", "--samples", value])?;
    Ok(*args.get_one::<u32>("samples").unwrap())
}

fn verify(path: &std::path::Path) {
    let count = parse_count("1024").unwrap();
    assert!(parse_count("0").is_err());
    assert!(parse_count("4097").is_err());
    let date = DateTime::parse_from_rfc3339("2024-02-29T23:30:00Z").unwrap();
    let local = date.with_timezone(&FixedOffset::east_opt(5 * 3600).unwrap());
    assert_eq!((local.month(), local.day(), local.hour()), (3, 1, 4));
    let timestamp = Utc::now();
    assert!(timestamp.year() >= 2020);
    println!("libraries: Clap argument validation and Chrono UTC passed");

    let report = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .stack_size(128 * 1024)
        .build_scoped(
            |worker| worker.run(),
            |pool| {
                let ids = pool.broadcast(|_| std::thread::current().id());
                assert_eq!(ids.len(), 2);
                assert_ne!(ids[0], ids[1]);
                rayon_worker_probe::verify(pool);
                let samples = pool.install(|| {
                    (1..=count)
                        .into_par_iter()
                        .map(|x| u64::from(x).pow(2))
                        .collect::<Vec<_>>()
                });
                Report { timestamp, samples }
            },
        )
        .unwrap();
    assert_eq!(report.samples.iter().sum::<u64>(), 358_438_400);
    assert!(report.samples.iter().tuple_windows().all(|(a, b)| a < b));
    println!("libraries: Rayon workers and Itertools windows passed");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(2)
        .thread_stack_size(128 * 1024)
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            tx.send(serde_json::to_vec(&report).unwrap()).unwrap();
            report
        });
        let data = tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .unwrap()
            .unwrap();
        tokio::fs::write(path, &data).await.unwrap();
        let bytes = tokio::fs::read(path).await.unwrap();
        tokio::fs::remove_file(path).await.unwrap();
        let decoded: Report = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded, task.await.unwrap());
    });
    drop(runtime);
    println!("libraries: Tokio workers, timer, channel, filesystem and Serde passed");
}

fn main() {
    #[cfg(target_os = "orbita")]
    let started = orbita_sdk::sys::time::now_ms();
    verify(std::path::Path::new("/home/stdlib-report.json"));
    #[cfg(target_os = "orbita")]
    assert!(orbita_sdk::sys::time::now_ms() >= started);
}

#[test]
fn native_library_workload() {
    let temp = std::env::temp_dir().join(format!("orbita-report-{}.json", std::process::id()));
    verify(&temp);
    assert!(!temp.exists());
}
