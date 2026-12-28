//! More than one JS mailbox, with the last target near the end. The
//! test uses the real isolated JS reactor and Rust's native DOM validator.
use super::super::{Batch, Change, Tree, initial};
use alloc::{format, string::String};
use core::task::Poll;
use orbita_js::{MESSAGE_BYTES, Mode, Realm};

const ENV: &str = r#"["https://example.org/",[390,810,false,true,false,"en"],[],0,true]"#;

fn run(tree: &Tree, js: &str) -> String {
    let mut setup = Batch::default();
    initial::queue(&mut setup, tree, ENV).unwrap();
    let mut realm = Realm::new([32; 64])
        .unwrap()
        .with_initial_document(tree.nodes.len());
    let mut steps = 0;
    let mut evaluate = |text: &str, mode| {
        let mut result = realm.start(text, mode, 1_780_000_000_000);
        loop {
            steps += 1;
            if let Poll::Ready(status) = result {
                return status.unwrap();
            }
            result = realm.resume(1_780_000_000_000);
        }
    };
    evaluate("", Mode::Browser);
    for text in setup.initial_messages() {
        assert!(text.len() <= MESSAGE_BYTES);
        evaluate(text, Mode::Message);
    }
    evaluate(js, Mode::Script);
    evaluate("[2]", Mode::Message);
    let result = evaluate("__orbita.flush()", Mode::Value);
    assert!(steps < 1024, "simple lookup took {steps} steps");
    result
}

#[test]
fn lazy_documents_cross_mailbox_boundaries_and_reuse_intact_subtrees() {
    let entry =
        "<i class='repeated' data-info='same payload repeated on this very large page'></i>\n";
    let html = format!(
        "<body><header id='start'></header><main>{}</main><article id='last'><a id='next' class='end' href='/ok'>next</a></article></body>",
        entry.repeat(5400)
    );
    let doc = Tree::parse(&html).unwrap();
    assert!(doc.snapshot().is_err());
    assert!(doc.nodes.len() > 10000);
    let raw = run(
        &doc,
        r##"
        const inert=document.implementation.createHTMLDocument();
        const shadow=inert.body.attachShadow({mode:"open"});
        const sheet=new CSSStyleSheet();
        shadow.adoptedStyleSheets=[sheet];
        sheet.replaceSync("i {color:red}");
        shadow.innerHTML="<style>b {color:blue}</style><slot></slot>";
        shadow.styleSheets[0].insertRule("p {color:red}");
        const link=document.querySelector("a[href]");
        if(link!==document.getElementById("next") || link!==window.next ||
           link!==document.querySelector(".end") ||
           link.parentElement!==document.querySelector("article") ||
           link.parentElement.firstChild!==link || link.textContent!=="next" ||
           link.href!=="https://example.org/ok" || !document.body.contains(link) ||
           document.querySelector("main").querySelector(".end")!==null)
            throw Error("identity or scope");
        link.setAttribute("id","changed");
        link.classList.add("updated");
        if(document.getElementById("next") || link!==document.getElementById("changed") ||
           document.querySelectorAll(".updated").length!==1) throw Error("stale index");
        const p=document.createElement("p");
        p.id="extra";
        p.textContent="ready";
        document.body.appendChild(p);
        if (document.querySelector("#extra")!==p ||
            document.querySelectorAll("main").length!==1 ||
            document.querySelectorAll("article").length!==1)
            throw Error("insert");
    "##,
    );
    assert!(raw.len() < 4096, "unobserved subtree leaked into message");
    let mut change = Change::decode(&raw).unwrap();
    let result = doc.splice(&change.splice.take().unwrap()).unwrap();
    assert_eq!(result.nodes.len(), doc.nodes.len() + 2);
    assert_eq!(result.nodes.last().unwrap().text, "ready");
    assert_eq!(
        result
            .nodes
            .iter()
            .filter(|n| n.get("id") == "changed")
            .count(),
        1
    );
    assert_eq!(
        result
            .nodes
            .iter()
            .filter(|n| n.get("class") == "repeated")
            .count(),
        5400
    );
}

#[test]
fn packed_document_sheets_publish_current_rules_without_copying_the_body() {
    let entry =
        "<i class='repeated' data-info='same payload repeated on this very large page'></i>\n";
    let doc = Tree::parse(&format!(
        "<head><style>i {{color:green}}</style></head><body><main>{}</main></body>",
        entry.repeat(5400)
    ))
    .unwrap();
    assert!(doc.snapshot().is_err());
    let raw = run(
        &doc,
        r#"
        const inline=document.head.firstChild;
        inline.sheet.insertRule("p {color:blue}");
        const theme=new CSSStyleSheet({media:"screen"});
        theme.replaceSync("a {color:red}");
        document.adoptedStyleSheets=[theme];
        if(inline.textContent!=="i {color:green}" || document.head.childNodes.length!==1)
            throw Error("CSSOM must not change light DOM");
        "#,
    );
    assert!(raw.len() < 1024);
    let change = Change::decode(&raw).unwrap();
    assert_eq!(change.errors, 0);
    let tree = doc.splice(change.splice.as_deref().unwrap()).unwrap();
    assert_eq!(tree.nodes.len(), doc.nodes.len() + 1);
    let mut styles = tree.nodes.iter().filter(|n| n.tag == "style");
    let inline = styles.next().unwrap();
    let adopted = styles.next().unwrap();
    assert_eq!(inline.text, "p {color:blue}\ni {color:green}");
    assert_eq!(adopted.text, "a {color:red}");
    assert_eq!(adopted.get("media"), "screen");
    assert_eq!(tree.nodes[adopted.parent].tag, "head");
    assert_ne!(inline.key, adopted.key);
    assert!(styles.next().is_none());
}

#[test]
fn packed_ids_reparenting_and_svg_are_consistent_with_the_eager_path() {
    let html = format!(
        "<body><main>{}</main><div id='a'><svg><circle id='dot'></circle></svg></div><span id='dup'>a</span><span id='dup'>b</span></body>",
        "<p>test</p>".repeat(90)
    );
    let old = Tree::parse(&html).unwrap();
    let raw = run(
        &old,
        r#"
        const x=document.getElementById("dup"), a=document.getElementById("a");
        const circle=document.getElementById("dot");
        if(!(circle instanceof SVGElement) || !a.contains(circle) ||
           x.textContent!=="a" || document.querySelectorAll("[id=dup]").length!==2)
            throw Error("index");
        document.body.insertBefore(circle,a);
        if(a.contains(circle)||circle.parentElement!==document.body) throw Error("stale parent");
        x.remove();
        if(document.getElementById("dup").textContent!=="b")throw Error("duplicate");
    "#,
    );
    let change = Change::decode(&raw).unwrap();
    let tree = old.splice(change.splice.as_deref().unwrap()).unwrap();
    assert_eq!(
        tree.nodes.iter().filter(|n| n.get("id") == "dup").count(),
        1
    );
    assert_eq!(
        tree.nodes
            .iter()
            .find(|n| n.get("id") == "dot")
            .unwrap()
            .parent,
        tree.body
    );
}

#[test]
fn packed_adoption_rebuilds_returning_subtrees_and_drops_hidden_video() {
    let old = Tree::parse(&format!(
        "<body><main>{}</main><p>old</p><video></video></body>",
        "<br>".repeat(99)
    ))
    .unwrap();
    let raw = run(
        &old,
        r#"
        const other=document.implementation.createHTMLDocument();
        const video=document.querySelector("video"), p=document.querySelector("p");
        other.body.append(video,p);
        video.src=URL.createObjectURL(new MediaSource());
        video.requestVideoFrameCallback(()=>{});
        p.innerHTML="<b>fresh</b>";
        document.body.append(p);
        "#,
    );
    let change = Change::decode(&raw).unwrap();
    assert!(change.source.is_none() && change.video_watch.is_empty());
    let tree = old.splice(change.splice.as_deref().unwrap()).unwrap();
    assert_eq!(tree.contents(tree.body), "fresh");
    assert!(!tree.nodes.iter().any(|n| n.tag == "video"));
}

fn packed_page(tree: &Tree) -> impl FnMut(&str, Mode) -> String {
    let mut setup = Batch::default();
    initial::queue(&mut setup, tree, ENV).unwrap();
    let mut realm = Realm::new([2; 64])
        .unwrap()
        .with_initial_document(tree.nodes.len());
    let mut run = move |text: &str, mode| {
        let mut next = realm.start(text, mode, 0);
        loop {
            match next {
                Poll::Ready(result) => return result.unwrap(),
                Poll::Pending => next = realm.resume(0),
            }
        }
    };
    run("", Mode::Browser);
    for text in setup.initial_messages() {
        run(text, Mode::Message);
    }
    run
}

#[test]
fn packed_shadow_hosts_keep_unrelated_branches_and_restore_unassigned_nodes() {
    let entry =
        "<i class='repeated' data-info='same payload repeated on this very large page'></i>\n";
    let old = Tree::parse(&format!(
        "<body><main>{}</main><section><div id='target'><span id='label'>old</span>\
         <video id='clip' slot='missing'></video></div></section></body>",
        entry.repeat(5400)
    ))
    .unwrap();
    assert!(old.snapshot().is_err());
    let mut eval = packed_page(&old);
    eval("[2]", Mode::Message);
    let mut publish = |tree: &Tree, script: &str| {
        eval(script, Mode::Script);
        let raw = eval("__orbita.flush()", Mode::Value);
        assert!(raw.len() < 1024);
        let change = Change::decode(&raw).unwrap();
        assert_eq!(change.errors, 0);
        assert!(change.source.is_none() && change.video_watch.is_empty());
        tree.splice(change.splice.as_deref().unwrap()).unwrap()
    };
    let shown = publish(
        &old,
        r#"
        const host=document.getElementById("target"), label=document.getElementById("label");
        const root=host.attachShadow({mode:"open"});
        root.innerHTML="<slot>empty</slot>";
        const clip=document.getElementById("clip");
        clip.src=URL.createObjectURL(new MediaSource());
        clip.requestVideoFrameCallback(()=>{});
        "#,
    );
    assert!(
        shown
            .nodes
            .iter()
            .any(|n| n.host && n.get("id") == "target")
    );
    assert!(
        shown
            .nodes
            .iter()
            .any(|n| n.assigned && n.get("id") == "label")
    );
    assert!(!shown.nodes.iter().any(|n| n.tag == "video"));
    let hidden = publish(&shown, "label.slot='other'");
    assert!(!hidden.nodes.iter().any(|n| n.get("id") == "label"));
    assert!(hidden.nodes.iter().any(|n| n.text == "empty"));
    let restored = publish(
        &hidden,
        r#"
        if(label!==document.getElementById("label") || label.assignedSlot)
            throw Error("lost light node");
        label.firstChild.data="changed";
        document.body.append(label);
        "#,
    );
    let label = restored
        .nodes
        .iter()
        .find(|n| n.get("id") == "label")
        .unwrap();
    assert_eq!(label.parent, restored.body);
    assert!(!label.assigned);
    assert_eq!(restored.nodes.last().unwrap().text, "changed");
}

#[test]
fn detached_content_can_be_changed_and_reattached_in_a_later_task() {
    let old = Tree::parse(&format!(
        "<body><main>{}</main><article id='item'><b id='title'>old</b><i>keep me</i></article></body>",
        "<br>".repeat(99)
    )).unwrap();
    let mut run = packed_page(&old);
    run(
        "const card=document.getElementById('item'); card.remove()",
        Mode::Script,
    );
    run("[2]", Mode::Message);
    let changes = Change::decode(&run("__orbita.flush()", Mode::Value)).unwrap();
    let empty = old.splice(changes.splice.as_deref().unwrap()).unwrap();
    assert!(!empty.nodes.iter().any(|n| n.get("id") == "title"));
    run(
        r#"
        if (document.getElementById('title') || card.isConnected) throw Error("still on page");
        const title = card.querySelector('b');
        title.textContent='new';
        document.body.append(card);
        if (document.getElementById('title')!==title || !title.isConnected)
            throw Error("stale selector");
    "#,
        Mode::Script,
    );
    let changes = Change::decode(&run("__orbita.flush()", Mode::Value)).unwrap();
    let restored = empty.splice(changes.splice.as_deref().unwrap()).unwrap();
    assert_eq!(old.nodes.len(), restored.nodes.len());
    assert!(restored.nodes.iter().any(|n| n.text == "new"));
    assert!(restored.nodes.iter().any(|n| n.text == "keep me"));
}

#[test]
fn key_listeners_query_compound_selectors_without_expanding_unrelated_subtrees() {
    let tree = Tree::parse(&format!(
        "<body><main>{}</main><section class='panel card' id='release 1'>\
         <form class='choice' id='entry' data-kind='day'></form></section>\
         <section id='other'></section></body>",
        "<i class='repeat'></i>\n".repeat(5300)
    ))
    .unwrap();
    assert!(tree.nodes.len() > 10000);
    let packet = run(
        &tree,
        r##"
        const panel=document.querySelector("section.panel");
        const entry=document.getElementById("entry");
        const other=document.getElementById("other");
        if (document.querySelector(".panel:target .choice") || document.querySelector(":target"))
            throw Error("empty fragment");
        location.hash="release%201";
        let found=0;
        document.addEventListener("keydown",()=>{
            if(document.querySelector(".panel:target .choice")===entry &&
               document.querySelector(".panel:target")===panel &&
               document.querySelectorAll("main + .panel > [data-kind='day']").length===1 &&
               document.querySelector("section.card > form.choice")===entry &&
               document.querySelectorAll(":target").length===1 &&
               document.querySelector("main").querySelector(":target")===null) found++;
        });
        for(let i=0;i<3;i++) document.dispatchEvent(new KeyboardEvent("keydown",{key:"PageDown"}));
        if(found!==3) throw Error("dispatch");
        history.pushState(null,"","#other");
        if(!panel.matches(":target") || other.matches(":target")) throw Error("pushState");
        entry.classList.remove("choice");
        if(document.querySelector(".panel:target .choice")) throw Error("stale class");
        other.appendChild(entry);
        if(document.querySelector(".panel > form.choice") ||
           document.querySelector("#other > form[data-kind]")!==entry) throw Error("reordered");
        location.hash="";
        if(document.querySelector(":target")) throw Error("cleared");
        "##,
    );
    let change = Change::decode(&packet).unwrap();
    assert_eq!(change.errors, 0);
    assert!(packet.len() < 4096);
}

#[test]
fn sparse_edits_preserve_other_indexes_and_live_token_checks() {
    for rows in [0, 24, 256, 2_600] {
        let html = format!(
            "<body><section>{}</section><p id='probe' data-kind='зима лето'>я</p></body>",
            "<div><i class='entry' data-row='item'>Мир</i></div>\n".repeat(rows)
        );
        let tree = Tree::parse(&html).unwrap();
        if rows == 2_600 {
            assert!(tree.nodes.len() > 10_000);
        }
        run(
            &tree,
            &format!(
                r##"
                const probe=document.getElementById("probe"), row=probe.previousElementSibling;
                const stable=document.querySelectorAll("[data-row]");
                probe.setAttribute("aria-checked","true");
                if(stable.length!=={rows} || probe.textContent!=="я" ||
                   !probe.matches('[data-kind~="зима"]') ||
                   probe.matches('[data-kind~="зима лето"]') ||
                   probe.matches('[data-kind~="има"]'))
                    throw Error("token bounds");
                const selector='[data-row~="item"]';
                probe.setAttribute("data-row","item");
                probe.className="entry";
                probe.id="renamed";
                if(!probe.matches(selector) || probe.closest(selector)!==probe ||
                   document.querySelectorAll("[data-row]").length!=={rows}+1 ||
                   document.querySelectorAll(".entry").length!=={rows}+1 ||
                   document.querySelector("#renamed")!==probe || stable.length!=={rows})
                    throw Error("membership edit");
                probe.removeAttribute("data-row");
                probe.className="different";
                if(probe.closest(selector) || document.querySelectorAll("[data-row]").length!=={rows} ||
                   document.querySelectorAll(".entry").length!=={rows}) throw Error("removed member");
                if({rows}) {{
                    const last=stable[{rows}-1];
                    if(last.textContent!=="Мир" || last.closest("section")!==row ||
                       last.closest("body>section")!==row) throw Error("nested record");
                    last.removeAttribute("data-row");
                    if(row.querySelectorAll("[data-row]").length!=={rows}-1 || stable.length!=={rows})
                        throw Error("nested edit");
                }}
                for(let i=0;i<70;i++) probe.setAttribute("data-key-"+i,"x");
                if(document.querySelector('[data-key-69="x"]')!==probe)
                    throw Error("eviction");
                "##
            ),
        );
    }
}

#[test]
fn broad_indexed_queries_and_comma_chains_fit_one_short_script() {
    let html = format!(
        "<body><main>{}</main><span id='last'>done</span></body>",
        "<i class='repeat' data-row='item'></i>\n".repeat(5400)
    );
    let doc = Tree::parse(&html).unwrap();
    assert!(doc.nodes.len() >= 10_800);
    let raw = run(
        &doc,
        r##"
        const tags=document.getElementsByTagName("I");
        const classes=document.getElementsByClassName("repeat");
        if(!(tags instanceof HTMLCollection) || tags.length!==5400 ||
           classes.length!==tags.length || tags.item(5399)!==classes[5399])
           throw Error("indexed collection");
        for(let i=0;i<10;i++) {
            const all=document.querySelectorAll("[data-row]");
            if(!(all instanceof NodeList) || all.length!==5400 ||
               all[3]!==tags[3] || all.item(5400)!==null) throw Error("snapshot");
        }
        const group="span, main > .missing";
        if(document.querySelectorAll(group).length!==1 ||
           document.querySelector(group)!==document.getElementById("last"))
           throw Error("group");
        const nodes=document.querySelectorAll(".repeat");
        if(!(3 in nodes) || 5400 in nodes || nodes.values().next().value!==tags[0] ||
           nodes.at(-1)!==tags[5399] || nodes.slice(5396).length!==4)
           throw Error("indexed operations");
        "##,
    );
    assert!(raw.len() < 1024);
}

#[test]
fn live_named_collections_and_static_queries_keep_distinct_membership_and_order() {
    for n in [3, 80] {
        let html = format!(
            "<body><main>{}</main><section><i id='spare'></i></section></body>",
            "<i class='row alias'></i>".repeat(n)
        );
        let doc = Tree::parse(&html).unwrap();
        run(
            &doc,
            &format!(
                r##"
            const root=document.querySelector("main");
            const live=root.getElementsByClassName("row");
            const rows=root.getElementsByTagName("i");
            const fixed=root.querySelectorAll("i, .alias, [class]");
            const spare=document.getElementById("spare"), first=fixed[0];
            if(live.length!=={n} || rows.length!=={n} || fixed.length!=={n} ||
                fixed[0]!==live[0] || document.getElementsByTagName("i.row").length ||
                document.getElementsByClassName("   ").length)
                throw Error("initial membership");
            first.className="was-row";
            if(live.length!=={n}-1 || rows.length!=={n} || fixed[0]!==first)
                throw Error("class edit");
            spare.className="row alias literal.dot";
            root.prepend(spare);
            if(rows[0]!==spare || rows.length!=={n}+1 ||
                live.namedItem("spare")!==spare || live[0]!==spare ||
                root.getElementsByClassName("literal.dot")[0]!==spare ||
                root.getElementsByClassName("alias row").length!=={n} ||
                fixed.length!=={n} || fixed.item(0)!==first)
                throw Error("moved node");
            first.remove();
            if(fixed[0]!==first || first.parentNode!==null || rows.length!=={n} ||
                [...live][0]!==spare || root.querySelectorAll("i, .row").length!=={n})
                throw Error("removal");
        "##
            ),
        );
    }
}

#[test]
fn selector_union_preserves_full_predicates_and_falls_back_for_unindexed_alternatives() {
    let html = format!(
        "<body><main>{}</main><section id='last'><p data-mark='x'>tail</p></section></body>",
        "<input class='entry' name='value'>".repeat(80)
    );
    let doc = Tree::parse(&html).unwrap();
    run(
        &doc,
        r##"
        const root=document.querySelector("main");
        const entries=document.querySelectorAll("input, [name], .entry");
        const all=document.getElementsByTagName("*");
        if(entries.length!==80 || root.getElementsByTagName("*").length!==80 ||
           all.length!==document.querySelectorAll("*").length ||
           all.item(0)!==document.documentElement) throw Error("union");
        if(root.querySelectorAll("section > input, p[data-mark]").length ||
           document.querySelectorAll("section > input, p[data-mark='x']").length!==1 ||
           document.querySelector("section, main")!==root ||
           document.querySelectorAll(":is(main,section),p").length!==3)
            throw Error("predicate");
        const row=entries.item(9);
        row.className="changed";
        if(document.querySelectorAll(".entry, .changed")[9]!==row ||
           document.querySelectorAll(".entry, .absent").length!==79) throw Error("edit");
    "##,
    );
}

/// Costs are per read. A fresh realm avoids reusing wrappers materialized
/// by a previous selector. The native parser and initial DOM messages are
/// deliberately outside the measured interval. Reuse this test with an
/// older matching bootstrap to inspect timeouts without relaxing limits.
#[test]
#[ignore = "host measurement, see docs/browser-performance.md"]
fn profile_indexed_dom_reads() {
    extern crate std;
    use std::time::Instant;
    let html = format!(
        "<body><main>{}</main><span id='last'>done</span></body>",
        "<i class='repeat' data-row='item'></i>\n".repeat(5400)
    );
    let doc = Tree::parse(&html).unwrap();
    let mut setup = Batch::default();
    initial::queue(&mut setup, &doc, ENV).unwrap();
    for sample in 1..=3 {
        for (label, script, expected) in [
            ("id", "document.getElementById('last').localName", "span"),
            ("tag", "document.getElementsByTagName('i').length", "5400"),
            (
                "class",
                "document.getElementsByClassName('repeat').length",
                "5400",
            ),
            (
                "attribute",
                "document.querySelectorAll('[data-row]').length",
                "5400",
            ),
            (
                "group",
                "document.querySelectorAll('span, main > .missing').length",
                "1",
            ),
            (
                "repeat",
                "(()=>{let n=0;for(let i=0;i<10;i++)n+=document.querySelectorAll('i').length;return n})()",
                "54000",
            ),
        ] {
            let mut realm = Realm::new([32; 64])
                .unwrap()
                .with_initial_document(doc.nodes.len());
            let mut evaluate = |source: &str, mode| {
                let mut result = realm.start(source, mode, 1_780_000_000_000);
                let mut slices = 1;
                loop {
                    if let Poll::Ready(status) = result {
                        return (slices, status);
                    }
                    slices += 1;
                    result = realm.resume(1_780_000_000_000);
                }
            };
            evaluate("", Mode::Browser).1.unwrap();
            for packet in setup.initial_messages() {
                evaluate(packet, Mode::Message).1.unwrap();
            }
            let start = Instant::now();
            let (slices, status) = evaluate(script, Mode::Value);
            let us = start.elapsed().as_micros();
            std::println!(
                "DOM_READ nodes={} sample={sample} case={label} slices={slices} us={us} result={status:?}",
                doc.nodes.len()
            );
            if let Ok(value) = status {
                assert_eq!(value, expected);
            }
        }
    }
}
