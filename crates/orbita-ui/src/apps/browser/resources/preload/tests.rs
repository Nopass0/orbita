use super::*;
use crate::apps::browser::{document::Document, profile::Preferences};
use alloc::format;

const BASE: &str = "https://news.example.org/stories/";
const A: &str = "https://news.example.org/stories/one.mjs";

fn page(html: &str, prefs: Preferences) -> (Resources, Document) {
    let mut r = Resources::default();
    let mut d = Document::html(html, true).unwrap();
    r.scan(&mut d, BASE, prefs);
    (r, d)
}

#[test]
fn only_an_active_script_can_displace_a_module_hint() {
    let (mut r, mut d) = page(
        r#"<link rel=modulepreload href=one.mjs>
           <link rel=modulepreload href=two.mjs>
           <script nomodule src=./one.mjs></script>
           <script type=module src=./two.mjs></script>"#,
        Preferences::default(),
    );
    assert_eq!((r.attempts, r.reserved_imports, r.queue.len()), (1, 1, 2));
    let entry = r.queue.pop_front().unwrap();
    assert_eq!(entry.role, Role::Script);
    assert!(!entry.classic(&d));
    assert!(entry.url.ends_with("/two.mjs"));
    assert!(!r.blocking());
    let hint = r.queue.pop_front().unwrap();
    assert!(r.preloads.pending(&hint));
    assert_eq!(hint.url, A);
    r.receive(&mut d, hint, 200, A.into(), "text/javascript", b"export {}".to_vec());
    assert!(r.scripts.is_empty());
    r.module(BASE, "./one.mjs");
    assert_eq!(r.imported.take(), Some(Some((A.into(), "export {}".into()))));
    assert!(!r.busy());
}

#[test]
fn hints_neither_execute_nor_reply_to_the_wrong_import() {
    let (mut r, mut d) = page(
        r#"<link rel=modulepreload href=one.mjs>
           <link rel="MODULEPRELOAD" href="./one.mjs">
           <link rel=modulepreload href=two.mjs>"#,
        Preferences::default(),
    );
    assert_eq!(r.queue.len(), 2);
    assert_eq!(r.reserved_imports, 2);
    assert!(!r.blocking());
    let first = r.queue.pop_front().unwrap();
    let second = r.queue.pop_front().unwrap();
    r.module(BASE, "./two.mjs");
    assert!(r.queue.is_empty());
    assert!(r.imported.is_none());
    let js = b"export default 9";
    let final_url = "https://news.example.org/v2/one.mjs";
    r.receive(
        &mut d,
        first,
        200,
        final_url.into(),
        "text/javascript",
        js.to_vec(),
    );
    assert!(r.imported.is_none());
    assert!(r.scripts.is_empty());
    let charge = r.script_bytes;
    assert_eq!(charge, js.len());
    r.failed(second);
    assert_eq!(r.imported.take(), Some(None));
    r.module(BASE, A);
    let (url, text) = r.imported.take().unwrap().unwrap();
    assert_eq!(url, final_url);
    assert_eq!(text.as_bytes(), js);
    assert_eq!(r.script_bytes, charge);
    assert!(r.queue.is_empty());
    assert!(r.preloads.0.is_empty());
}

#[test]
fn waiting_import_takes_priority_and_retains_integrity() {
    let (mut r, _) = page(
        r#"<link rel=modulepreload href=two.mjs>
        <link rel=modulepreload href=one.mjs integrity=sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=>"#,
        Preferences::default(),
    );
    r.module(BASE, A);
    let first = r.queue.pop_front().unwrap();
    assert_eq!(first.url, A);
    assert!(first.integrity.is_some());
    assert_eq!(r.queue.len(), 1);
    r.failed(first);
    assert_eq!(r.imported.take(), Some(None));
    assert_eq!(r.reserved_imports, 2);
}

#[test]
fn untrusted_and_inert_hints_do_not_open_connections() {
    let html = r#"<link rel=modulepreload href=file:///bar>
        <link rel=modulepreload href="https://elsewhere.test/a.js">
        <link rel=modulepreload href=/bad.js crossorigin=use-credentials>
        <link rel=modulepreload as=image href=p.png>
        <link rel=modulepreload type=text/html href=h>
        <link rel=modulepreload href=off disabled>
        <link rel=modulepreload media=print href=p>
        <template><link rel=modulepreload href=inside></template>
        <link rel=modulepreload href=one.mjs>"#;
    let (r, _) = page(
        html,
        Preferences {
            external: false,
            ..Default::default()
        },
    );
    assert_eq!(r.queue.len(), 1);
    assert_eq!(r.queue[0].url, A);
    let (r, _) = page(
        html,
        Preferences {
            scripts: false,
            ..Default::default()
        },
    );
    assert!(!r.busy());
    assert_eq!(r.reserved_imports, 0);
}

#[test]
fn denied_mime_and_revocation_cannot_publish_or_reuse_a_foreign_body() {
    let (mut r, mut d) = page(
        r#"<link rel=modulepreload href=one.mjs><link rel=modulepreload href=https://static.example.org/lib.js>"#,
        Preferences {
            external: true,
            ..Default::default()
        },
    );
    assert_eq!(r.queue.len(), 2);
    let first = r.queue.pop_front().unwrap();
    r.receive(
        &mut d,
        first,
        200,
        A.into(),
        "text/html",
        b"<p>oops".to_vec(),
    );
    assert!(r.imported.is_none());
    r.module(BASE, A);
    assert_eq!(r.imported.take(), Some(None));
    let second = r.queue.pop_front().unwrap();
    assert!(second.anonymous);
    let cdn = second.url.clone();
    r.receive(
        &mut d,
        second,
        200,
        cdn.clone(),
        "text/javascript",
        b"export default 4".to_vec(),
    );
    assert!(!r.foreign_scripts);
    assert_eq!(r.preloads.0.len(), 1);
    r.restrict(
        &mut crate::system::NullSystem,
        Preferences {
            external: false,
            ..Default::default()
        },
    );
    assert!(r.preloads.0.is_empty());
    r.module(BASE, &cdn);
    assert_eq!(r.imported.take(), Some(None));
}

#[test]
fn hint_budget_cannot_consume_all_ordinary_slots() {
    let mut markup = String::new();
    for n in 0..90 {
        markup.push_str(&format!("<link rel=modulepreload href=part{n}.mjs>"));
    }
    let (mut r, _) = page(&markup, Preferences::default());
    assert_eq!(r.queue.len(), HINTS);
    assert_eq!(r.reserved_imports, IMPORT_RESERVE);
    assert_eq!(r.attempts, 0);
    // A hint that becomes an import does not consume a second entry.
    r.module(BASE, "part12.mjs");
    assert_eq!(r.attempts, 0);
    r.module(BASE, "/explicit.js");
    assert_eq!(r.queue.front().unwrap().key, 0);
    assert_eq!(r.attempts, 1);
    r.cancel(&mut crate::system::NullSystem);
    assert!(!r.busy());
    assert!(r.preloads.0.is_empty());
    r.module(BASE, A);
    assert_eq!(r.imported.take(), Some(None));
}

#[test]
fn speculative_modules_yield_to_a_logo_without_blocking_real_imports() {
    use super::super::{Loading, PARALLEL};
    let mut markup = String::new();
    for n in 0..12 {
        markup.push_str(&format!("<link rel=modulepreload href=part{n}.mjs>"));
    }
    markup.push_str("<img src=logo.png><img src=hero.jpg>");
    let (mut r, _) = page(&markup, Preferences::default());
    for _ in 0..PARALLEL - 2 {
        let request = r.next_dispatch().unwrap();
        assert!(r.preloads.pending(&request));
        r.loading.push(Loading {
            ticket: 1,
            method: "GET",
            started: 0,
            request,
        });
    }
    assert!(r.next_dispatch().unwrap().url.ends_with("/logo.png"));
    r.module(BASE, "./part11.mjs");
    let import = r.next_dispatch().unwrap();
    assert!(import.url.ends_with("/part11.mjs"));
    assert!(!r.preloads.pending(&import));
    assert!(r.next_dispatch().unwrap().url.ends_with("/hero.jpg"));
    assert!(r.next_dispatch().is_some());
}
