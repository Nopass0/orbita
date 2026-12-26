//! Offline counterpart to scripts/qemu-network-cards.py --http-timing.
//! Exercise the real gates and HTML parsers up to the first stylesheet,
//! without a transport, layout, shell or guest scheduling delays.
use crate::{
    css::{Loaded, Sheet},
    devtools::{Cache, Network, Snapshot},
    html, net, policy,
    scripts::Session,
};
use html5ever::{driver, tendril::TendrilSink};
use scraper::{Html, HtmlTreeSink};
use std::{hint::black_box, time::Instant};
use url::Url;

const SHAPES: [&str; 3] = ["comment", "markup", "space"];
const CSS: &str = "/0123456789abcdef01234567.css";

fn fixture(shape: &str, kib: usize) -> String {
    let pad = match shape {
        "comment" => format!("<!--{}-->", "a".repeat(kib * 1024)),
        "markup" => {
            let (prefix, suffix) = ("<meta name=\"orbita-test\" content=\"", "\">");
            let content = "a".repeat(1024 - prefix.len() - suffix.len());
            format!("{prefix}{content}{suffix}").repeat(kib) + "       "
        }
        "space" => " ".repeat(kib * 1024 + 7),
        _ => unreachable!(),
    };
    format!(
        "<!doctype html><html><head><title>Orbita</title>{pad}\
         <link rel=\"stylesheet\" href=\"{CSS}\">\
         </head><body>Orbita network test</body></html>"
    )
}

// Cumulative elapsed microseconds at each boundary. Sample before
// dropping the tree to exclude time spent releasing the document.
fn time_to_stylesheet(bytes: &[u8]) -> [u128; 5] {
    let url = Url::parse("https://example.org/").unwrap();
    let mut network = Network::default();
    let mut cache = Cache::default();
    let mut snapshot = Snapshot::default();
    let meta = net::Meta::default();
    let start = Instant::now();
    let (input, _, _) = encoding_rs::UTF_8.decode(black_box(bytes));
    snapshot.source(&input);
    let decoded = start.elapsed().as_micros();
    assert!(!policy::has_meta_policy(&input));
    assert!(
        Session::open(&url, &input, &mut network, &mut cache, &meta, "UTF-8")
            .unwrap()
            .is_none()
    );
    let checked = start.elapsed().as_micros();
    let end = html::inspect_html(&input, &mut snapshot, false);
    assert_eq!(end, input.len());
    black_box(&snapshot);
    let inspected = start.elapsed().as_micros();
    let mut options = driver::ParseOpts::default();
    options.tree_builder.scripting_enabled = false;
    let tree =
        driver::parse_document(HtmlTreeSink::new(Html::new_document()), options).one(&input[..end]);
    let parsed = start.elapsed().as_micros();
    let mut elapsed = None;
    let sheet = Sheet::with_links(&tree, &url, network.viewport, true, |src, _, _, _| {
        let now = start.elapsed().as_micros();
        assert!(elapsed.replace(now).is_none());
        assert_eq!(src.path(), CSS);
        Loaded::One(None)
    });
    black_box(sheet);
    [
        decoded,
        checked,
        inspected,
        parsed,
        elapsed.expect("stylesheet was skipped"),
    ]
}

#[test]
fn stylesheet_is_discovered_after_equal_sized_html_workloads() {
    for shape in SHAPES {
        let input = fixture(shape, 768);
        assert_eq!(input.len(), 786_593);
        assert!(input[input.len() - 100..].contains(CSS));
        time_to_stylesheet(input.as_bytes());
    }
}

#[test]
#[ignore = "Run in release mode with --ignored --nocapture to print stage timings"]
fn profile_html_to_stylesheet() {
    for shape in SHAPES {
        let input = fixture(shape, 768);
        time_to_stylesheet(input.as_bytes());
        let mut columns: [Vec<u128>; 5] = Default::default();
        for _ in 0..11 {
            let sample = time_to_stylesheet(input.as_bytes());
            for (column, value) in columns.iter_mut().zip(sample) {
                column.push(value);
            }
        }
        let [source, checks, inspect, tree, css] = columns.map(|mut times| {
            times.sort_unstable();
            times[5]
        });
        println!(
            "{shape}, {} bytes, cumulative median in µs: source={source}, \
             checks={checks}, inspect={inspect}, tree={tree}, stylesheet={css}",
            input.len()
        );
    }
}
