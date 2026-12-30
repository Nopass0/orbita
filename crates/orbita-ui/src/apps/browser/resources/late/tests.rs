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
            headers: None,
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
        let key = req.key;
        r.failed(req);
        r.settle_script(key, doc.tree.index(key).map(|i| &doc.tree.nodes[i]));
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
fn waiting_classics_share_one_window_and_do_not_block_fetch_or_import() {
    let mut r = full();
    let html = "<script src=late.js></script>".repeat(SCRIPTS + 1);
    let mut doc = Document::html(&html, true).unwrap();
    let keys: alloc::vec::Vec<_> = doc
        .tree
        .nodes
        .iter()
        .filter(|node| node.script())
        .map(|node| node.key)
        .collect();
    for &key in &keys[..SCRIPTS] {
        assert!(r.queue_script(PAGE, &doc.tree.nodes[doc.tree.index(key).unwrap()]));
    }
    assert!(!r.queue_script(
        PAGE,
        &doc.tree.nodes[doc.tree.index(keys[SCRIPTS]).unwrap()]
    ));
    for &key in &keys[..WINDOW] {
        let req = r.next_dispatch().unwrap();
        assert_eq!(req.key, key);
        let url = req.url.clone();
        r.receive(&mut doc, req, 200, url, "text/javascript", b"1".to_vec());
    }
    // Verified bodies still occupy their slots while JS is busy.
    assert_eq!(r.scripts.len(), WINDOW);
    assert!(r.next_dispatch().is_none());
    get(&mut r, 9, "/api");
    r.module(PAGE, "/child.mjs");
    assert_eq!(r.next_dispatch().unwrap().role, Role::Import);
    assert_eq!(r.next_dispatch().unwrap().role, Role::Fetch);
    assert!(r.next_dispatch().is_none());
    for i in 0..WINDOW {
        let key = keys[WINDOW - 1 - i];
        r.scripts.remove(&key).unwrap();
        assert!(r.settle_script(key, doc.tree.nodes.get(doc.tree.index(key).unwrap())));
        let req = r.next_dispatch().unwrap();
        assert_eq!(req.key, keys[WINDOW + i]);
        r.failed(req);
        assert!(r.next_dispatch().is_none());
    }
    assert_eq!(r.late.scripts, SCRIPTS);
    assert_eq!(r.late.outstanding.len(), WINDOW);
}

#[test]
fn a_queued_continuation_is_still_bound_to_the_node_and_its_original_integrity() {
    let mut r = full();
    let mut html = "<script src=late.js></script>".repeat(WINDOW);
    html.push_str("<script type=module src=module.js></script>");
    html.push_str("<script src=bad.js integrity=bad></script>");
    html.push_str(
        "<script src='https://other.example.org/forbidden' crossorigin=use-credentials></script>",
    );
    html.push_str("<script src=bound.js integrity='sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0='></script>");
    let mut doc = Document::html(&html, true).unwrap();
    let mut scripts = doc.tree.nodes.iter().filter(|n| n.script());
    for _ in 0..WINDOW {
        assert!(r.queue_script(PAGE, scripts.next().unwrap()));
    }
    for _ in 0..3 {
        assert!(!r.queue_script(PAGE, scripts.next().unwrap()));
    }
    assert_eq!(r.late.scripts, WINDOW);
    let last = scripts.next().unwrap();
    assert!(r.queue_script(PAGE, last));
    let key = last.key;
    for _ in 0..WINDOW {
        let req = r.next_dispatch().unwrap();
        let released = req.key;
        r.failed(req);
        assert!(r.settle_script(released, None));
    }
    let req = r.next_dispatch().unwrap();
    assert_eq!(req.key, key);
    assert!(r.current(&doc, &req));
    let i = doc.tree.index(key).unwrap();
    doc.tree.nodes[i]
        .attrs
        .retain(|(name, _)| name != "integrity");
    assert!(!r.current(&doc, &req));
    assert!(!r.settle_script(key, Some(&doc.tree.nodes[i])));
    assert_eq!(r.late.scripts, WINDOW + 1);
}

#[test]
fn continuations_stop_on_exhaustion_revocation_realm_failure_and_navigation() {
    let html = "<script src=https://other.example.org/code.js></script>".repeat(SCRIPTS);
    let doc = Document::html(&html, true).unwrap();
    for action in 0..5 {
        let mut r = full();
        let mut nodes = doc.tree.nodes.iter().filter(|n| n.script());
        for _ in 0..WINDOW {
            assert!(r.queue_script(PAGE, nodes.next().unwrap()));
        }
        if action == 0 {
            r.classic_bytes = r.script_budget().reserve();
            r.script_bytes = r.classic_bytes + super::super::SCRIPT_BYTES;
            assert!(!r.queue_script(PAGE, nodes.next().unwrap()));
            assert_eq!(r.late.scripts, WINDOW);
            continue;
        }
        for n in nodes {
            assert!(r.queue_script(PAGE, n));
        }
        r.loading.push(Loading {
            request: r.queue.pop_front().unwrap(),
            method: "GET",
            ticket: 2,
            started: 0,
        });
        match action {
            1 => r.cancel(&mut NullSystem),
            2 => r.reconcile_async_scripts(&mut NullSystem, true),
            3 => r.restrict(
                &mut NullSystem,
                Preferences {
                    scripts: false,
                    ..Default::default()
                },
            ),
            _ => r.restrict(
                &mut NullSystem,
                Preferences {
                    external: false,
                    ..Default::default()
                },
            ),
        }
        assert!(r.next_dispatch().is_none());
        assert!(!r.busy());
        assert!(r.late.idle());
        assert_eq!(r.late.scripts, SCRIPTS);
        assert!(r.scripts.is_empty());
    }
}

#[test]
fn revoking_external_access_clears_ready_code_and_preserves_local_requests() {
    let mut r = full();
    let mut html = "<script src=https://other.example.org/code.js></script>".repeat(WINDOW);
    html.push_str("<script src=local.js></script>");
    let mut doc = Document::html(&html, true).unwrap();
    for n in doc.tree.nodes.iter().filter(|n| n.script()) {
        assert!(r.queue_script(PAGE, n));
    }
    let req = r.next_dispatch().unwrap();
    let url = req.url.clone();
    let key = req.key;
    r.receive(&mut doc, req, 200, url, "text/javascript", b"1".to_vec());
    assert!(r.scripts.contains_key(&key));
    r.restrict(
        &mut NullSystem,
        Preferences {
            scripts: true,
            external: false,
            ..Default::default()
        },
    );
    assert!(!r.scripts.contains_key(&key));
    assert!(!r.seen.contains_key(&(Role::Script, key)));
    let local = r.next_dispatch().unwrap();
    assert_eq!(local.url, format!("{PAGE}local.js"));
    assert!(r.next_dispatch().is_none());
    // A competing resource used the final byte after this request began.
    // No response in a later window gets a separate page budget.
    r.used = TOTAL;
    let key = local.key;
    let url = local.url.clone();
    r.receive(&mut doc, local, 200, url, "text/javascript", b"2".to_vec());
    assert!(!r.scripts.contains_key(&key));
    assert_eq!(r.late.scripts, WINDOW + 1);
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
            headers: None,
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
