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
fn detached_content_can_be_changed_and_reattached_in_a_later_task() {
    let old = Tree::parse(&format!(
        "<body><main>{}</main><article id='item'><b id='title'>old</b><i>keep me</i></article></body>",
        "<br>".repeat(99)
    )).unwrap();
    let mut setup = Batch::default();
    initial::queue(&mut setup, &old, ENV).unwrap();
    let mut realm = Realm::new([2; 64]).unwrap();
    let mut run = |text: &str, mode| {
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
