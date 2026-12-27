use super::super::{Document, IMPORT_RESERVE, Loading, Preferences};
use super::*;
use crate::{apps::browser::script::Fetch, system::NullSystem};
use alloc::{format, string::String};

const PAGE: &str = "https://news.example.org/watch/";

fn get(r: &mut Resources, id: u32, path: &str) {
    r.fetch(
        &mut NullSystem,
        PAGE,
        Fetch::Request {
            id,
            path: path.into(),
            body: None,
            range: None,
            cors: true,
        },
    );
}

fn full() -> Resources {
    Resources {
        attempts: REQUESTS,
        reserved_imports: IMPORT_RESERVE,
        external: true,
        ..Default::default()
    }
}

#[test]
fn a_full_parser_queue_still_allows_a_chunk_an_import_and_an_api_reply() {
    let mut html = String::new();
    for i in 0..REQUESTS {
        html.push_str(&format!("<script src=start-{i}.js></script>"));
    }
    for i in 0..IMPORT_RESERVE {
        html.push_str(&format!("<link rel=modulepreload href=hint-{i}.mjs>"));
    }
    let mut doc = Document::html(&html, true).unwrap();
    let mut r = Resources::default();
    r.scan(&mut doc, PAGE, Preferences::default());
    while let Some(req) = r.next_dispatch() {
        let url = req.url.clone();
        r.receive(&mut doc, req, 200, url, "text/javascript", b"0".to_vec());
    }
    assert_eq!(r.admission_counts(), (REQUESTS, IMPORT_RESERVE));
    assert_eq!(r.scripts.len(), REQUESTS);
    r.scripts.clear();

    html.push_str("<script async src=late.js></script><img src=extra.png>");
    let mut doc = Document::html(&html, true).unwrap();
    r.scan(&mut doc, PAGE, Preferences::default());
    assert!(!r.busy());
    let n = doc
        .tree
        .nodes
        .iter()
        .find(|n| n.get("src") == "late.js")
        .unwrap();
    let key = n.key;
    assert!(r.queue_script(PAGE, n));
    assert!(!r.queue_script(PAGE, n));
    let req = r.next_dispatch().unwrap();
    let url = req.url.clone();
    r.receive(
        &mut doc,
        req,
        200,
        url,
        "application/javascript",
        b"1".to_vec(),
    );
    assert_eq!(r.scripts[&key].1, "1");

    r.module(PAGE, "hint-0.mjs");
    assert_eq!(r.imported.take().unwrap().unwrap().1, "0");
    assert!(!r.busy());
    get(&mut r, 1, "/api");
    r.module(PAGE, "new.mjs");
    let req = r.next_dispatch().unwrap();
    assert_eq!(req.role, Role::Import);
    let url = req.url.clone();
    r.receive(
        &mut doc,
        req,
        200,
        url,
        "text/javascript",
        b"export {}".to_vec(),
    );
    assert_eq!(r.imported.take().unwrap().unwrap().1, "export {}");
    let req = r.next_dispatch().unwrap();
    assert_eq!(req.role, Role::Fetch);
    let url = req.url.clone();
    r.finish_fetch(
        req,
        200,
        url,
        "text/plain".into(),
        Some(2),
        None,
        b"ok".to_vec(),
    );
    assert_eq!(r.replies.pop_front().unwrap().text, "ok");
    assert_eq!(r.admission_counts(), (REQUESTS + 2, IMPORT_RESERVE + 1));
    assert_eq!(
        r.used,
        REQUESTS + IMPORT_RESERVE + 1 + "export {}".len() + 2
    );
    assert!(!r.busy());
}

#[test]
fn cancellations_and_failures_do_not_replenish_or_share_late_tickets() {
    let mut r = full();
    for id in 1..=FETCHES as u32 {
        get(&mut r, id, "./api");
        get(&mut r, id, "./duplicate");
        assert_eq!(r.queue.len(), 1);
        r.fetch(&mut NullSystem, PAGE, Fetch::Abort(id));
    }
    get(&mut r, 100, "./over");
    assert!(r.queue.is_empty());
    assert_eq!(r.replies.pop_front().unwrap().status, 0);

    let html = "<script src=late.js></script>".repeat(SCRIPTS + 1);
    let doc = Document::html(&html, true).unwrap();
    let mut scripts = doc.tree.nodes.iter().filter(|n| n.tag == "script");
    for _ in 0..SCRIPTS {
        assert!(r.queue_script(PAGE, scripts.next().unwrap()));
        let req = r.next_dispatch().unwrap();
        r.failed(req);
    }
    let last = scripts.next().unwrap();
    assert!(!r.queue_script(PAGE, last));
    assert!(!r.seen.contains_key(&(Role::Script, last.key)));
    r.module(PAGE, "./child.mjs");
    assert_eq!(r.next_dispatch().unwrap().role, Role::Import);
    assert_eq!(
        r.admission_counts(),
        (REQUESTS + FETCHES + SCRIPTS, IMPORT_RESERVE + 1)
    );
    assert_eq!(r.attempts, REQUESTS);
}

#[test]
fn only_authorized_requests_spend_tickets_and_mime_still_applies() {
    let mut r = full();
    for path in [
        "file:///etc/keys",
        "https://127.0.0.1/",
        "http://cdn.example.org/x",
    ] {
        get(&mut r, 1, path);
        assert_eq!(r.replies.pop_front().unwrap().status, 0);
        r.module(PAGE, path);
        assert_eq!(r.imported.take(), Some(None));
    }
    r.fetch(
        &mut NullSystem,
        PAGE,
        Fetch::Request {
            id: 1,
            path: "https://cdn.example.org/api".into(),
            body: Some(orbita_web::Post::new("application/json", "{}".into()).unwrap()),
            range: None,
            cors: false,
        },
    );
    assert_eq!(r.replies.pop_front().unwrap().status, 0);
    let mut doc = Document::html(
        "<script src=file:///private></script>
         <script src=./bad.js integrity=invalid></script>
         <script src=https://cdn.example.org/chunk.js crossorigin=use-credentials></script>
         <script src=https://cdn.example.org/chunk.js></script>",
        true,
    )
    .unwrap();
    let mut scripts = doc.tree.nodes.iter().filter(|n| n.tag == "script");
    for _ in 0..3 {
        assert!(!r.queue_script(PAGE, scripts.next().unwrap()));
    }
    assert_eq!(r.admission_counts(), (REQUESTS, IMPORT_RESERVE));
    assert!(r.queue_script(PAGE, scripts.next().unwrap()));
    let req = r.next_dispatch().unwrap();
    assert!(req.anonymous);
    assert!(!req.valid_reply(PAGE, "https://elsewhere.example.org/chunk.js", true));
    let url = req.url.clone();
    r.receive(&mut doc, req, 200, url, "text/html", b"error".to_vec());
    assert!(r.scripts.is_empty());
    assert_eq!(r.failures, 1);
    get(&mut r, 2, "https://cdn.example.org/api");
    r.module(PAGE, "https://cdn.example.org/module.js");
    r.restrict(
        &mut NullSystem,
        Preferences {
            external: false,
            ..Default::default()
        },
    );
    assert!(!r.busy());
    assert_eq!(r.imported.take(), Some(None));
    assert_eq!(r.replies.pop_front().unwrap().status, 0);
    assert_eq!(r.admission_counts(), (REQUESTS + 2, IMPORT_RESERVE + 1));
}

#[test]
fn late_fetches_cannot_expand_a_full_batch_or_reset_the_byte_budget() {
    let mut r = full();
    r.attempts -= FETCHES;
    for id in 1..=FETCHES as u32 {
        get(&mut r, id, "./api");
    }
    // Both an active transfer and a reply awaiting JS still occupy a slot.
    let request = r.next_dispatch().unwrap();
    r.loading.push(Loading {
        request,
        method: "GET",
        ticket: 1,
        started: 0,
    });
    let req = r.next_dispatch().unwrap();
    let url = req.url.clone();
    r.finish_fetch(
        req,
        204,
        url,
        String::new(),
        Some(0),
        None,
        Default::default(),
    );
    get(&mut r, 100, "./extra");
    assert_eq!(r.replies.pop_back().unwrap().status, 0);
    assert_eq!(r.queue.len(), FETCHES - 2);
    assert_eq!(r.admission_counts(), (REQUESTS, IMPORT_RESERVE));
    for id in 1..=FETCHES as u32 {
        r.fetch(&mut NullSystem, PAGE, Fetch::Abort(id));
    }
    r.used = TOTAL - 1;
    get(&mut r, 101, "./api");
    let req = r.next_dispatch().unwrap();
    let url = req.url.clone();
    r.finish_fetch(
        req,
        200,
        url,
        "text/plain".into(),
        Some(2),
        None,
        b"xx".to_vec(),
    );
    assert_eq!(r.replies.pop_front().unwrap().status, 0);
    assert!(r.bodies.is_empty());
    get(&mut r, 102, "./api");
    assert_eq!(r.replies.pop_front().unwrap().status, 0);
    r.module(PAGE, "more.mjs");
    assert_eq!(r.imported.take(), Some(None));
    assert_eq!(r.admission_counts(), (REQUESTS + 1, IMPORT_RESERVE));
    assert!(!r.busy());
}
