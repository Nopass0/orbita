//! Explicit, offline replay of a public document and its captured assets.
//! No outbound connections, module fallback, response or script text logging.
use super::*;
use orbita_web::{Address, BrowserRequest};
use std::{env, fs, path::Path, sync::OnceLock, time::Instant};

pub(super) fn micros() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_micros() as u64
}

#[derive(Default)]
pub(super) struct Site {
    files: BTreeMap<String, (&'static str, Vec<u8>)>,
}

impl Site {
    pub(super) fn approve(&self, url: &str, req: BrowserRequest<'_>) -> bool {
        let page = match req {
            BrowserRequest::Asset(page, id) if id != 0 => page,
            BrowserRequest::ClassicScript { document, anonymous: false, .. } => document,
            BrowserRequest::Resource(page) => page,
            _ => return false,
        };
        self.files.contains_key(url)
            && Address::parse(page).is_some_and(|owner| {
                Address::parse(url).is_some_and(|dest| owner.same_origin(&dest))
            })
    }

    pub(super) fn respond(&self, url: String) -> HttpProgress {
        let (kind, body) = self.files.get(&url).expect("unvalidated replay resource");
        HttpProgress::Complete {
            url,
            status: 200,
            content_type: String::from(*kind),
            wire_length: Some(body.len()),
            body: body.clone(),
            content_range: None,
        }
    }
}

fn measure(mut sys: Broker, entry: &str, body: Vec<u8>, width: u32) -> String {
    let mut tab = Tab::blank(1);
    tab.history[0] = String::from(entry);
    tab.address = TextEdit::new(entry);
    tab.prefs.record = false;
    tab.prefs.scripts = true;
    let mut ui = Ui::new();
    ui.touch = width < 620;
    micros();
    let begin = Instant::now();
    tab.accept(body, "text/html").expect("invalid HTML");
    for tick in 0..12000 {
        tab.session.now = 10 + tick * 20;
        if tick == 0 || (tab.document.needs_layout() && !tab.resources.waiting_for_styles()) {
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
            ui.p.end_frame();
        }
        tab.poll(&mut sys);
        assert_eq!(tab.session.fault, None);
        if !tab.session.starting() && tab.session.initial_cost.calls[7] != 0 {
            break;
        }
    }
    let first = begin.elapsed().as_micros();
    frame(&mut tab, &mut sys, &mut ui, width, None, false);
    ui.p.end_frame();
    let profile = tab.session.initial_cost;
    assert!(profile.calls[3] + profile.calls[4] > 0, "no script ran");
    assert!(profile.calls[7] > 0, "no initial DOM publication");
    let [a, b, c, d, e, f, g, h] = profile.calls;
    let [i, j, k, l, m, n, o, p] = profile.us;
    std::println!(
        "web-online: js-cost 1 {a} {b} {c} {d} {e} {f} {g} {h} {i} {j} {k} {l} {m} {n} {o} {p}"
    );
    std::println!(
        "JS_PROFILE width={} publish_us={} workers={} nodes={} boxes={} errors={}",
        width,
        first,
        sys.workers,
        tab.document.tree.nodes.len(),
        tab.document.boxes.len(),
        tab.session.errors
    );
    assert_eq!(tab.session.errors, 0);
    tab.document.title.clone()
}

#[test]
fn many_classic_scripts_share_one_initial_budget_and_keep_source_order() {
    let mut sys = Broker::default();
    let mut site = Site::default();
    let mut html = String::from("<title>waiting</title><main>Library test</main>");
    // Synthetic bodies match a 47-file request fan-out with two large
    // bundles. The final DOM mutation proves the scripts actually ran.
    for i in 0..47 {
        let target = match i {
            0 => 1_809_726,
            1 => 1_258_673,
            _ => 32_803,
        };
        let name = alloc::format!("part-{i}.js");
        let mut code = alloc::format!(
            "if((globalThis.count||0)!=={i})throw Error('order');globalThis.count={};",
            i + 1
        );
        if i == 46 {
            code.push_str("document.title='Ready '+count;");
        }
        code.push_str("/*");
        code.push_str(&"x".repeat(target - code.len() - 2));
        code.push_str("*/");
        site.files.insert(
            alloc::format!("https://example.test/{name}"),
            ("application/x-javascript", code.into_bytes()),
        );
        html.push_str(&alloc::format!("<script src='/{name}'></script>"));
    }
    sys.replay = Some(site);
    assert_eq!(
        measure(sys, "https://example.test/", html.into_bytes(), 480),
        "Ready 47"
    );
}

#[test]
fn inline_startup_produces_only_counts_and_worker_durations() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    sys.replay = Some(Site::default());
    measure(sys,"https://example.test/bench",b"<body><p>Speed</p><script>document.querySelector('p').textContent='Ready'</script></body>".to_vec(),390);
}

#[test]
#[ignore = "requires a public, locally captured site, see docs/browser-performance.md"]
fn local_script_costs() {
    let _slot = JS_SLOT.lock().unwrap();
    let root = env::var_os("ORBITA_JS_CAPTURE").expect("missing ORBITA_JS_CAPTURE");
    let root = Path::new(&root);
    let read = |name: &str, limit: u64| {
        let path = root.join(name);
        let meta = fs::symlink_metadata(&path).expect("missing captured file");
        assert!(meta.is_file() && meta.len() <= limit);
        fs::read(path).expect("unreadable file")
    };
    let urls: Vec<String> =
        serde_json::from_slice(&read("urls.json", 262144)).expect("invalid URL list");
    assert!((1..=96).contains(&urls.len()));
    let main = Address::parse(&urls[0]).expect("invalid entry");
    assert!(main.secure());
    let mut site = Site::default();
    let mut total = 0;
    for (index, url) in urls.iter().enumerate().skip(1) {
        let url = Address::parse(url).expect("invalid address");
        assert!(
            main.same_origin(&url),
            "a captured resource must belong to the document origin"
        );
        let path = url.target().split('?').next().unwrap_or("");
        let mime = match path.rsplit('.').next() {
            Some("js" | "mjs") => "application/javascript",
            Some("css") => "text/css",
            Some("svg") => "image/svg+xml",
            Some("json") => "application/json",
            _ => continue,
        };
        let cap = match path.rsplit('.').next() {
            Some("js") => orbita_js::BUNDLE_BYTES as u64,
            Some("css") => 4 * 1024 * 1024,
            _ => orbita_js::MESSAGE_BYTES as u64,
        };
        let bytes = read(&alloc::format!("{index}"), cap);
        total += bytes.len();
        assert!(total <= 8 * 1024 * 1024);
        assert!(
            site.files
                .insert(url.into_string(), (mime, bytes))
                .is_none()
        );
    }
    let width = env::var("ORBITA_JS_WIDTH").map_or(480, |v| v.parse().unwrap());
    assert!((320..=1920).contains(&width));
    let mut sys = Broker::default();
    sys.replay = Some(site);
    measure(sys, main.as_str(), read("0", 1024 * 1024), width);
}

#[cfg(all(target_os = "linux", not(feature = "quickjs")))]
#[test]
fn v8_runs_sixteen_ordered_additions_after_full_parser_queue() {
    ordered_additions(16);
}

#[cfg(all(target_os = "linux", not(feature = "quickjs")))]
#[test]
fn v8_runs_two_windows_after_full_parser_queue_with_live_timers() {
    ordered_additions(32);
}

#[cfg(all(target_os = "linux", not(feature = "quickjs")))]
fn ordered_additions(count: usize) {
    let title = alloc::format!("Loaded {count}");
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut site = Site::default();
    site.files.insert(
        "https://example.test/site.css".into(),
        ("text/css", b"main{color:#234}".to_vec()),
    );
    let mut html =
        String::from("<html><head><title>Waiting</title><link rel=stylesheet href=/site.css>");
    html.push_str(&"<script>globalThis.inlines=(globalThis.inlines||0)+1;</script>".repeat(11));
    for i in 0..109 {
        let name = alloc::format!("part-{i}.js");
        let body = b"globalThis.parts=(globalThis.parts||0)+1;";
        site.files.insert(
            alloc::format!("https://example.test/{name}"),
            ("text/javascript", body.to_vec()),
        );
        html.push_str(&alloc::format!("<script src='/{name}'></script>"));
    }
    for i in 0..count {
        let body = alloc::format!("if(globalThis.received++!=={i}) throw Error('order');");
        site.files.insert(
            alloc::format!("https://example.test/follow-{i}.js"),
            ("text/javascript", body.into_bytes()),
        );
    }
    html.push_str(
        &r#"</head><body><main>Queue</main><script>
        if(inlines!==11||parts!==109)throw Error("missing dependency");
        globalThis.received=0;
        globalThis.loads=0;
        const expected=SCRIPT_COUNT;
        let during=false;
        function pulse() {
            if(loads>0 && loads<expected) during=true;
            if(loads<expected) setTimeout(pulse,4);
        }
        if(expected>16) setTimeout(pulse,4);
        for(let i=0;i<expected;i++) {
            const tag=document.createElement("script");
            tag.async=false;
            tag.setAttribute("src","/follow-"+i+".js");
            tag.onload=()=>{
                if(loads++!==i)throw Error("load sequence");
                if(loads===expected&&received===expected) {
                    if(expected>16&&!during)throw Error("timer starved");
                    document.title="Loaded "+loads;
                }
            };
            document.head.appendChild(tag);
        }
        </script></body></html>"#
            .replace("SCRIPT_COUNT", &alloc::format!("{count}")),
    );
    let mut sys = Broker {
        replay: Some(site),
        ..Default::default()
    };
    let mut tab = start(&html);
    let mut ui = Ui::new();
    for tick in 0..1200 {
        tab.session.now = 10 + tick * 20;
        if tick == 0 || (tab.document.needs_layout() && !tab.resources.waiting_for_styles()) {
            frame(&mut tab, &mut sys, &mut ui, 900, None, false);
            ui.p.end_frame();
        }
        tab.poll(&mut sys);
        assert_eq!(tab.session.fault, None);
        if tab.document.title == title {
            break;
        }
    }
    assert_eq!(sys.requests.len(), 110 + count);
    assert_eq!(sys.script_origins.len(), 1);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, title);
    assert_eq!(tab.session.initial_v8_errors(), Some([0, 0, 0, 121, 0, 0]));
    assert_eq!(
        tab.session.late_v8_counts(),
        Some([
            count as u32,
            0,
            0,
            0,
            0,
            0,
            count as u32,
            count as u32,
            0,
            0
        ])
    );
}
