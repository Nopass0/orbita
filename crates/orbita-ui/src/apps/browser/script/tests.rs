use alloc::string::String;
use core::task::Poll;
use orbita_js::{Mode, Realm};

mod codec_profile;
mod dom_budget;
mod large;
mod messages;
mod performance;
mod request_refusals;
mod warehouse;

#[test]
fn dom_in_quickjs_has_no_host_bindings_and_receives_only_a_snapshot() {
    let mut realm = Realm::new([0x65; 64]).unwrap();
    let mut eval = |s: &str, mode: Mode| -> String {
        let mut p = realm.start(s, mode, 1_700_000_000_000);
        let mut n = 1;
        while p.is_pending() {
            p = realm.resume(1_700_000_000_000);
            n += 1;
        }
        let Poll::Ready(result) = p else {
            unreachable!()
        };
        assert!(
            result.is_ok(),
            "script of {} bytes after {n} slices: {result:?}",
            s.len()
        );
        result.unwrap()
    };
    eval("", Mode::Browser);
    eval(
        r##"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"button",[["id","tap"]],""]],"https://example.org/",[900,600,false,false,false,"en"],[],0]"##,
        Mode::Message,
    );
    eval(
        r##"document.querySelector("#tap").onclick=async event=>{
        const title=document.createElement("h2");
        title.innerHTML="<em>Hello</em> <strong data-user='you'>you</strong>";
        document.body.append(title);
        await Promise.resolve();
        title.classList.toggle("active");
        title.style.backgroundColor="#884422";
        document.title=title.querySelector("strong[data-user]").dataset.user;
        event.target.textContent="done";
    };"##,
        Mode::Script,
    );
    eval("[2]", Mode::Message);
    eval(
        r#"[3,20,null,null,["click",4,null,null,2,3],null]"#,
        Mode::Message,
    );
    let msg = eval("__orbita.flush()", Mode::Value);
    let value: serde_json::Value = serde_json::from_str(&msg).unwrap();
    let tree = super::super::dom::Tree::replace(value[0].as_array().unwrap()).unwrap();
    assert_eq!(tree.title(), "you");
    assert_eq!(tree.contents(tree.body), "doneHello you");
    assert_eq!(value[7], 0);
    assert_eq!(
        eval(
            "[typeof process,typeof os,typeof require,typeof std].join(',')",
            Mode::Value
        ),
        "undefined,undefined,undefined,undefined"
    );
}

#[test]
fn field_notes_site_executes_with_bounded_slices() {
    use super::super::dom::Tree;
    use alloc::format;
    let tree = Tree::parse(include_str!(
        "../../../../../../scripts/fixtures/web/index.html"
    ))
    .unwrap();
    let rows = tree.snapshot().unwrap();
    let mut q = Realm::new([0x23; 64]).unwrap();
    let mount =
        format!(r#"[0,{rows},"http://10.0.2.2:51109/",[900,520,true,false,false,"ru"],[],17000]"#);
    let mut counts = [0usize; 6];
    let mut last = String::new();
    for (i, (code, mode)) in [
        ("", Mode::Browser),
        ("http://10.0.2.2:51109/garden.js", Mode::Base),
        (mount.as_str(), Mode::Message),
        (
            include_str!("../../../../../../scripts/fixtures/web/garden.js"),
            Mode::Module,
        ),
        ("[2]", Mode::Message),
        ("__orbita.flush()", Mode::Value),
    ]
    .iter()
    .enumerate()
    {
        let mut result = q.start(code, *mode, 1_700_000_000_000);
        counts[i] += 1;
        while result.is_pending() {
            if let Some(url) = q.requested_module() {
                assert_eq!(url, "http://10.0.2.2:51109/preact.mjs");
                q.supply_module(
                    url.into(),
                    include_str!(
                        "../../../../../../scripts/fixtures/web/vendor/preact-11.3.0/preact.mjs"
                    )
                    .into(),
                )
                .unwrap();
            }
            result = q.resume(1_700_000_000_000);
            counts[i] += 1;
        }
        let Poll::Ready(result) = result else {
            unreachable!()
        };
        assert!(result.is_ok(), "steps {counts:?} error {result:?}");
        last = result.unwrap();
    }
    assert!(
        last.contains("readings"),
        "phase steps {counts:?}, response {last}"
    );
    assert!(counts.iter().sum::<usize>() < 512, "phase steps {counts:?}");
}

#[test]
fn vue_creates_a_button_and_updates_reactive_state_after_real_event_dispatch() {
    framework(
        include_str!(
            "../../../../../../scripts/fixtures/web/vendor/vue-3.5.48/vue.runtime.esm-browser.prod.js"
        ),
        r#"
        import { h, createApp, ref } from './ui.mjs';
        createApp({
            setup(){
                const count=ref(41);
                return ()=>h("button",{onClick:()=>count.value++},"Count "+count.value);
            }
        }).mount('#mount');
    "#,
        Interaction::Click,
    );
}

#[test]
fn react_dom_client_delegates_click_and_updates_use_state() {
    framework(
        include_str!("../../../../../../scripts/fixtures/web/vendor/react-19.3.1/react.client.mjs"),
        r#"
        import {React, ReactDOM, client} from './ui.mjs';
        function Counter() {
            const [count,setCount]=React.useState(41);
            return React.createElement("button",{onClick:()=>setCount(v=>v+1)},"Count "+count);
        }
        const root=client.createRoot(document.getElementById("mount"));
        ReactDOM.flushSync(()=>root.render(React.createElement(Counter)));
        "#,
        Interaction::Click,
    );
}

#[test]
fn react_posts_concurrent_mount_and_transition_without_forced_flush_or_timer() {
    framework(
        include_str!("../../../../../../scripts/fixtures/web/vendor/react-19.3.1/react.client.mjs"),
        r#"
        import {React,client} from './ui.mjs';
        function Counter() {
            const [count,setCount]=React.useState(41);
            const onClick=()=>React.startTransition(()=>setCount(n=>n+1));
            return React.createElement("button",{onClick},"Count "+count);
        }
        const root=client.createRoot(document.getElementById("mount"));
        root.render(React.createElement(Counter));
        "#,
        Interaction::PostedClick,
    );
}

#[test]
fn react_tracks_real_input_and_ignores_identical_followup_events() {
    framework(
        include_str!("../../../../../../scripts/fixtures/web/vendor/react-19.3.1/react.client.mjs"),
        r#"
        import {React, ReactDOM, client} from './ui.mjs';
        globalThis.changed=[];
        function Editor() {
            const [value,setValue]=React.useState("41");
            const onChange=e=>{
                changed.push(e.target.value);
                ReactDOM.flushSync(()=>setValue(e.target.value));
            };
            return React.createElement("form",null,React.createElement("input",{value,onChange}),
                React.createElement("span",null,"Count "+value));
        }
        const root=client.createRoot(document.getElementById("mount"));
        ReactDOM.flushSync(()=>root.render(React.createElement(Editor)));
        "#,
        Interaction::Input,
    );
}

enum Interaction {
    Click,
    PostedClick,
    Input,
}

fn framework(source: &str, main: &str, action: Interaction) {
    let posted = matches!(action, Interaction::PostedClick);
    let mut realm = Realm::new([43; 64]).unwrap();
    let mut slices = 0;
    let mut evaluate = |mode: Mode, input: &str| -> String {
        slices += 1;
        let mut result = realm.start(input, mode, 1_800_000_000_000);
        while result.is_pending() {
            if let Some(url) = realm.requested_module() {
                assert_eq!(url, "https://example.test/modules/ui.mjs");
                realm.supply_module(url.into(), source.into()).unwrap();
            }
            result = realm.resume(1_800_000_000_000);
            slices += 1;
        }
        let Poll::Ready(result) = result else {
            unreachable!()
        };
        result.unwrap()
    };
    evaluate(Mode::Browser, "");
    evaluate(Mode::Base, "https://example.test/modules/site.js");
    evaluate(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"main",[["id","mount"]],""]],"https://example.test/",[390,804,true,true,false,"en"],[],17000]"#,
    );
    evaluate(Mode::Module, main);
    evaluate(Mode::Message, "[2]");
    if posted {
        let pending: serde_json::Value =
            serde_json::from_str(&evaluate(Mode::Value, "__orbita.flush()")).unwrap();
        assert_eq!(pending[3], 0, "mount should yield to a posted task");
        evaluate(Mode::Message, "[3,17000,null,null,null,null]");
    }
    let first = evaluate(Mode::Value, "__orbita.flush()");
    assert!(first.contains("Count 41"), "{first}");
    let snapshot: serde_json::Value = serde_json::from_str(&first).unwrap();
    let rows = snapshot[0].as_array().unwrap();
    let input = matches!(action, Interaction::Input);
    let control = if input { "input" } else { "button" };
    let key = rows.iter().find(|e| e[2] == control).unwrap()[0]
        .as_u64()
        .unwrap();
    if input {
        let message = alloc::format!(r#"[3,17020,null,null,["input",{key},"42",null],null]"#);
        evaluate(Mode::Message, &message);
        evaluate(Mode::Message, &message);
        assert_eq!(evaluate(Mode::Value, "changed.join()"), "42");
    } else {
        evaluate(
            Mode::Message,
            &alloc::format!(r#"[3,17020,null,null,["click",{key},null,null,2,3],null]"#),
        );
    }
    if posted {
        let pending: serde_json::Value =
            serde_json::from_str(&evaluate(Mode::Value, "__orbita.flush()")).unwrap();
        assert_eq!(pending[3], 0, "transition should yield to a posted task");
        evaluate(Mode::Message, "[3,17020,null,null,null,null]");
    }
    let second = evaluate(Mode::Value, "__orbita.flush()");
    assert!(second.contains("Count 42"), "{second}");
    assert!(slices < 1024, "{slices} slices");
}

#[test]
fn history_events_state_and_url_update_as_one_document() {
    let mut realm = Realm::new([73; 64]).unwrap();
    let mut eval = |mode, input: &str| {
        let mut run = realm.start(input, mode, 1_800_000_000_000);
        while run.is_pending() {
            run = realm.resume(1_800_000_000_000);
        }
        let Poll::Ready(value) = run else {
            unreachable!()
        };
        value.unwrap()
    };
    eval(Mode::Browser, "");
    eval(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en"],[],17000]"#,
    );
    eval(
        Mode::Script,
        r##"
        let events=[];
        let denied=0;
        onpopstate=e=>events.push(e.state?.section);
        onhashchange=e=>events.push(e.newURL);
        for(const target of ["file:///etc/a","orbita:home","http://example.test/a","https://foreign.test/"]) {
            try{history.pushState({},"",target);}catch(e){if(e.name==="SecurityError")denied++;}
        }
        history.replaceState({section:1},"","/index");
        const state={section:2};
        history.pushState(state,"","/photos/?view=list");
        state.section=20;
        history.back();
    "##,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[denied,history.state.section,history.length,location.pathname,location.search].join('|')"
        ),
        "4|2|2|/photos/|?view=list"
    );
    let msg = eval(Mode::Value, "__orbita.flush()");
    let batch = super::Change::decode(&msg).unwrap();
    assert_eq!(batch.routes.len(), 3);
    assert!(batch.redirect.is_none());
    let route =
        serde_json::to_string(&("https://example.test/index", r#"{"section":1}"#, 2, 0, true))
            .unwrap();
    let encoded = serde_json::to_string(&(
        3,
        18,
        None::<u16>,
        None::<u16>,
        ("navigation", 0, route),
        None::<u16>,
    ))
    .unwrap();
    eval(Mode::Message, &encoded);
    eval(Mode::Script, "location.hash='chapter';");
    assert_eq!(
        eval(
            Mode::Value,
            "[document.URL,history.length,events.join('/')].join('|')"
        ),
        "https://example.test/index#chapter|2|1/https://example.test/index#chapter"
    );
}

#[test]
fn density_listener_and_attached_image_decode_follow_native_selection() {
    let mut realm = Realm::new([0xd3; 64])
        .unwrap()
        .with_styles(super::super::css::probe);
    let mut eval = |mode, input: &str| {
        let mut run = realm.start(input, mode, 1_800_000_000_000);
        while run.is_pending() {
            run = realm.resume(1_800_000_000_000);
        }
        let Poll::Ready(value) = run else {
            unreachable!()
        };
        value.unwrap()
    };
    eval(Mode::Browser, "");
    eval(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"img",[["src","/base.png"],["srcset","/retina.png 2x"]],""]],"https://example.test/",[390,804,true,true,false,"en",100],[],17000]"#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            r#"[
            typeof window.__orbitaStyle,
            CSS.supports("display","grid"),
            CSS.supports("(display: masonry) or (color: invalid)"),
            CSS.supports("selector(:where(.light, .dark))"),
            CSS.supports("width: calc(100% - 4px)"),
            CSS.escape("1st:stop"),
            matchMedia("(360px <= width < 42rem) and (pointer: coarse)").matches
        ].join("|")"#
        ),
        "undefined|true|false|true|true|\\31 st\\:stop|true"
    );
    eval(
        Mode::Script,
        r#"
        const density=matchMedia("screen and (min-resolution: 192dpi) and (min-width: 30em)");
        let notifications=[];
        function changed(e){notifications.push([e.matches,e.target===density].join(":"));density.removeListener(changed);}
        density.addListener(changed);
        const picture=document.querySelector("img");
        const copy=new Image(44,22);
        if (!(picture instanceof HTMLImageElement) || copy.width!==44 || picture.complete) throw Error();
        picture.decode().then(()=>notifications.push("decoded"));
        picture.onload=()=>notifications.push([picture.currentSrc,picture.naturalWidth,picture.naturalHeight].join(":"));
    "#,
    );
    eval(
        Mode::Message,
        r#"[3,17020,[900,510,false,false,false,"en",200],[],["image",4,"https://example.test/retina.png",null,64,32],null]"#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[window.devicePixelRatio,density.matches,picture.complete].join('|')"
        ),
        "2|true|true"
    );
    eval(
        Mode::Message,
        r#"[3,17040,[390,800,false,true,false,"en",100],[],null,null]"#,
    );
    assert_eq!(
        eval(Mode::Value, "notifications.join('|')"),
        "true:true|https://example.test/retina.png:64:32|decoded"
    );
    assert_eq!(eval(Mode::Value, "String(density.matches)"), "false");
}

#[test]
fn mutation_batches_layout_observers_and_scroll_snapshots() {
    let mut realm = Realm::new([0xb3; 64]).unwrap();
    let mut run = |mode, input: &str| {
        let mut n = realm.start(input, mode, 1_800_000_000_000);
        while n.is_pending() {
            n = realm.resume(1_800_000_000_000);
        }
        let Poll::Ready(reply) = n else {
            unreachable!()
        };
        reply.unwrap()
    };
    run(Mode::Browser, "");
    run(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"img",[["src","/icon.png"]],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,1,1200],[[4,[10,824,128,64,2,2,124,60]]],17000]"#,
    );
    run(
        Mode::Script,
        r#"
        const log=[];
        const photo=document.querySelector("img");
        const box=document.createElement("div");
        const a=document.createTextNode("A");
        document.body.append(box);
        const observer=new MutationObserver((records,owner)=>{
            if (owner!==observer || records[2].addedNodes.item(1)!==a ||
                records[4].removedNodes[1]!==a || records[0].target!==box)
                throw Error("observer contents");
            log.push(records.map(m=>m.type+":"+(m.attributeName || m.addedNodes.length)+":"+(m.oldValue || "-")).join(","));
        });
        observer.observe(box,{subtree:true,attributeFilter:["class"],attributeOldValue:true,childList:true,characterDataOldValue:true});
        box.setAttribute("id","untouched");
        box.className="blue";
        box.className="green";
        box.append("Head",a);
        a.data="B";
        box.replaceChildren("Only");
        const size=new ResizeObserver(entries=>log.push("w"+entries[0].contentRect.width));
        size.observe(photo);
        const enter=new IntersectionObserver(entries=>log.push("i"+entries[0].isIntersecting));
        enter.observe(photo);
        window.onscroll=()=>log.push("y"+window.scrollY);
        window.scrollBy(0,120);
    "#,
    );
    let packet = super::Change::decode(&run(Mode::Value, "__orbita.flush()")).unwrap();
    assert_eq!(packet.errors, 0);
    assert_eq!(packet.scroll, Some(120));
    assert!(packet.watch_geometry);
    let update = r#"[3,17020,[390,804,true,true,false,"en",100,120,2,1200],[[4,[10,704,154,64,2,2,150,60]]],null,null]"#;
    run(Mode::Message, update);
    run(Mode::Message, update);
    assert_eq!(
        run(Mode::Value, "log.join('|')"),
        "attributes:class:-,attributes:class:blue,childList:2:-,characterData:0:A,childList:1:-|w124|ifalse|y120|w150|itrue"
    );
    run(
        Mode::Script,
        r#"
        size.unobserve(photo);
        enter.disconnect();
        window.onscroll=null;
        box.removeAttribute("class");
        const pending=observer.takeRecords();
        if(pending.length!==1 || pending[0].oldValue!=="green") throw Error("missing record");
        box.className="blue";
        observer.disconnect();
        box.className="orange";
        photo.scrollIntoView({block:"center"});
    "#,
    );
    let packet = super::Change::decode(&run(Mode::Value, "__orbita.flush()")).unwrap();
    assert_eq!(packet.errors, 0);
    assert_eq!(packet.scroll, Some(454));
    assert!(!packet.watch_geometry);
    assert_eq!(run(Mode::Value, "String(log.length)"), "6");
}

#[test]
fn scroll_uses_offsets_and_compiled_selectors_see_live_classes() {
    extern crate std;
    use alloc::format;
    let mut realm = Realm::new([0x71; 64]).unwrap();
    let mut run = |mode, code: &str| {
        let mut step = realm.start(code, mode, 1_800_000_000_000);
        let mut slices = 1;
        while step.is_pending() {
            step = realm.resume(1_800_000_000_000);
            slices += 1;
        }
        let Poll::Ready(reply) = step else {
            unreachable!()
        };
        (reply.unwrap(), slices)
    };
    run(Mode::Browser, "");
    run(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"section",[["class","item visible"],["title","Blue bay"]],""],[5,3,"section",[["id","next"]],""]],"https://example.test/",[390,710,true,true,false,"en",100,0,1,8000],[],0]"#,
    );
    run(
        Mode::Script,
        r#"
        const first=document.querySelector('body > .item[title="blue bay" i]');
        const selector='section.visible + section:nth-child(2n)';
        if(!first || document.querySelector(selector)?.id!=="next") throw Error("selector");
        first.classList.remove("visible");
        if(document.querySelector(selector)!==null) throw Error("stale selector");
        first.classList.add("visible");
        if(document.querySelectorAll("section:not(.visible), .item:nth-child(odd)").length!==2) throw Error("group");
        const sizes=[];
        new ResizeObserver(items=>sizes.push(items[0].contentRect.width)).observe(first);
    "#,
    );
    let packet = super::Change::decode(&run(Mode::Value, "__orbita.flush()").0).unwrap();
    assert!(packet.watch_geometry && !packet.watch_scroll);
    let geometry = serde_json::to_string(
        &(4..772)
            .map(|key| (key, [10, key * 20, 240, 30, 1, 1, 238, 28]))
            .collect::<alloc::vec::Vec<_>>(),
    )
    .unwrap();
    let full =
        format!(r#"[3,100,[390,710,true,true,false,"en",100,0,2,8000],{geometry},null,null]"#);
    let full_cost = run(Mode::Message, &full).1;
    run(
        Mode::Script,
        "const scrolls=[];window.onscroll=()=>scrolls.push(first.getBoundingClientRect().top);",
    );
    let packet = super::Change::decode(&run(Mode::Value, "__orbita.flush()").0).unwrap();
    assert!(packet.watch_scroll);
    let delta = r#"[3,120,[390,710,true,true,false,"en",100,44,2,8000],null,null,null]"#;
    let cost = run(Mode::Message, delta).1;
    run(
        Mode::Message,
        r#"[3,140,[390,710,true,true,false,"en",100,80,2,8000],null,null,null]"#,
    );
    assert_eq!(run(Mode::Value, "[sizes,scrolls].join('|')").0, "238|36,0");
    std::println!(
        "768 rectangles {} bytes {full_cost} slices, scroll {} bytes {cost} slices",
        full.len(),
        delta.len()
    );
    assert!(delta.len() < 100 && cost * 2 < full_cost && cost < 32);
}

#[test]
fn text_clock_only_sends_the_changed_slots_and_reverts_to_full_on_reparent() {
    extern crate std;
    use super::super::dom::Tree;
    use alloc::format;
    let mut realm = Realm::new([84; 64]).unwrap();
    let mut run = |source: &str, mode| {
        let mut reply = realm.start(source, mode, 1_800_000_000_000);
        let mut slices = 1;
        while reply.is_pending() {
            reply = realm.resume(1_800_000_000_000);
            slices += 1;
        }
        let Poll::Ready(output) = reply else {
            unreachable!()
        };
        (output.unwrap(), slices)
    };
    let mut tree = Tree::parse(&format!(
        "<body><p id=clock>00</p>{}</body>",
        "<i>Tick</i>".repeat(96)
    ))
    .unwrap();
    run("", Mode::Browser);
    run(
        &format!(
            r#"[0,{},"https://test.example/",[390,800,false,true,false,"en",100,0,1,1000,true],[],0,true]"#,
            tree.snapshot().unwrap()
        ),
        Mode::Message,
    );
    run(
        "const el=document.getElementById('clock'); const old=el.firstChild; const records=[]; new MutationObserver(list=>records.push(...list)).observe(el,{childList:true});",
        Mode::Script,
    );
    run("__orbita.flush()", Mode::Value);
    run(
        "el.textContent='01';el.textContent='02';el.classList.add('active')",
        Mode::Script,
    );
    let (brief, small) = run("__orbita.flush()", Mode::Value);
    let mut delta = super::Change::decode(&brief).unwrap();
    assert!(delta.tree.is_none() && !delta.edits.is_empty(), "{brief}");
    delta.edits.validate(&tree).unwrap();
    delta.edits.apply(&mut tree);
    assert!(tree.contents(tree.body).starts_with("02Tick"));
    assert_eq!(
        run(
            "records[0].removedNodes[0]===old && old.parentNode===null && el.firstChild!==old",
            Mode::Value
        )
        .0,
        "true"
    );
    run("el.textContent='02'; old.data='saved'", Mode::Script);
    let same = super::Change::decode(&run("__orbita.flush()", Mode::Value).0).unwrap();
    assert!(same.edits.is_empty() && same.tree.is_none());
    run("el.firstChild.data='03';el.appendChild(old)", Mode::Script);
    let (full, large) = run("__orbita.flush()", Mode::Value);
    let next = super::Change::decode(&full).unwrap().tree.unwrap();
    assert!(next.contents(next.body).starts_with("03savedTick"));
    std::println!(
        "Clock delta {} B {small} slices, full {} B {large} slices",
        brief.len(),
        full.len()
    );
    assert!(brief.len() < 150 && small * 4 < large);
}

#[test]
fn encoding_boundaries_streams_and_invalid_data_stay_in_the_realm() {
    let mut q = Realm::new([0x26; 64]).unwrap();
    let mut eval = |source: &str, mode: Mode| {
        let mut p = q.start(source, mode, 1_733_000_000_000);
        while p.is_pending() {
            p = q.resume(1_733_000_000_000);
        }
        let Poll::Ready(result) = p else {
            unreachable!()
        };
        result.unwrap()
    };
    eval("", Mode::Browser);
    eval(
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.org/",[900,600,false,false,false,"en",0,0,0,0,true],[],0]"#,
        Mode::Message,
    );
    assert_eq!(
        eval(
            r#"(()=>{
      const check=(test,msg)=>{if(!test) throw Error(msg)};
      const input="aв🌊\uDDEF";
      const enc=new TextEncoder(),dec=new TextDecoder();
      const bytes=enc.encode(input);
      check(bytes.join()==="97,208,178,240,159,140,138,239,191,189","surrogates");
      check(dec.decode(bytes)==="aв🌊\uFFFD","decode");
      check(dec.decode(new DataView(bytes.buffer,1,2))==="в","DataView");
      check(dec.decode(bytes.subarray(3,7))==="🌊","offset");
      for(let i=0; i<=bytes.length; i++){
        const tiny=new Uint8Array(i);
        const result=enc.encodeInto(input,tiny);
        check(result.written===[0,1,1,3,3,3,3,7,7,7,10][i],"write");
        check(result.read===[0,1,1,2,2,2,2,4,4,4,5][i],"read");
        check(tiny.subarray(0,result.written).join()===bytes.subarray(0,result.written).join(),"encoding");
        const partial=dec.decode(bytes.subarray(0,i),{stream:true});
        check(partial+dec.decode(bytes.subarray(i))==="aв🌊\uFFFD","stream");
      }
      const bom=new Uint8Array([239,187,191,97,239,187,191]);
      check(dec.decode(bom.subarray(0,2),{stream:true})==="" &&
            dec.decode(bom.subarray(2))==="a\uFEFF","BOM");
      check(new TextDecoder("UTF-8",{ignoreBOM:true}).decode(bom)==="\uFEFFa\uFEFF","ignoreBOM");
      const fatal=new TextDecoder("utf8",{fatal:true});
      const invalid=new Uint8Array([0xe2,0x82,0x41,0xed,0xa0,0x80]);
      check(dec.decode(invalid)==="\uFFFDA\uFFFD\uFFFD\uFFFD","bad prefix");
      let errors=0;
      try{fatal.decode(invalid)}catch(e){if(e instanceof TypeError) errors++}
      try{fatal.decode(new Uint8Array([0xf4,0x90]),{stream:true})}catch(e){if(e instanceof TypeError) errors++}
      check(errors===2 && fatal.decode(bytes)==="aв🌊\uFFFD","fatal");
      check(btoa("\x00ÿ")==="AP8=" && atob("A P8\t")==="\x00ÿ" && btoa("")==="" && atob("")==="","base64");
      for(const action of [()=>btoa("Ǝ"),()=>atob("A"),()=>atob("AA==Q"),()=>atob("AA=")]){
        try{action()}catch(e){if(e.name==="InvalidCharacterError") errors++}
      }
      check(errors===6,"base64 errors");
      check(typeof __orbitaCodec==="undefined" && typeof require==="undefined","ambient");
      const player=document.createElement("video");
      check(!!player.canPlayType('application/dash+xml; codecs="avc1.42E01E,mp4a.40.2"') &&
            !player.canPlayType('application/dash+xml; codecs="vp09"'),"DASH codecs");
      return "OK";
    })()"#,
            Mode::Value
        ),
        "OK"
    );
}

#[test]
fn templates_tree_walkers_and_connection_reactions_preserve_identities() {
    let mut q = Realm::new([0x34; 64]).unwrap();
    let mut eval = |source: &str, mode: Mode| {
        let mut p = q.start(source, mode, 1_760_000_000_000);
        while p.is_pending() {
            p = q.resume(1_760_000_000_000);
        }
        let Poll::Ready(result) = p else {
            unreachable!()
        };
        result.unwrap()
    };
    eval("", Mode::Browser);
    eval(
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"light-box",[["id","reader"],["mode","low"]],""]],"https://example.org/",[390,648,false,true,false,"en"],[],0]"#,
        Mode::Message,
    );
    assert_eq!(
        eval(
            r##"(()=>{
        const trace=[],reader=document.querySelector("#reader");
        const check=(yes,site)=>{if(!yes) throw Error(site+" "+trace)};
        class Light extends HTMLElement {
          static observedAttributes=["mode"];
          #id=2;
          constructor(){super();trace.push("build"+this.#id)}
          connectedCallback(){trace.push("connect"+this.#id)}
          disconnectedCallback(){trace.push("disconnect"+this.#id)}
          attributeChangedCallback(name,old,value,ns){trace.push([name,old,value,ns].join("/"))}
        }
        customElements.define("light-box",Light);
        check(customElements.get("light-box")===Light && customElements.getName(Light)==="light-box","lookup");
        check(document.querySelector("#reader")===reader && reader instanceof Light,"upgrade");
        reader.setAttribute("mode","high");
        reader.setAttribute("lang","en");
        reader.removeAttribute("mode");
        reader.remove();
        check(trace.join()==="build2,mode//low/,connect2,mode/low/high/,mode/high//,disconnect2","reactions");
        const t=document.createElement("template"), frag=t.content;
        t.innerHTML='<aside><light-box mode="warm"></light-box><template><light-box/></template><!--trace--><i>123</i></aside>';
        check(t instanceof HTMLTemplateElement && t.content===frag && t.childNodes.length===0,"content");
        check(trace.length===6 && !frag.querySelector("light-box").isConnected,"inert");
        const copy=t.cloneNode(true);
        check(copy.content!==frag && trace.length===6,"clone inert");
        const imported=document.importNode(copy.content,true);
        check(trace.join().endsWith("build2,mode//warm/"),"import");
        document.body.appendChild(imported);
        check(imported.childNodes.length===0 && trace.at(-1)==="connect2","append");
        const nested=document.querySelector("aside template");
        check(nested instanceof HTMLTemplateElement && !(nested.content.firstChild instanceof Light),"nested");
        const walker=document.createTreeWalker(frag,NodeFilter.SHOW_ELEMENT|NodeFilter.SHOW_COMMENT,
            node=>node.localName==="light-box"?NodeFilter.FILTER_REJECT:node.localName==="aside"?NodeFilter.FILTER_SKIP:NodeFilter.FILTER_ACCEPT);
        check(walker.firstChild().localName==="template" && walker.nextNode().data==="trace","walk");
        check(walker.nextSibling().localName==="i" && walker.previousNode().data==="trace","reverse");
        check(walker.previousSibling().localName==="template" && walker.parentNode()===null,"filtered");
        const single=new Light();
        check(single.localName==="light-box" && single.constructor===Light,"new");
        const other=document.createElement("light-box");
        check(other instanceof Light && !other.isConnected,"create");
        const regular=document.createElementNS("http://www.w3.org/2000/svg","template");
        check(regular.cloneNode(true) instanceof SVGElement,"namespaces");
        let bad=0;
        try{customElements.define("light-box",Light)}catch(e){if(e.name==="NotSupportedError") bad++}
        try{customElements.define("name",Light)}catch(e){if(e.name==="SyntaxError") bad++}
        check(bad===2,"invalid");
        return "OK";
    })()"##,
            Mode::Value
        ),
        "OK"
    );
}

fn navigator_realm(secure: bool) -> impl FnMut(Mode, &str) -> String {
    let mut realm = Realm::new([0x43; 64]).unwrap();
    let mut eval = move |mode, input: &str| {
        let mut run = realm.start(input, mode, 1_815_000_000_000);
        while run.is_pending() {
            run = realm.resume(1_815_000_000_000);
        }
        let Poll::Ready(answer) = run else {
            unreachable!()
        };
        answer.unwrap()
    };
    eval(Mode::Browser, "");
    let scheme = if secure { "https" } else { "http" };
    eval(
        Mode::Message,
        &alloc::format!(
            r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"{scheme}://example.test/",[390,804,true,true,true,"ru",100,0,0,800,true,"KZ"],[],17000]"#
        ),
    );
    eval
}

#[test]
fn navigator_plugin_collections_are_empty_without_an_inline_pdf_viewer() {
    let mut eval = navigator_realm(true);
    assert_eq!(
        eval(
            Mode::Value,
            r#"(()=>{
            const check=(ok,where)=>{if(!ok) throw Error(where)};
            const rejects=fn=>{try{fn()}catch(e){return e instanceof TypeError}return false};
            const {plugins,mimeTypes,pdfViewerEnabled}=navigator;
            check(navigator instanceof Navigator && rejects(()=>new Navigator()),"Navigator");
            check(pdfViewerEnabled===false && plugins.refresh(true)===undefined &&
                !("refresh" in mimeTypes) && rejects(()=>plugins.refresh.call(mimeTypes)),"PDF");
            for(const key of ["plugins","mimeTypes","pdfViewerEnabled"]) {
                const attr=Object.getOwnPropertyDescriptor(Navigator.prototype,key);
                check(attr.enumerable && attr.configurable && !attr.set &&
                    rejects(()=>attr.get.call({})) && !Reflect.set(navigator,key,null),key);
            }
            for(const [list,Type,other,name] of [[plugins,PluginArray,mimeTypes,"PDF Viewer"],
                                                [mimeTypes,MimeTypeArray,plugins,"application/pdf"]]) {
                const proto=Type.prototype, fake=Object.create(proto);
                check(Object.getPrototypeOf(list)===proto && list.constructor===Type &&
                    String(list)==="[object "+Type.name+"]" && rejects(()=>new Type()),Type.name);
                check(!Array.isArray(list) && list.length===0 && list[0]===undefined &&
                    list[name]===undefined && !Object.keys(list).length && ![...list].length &&
                    proto[Symbol.iterator]===Array.prototype.values,"enumeration");
                check(list.item(0)===null && list.namedItem(name)===null &&
                    !Reflect.set(list,"length",1) && !Reflect.set(list,"0",name),"lookup");
                check(rejects(()=>fake.length) && rejects(()=>list.item.call(other,0)) &&
                    rejects(()=>list.namedItem.call(fake,name)),"receiver");
                check(rejects(()=>list.item()) && rejects(()=>list.namedItem()) &&
                    rejects(()=>list.item(0n)) && rejects(()=>list.namedItem(Symbol())),"arguments");
                const hints=[],arg={[Symbol.toPrimitive](hint){hints.push(hint);return "0"}};
                check(list.item(arg)===null && list.namedItem(arg)===null &&
                    hints.join()==="number,string","Web IDL conversion");
            }
            return "OK";
        })()"#
        ),
        "OK"
    );
}

#[test]
fn navigator_identity_matches_http_and_updates_language_without_replacing_the_object() {
    for secure in [true, false] {
        let mut eval = navigator_realm(secure);
        let mut c = orbita_web::BrowserClient::default();
        c.mobile = true;
        assert_eq!(eval(Mode::Value, "navigator.userAgent"), c.user_agent());
        assert_eq!(
            eval(Mode::Value, "navigator.appVersion"),
            &c.user_agent()[8..]
        );
        assert_eq!(
            eval(
                Mode::Value,
                r#"[isSecureContext,navigator.language,navigator.languages.join("/"),navigator.maxTouchPoints,navigator.cookieEnabled].join("|")"#
            ),
            alloc::format!("{secure}|ru-KZ|ru-KZ/ru|5|false")
        );
        if secure {
            eval(
                Mode::Script,
                r#"let high; navigator.userAgentData.getHighEntropyValues(["platformVersion","model"]).then(x=>high=x)"#,
            );
            assert_eq!(
                eval(
                    Mode::Value,
                    "[high.brands[0].brand,high.platform,high.mobile,typeof high.model,typeof high.platformVersion].join('|')"
                ),
                "Orbita|Orbita|true|undefined|undefined"
            );
        } else {
            assert_eq!(
                eval(Mode::Value, "typeof navigator.userAgentData"),
                "undefined"
            );
        }
        eval(
            Mode::Script,
            r#"const agent=navigator,langs=agent.languages,plugins=agent.plugins,types=agent.mimeTypes;
            let notifications=[]; addEventListener("languagechange",()=>notifications.push(agent.language))"#,
        );
        for _ in 0..2 {
            eval(
                Mode::Message,
                r#"[3,50,[390,804,true,true,true,"ru",100,0,0,800,true,""],null,null,null]"#,
            );
        }
        eval(
            Mode::Message,
            r#"[3,70,[920,600,false,false,false,"en",100,0,0,800,true,"GB"],null,null,null]"#,
        );
        c.mobile = false;
        assert_eq!(
            eval(
                Mode::Value,
                "plugins===navigator.plugins && types===navigator.mimeTypes && !plugins.length && !types.length"
            ),
            "true"
        );
        assert_eq!(eval(Mode::Value, "navigator.userAgent"), c.user_agent());
        assert_eq!(
            eval(Mode::Value, "navigator.appVersion"),
            &c.user_agent()[8..]
        );
        assert_eq!(
            eval(
                Mode::Value,
                "[agent===navigator,langs[0],agent.language,Object.isFrozen(agent.languages),notifications.join('/'),agent.maxTouchPoints].join('|')"
            ),
            "true|ru-KZ|en-GB|true|ru/en-GB|0"
        );
    }
}
