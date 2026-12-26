use super::*;
use orbita_sdk::view::workspace::document::Page;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

fn page(browser: &mut Browser, event: &str, data: &str) -> Page {
    Page::decode(&browser.handle(event, data)).unwrap()
}

fn fixture(input: &str) -> Browser {
    let mut browser = Browser::new(None, Language::English);
    browser.document = html::render(
        net::Response {
            status: 200,
            url: Url::parse("https://example.org/demo").unwrap(),
            content_type: "text/html".into(),
            meta: Default::default(),
            body: input.as_bytes().to_vec(),
        },
        Language::English,
    );
    browser
}

fn text(page: &Page) -> String {
    page.runs.iter().map(|r| r.text.trim()).collect()
}

fn index(page: &Page, role: Role) -> String {
    page.runs
        .iter()
        .position(|r| r.role == role)
        .unwrap_or_else(|| panic!("missing {role:?}: {page:?}"))
        .to_string()
}

#[test]
fn a_script_shell_with_only_unlabelled_vectors_retains_images_and_its_real_description() {
    let b = fixture(
        r#"<title>Gallery</title><meta name="description" content="Open an exhibit">
        <svg width="20" height="20"><circle cx="10" cy="10" r="8"></circle></svg>
        <script>setInterval(()=>{},60000)</script>"#,
    );
    assert!(
        text(&b.document.page).contains("Open an exhibit"),
        "{:?}",
        b.document.page
    );
    assert_eq!(text(&b.document.page).contains("Servo"), cfg!(feature = "servo-abi"));
    assert!(b.document.page.runs.iter().any(|r| r.role == Role::Image));
    assert!(b.document.page.encode().is_some());
    let article = fixture(
        r#"<meta name="description" content="Private summary"><p>Visible</p>
        <svg width="24" height="24"></svg><script>void 0</script>"#,
    );
    assert!(!text(&article.document.page).contains("Private summary"));
}

#[test]
fn a_blank_live_document_keeps_its_metadata_until_the_site_renders_content() {
    let mut b = fixture(
        r#"<head><title>Channel</title><meta name="description" content="Real description"></head>
        <body><div id="root"></div><script>
        const root = document.getElementById('root');
        setInterval(() => {}, 60000);
        window.addEventListener('resize', () => {root.textContent="Arrived"});
        </script></body>"#,
    );
    assert!(b.document.live.is_some() && b.document.page.next_tick.is_some());
    assert!(text(&b.document.page).contains("Real description"));
    assert_eq!(text(&b.document.page).contains("Servo"), cfg!(feature = "servo-abi"));
    assert!(b.document.page.runs.iter().all(|run| run.target.is_empty()));
    assert_eq!(b.preferred, Engine::Native);
    let painted = page(&mut b, "viewport", "996,641,0,0");
    assert!(text(&painted).contains("Arrived"));
    assert!(!text(&painted).contains("Real description"));
    assert!(painted.next_tick.is_some());
}

#[test]
fn a_timer_that_empties_the_body_cannot_leave_an_invisible_workspace() {
    let mut b = fixture(
        r#"<p>Start</p><script>
        setInterval(() => {}, 60000);
        window.addEventListener("resize", () => {document.body.innerHTML='<div id="empty"></div>'});
        </script>"#,
    );
    assert_eq!(text(&b.document.page), "Start");
    let blank = page(&mut b, "viewport", "996,641,0,0");
    assert!(
        blank
            .runs
            .iter()
            .any(|r| r.role == Role::Note && r.text.contains("F12"))
    );
    assert!(blank.next_tick.is_some());
}

#[test]
fn window_uses_its_event_target_prototype_and_document_view() {
    let b = fixture(
        r#"<p>failed</p><script>
        const out=[];
        Window.prototype.addEventListener.call(window,"probe",e=>out.push(e.target===window));
        dispatchEvent(new Event("probe"));
        try {new Window()} catch(e){out.push(e.name)}
        out.push(window===document.defaultView,window instanceof Window,window instanceof EventTarget,
                 Object.prototype.toString.call(window));
        document.querySelector("p").textContent=out.join("|");
        </script>"#,
    );
    assert_eq!(
        text(&b.document.page),
        "true|TypeError|true|true|true|[object Window]"
    );
}

#[test]
fn programmatic_xml_nodes_keep_character_data_distinct_from_processing_instructions() {
    let b = fixture(
        r#"<p>failed</p><script>
        const api=document.implementation, type=api.createDocumentType("catalog");
        const xml=api.createDocument(null,"catalog",type), root=xml.documentElement;
        const c=xml.createCDATASection("<hello>"),pi=xml.createProcessingInstruction("index","active");
        root.append(pi,c,"!");
        const clone=xml.importNode(root,true);
        const flags=[xml instanceof XMLDocument,type.ownerDocument===xml,pi instanceof ProcessingInstruction,
          c instanceof CDATASection,c instanceof Text,c.wholeText,root.textContent,clone.innerHTML];
        for(const f of [()=>document.createCDATASection("a"),()=>xml.createCDATASection("a]]>"),
            ()=>xml.createProcessingInstruction("index","?>")]){
          try{f()}catch(e){flags.push(e.name)}
        }
        document.querySelector("p").textContent=flags.join("|");
        </script>"#,
    );
    assert_eq!(
        text(&b.document.page),
        "true|true|true|true|true|<hello>!|<hello>!|<?index active?><![CDATA[<hello>]]>!|NotSupportedError|InvalidCharacterError|InvalidCharacterError"
    );
}

#[test]
fn inert_documents_keep_url_ownership_and_do_not_issue_resource_requests() {
    let b = fixture(
        r#"<p>failed</p><script>
        const other=document.implementation.createHTMLDocument("Inert <title>");
        const script=other.createElement("script");script.src="/not-run.js";
        const image=other.createElement("img");image.src="/not-requested.png";
        other.body.innerHTML='<a href="/unused"><b>Transferred</b></a>';
        const anchor=other.links[0], child=anchor.firstChild;
        const copy=document.importNode(anchor,true);
        const reserved=anchor.ownerDocument===other && anchor.isConnected &&
            child.firstChild.ownerDocument===other && child.baseURI==="about:blank" &&
            anchor.href==="/unused" && copy.href==="https://example.org/unused" &&
            copy.firstChild.firstChild.ownerDocument===document && copy.parentNode===null;
        other.body.append(script,image);
        const moved=document.adoptNode(anchor);
        let err;
        try {other.adoptNode(document)}catch(e){err=e.name}
        const state=[other.title, other.doctype.name, other.body.ownerDocument===other,
           other.ownerDocument===null, other.location===null,other.defaultView===null,
           reserved,child.ownerDocument===document,moved===anchor,!moved.isConnected,err];
        document.querySelector("p").textContent=state.join("|");
        </script>"#,
    );
    assert_eq!(
        text(&b.document.page),
        "Inert <title>|html|true|true|true|true|true|true|true|true|NotSupportedError"
    );
}

#[test]
fn character_data_preserves_utf16_offsets_and_text_identity_after_normalize() {
    let b = fixture(
        r#"<p></p><script>
        const root=document.querySelector("p"), s=document.createTextNode("A🌐B");
        root.appendChild(s);
        const watch=new MutationObserver(()=>{});
        watch.observe(s,{characterData:true,characterDataOldValue:true});
        const t=s.splitText(3), first=s.substringData(1,2);
        t.appendData("C"); t.insertData(1,"*");t.deleteData(1,1);t.replaceData(1,10,"!");
        const note=document.createComment("boundary");
        root.append(note,new Text("D"));
        let error;
        try { t.deleteData(-1,1); } catch(e) { error=e.name; }
        const ok=s instanceof CharacterData && t instanceof Text && note instanceof Comment &&
          t.cloneNode() instanceof Text && note.cloneNode() instanceof Comment &&
          s.wholeText==="A🌐B!" && t.wholeText===s.wholeText && first==="🌐" &&
          error==="IndexSizeError" && watch.takeRecords()[0].oldValue==="A🌐B";
        root.normalize();
        if(!ok || root.firstChild!==s || s.length!==5 || root.childNodes.length!==3)
          root.textContent="wrong result";
        </script>"#,
    );
    assert_eq!(text(&b.document.page), "A🌐B!D");
}

#[test]
fn legacy_dispatch_and_modern_pointer_events_share_the_dom_path() {
    let b = fixture(
        r#"<p></p><button>Press</button><script>
        const out=document.querySelector('p'), button=document.querySelector('button');
        const log=[], mouse=document.createEvent("MouseEvents");
        try{button.dispatchEvent(mouse)}catch(e){log.push(e.name)}
        mouse.initMouseEvent("press",true,true,window,2,70,80,40,50,true,false,true,false,1,null);
        document.addEventListener("press",e=>{
          log.push(e.eventPhase===Event.CAPTURING_PHASE,e.target===button,e.composedPath()[0]===button);
          e.initEvent("should-not-change",false,false);
        },true);
        button.addEventListener("press",e=>{
          log.push(e.type,e instanceof MouseEvent,e instanceof UIEvent,e.detail,e.button,
            e.getModifierState("Control"),e.shiftKey,e.clientX,e.y,e.view===window,e.isTrusted);
          e.returnValue=false;
        });
        log.push(button.dispatchEvent(mouse),mouse.defaultPrevented,mouse.currentTarget===null);
        mouse.initEvent("change",false,false);
        log.push(mouse.type,mouse.defaultPrevented,mouse.target===null);
        const event=document.createEvent("CustomEvent");
        event.initCustomEvent("ready",true,false,{answer:42});
        document.addEventListener("ready",e=>log.push(e.detail.answer),{once:true});
        button.dispatchEvent(event);button.dispatchEvent(event);
        const wheel=new WheelEvent("wheel",{deltaY:30,deltaMode:WheelEvent.DOM_DELTA_LINE});
        log.push(wheel.deltaY,wheel.deltaMode,new KeyboardEvent("keyup",{altKey:true}).getModifierState("Alt"));
        try{document.createEvent("FakeInterface")}catch(e){log.push(e.name)}
        out.textContent=log.join("|");
    </script>"#,
    );
    let expected = "InvalidStateError|true|true|true|press|true|true|2|1|true|true|40|50|true|false|false|true|true|change|false|true|42|30|1|true|NotSupportedError";
    assert!(
        text(&b.document.page).starts_with(expected),
        "{:?}",
        b.document.page
    );
}

#[test]
fn tree_walker_filters_component_templates_and_tracks_new_nodes() {
    let b = fixture(
        r#"<output></output><template><span>A</span><aside><span>B</span></aside><div><span>C</span></div></template><script>
        const root=document.querySelector('template').content;
        const w=document.createTreeWalker(root,NodeFilter.SHOW_ELEMENT,{
          acceptNode(node){return node.localName==="aside"?2:node.localName==="span"?1:3}
        });
        const result=[w.firstChild().textContent,w.nextSibling().textContent,w.previousNode().textContent];
        const extra=document.createElement("span");extra.textContent="D";root.append(extra);
        result.push(w.nextNode().textContent,w.nextNode().textContent,w.nextNode()===null);
        w.currentNode=root;
        result.push(w.lastChild().textContent);
        document.querySelector("output").textContent=result.join("|");
    </script>"#,
    );
    assert_eq!(text(&b.document.page), "A|C|A|C|D|true|D");
}

#[test]
fn window_error_reports_source_coordinates_and_allows_cancellation() {
    let b = fixture(
        r#"<p></p><script>
       window.onerror=(message,filename,line,column,error)=>{
         document.querySelector('p').textContent=[message.includes("oops"),line>0,column>=0,error instanceof Error].join("|");
         return true;
       };
       throw new Error("oops");
    </script><script>document.querySelector('p').append("|next");</script>"#,
    );
    assert_eq!(text(&b.document.page), "true|true|true|true|next");
    let report = b
        .network
        .inspect(&b.document.inspector, "console\n0\n", Language::English)
        .unwrap();
    assert!(!text(&report).contains("oops"));
}

#[test]
fn same_document_history_clones_state_and_drives_the_native_arrows() {
    let mut b = fixture(
        r#"<p></p><script>
        const report=event=>document.querySelector('p').textContent=[
          event?.state?.id||history.state.id, location.pathname, location.hash,
          history.length, document.URL===location.href, document.documentURI===String(location)
        ].join('|');
        const data={id:1};
        history.replaceState(data,'','/article/start#first');
        data.id=99;
        history.state.id=80;
        history.pushState({id:2},'','final#last');
        addEventListener('popstate',report);
        report();
    </script>"#,
    );
    assert_eq!(
        b.document.page.url,
        "https://example.org/article/final#last"
    );
    assert_eq!(text(&b.document.page), "2|/article/final|#last|2|true|true");
    let first = page(&mut b, "back", "");
    assert_eq!(first.url, "https://example.org/article/start#first");
    assert_eq!(text(&first), "1|/article/start|#first|2|true|true");
    assert!(first.forward && !first.back);
    let second = page(&mut b, "forward", "");
    assert_eq!(text(&second), "2|/article/final|#last|2|true|true");
    assert!(second.back && !second.forward);
    assert!(b.history.is_empty() && b.future.is_empty() && b.past.is_empty());
}

#[test]
fn history_and_location_refuse_foreign_state_and_privileged_schemes() {
    let b = fixture(
        r#"<p></p><script>
        let denied=0;
        for(const url of ['https://other.invalid/','http://example.org/','https://me@example.org/',
            'file:///tmp/private','servo:https://example.org/', 'orbita:history']) {
            try { history.pushState(null,'',url); } catch(error) {
                if(error.name==='SecurityError') denied++;
            }
        }
        try { location.assign('orbita:history'); } catch(e) {if(e.name==='SecurityError') denied++;}
        try { history.pushState(()=>0,'','/x'); } catch(e) {if(e.name==='DataCloneError') denied++;}
        location.replace('/no-user-action');
        document.querySelector('p').textContent=[
          denied,history.length,location.port,origin,location instanceof Location,
          history instanceof History,document.location===window.location].join('|');
    </script>"#,
    );
    assert_eq!(b.document.page.url, "https://example.org/demo");
    assert_eq!(
        text(&b.document.page),
        "8|1||https://example.org|true|true|true"
    );
    let forged = fixture(
        r#"<p>original</p><script>
        window.__historyInfo=()=>'11 https://other.invalid/';
        document.querySelector('p').textContent='changed';
    </script>"#,
    );
    assert_eq!(forged.document.page.url, "https://example.org/demo");
    assert_eq!(text(&forged.document.page), "original");
}

#[test]
fn fragment_events_update_the_displayed_address_without_a_network_request() {
    let mut b = fixture(
        r#"<p></p><button>jump</button><script>
        const output=document.querySelector('p');
        document.querySelector('button').onclick=()=>location.hash='top';
        addEventListener('hashchange',e=>{
            output.textContent=new URL(e.oldURL).hash+'->'+new URL(e.newURL).hash;
        });
    </script>"#,
    );
    let button = index(&b.document.page, Role::Submit);
    let top = page(&mut b, "event", &button);
    assert_eq!(top.url, "https://example.org/demo#top");
    assert!(text(&top).contains("->#top"));
    let prev = page(&mut b, "back", "");
    assert_eq!(prev.url, "https://example.org/demo");
    assert!(text(&prev).contains("#top->"));
    let typed = page(&mut b, "open", "https://example.org/demo#direct");
    assert_eq!(typed.url, "https://example.org/demo#direct");
    assert!(text(&typed).contains("->#direct"));
    assert!(!typed.forward);
}

#[test]
fn location_assign_and_replace_deliver_a_checked_user_navigation() {
    for (code, replace) in [
        ("location.assign('results?term=1')", false),
        ("document.location='/results?term=1'", false),
        ("window.location.href='/results?term=1'", false),
        ("location.replace('/results?term=1')", true),
    ] {
        let mut b = fixture(&format!(
            r#"<button>Go</button><script>
            document.querySelector('button').onclick=()=>{{{code}}};
        </script>"#
        ));
        let i = index(&b.document.page, Role::Submit).parse().unwrap();
        let target = b
            .document
            .event(i, "", Language::English, &mut b.network, &mut b.cache)
            .unwrap();
        assert_eq!(target.url.as_str(), "https://example.org/results?term=1");
        assert_eq!(target.replace, replace);
    }
}

#[test]
fn enforced_header_checks_nonce_trusted_values_and_current_script() {
    let mut meta = net::Meta::default();
    meta.policy.header("base-uri 'self'; object-src 'none'; script-src 'nonce-Ym91bmRlZA==' 'strict-dynamic' 'unsafe-inline' 'unsafe-eval' https:; require-trusted-types-for 'script'; report-uri /report");
    let doc = html::render(
        net::Response {
            url: Url::parse("https://example.org/").unwrap(),
            status: 200,
            meta,
            content_type: "text/html".into(),
            body: br#"<html><head>
                <base href="https://elsewhere.invalid/">
                <script>globalThis.unapproved=true;</script>
                <script nonce="different">globalThis.unapproved=true;</script>
                </head><body><p>pending</p>
                <script id=approved nonce="Ym91bmRlZA==">
                const result=document.querySelector('p');
                let blocked=0;
                for(const update of [
                    ()=>result.innerHTML='blocked',
                    ()=>result.setAttribute('onclick','alert()'),
                    ()=>document.createElement('script').src='other.js',
                    ()=>new Function('return 1'),
                    ()=>eval('1')
                ]) {try{update();}catch(e){blocked++;}}
                const policy=trustedTypes.createPolicy("render",{createHTML:value=>value});
                const safe=policy.createHTML("<strong>visible</strong>");
                result.innerHTML=safe;
                result.append("|"+[blocked,typeof unapproved,document.currentScript.id,
                    trustedTypes.isHTML(safe),document.baseURI].join("|"));
                </script></body></html>"#
                .to_vec(),
        },
        Language::English,
    );
    assert!(doc.live.is_some(), "{:?}", doc.page);
    let result: String = doc.page.runs.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(
        result,
        "visible|5|undefined|approved|true|https://example.org/"
    );
}

#[test]
fn passive_policy_mentions_do_not_cancel_a_valid_script_and_real_meta_stays_inert() {
    let browser = fixture(
        r#"<p>Content-Security-Policy</p><script>
        document.querySelector("p").textContent="active";
    </script>"#,
    );
    assert_eq!(text(&browser.document.page), "active");
    let browser = fixture(
        r#"<meta http-equiv="Content&#45;Security&#45;Policy" content="script-src 'none'">
        <p>inactive</p><script>document.querySelector("p").remove();</script>"#,
    );
    assert!(browser.document.live.is_none());
    assert_eq!(text(&browser.document.page), "inactive");
}

#[test]
fn noscript_fallback_is_markup_with_decoded_links_and_a_bounded_tree() {
    let browser = fixture(
        r#"<html><head><title>Search</title></head><body>
           <noscript><style>table,div,span,p{display:none}</style>
           <meta content="0;url=/retry?a=1&amp;b=2" http-equiv="refresh">
           <div style="display:block">&#1053;&#1072;&#1078;&#1084;&#1080;&#1090;&#1077;
           <a href="/retry?a=1&amp;b=2">&#1079;&#1076;&#1077;&#1089;&#1100;</a>.</div>
           </noscript><p>Hidden by the fallback style</p></body></html>"#,
    );
    let page = &browser.document.page;
    assert!(browser.document.live.is_none());
    assert_eq!(text(page), "Нажмитездесь.");
    let link = page.runs.iter().find(|r| r.role == Role::Link).unwrap();
    assert_eq!(link.target, "https://example.org/retry?a=1&b=2");
    assert_eq!(page.url, "https://example.org/demo");

    let many = fixture(&format!(
        "<body><noscript>{}tail</noscript></body>",
        "<i></i>".repeat(13_000)
    ));
    assert!(!text(&many.document.page).contains("tail"));
}

#[test]
fn noscript_is_inert_raw_text_when_scripts_run() {
    let browser = fixture(
        r#"<body><noscript><style>p{display:none}</style>
           <meta http-equiv="refresh" content="0;url=/unwanted">
           <a href="/retry">A&amp;B</a><script>window.inert=1</script></noscript>
           <p>pending</p>
           <script id="run">const fallback=document.querySelector('noscript');
              document.querySelector('p').textContent=[
                fallback.children.length,fallback.textContent.includes('A&amp;B'),
                document.querySelectorAll('meta').length,typeof inert,document.currentScript.id
              ].join('|');</script></body>"#,
    );
    assert!(browser.document.live.is_some());
    assert_eq!(text(&browser.document.page), "0|true|0|undefined|run");
    assert!(browser.document.page.next_tick.is_none());
}

#[test]
fn large_documents_load_data_without_compiling_html_as_script() {
    let data = "x".repeat(760 * 1024);
    let scripts = "<script>globalThis.n=(globalThis.n||0)+1;</script>".repeat(44);
    let browser = fixture(&format!(
        r#"<html><head>
        <script id=payload type="application/json">{{"large":"{data}"}}</script>
        </head><body><p id=state>pending</p>
        <!-- "; throw new Error("HTML is data"); // -->
        {scripts}
        <script>
        const len = JSON.parse(document.getElementById("payload").textContent).large.length;
        document.getElementById("state").textContent=[len, n, typeof __html].join("|");
        </script></body></html>"#
    ));
    assert_eq!(text(&browser.document.page), "778240|44|undefined");
    assert!(browser.document.live.is_some());
}

#[test]
fn script_dom_and_static_tree_share_the_html5_named_character_table() {
    let browser = fixture(
        r#"<p id=t>&copy; &mdash; &frac12; &NotEqualTilde; &unknown;</p>
        <script>document.getElementById("t").append("!")</script>"#,
    );
    assert_eq!(text(&browser.document.page), "© — ½ ≂\u{338} &unknown;!");
    assert_eq!(scripts::parse_web("entity\n", "&lt;<em>"), None);
}

#[test]
fn textarea_search_uses_the_edited_value_and_keeps_the_dom_default() {
    let mut browser = fixture(
        r#"<form>
        <textarea name=q rows=1 aria-label="Search events">initial</textarea>
        <button type="submit" aria-label="Go"><svg aria-hidden="true"></svg></button>
        <textarea name=notes readonly>same</textarea>
        <p id=result>Waiting</p></form><script>
        const f=document.forms[0], box=f.querySelector("textarea");
        f.onsubmit = e => {
            e.preventDefault();
            const data=new FormData(f,e.submitter);
            document.querySelector('#result').textContent=[
                box.defaultValue, box.textLength, box.value,
                data.get("q"),data.get("notes"),f.elements.length
            ].join("|");
        };
    </script>"#,
    );
    let field = index(&browser.document.page, Role::Field);
    let search = &browser.document.page.runs[field.parse::<usize>().unwrap()];
    assert_eq!(search.text, "Search events");
    assert!(search.target.ends_with("\tinitial"));
    assert!(
        browser
            .document
            .page
            .runs
            .iter()
            .any(|r| r.role == Role::Submit && r.text == "Go")
    );
    let result = page(&mut browser, "event", &format!("{field}\n{field}\tlake"));
    assert!(
        text(&result).contains("initial|4|lake|lake|same|3"),
        "{result:?}"
    );
}

#[test]
fn aria_label_is_a_fallback_and_button_images_preserve_the_control() {
    let browser = fixture(
        r#"<form>
        <input name=q aria-label="Find" value="x">
        <button aria-label="Fallback">Visible</button>
        <button title="Picture button"><img src="/icon" alt="Save"></button>
        <button title="Open"><i></i></button>
    </form>"#,
    );
    let page = &browser.document.page;
    let controls: Vec<_> = page
        .runs
        .iter()
        .filter(|r| matches!(r.role, Role::Submit | Role::Field))
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(controls, ["Find", "Visible", "Save", "Open"]);
    assert!(!page.runs.iter().any(|r| r.role == Role::Image));
}

#[test]
fn click_state_capture_and_prevent_default_survive_multiple_round_trips() {
    let mut b = fixture(
        r#"<button id="count">Count</button><p id="answer">ready</p>
        <a href="/unused">cancel</a><script>
        let n=0;
        const p=document.querySelector('#answer');
        document.addEventListener('click',()=>p.textContent='start ',true);
        document.querySelector('#count').onclick=()=>p.append(String(++n));
        document.querySelector('a').addEventListener('click',e=>{e.preventDefault();p.textContent='cancelled';});
        </script>"#,
    );
    let button = index(&b.document.page, Role::Submit);
    for n in 1..=3 {
        let result = page(&mut b, "event", &button);
        assert!(text(&result).contains(&format!("start {n}")), "{result:?}");
        assert!(b.past.is_empty());
    }
    let link = index(&b.document.page, Role::Link);
    assert!(text(&page(&mut b, "link", &link)).contains("cancelled"));
    let output = page(&mut b, "devtools", "source\n0\nlet n=0");
    assert!(text(&output).contains("let n=0"));
    let tree = page(&mut b, "devtools", "elements\n0\n");
    assert!(!text(&tree).contains("data-oid"));
    page(&mut b, "open", HOME);
    assert!(b.document.live.is_none());
    assert!(b.cache.restore("https://example.org/demo").is_none());
}

#[test]
fn live_input_updates_before_enter_allows_cancellation_and_commits_once() {
    let mut b = fixture(
        r#"<form><input name="q"><button>Go</button></form>
      <p>before</p><script>
        const field=document.querySelector('input');
        const result=document.querySelector('p');
        let changes=0;
        field.onbeforeinput=e=>{if(e.data==='!')e.preventDefault()};
        field.oninput=e=>result.textContent=e.inputType+" "+field.value;
        field.onchange=()=>changes++;
        field.onkeydown=e=>{if(e.key==='Enter' && e instanceof KeyboardEvent){
          e.preventDefault();
          result.textContent="committed "+changes+" "+field.value;
        }};
      </script>"#,
    );
    let field = index(&b.document.page, Role::Field);
    let p = page(&mut b, "input", &format!("{field}\nМир"));
    assert!(text(&p).contains("insertText Мир"));
    let p = page(&mut b, "input", &format!("{field}\nМир!"));
    assert!(p.runs.iter().any(|r| r.target.ends_with("\tМир")));
    let p = page(&mut b, "input", &format!("{field}\nМи"));
    assert!(text(&p).contains("deleteContentBackward Ми"));
    let p = page(&mut b, "event", &format!("{field}\n{field}\tМи"));
    assert!(text(&p).contains("committed 1 Ми"));
    assert!(b.past.is_empty());
}

#[test]
fn forms_handle_quoted_unicode_input_inline_and_registered_events() {
    let mut b = fixture(
        r#"<form id="f"><input name="q" value="old"><button>Go</button></form>
        <p id="answer"></p>
        <script>
        const f=document.getElementById("f");
        let notifications=0;
        f.addEventListener("input",()=>notifications++);
        f.onsubmit=e=>{
            e.preventDefault();
            const v=new FormData(f).get("q");
            document.querySelector('#answer').textContent=notifications+":"+v;
            f.elements[0].value=v.toUpperCase();
        };
        </script>"#,
    );
    let field = index(&b.document.page, Role::Field);
    let submit = index(&b.document.page, Role::Submit);
    let input = "Мир \" + 1";
    let result = page(&mut b, "event", &format!("{submit}\n{field}\t{input}"));
    assert!(text(&result).contains(&format!("1:{input}")), "{result:?}");
    assert!(result.runs.iter().any(|r| r.target.ends_with("МИР \" + 1")));
    let result = page(&mut b, "event", &format!("{field}\n{field}\tEnter"));
    assert!(text(&result).contains("2:Enter"), "{result:?}");
    let mut inline = fixture(r#"<button onclick="this.textContent='clicked'">old</button>"#);
    assert_eq!(text(&page(&mut inline, "event", "0")), "clicked");
}

fn control(browser: &Browser, label: &str) -> String {
    browser
        .document
        .page
        .runs
        .iter()
        .position(|run| run.role == Role::Submit && run.text.contains(label))
        .unwrap_or_else(|| panic!("missing {label}: {:?}", browser.document.page))
        .to_string()
}

#[test]
fn choice_controls_dispatch_events_and_revert_cancelled_clicks() {
    let mut b = fixture(
        r#"
        <form>
        <input type="checkbox" name="star" aria-label="Star">
        <input type="radio" name="side" value="left" checked>
        <input type="radio" name="side" value="right">
        <input type="radio" name="side" value="cancel" onclick="return false">
        <select name="lang" aria-label="Язык"><option value="ru">Русский<option disabled>Skip<option value="en">English</select>
        <button>Save</button></form><p></p>
        <script>
          const f=document.forms[0], p=document.querySelector("p");
          let log="";
          f.oninput=()=>log+="I";
          f.onchange=()=>log+="C";
          f.onsubmit=e=>{
            e.preventDefault();
            p.textContent=log+" "+new URLSearchParams(new FormData(f))+" "+f.querySelector("input:checked").value;
          };
        </script>
    "#,
    );
    for label in [
        "[ ] Star",
        "( ) right",
        "( ) cancel",
        "Язык · Русский",
        "Save",
    ] {
        let i = control(&b, label);
        page(&mut b, "event", &i);
    }
    let result = text(&b.document.page);
    assert!(
        result.contains("[x] Star") && result.contains("(•) right"),
        "{result}"
    );
    assert!(
        result.contains("Язык · English") && !result.contains("Skip"),
        "{result}"
    );
    assert!(
        result.contains("ICICIC star=on&side=right&lang=en on"),
        "{result}"
    );
}

#[test]
fn messaging_clones_graphs_and_transfers_ports_between_async_listeners() {
    let b = fixture(
        r#"<p></p><script>
        const log = value => document.querySelector("p").append(value);
        const channel = new MessageChannel();
        const payload = {name:"queued"};
        payload.back = payload;
        payload.list = new Map([[payload, new Set([payload])]]);
        channel.port2.postMessage(payload);
        payload.name="mutated";
        channel.port1.addEventListener("message",e=>{
            if(e.data.back===e.data && e.data.list.get(e.data).has(e.data))
                log(e.data.name);
            queueMicrotask(()=>log("+"));
        });
        const reply = new MessageChannel();
        channel.port2.onmessage=e=>{
            if (e.data===e.ports[0] && e.target===channel.port2 && e instanceof MessageEvent)
                e.ports[0].postMessage("reply");
        };
        reply.port1.onmessage=e=>log(e.data);
        setTimeout(()=>{
            log("started");
            channel.port1.start();
            channel.port1.postMessage(reply.port2,[reply.port2]);
            reply.port2.postMessage("detached");
        },0);
        log("ready");
    </script>"#,
    );
    assert_eq!(text(&b.document.page), "readystartedqueued+reply");
    assert_eq!(b.document.page.next_tick, None);
}

#[test]
fn window_post_message_checks_target_origin_and_preserves_sender_identity() {
    let b = fixture(
        r#"<p></p><script>
        const log = value => document.querySelector("p").append(value);
        addEventListener("message",e=>{
            if(e.source===self && e.target===window && e.origin===location.origin) log(e.data);
        });
        window.postMessage("x","https://other.invalid");
        window.postMessage("x","http://example.org");
        postMessage("a");
        self.postMessage("b",{targetOrigin:"https://example.org:443/path"});
        window.postMessage("c","*");
        try {postMessage("x","bad origin");} catch(e) {log(e.name);}
        log(typeof __detachBuffer);
    </script>"#,
    );
    assert_eq!(text(&b.document.page), "SyntaxErrorundefinedabc");
}

#[test]
fn binary_transfers_detach_only_after_a_successful_clone() {
    let b = fixture(
        r#"<p></p><script>
        const log = value => document.querySelector("p").append(value);
        const buffer = new Uint8Array([3,7,42]).buffer;
        const first = new Uint8Array(buffer,1);
        const second = new DataView(buffer,2);
        for (const value of [document,()=>{},Symbol(),new MessageChannel().port1]) {
            try {structuredClone({buffer,value},{transfer:[buffer]});}
            catch(e) {if(e instanceof DOMException && e.name==="DataCloneError" && buffer.byteLength===3) log("+");}
        }
        const {port1,port2} = new MessageChannel();
        port1.onmessage=({data})=>{
            if(data.first.buffer===data.second.buffer && data.first.buffer===data.buffer)
                log(data.first[0]+"="+data.second.getUint8(0));
            port1.close();
            port2.postMessage(null);
        };
        port2.postMessage({buffer,first,second},{transfer:[buffer]});
        log(buffer.byteLength);
    </script>"#,
    );
    assert_eq!(text(&b.document.page), "++++07=42");
}

#[test]
fn native_promise_queue_is_drained_between_individual_document_tasks() {
    let b = fixture(
        r#"<p></p><script>
        const add = value => document.querySelector('p').append(value);
        Promise.resolve().then(()=>add('a'));
        queueMicrotask(()=>add('b'));
        Promise.resolve().then(()=>add('c'));
        document.addEventListener("DOMContentLoaded",()=>{
            add('d');
            queueMicrotask(()=>add('e'));
        });
        window.addEventListener("load",()=>{
            add('f');
            Promise.resolve().then(()=>add('g'));
        });
        setTimeout(()=>{
            add('h');
            Promise.resolve().then(()=>{add('i'); queueMicrotask(()=>add('k'));});
            queueMicrotask(()=>add('j'));
        },0);
        setTimeout(()=>add('l'),0);
    </script>"#,
    );
    assert_eq!(text(&b.document.page), "abcdefghijkl");
    assert_eq!(b.document.page.next_tick, None);
}

#[test]
fn legacy_search_forms_advertise_the_encoding_of_the_submitted_bytes() {
    let form = r#"<form action="/search"><input type=hidden name=ie value=windows-1251>
        <input type=hidden name=_charset_ value=unused><input name=q><button>Find</button></form>"#;
    let script = r#"<script>
        document.forms[0].onsubmit = () => true;
        document.body.append(document.characterSet+" "+document.inputEncoding+" "+document.charset);
    </script>"#;
    for live in [false, true] {
        let mut doc = html::render(
            net::Response {
                url: Url::parse("https://example.org/").unwrap(),
                status: 200,
                meta: Default::default(),
                content_type: "text/html; charset=windows-1251".into(),
                body: format!("{form}{}", if live { script } else { "" }).into_bytes(),
            },
            Language::English,
        );
        let submitted = if live {
            assert!(text(&doc.page).contains("windows-1251 windows-1251 windows-1251"));
            let field = index(&doc.page, Role::Field);
            doc.event(
                field.parse().unwrap(),
                &format!("{field}\tось & 1"),
                Language::English,
                &mut devtools::Network::default(),
                &mut devtools::Cache::default(),
            )
            .map(|destination| destination.url)
        } else {
            doc.forms[0].submit("0\tось & 1")
        };
        assert_eq!(
            submitted.unwrap().as_str(),
            "https://example.org/search?ie=UTF-8&_charset_=UTF-8&q=%D0%BE%D1%81%D1%8C+%26+1"
        );
    }
    let other =
        fixture("<form><input type=hidden name=ie value=windows-1251><input name=note></form>");
    assert_eq!(
        other.document.forms[0].submit("0\ttest").unwrap().query(),
        Some("ie=windows-1251&note=test")
    );
}

#[test]
fn static_search_page_collapses_options_and_keeps_the_selected_values() {
    let b = fixture(
        r#"<meta http-equiv=Content-Security-Policy content="script-src 'none'">
        <form><input name=q>
        <select name=region>
            <option>All regions</option><option>Other</option>
            <option selected value=en>English</option>
        </select>
        <select name=when><optgroup disabled><option>Old</option></optgroup>
            <option value=day>Today</option><option>Yesterday</option>
        </select>
        <select disabled name=lang><option value=ru>Russian</option></select>
        <select multiple name=filter><option selected>a<option>b<option selected>c</select>
        <button>Find</button></form><h2>Top result</h2>"#,
    );
    assert!(b.document.live.is_none());
    let rendered = text(&b.document.page);
    for expected in ["English", "Today", "Russian", "Top result"] {
        assert!(rendered.contains(expected), "{rendered}");
    }
    for excluded in ["All regions", "Other", "Old", "Yesterday"] {
        assert!(!rendered.contains(excluded), "{rendered}");
    }
    assert_eq!(
        b.document.forms[0].submit("0\torbita").unwrap().query(),
        Some("region=en&when=day&filter=a&filter=c&q=orbita")
    );
}

#[test]
fn scriptless_get_choices_keep_entered_text_and_submit_with_the_named_button() {
    let (origin, worker) = server(vec![
        ("/", "text/html",r#"<form action="/results?old=1">
            <input name="q" value="before"><input type="checkbox" name="tag" value="rust">
            <select name="view"><option>One</option><option selected value="two">Second</option></select>
            <input type="password" name="password" value="secret">
            <input type="checkbox" name="disabled" disabled checked>
            <button name="go" value="find">Search</button></form>"#.into()),
        ("/results?q=abc+%26+x&tag=rust&view=two&go=find", "text/html", "Results".into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    let field = index(&first, Role::Field);
    assert!(
        first
            .runs
            .iter()
            .any(|run| run.target.ends_with("\tbefore"))
    );
    let toggle = control(&b, "[ ] rust");
    let second = page(&mut b, "event", &format!("{toggle}\n{field}\tabc & x"));
    assert!(
        second
            .runs
            .iter()
            .any(|run| run.target.ends_with("\tabc & x"))
    );
    let result = page(&mut b, "event", &index(&second, Role::Field));
    worker.join().unwrap();
    assert_eq!(text(&result), "Results");
}

#[test]
fn rejected_fetches_are_observable_and_cannot_open_system_urls() {
    let mut b = fixture(
        r#"<button>Try</button><p></p><script>
        const b=document.querySelector('button');
        b.onclick=async()=>{
            const p=document.querySelector('p');
            for (const url of ['https://other.example/path','file:///etc/x','orbita:clear']){
                try { await fetch(url); } catch(e){ p.append('X'); }
            }
            try {await fetch('/x',{method:'POST'});}catch(e){p.append('Y');}
        };
        </script>"#,
    );
    assert_eq!(text(&page(&mut b, "event", "0")), "TryXXXY");
    assert!(b.past.is_empty());
    let mut blocked = fixture(
        "<meta http-equiv='Content-Security-Policy'><button onclick='this.remove()'>hidden</button>",
    );
    assert!(blocked.document.live.is_none());
    assert!(
        page(&mut blocked, "event", "0")
            .runs
            .iter()
            .all(|r| r.role != Role::Submit)
    );
}

fn server(files: Vec<(&'static str, &'static str, String)>) -> (String, thread::JoinHandle<()>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for (path, mime, payload) in files {
            let start = Instant::now();
            let mut stream = loop {
                if let Ok((s, _)) = server.accept() {
                    break s;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(4),
                    "no request for {path}"
                );
                thread::sleep(Duration::from_millis(2));
            };
            stream.set_nonblocking(false).unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {path} HTTP/1.1")
            );
            while !lines.next().unwrap().unwrap().is_empty() {}
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: public,max-age=55\r\nConnection: close\r\n\r\n{payload}",payload.len()).unwrap();
        }
    });
    (origin, worker)
}

fn concurrent_assets(
    document: &'static str,
    mime: &'static str,
    first: &'static str,
    second: &'static str,
) -> Page {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let read = || {
            let mut stream = BufReader::new(listener.accept().unwrap().0);
            stream
                .get_ref()
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                assert_ne!(stream.read_line(&mut request).unwrap(), 0);
            }
            (
                request.split_ascii_whitespace().nth(1).unwrap().to_owned(),
                stream.into_inner(),
            )
        };
        let reply = |mut stream: std::net::TcpStream, kind: &str, body: &str| {
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        };
        let (path, stream) = read();
        assert_eq!(path, "/");
        reply(stream, "text/html", document);
        // Withhold the first response until the other GET has arrived.
        // A serial client cannot pass this barrier.
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut requests = std::collections::BTreeMap::new();
        while requests.len() < 2 && Instant::now() < deadline {
            let Ok((stream, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(2));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut stream = BufReader::new(stream);
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                assert_ne!(stream.read_line(&mut request).unwrap(), 0);
            }
            requests.insert(
                request.split_ascii_whitespace().nth(1).unwrap().to_owned(),
                stream.into_inner(),
            );
        }
        assert_eq!(requests.len(), 2);
        for (path, body) in [("/b", second), ("/a", first)] {
            reply(requests.remove(path).unwrap(), mime, body);
        }
    });
    let mut b = Browser::new(None, Language::English);
    let output = page(&mut b, "open", &url);
    server.join().unwrap();
    output
}

#[test]
fn deferred_scripts_overlap_network_io_but_execute_in_source_order() {
    let js = "document.querySelector('p').append(document.currentScript.id);";
    let output = concurrent_assets(
        r#"<p></p><script defer id="a" src="/a"></script><script defer id="b" src="/b"></script>"#,
        "text/javascript",
        js,
        js,
    );
    assert_eq!(text(&output), "ab");
}

#[test]
fn stylesheets_overlap_network_io_but_cascade_in_source_order() {
    let output = concurrent_assets(
        r#"<link rel=stylesheet href="/a"><link rel="STYLESHEET" href="/b">
            <p id=keep>ordered</p><p id=hide>out of order</p>"#,
        "text/css",
        "#keep {display:none} #hide {display:block} p {color:#418}",
        "#keep {display:block} #hide {display:none}",
    );
    assert_eq!(text(&output), "ordered");
    let i = output
        .runs
        .iter()
        .position(|run| run.text == "ordered")
        .unwrap();
    assert_eq!(output.appearance.text(i).ink, 0x441188ff);
}

#[test]
fn large_script_sets_paint_first_then_load_one_parser_resource_per_turn() {
    let markup = r#"<p>first paint</p>
        <script>const events=[]; document.addEventListener("DOMContentLoaded",()=>{
            events.push("ready");
            document.querySelector("p").textContent=events.join("|");
        });</script>
        <script id=one src="/one.js"></script>
        <script id=deferred src="/deferred.js" defer></script>
        <script id=two src="/two.js"></script>
        <script>events.push("inline")</script>
        <script id=three src="/three.js"></script>
        <link rel=stylesheet href="/theme.css">"#;
    let external = || String::from("events.push(document.currentScript.id);");
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        ("/one.js", "text/javascript", external()),
        ("/two.js", "text/javascript", external()),
        ("/three.js", "text/javascript", external()),
        ("/deferred.js", "text/javascript", external()),
        ("/theme.css", "text/css", "p { color: #c20044 }".into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    let initial = page(&mut b, "open", &origin);
    assert_eq!(text(&initial), "first paint");
    assert!(initial.next_tick.is_some());
    for expected in [0, 0, 1, 2, 2, 3] {
        let network = text(&page(&mut b, "devtools", "network\n0\n  script  "));
        assert_eq!(network.matches("GET 200").count(), expected, "{network}");
        assert_eq!(text(&b.document.page), "first paint");
        assert!(b.document.live.as_ref().unwrap().loading());
        b.document.tick(b.lang, &mut b.network, &mut b.cache);
    }
    assert_eq!(
        text(&b.document.page),
        "one|two|inline|three|deferred|ready"
    );
    assert!(!b.document.live.as_ref().unwrap().loading());
    assert!(b.document.page.next_tick.is_none());
    worker.join().unwrap();
}

#[test]
fn navigating_away_discards_unstarted_parser_requests_and_timeouts() {
    let markup = (1..=4)
        .map(|i| format!(r#"<script src="/{i}.js"></script>"#))
        .collect::<String>();
    let (origin, worker) = server(vec![
        ("/", "text/html", markup),
        ("/next", "text/html", "<p>next document</p>".into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    assert!(first.next_tick.is_some());
    let second = page(&mut b, "open", &format!("{origin}/next"));
    assert!(second.next_tick.is_none());
    assert_eq!(text(&second), "next document");
    worker.join().unwrap();
}

#[test]
fn custom_elements_upgrade_live_nodes_preserving_identity_attributes_and_event_order() {
    let b = fixture(
        r#"<orb-title text="Intro"></orb-title><p></p>
       <script>
        const events=[];
        const node=document.querySelector('orb-title');
        const parent=node.parentNode;
        class NameTag extends HTMLElement {
            static observedAttributes=["text"];
            constructor(){super(); events.push("new");}
            connectedCallback(){events.push("attached");}
            disconnectedCallback(){events.push("detached");}
            attributeChangedCallback(key,old,next){
                events.push([key,old,next].join(":"));
                this.textContent=next||"";
            }
        }
        customElements.whenDefined("orb-title").then(ctor=>{
            events.push(ctor===NameTag?"defined":"failed");
            document.querySelector("p").textContent=events.join("|");
        });
        customElements.define("orb-title",NameTag);
        if(node!==document.querySelector("orb-title") || !(node instanceof NameTag))
            throw new Error("The node was replaced");
        node.setAttribute("text","Updated");
        node.setAttribute("color","ignored");
        node.remove();
        parent.prepend(node);
        events.push(customElements.getName(NameTag));
       </script>"#,
    );
    assert_eq!(
        text(&b.document.page),
        "Updatednew|text::Intro|attached|text:Intro:Updated|detached|attached|orb-title|defined"
    );
}

#[test]
fn custom_elements_support_detached_upgrade_create_element_and_direct_constructor() {
    let b = fixture(
        r#"<p></p><div id=mount></div>
       <script>
        const counts=[];
        const detached=document.createElement("orb-tile");
        class Tile extends HTMLElement {
            constructor(){super(); this.textContent="tile";}
            connectedCallback(){counts.push("+");}
            disconnectedCallback(){counts.push("-");}
        }
        customElements.define("orb-tile",Tile);
        counts.push(detached instanceof Tile);
        customElements.upgrade(detached);
        counts.push(detached instanceof Tile);
        const parent=document.getElementById("mount");
        parent.append(detached,new Tile(),document.createElement("orb-tile"));
        counts.push(parent.textContent);
        parent.replaceChildren();
        try{customElements.define("orb-tile",Tile);} catch(e){counts.push(e.name);}
        document.querySelector("p").textContent=counts.join("|");
       </script>"#,
    );
    assert_eq!(
        text(&b.document.page),
        "false|true|+|+|+|tiletiletile|-|-|-|NotSupportedError"
    );
}

#[test]
fn templates_keep_an_inert_tree_and_script_order_when_imported() {
    let b = fixture(
        r#"<template id=story><article><strong>base</strong>
        <script>throw new Error("template executed")</script></article></template>
        <main></main><script id=mount>
          const template=document.getElementById("story");
          if(document.querySelector("article") || document.scripts.length!==1)
            throw new Error("template leaked");
          const copy=document.importNode(template,true);
          const fragment=copy.content.cloneNode(true);
          const title=fragment.querySelector("strong");
          if(title.getRootNode()!==fragment || title.isConnected) throw new Error("Invalid container");
          title.insertAdjacentText("beforebegin",document.currentScript.id+"|");
          title.textContent="copy";
          const root=document.querySelector("main");
          root.append(fragment);
          root.insertAdjacentElement("beforeend",document.createElement("b")).textContent="|"+template.content.querySelector("strong").textContent;
        </script>"#,
    );
    assert_eq!(text(&b.document.page), "mount|copy|base");
}

#[test]
fn navigation_timing_uses_the_measured_response_and_user_marks() {
    let mut meta = net::Meta::default();
    meta.request_ms = 43;
    meta.response_ms = 91;
    meta.elapsed_ms = 217;
    let doc=html::render(net::Response{
        url:Url::parse("https://example.org/").unwrap(),status:200,meta,
        content_type:"text/html".into(),body:br#"<p>loading</p><script>
          const p=performance, n=p.getEntriesByType("navigation")[0];
          p.mark("a",{startTime:46});
          p.mark("b",{startTime:98});
          const m=p.measure("span","a","b");
          p.clearMarks("a");
          addEventListener("load",()=>{
            document.querySelector("p").textContent=[n.requestStart,n.responseStart,n.responseEnd,
              p.timing.responseStart-p.timing.navigationStart,p.now()>=217,
              n.domInteractive>=217,n.loadEventStart>=n.domComplete,
              m.duration,p.getEntriesByName("a").length,p.getEntriesByType("measure").length].join("|");
          });
        </script>"#.to_vec()
    },Language::English);
    assert_eq!(text(&doc.page), "43|91|217|91|true|true|true|52|0|1");
}

#[test]
fn canvas_composites_pixels_into_the_embedded_reader_and_preserves_live_markup() {
    let b = fixture(
        r##"<p>failed</p><canvas width=24 height=12>fallback</canvas><script>
        const c=document.querySelector("canvas"), ctx=c.getContext("2d");
        const off=document.createElementNS("http://www.w3.org/1999/xhtml","canvas");
        off.width=off.height=1;
        const probe=off.getContext("2d");
        probe.fillStyle="hsl(120,100%,50%)";probe.fillRect(0,0,1,1);
        const green=probe.getImageData(0,0,1,1);
        ctx.fillStyle="#113355";ctx.fillRect(0,0,4,2);
        ctx.save();ctx.globalAlpha=.5;ctx.fillStyle="rgb(255,255,255)";
        ctx.fillRect(2,0,2,1);ctx.restore();
        ctx.putImageData(green,1,0);
        const pixels=ctx.getImageData(-1,0,4,1).data;
        const test=c instanceof HTMLCanvasElement && ctx instanceof CanvasRenderingContext2D &&
          c.getContext("2d")===ctx && c.getContext("webgl")===null &&
          c.toDataURL().startsWith("data:image/png;base64,") && c.outerHTML.startsWith("<canvas") &&
          green instanceof ImageData && ctx.fillStyle==="#113355" &&
          pixels.join(",")==="0,0,0,0,17,51,85,255,0,255,0,255,136,153,170,255";
        if(test)document.querySelector("p").textContent="painted";
        </script>"##,
    );
    let page = &b.document.page;
    assert!(text(page).contains("painted"), "{page:?}");
    let image = page.runs.iter().find(|r| r.role == Role::Image).unwrap();
    let raster = b.document.embedded.raster(&image.target).unwrap();
    assert_eq!((raster.width, raster.height), (24, 12));
    let (w, h, pixels) = workspace::document::read_picture(&raster.encoded).unwrap();
    assert_eq!((w, h), (24, 12));
    assert_eq!(&pixels[..9], &[17, 51, 85, 0, 255, 0, 136, 153, 170]);
}

#[test]
fn canvas_size_reset_clipping_and_invalid_buffers_obey_shared_limits() {
    let b = fixture(
        r##"<p>failed</p><script>
        const c=document.createElement("canvas");
        const ok=c.width===300 && c.height===150;
        c.width=8;c.height=3;
        const ctx=c.getContext("2d");
        ctx.fillStyle="red";ctx.fillRect(9,4,-3,-3);ctx.clearRect(6,1,1,1);
        const pixels=ctx.getImageData(6,1,2,1).data;
        c.width=8;
        const reset=ctx.fillStyle==="#000000" && ctx.getImageData(7,1,1,1).data[3]===0;
        let err;
        try { ctx.getImageData(0,0,1024,1024); }catch(e){err=e.name}
        c.width=2049;
        if (ok && pixels.join(",")==="0,0,0,0,255,0,0,255" && reset && err==="IndexSizeError" &&
            c.getContext("2d")===null && c.toDataURL()==="data:,")
          document.querySelector("p").textContent="ok";
        </script>"##,
    );
    assert_eq!(text(&b.document.page), "ok");
    for (size, data) in [
        ("0x1", ""),
        ("1x1", "AAAA"),
        ("2049x1", "A==="),
        ("512x512", ""),
        ("1x1", "AAAAAAA!"),
    ] {
        assert!(pictures::canvas(size, data).is_none());
    }
}

#[test]
fn image_api_uses_real_dimensions_decoded_content_and_origin_checks() {
    let (origin,worker)=server(vec![
        ("/","text/html",r#"<p>start</p><script>
        const result=document.querySelector("p");
        const a=new Image(200,100);
        a.onload=()=>result.append("|"+[a.complete,a.width,a.height,a.naturalWidth,a.naturalHeight].join(","));
        a.src="/ignored";
        a.src="/sign.svg";
        a.decode().then(()=>result.append("|decoded"));
        const b=document.createElement("img");
        b.onerror=()=>result.append("|denied");
        b.src="https://example.invalid/missing.png";
        const c=new Image();
        c.onload=()=>result.append("|"+c.naturalWidth);
        c.src="data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='24'%20height='24'%3E%3Crect%20width='20'%20height='20'/%3E%3C/svg%3E";
        </script>"#.into()),
        ("/sign.svg","image/svg+xml",r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="28"><rect width="40" height="23"/></svg>"#.into())
    ]);
    let mut b = Browser::new(None, Language::English);
    let page = page(&mut b, "open", &origin);
    worker.join().unwrap();
    assert_eq!(text(&page), "start|true,200,100,48,28|decoded|denied|24");
}

#[test]
fn late_script_interrupt_keeps_the_previous_paint_and_loads_its_stylesheet() {
    let (origin, worker) = server(vec![
        (
            "/",
            "text/html",
            r#"<link rel=stylesheet href="/look.css"><p>first</p><b>secondary</b>
          <script src="/early"></script><script src="/busy"></script>
          <script src="/unused"></script><script src="/unused2"></script>"#
                .into(),
        ),
        (
            "/early",
            "text/javascript",
            "document.querySelector('p').textContent='updated';".into(),
        ),
        ("/busy", "text/javascript", "for(;;){}".into()),
        ("/look.css", "text/css", "b{display:none}".into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    assert_eq!(text(&first), "firstsecondary");
    b.document.tick(b.lang, &mut b.network, &mut b.cache);
    assert_eq!(text(&b.document.page), "updatedsecondary");
    b.document.tick(b.lang, &mut b.network, &mut b.cache);
    assert_eq!(text(&b.document.page), "updated");
    assert!(b.document.live.is_none() && b.document.page.next_tick.is_none());
    assert!(b.document.page.status.contains("Script stopped"));
    worker.join().unwrap();
}

#[test]
fn connected_scripts_observe_load_errors_and_inert_fragment_rules() {
    let markup = r#"<p>ready</p><script>
        const out=document.querySelector("p");
        const fragment=document.createElement("section");
        fragment.innerHTML='<script src="never.js"><\/script>';
        document.body.append(fragment);
        const bad=document.createElement("script");
        bad.src="https://another.invalid/forbidden.js";
        bad.onerror=()=>out.append(" denied");
        document.head.append(bad);
        const active=document.createElement("script");
        active.onload=()=>{out.append(" loaded");document.head.append(active);};
        document.head.append(active);
        active.src="./added.js";
    </script>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        (
            "/added.js",
            "text/javascript",
            r#"out.append(" "+new URL(document.currentScript.src).pathname);"#.into(),
        ),
    ]);
    let mut b = Browser::new(None, Language::English);
    let result = page(&mut b, "open", &origin);
    worker.join().unwrap();
    assert_eq!(text(&result), "ready denied /added.js loaded");
    assert_eq!(
        text(&page(&mut b, "devtools", "network\n0\nforbidden.js"))
            .matches("GET")
            .count(),
        0
    );
}

#[test]
fn queued_script_bursts_continue_on_the_next_turn() {
    let mut b = fixture(
        r#"<p>pending</p><script>
        let failures=0;
        for(let i=0;i<10;i++) {
          const s=document.createElement('script');
          s.src='https://elsewhere.invalid/'+i;
          s.onerror=()=>document.querySelector('p').textContent=String(++failures);
          document.head.appendChild(s);
        }
    </script>"#,
    );
    assert_eq!(text(&b.document.page), "8");
    assert!(b.document.page.next_tick.is_some());
    let done = page(&mut b, "tick", "");
    assert_eq!(text(&done), "10");
    assert!(done.next_tick.is_none());
}

#[test]
fn async_xhr_delivers_network_events_and_an_aborted_request_never_runs() {
    let markup = r#"<p>waiting</p><script>
        const old=new XMLHttpRequest();
        const log=[];
        old.open("GET","/cancelled");
        old.onabort=()=>log.push("aborted");
        old.send();
        old.abort();
        const req=new XMLHttpRequest();
        req.onreadystatechange=()=>log.push(req.readyState);
        req.open("GET","/answer");
        req.responseType="json";
        req.onprogress=e=>log.push(e.loaded);
        req.onload=()=>log.push(req.status,req.response.value,req.getResponseHeader("content-type"));
        req.onloadend=()=>document.querySelector("p").textContent=log.join("/");
        req.send();
    </script>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        ("/answer", "application/json", r#"{"value":42}"#.into()),
    ]);
    let mut browser = Browser::new(None, Language::English);
    let p = page(&mut browser, "open", &origin);
    assert!(
        text(&p).contains("aborted/1/2/3/12/4/200/42/application/json"),
        "{p:?}"
    );
    worker.join().unwrap();
}

#[test]
fn real_same_origin_external_sheet_script_and_json_fetch_reuse_fresh_assets() {
    let markup = r#"<link rel="stylesheet" href="/style.css"><style>.show{display:block}</style>
       <p class="ad">ad</p><p class="show">content</p>
       <button>Load</button><p id="result">waiting</p><script src="/app.js"></script>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        (
            "/app.js",
            "text/javascript",
            r#"document.querySelector('button').onclick=async()=>{
            const r=await fetch('/data');
            const json=await r.json();
            document.querySelector('#result').textContent=r.status+':'+json.count;
        }"#
            .into(),
        ),
        ("/style.css", "text/css", ".ad,.show{display:none}".into()),
        ("/data", "application/json", r#"{"count":42}"#.into()),
        ("/next", "text/html", markup.into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    assert_eq!(text(&first), "contentLoadwaiting", "{first:?}");
    let second = page(&mut b, "event", &index(&first, Role::Submit));
    assert_eq!(text(&second), "contentLoad200:42");
    let next = page(&mut b, "open", &format!("{origin}/next"));
    assert_eq!(text(&next), "contentLoadwaiting");
    worker.join().unwrap();
    let log = text(&page(&mut b, "devtools", "network\n0\n"));
    for s in ["CACHE  style", "CACHE  script", "fetch", "/data"] {
        assert!(log.contains(s), "{log}");
    }
}

#[test]
#[ignore = "requires local React 18 UMD packages in ORBITA_REACT_UMD"]
fn production_react_counter_click_runs_in_quickjs() {
    let root = std::env::var_os("ORBITA_REACT_UMD")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../target/react-check/node_modules"));
    let markup = r#"<div id="root"></div>
       <script src="/react.js"></script><script src="/dom.js"></script>
       <script>function Demo(){
         const [value,set]=React.useState(20);
         return React.createElement("button",{onClick:()=>set(v=>v+1)},String(value))
       } ReactDOM.createRoot(document.getElementById('root')).render(React.createElement(Demo));</script>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        (
            "/react.js",
            "application/javascript",
            fs::read_to_string(root.join("react/umd/react.production.min.js")).unwrap(),
        ),
        (
            "/dom.js",
            "application/javascript",
            fs::read_to_string(root.join("react-dom/umd/react-dom.production.min.js")).unwrap(),
        ),
    ]);
    let mut b = Browser::new(None, Language::English);
    // React's concurrent renderer may yield after its frame budget. Follow
    // only ticks requested by the application, as the hosted window does.
    fn rendered(b: &mut Browser, event: &str, arg: &str, expected: &str) -> Page {
        let mut current = page(b, event, arg);
        for _ in 0..8 {
            if text(&current) == expected {
                break;
            }
            let Some(ms) = b.document.page.next_tick.filter(|&delay| delay <= 100) else {
                break;
            };
            thread::sleep(Duration::from_millis(ms as u64));
            let reply = b.handle("tick", "");
            if !reply.starts_with("idle\n") {
                current = Page::decode(&reply).unwrap();
            }
        }
        assert_eq!(text(&current), expected, "{current:?}");
        current
    }
    let first = rendered(&mut b, "open", &origin, "20");
    worker.join().unwrap();
    let button = index(&first, Role::Submit);
    rendered(&mut b, "event", &button, "21");
    rendered(&mut b, "event", &button, "22");
}

#[test]
fn page_script_errors_reach_console_but_later_scripts_share_the_same_globals() {
    let mut b = fixture(
        r#"<p>initial</p><script>
        console.log('loading', {page: 2});
        let value=40;
        throw new Error('one broken script');
        </script>
        <script>if (</script>
        <script>
          document.querySelector('p').textContent=String(value+2);
          console.warn('after exception');
          console.assert(false, 'still running');
        </script>"#,
    );
    assert_eq!(text(&b.document.page), "42");
    let output = text(&page(&mut b, "devtools", "console\n0\n"));
    for expected in [
        "loading",
        r#"{"page":2}"#,
        "one broken script",
        "SyntaxError",
        "after exception",
        "still running",
    ] {
        assert!(output.contains(expected), "{output}");
    }
    let filtered = text(&page(&mut b, "devtools", "console\n0\nwarn"));
    assert!(filtered.contains("after exception") && !filtered.contains("loading"));
}

#[test]
fn quickjs_es_modules_resolve_relative_imports_and_dynamic_imports_on_click() {
    let markup = r#"<p>pending</p><button>More</button>
        <script nomodule>document.querySelector('p').remove()</script>
        <script type="module" src="/assets/main.js"></script>"#;
    let main = r#"
        import {multiply} from './math.js';
        import {six} from '../constants.js';
        const value = await Promise.resolve(multiply(six,7));
        document.querySelector('p').textContent=String(value);
        console.info(import.meta.url);
        document.querySelector('button').onclick=async()=>{
          const lazy=await import('./lazy.js');
          document.querySelector('p').textContent=lazy.message;
        };
    "#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        ("/assets/main.js", "application/javascript", main.into()),
        (
            "/assets/math.js",
            "text/javascript",
            "export const multiply=(a,b)=>a*b;".into(),
        ),
        (
            "/constants.js",
            "text/javascript",
            "export const six=6;".into(),
        ),
        (
            "/assets/lazy.js",
            "application/javascript",
            "export const message='ok';".into(),
        ),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    let log = text(&page(&mut b, "devtools", "console\n0\n"));
    assert_eq!(text(&first), "42More", "{log}");
    assert!(log.contains(&format!("{origin}/assets/main.js")));
    let next = page(&mut b, "event", &index(&first, Role::Submit));
    assert_eq!(text(&next), "okMore");
    worker.join().unwrap();
}

#[test]
fn module_policy_and_wrong_mime_do_not_remove_the_other_page_scripts() {
    let markup = r#"<p>pending</p>
        <script src="/not-js"></script>
        <script type=module>import "file:///invalid";</script>
        <script type=module>import "https://cdn.example.com/script.js";</script>
        <script type=module>import "bare-package";</script>
        <script type=module>document.querySelector("p").textContent="still here";</script>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", markup.into()),
        (
            "/not-js",
            "text/plain",
            "document.querySelector('p').remove()".into(),
        ),
    ]);
    let mut b = Browser::new(None, Language::English);
    let first = page(&mut b, "open", &origin);
    worker.join().unwrap();
    let log = text(&page(&mut b, "devtools", "console\n0\n"));
    assert_eq!(text(&first), "still here", "{log}");
    assert!(
        log.contains("Script unavailable")
            && log.matches("Unsupported module specifier").count() == 3,
        "{log}"
    );
}

#[test]
fn delayed_page_turns_run_without_input_and_stop_after_cancellation() {
    let mut b = fixture(
        r#"<p>start</p><script>
        const out=document.querySelector('p');let n=0;
        const id=setInterval(()=>{out.textContent=String(++n);if(n===2)clearInterval(id)},30);
        setTimeout(()=>{},5);
    </script>"#,
    );
    assert_eq!(text(&b.document.page), "start");
    assert!(b.document.page.next_tick.is_some());
    for i in 1..=2 {
        thread::sleep(Duration::from_millis(60));
        let next = page(&mut b, "tick", "");
        assert_eq!(text(&next), i.to_string());
        assert_eq!(next.next_tick.is_some(), i < 2);
    }
    assert_eq!(b.handle("tick", ""), "idle\n0");
}

#[test]
fn paused_timer_replies_do_not_reencode_or_replace_an_unchanged_document() {
    let mut b =
        fixture(r#"<p>still</p><script>setTimeout(()=>document.body.remove(),60000)</script>"#);
    assert_eq!(text(&b.document.page), "still");
    let value = b.handle("tick", "");
    assert!(value.starts_with("idle\n") && value.len() < 24, "{value}");
    assert_eq!(text(&b.document.page), "still");
}

#[test]
fn viewport_reflows_existing_css_and_dispatches_media_change_without_script_restart() {
    let mut b = fixture(
        r#"<style>
      .small {display:none}
      @media (max-width: 600px){.small{display:block}.wide{display:none}}
      @media (prefers-color-scheme: dark){ body{background: #122639} }
      </style><p class="small">compact</p><p class="wide">large</p>
      <p id="state">before</p>
      <script>
        const state=document.getElementById("state");
        let resizes=0;
        const m=matchMedia("screen and (max-width: 600px)");
        const dark=matchMedia("(prefers-color-scheme: dark)");
        m.addListener(e=>state.append(" mq:"+e.matches));
        dark.onchange=e=>state.append(" dark:"+e.matches);
        window.addEventListener("resize",()=>{
          state.textContent=++resizes+" "+document.documentElement.clientWidth+"x"+visualViewport.height;
        });
      </script>"#,
    );
    assert!(text(&b.document.page).contains("large"));
    let p = page(&mut b, "viewport", "420,610,0,0");
    let visible = text(&p);
    assert!(
        visible.contains("compact") && visible.contains("1 420x610 mq:true"),
        "{visible:?}"
    );
    assert!(!visible.contains("large"));
    let p = page(&mut b, "viewport", "410,610,0,0");
    assert!(text(&p).contains("2 410x610"));
    assert!(!text(&p).contains("mq:"));
    let p = page(&mut b, "viewport", "410,610,1,0");
    assert!(text(&p).contains("2 410x610 dark:true"), "{p:?}");
    assert_eq!(p.appearance.canvas, 0x122639ff);
    assert_eq!(b.handle("viewport", "410,610,1,0"), "idle\n0");
    assert_eq!(b.handle("viewport", "0,610,1,0"), "error\ninvalid viewport");
    assert!(b.past.is_empty());
}

#[test]
fn responsive_style_reflows_without_quickjs_or_script_permissions() {
    let mut b = fixture(
        r#"<style>
      @media (max-width: 440px){a{display:none}}
      @media (prefers-reduced-motion: reduce){p{color: #543210}}
      </style><p>motion</p><a href="/next">Next</a>"#,
    );
    assert!(b.document.live.is_none());
    let p = page(&mut b, "viewport", "400,450,1,1");
    assert!(!text(&p).contains("Next"));
    let i = p.runs.iter().position(|r| r.text == "motion").unwrap();
    assert_eq!(p.appearance.text(i).ink, 0x543210ff);
    let p = page(&mut b, "viewport", "900,450,0,0");
    assert!(text(&p).contains("Next"));
}

#[test]
#[ignore = "run in isolation with both ORBITA_BROWSER_BOOTSTRAP modes"]
fn measure_browser_first_script_on_fresh_documents() {
    // No network or sleeps. Include HTML parsing, a fresh isolated runtime,
    // a script, DOM projection and first layout. Exclude teardown and checks.
    let mut durations = Vec::with_capacity(100);
    for i in 0..105 {
        let input = format!(
            r#"<p id="value">Page {i}</p><script>
                const node = document.getElementById('value');
                node.textContent += " " + new URL("/next", location.href).pathname;
            </script>"#
        );
        let start = std::time::Instant::now();
        let browser = fixture(&input);
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(text(&browser.document.page), format!("Page {i} /next"));
        if i >= 5 {
            durations.push(elapsed);
        }
    }
    durations.sort_unstable();
    eprintln!(
        "BROWSER_FIRST_SCRIPT count={} p50_ns={} p95_ns={}",
        durations.len(),
        durations[49],
        durations[94]
    );
}

#[test]
fn repeated_http_documents_get_independent_sdk_runtimes() {
    let source = include_str!("../../../scripts/fixtures/web/sdk-runtime.html");
    let (origin, worker) = server(vec![
        ("/first", "text/html", source.into()),
        ("/ready/first/6", "text/plain", "ok".into()),
        ("/second", "text/html", source.into()),
        ("/ready/second/7", "text/plain", "ok".into()),
    ]);
    let mut browser = Browser::new(None, Language::English);
    for (path, expected) in [("first", "6 m"), ("second", "7 m")] {
        let result = page(&mut browser, "open", &format!("{origin}/{path}"));
        assert!(text(&result).contains(expected), "{}", text(&result));
    }
    worker.join().unwrap();
}

#[test]
fn trusted_runtime_preserves_author_debug_info_and_fresh_document_state() {
    // Bytecode is shared, while the DOM, author text and prototypes are
    // private to each document. The source-only build has the same rules.
    for name in ["first", "second"] {
        let b = fixture(&format!(
            r#"<p id="out">{name}</p><script>
            function pageFunction() {{ return "author_marker"; }}
            const p=document.querySelector('#out');
            p.textContent += "|" + [
                typeof Node.prototype.previousPage,
                typeof globalThis.__orbitaRandom,
                pageFunction.toString().includes("author_marker"),
                new TextEncoder().encode("ok").length
            ].join("|");
            Node.prototype.previousPage = true;
            </script>"#
        ));
        assert_eq!(
            text(&b.document.page),
            format!("{name}|undefined|undefined|true|2")
        );
    }
}

#[test]
fn crypto_typed_arrays_limits_and_uuid_are_available_to_page_scripts() {
    let b = fixture(concat!(
        "<p id='out'>before</p><script>document.querySelector('#out').textContent=",
        include_str!("../../../tests/ports/web-random.js"),
        "</script>"
    ));
    assert_eq!(text(&b.document.page), "ok");
}

#[test]
fn crypto_uuid_requires_secure_context_and_uses_the_document_origin() {
    for (url, expected) in [
        ("http://example.org/", "false|undefined|32"),
        ("http://localhost.evil.test/", "false|undefined|32"),
        ("http://127.0.0.1:3443/", "true|function|32"),
        ("http://[::1]/", "true|function|32"),
        ("https://example.org/", "true|function|32"),
    ] {
        let result = html::render(
            net::Response {
                status: 200,
                url: Url::parse(url).unwrap(),
                content_type: "text/html".into(),
                meta: Default::default(),
                body: br#"<base href="https://elsewhere.test/"><p id="out">before</p>
                <script>document.querySelector('#out').textContent=[
                    isSecureContext,typeof crypto.randomUUID,
                    crypto.getRandomValues(new Uint8Array(32)).length
                ].join('|');</script>"#
                    .to_vec(),
            },
            Language::English,
        );
        assert_eq!(text(&result.page), expected, "{url}");
    }
}

#[test]
fn url_uses_native_parser_and_live_search_params_do_not_grant_network_access() {
    let b = fixture(
        r#"<base href="/notes/"><p id="out">before</p><a href="../résumé">Link</a>
      <script>
        const u=new URL("report?foo=first&bar=ok&foo=second",document.baseURI);
        const params=u.searchParams;
        params.set("foo","two spaces");
        params.append("key","a+b");
        u.hash="see";
        u.port="443";
        const a=document.querySelector("a");
        document.querySelector('#out').textContent=JSON.stringify([
          u.href,u.origin,a.href,URL.canParse("::invalid"),URL.canParse("../",document.baseURI)
        ]);
        u.search="?again=1";
        document.querySelector('#out').append(params.get("again"));
      </script>"#,
    );
    let value = text(&b.document.page);
    assert!(
        value.contains("https://example.org/notes/report?foo=two+spaces&bar=ok&key=a%2Bb#see"),
        "{value}"
    );
    assert!(
        value.contains("https://example.org/r%C3%A9sum%C3%A9"),
        "{value}"
    );
    assert!(value.contains("false,true]1"), "{value}");
}

#[test]
fn fetch_request_headers_binary_clone_and_abort_signal() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    let worker = thread::spawn(move || {
        let mut conn = BufReader::new(server.accept().unwrap().0);
        let mut line = String::new();
        conn.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /data "));
        loop {
            line.clear();
            assert!(conn.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
        }
        conn.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nContent-Type: application/octet-stream\r\nContent-Language: ru\r\nSet-Cookie: private\r\n\r\n\x00\x80\xffX").unwrap();
    });
    let doc=html::render(
        net::Response{
            status:200,url,content_type:"text/html".into(),meta:Default::default(),
            body:br#"<p id="out">before</p>
             <script>
               const out=document.querySelector('#out');
               const controller=new AbortController();
               out.addEventListener("click",()=>out.textContent="failed",{signal:controller.signal});
               const skipped=fetch("/aborted",{signal:controller.signal});
               controller.abort();
               out.click();
               (async()=>{
                 let result="";
                 try {await skipped;}catch(e){ result+=e.name; }
                 const r=await fetch(new Request("/data").clone());
                 const clone=r.clone();
                 const data=new Uint8Array(await r.arrayBuffer());
                 result+=" "+data.join(",")+" "+r.headers.get("CONTENT-LANGUAGE");
                 result+=" "+r.headers.has("set-cookie")+" "+r.bodyUsed+" "+clone.bodyUsed;
                 result+=" "+(await clone.bytes()).length;
                 out.textContent=result;
               })();
             </script>"#.to_vec()
        },Language::English);
    assert!(
        text(&doc.page).contains("AbortError 0,128,255,88 ru false true false 4"),
        "{:?}",
        doc.page
    );
    worker.join().unwrap();
}

#[test]
fn utf8_buffers_streaming_base64_and_local_json_responses() {
    let b = fixture(
        r#"<p>before</p><script>
       (async()=>{
         const value="A✓🌍";
         const bytes=new TextEncoder().encode(value);
         const decoder=new TextDecoder();
         const first=decoder.decode(bytes.subarray(0,6),{stream:true});
         const last=decoder.decode(bytes.subarray(6));
         const small=new Uint8Array(5);
         const part=new TextEncoder().encodeInto(value,small);
         const result=await Response.json({value:first+last}).json();
         const headers=new Headers([["Accept","a"],["accept","b"]]);
         document.querySelector('p').textContent=[result.value,part.read,part.written,
           atob(btoa("binary")),headers.get("Accept")].join("|");
       })();
    </script>"#,
    );
    assert!(
        text(&b.document.page).contains("A✓🌍|2|4|binary|a, b"),
        "{:?}",
        b.document.page
    );
}

#[test]
fn mutation_observer_filters_batches_and_disconnects_on_the_real_dom() {
    let b = fixture(
        r#"<div id="root"><span id="label" class="old">first</span></div><p>before</p>
      <script>
        const label=document.querySelector('#label');
        const observer=new MutationObserver((items,owner)=>{
          owner.disconnect();
          document.querySelector('p').textContent=items.map(e=>e.type+":"+(e.oldValue??e.addedNodes.length)).join("/");
          label.setAttribute("class","ignored");
        });
        observer.observe(document.querySelector('#root'),{subtree:true,childList:true,
          attributeOldValue:true,attributeFilter:["class"],characterDataOldValue:true});
        label.setAttribute("title","skip");
        label.className="new";
        label.firstChild.data="next";
        label.append(" end");
      </script>"#,
    );
    assert!(
        text(&b.document.page).contains("attributes:old/characterData:first/childList:1"),
        "{:?}",
        b.document.page
    );
}

#[test]
fn approved_subresources_are_verified_on_bytes_and_cache_entries_cannot_hide_a_changed_digest() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha384};
    let source = b"\xef\xbb\xbfdocument.querySelector('h1').append('!')";
    let css = b"h1 {color:#123abc}";
    let hash = |s: &[u8]| format!("sha384-{}", STANDARD.encode(Sha384::digest(s)));
    let script_hash = hash(source);
    let sheet_hash = hash(css);
    let html = format!(
        r#"<link rel=stylesheet href="/css" integrity="{sheet_hash}">
        <h1>verified</h1>
        <script src="/app" integrity="{script_hash}"></script>
        <script src="/app" integrity="{sheet_hash}"></script>"#
    );
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    let worker = thread::spawn(move || {
        for _ in 0..3 {
            let mut conn = BufReader::new(server.accept().unwrap().0);
            let mut line = String::new();
            conn.read_line(&mut line).unwrap();
            let (body, mime) = if line.starts_with("GET /app ") {
                (source.as_slice(), "text/javascript")
            } else {
                (css.as_slice(), "text/css")
            };
            loop {
                line.clear();
                assert!(conn.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            write!(conn.get_mut(),"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {mime}\r\nConnection: close\r\nCache-Control: max-age=120\r\n\r\n",body.len()).unwrap();
            conn.get_mut().write_all(body).unwrap();
        }
    });
    let doc = html::render(
        net::Response {
            status: 200,
            url,
            content_type: "text/html".into(),
            meta: Default::default(),
            body: html.into_bytes(),
        },
        Language::English,
    );
    let i = doc
        .page
        .runs
        .iter()
        .position(|r| r.role == Role::Heading)
        .unwrap();
    assert_eq!(doc.page.runs[i].text, "verified!");
    assert_eq!(doc.page.appearance.text(i).ink, 0x123abcff);
    worker.join().unwrap();
}

#[test]
fn desktop_paints_styled_article_before_deferred_get_and_keeps_dom_ready_order() {
    let source = r#"<link rel=stylesheet href="/first.css">
      <script defer id=read src="/ready.js"></script>
      <p>Article</p><p class=hide>Hidden</p>
      <noscript><a href="/wrong">No JS</a></noscript>"#;
    let (origin, worker) = server(vec![
        ("/", "text/html", source.into()),
        ("/first.css", "text/css", ".hide{display:none} p{color:#284870}".into()),
        ("/ready.js", "text/javascript", r#"
          const id = document.currentScript.id;
          document.addEventListener("DOMContentLoaded", () => {
            document.querySelector("p").textContent += " " + id;
          });"#.into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    b.network.interactive = true;
    let first = page(&mut b, "open", &origin);
    assert_eq!(text(&first), "Article");
    let i = first.runs.iter().position(|r| r.text == "Article").unwrap();
    assert_eq!(first.appearance.text(i).ink, 0x284870ff);
    assert!(first.next_tick.is_some());
    let requests = text(&page(&mut b, "devtools", "network\n0\n"));
    assert!(requests.contains("/first.css") && !requests.contains("/ready.js"));
    let complete = page(&mut b, "tick", "");
    assert_eq!(text(&complete), "Article read");
    assert!(complete.next_tick.is_none());
    worker.join().unwrap();
}

#[test]
fn early_article_does_not_change_blocking_scripts_or_fetch_after_leaving() {
    let (origin, worker) = server(vec![
        ("/", "text/html", r#"<p>Waiting</p><script defer src="/late.js"></script>"#.into()),
        ("/next", "text/html", r#"<p>Second</p><script src="/now.js"></script>"#.into()),
        ("/now.js", "text/javascript", r#"document.querySelector("p").textContent="Now""#.into()),
    ]);
    let mut b = Browser::new(None, Language::English);
    b.network.interactive = true;
    assert!(page(&mut b, "open", &origin).next_tick.is_some());
    let next = page(&mut b, "open", &format!("{origin}/next"));
    assert_eq!(text(&next), "Now");
    assert!(next.next_tick.is_none());
    worker.join().unwrap();
}
