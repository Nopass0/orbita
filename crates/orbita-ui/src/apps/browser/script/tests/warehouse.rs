//! DOM paths used by real catalogue pages. All test code runs in the same
//! isolated reactor as a guest tab and uses no server or persistent state.
use super::{Mode, Poll, Realm, String};

fn page() -> impl FnMut(Mode, &str) -> String {
    let mut realm = Realm::new([0x36; 64]).unwrap();
    let mut eval = move |mode: Mode, source: &str| {
        let mut result = realm.start(source, mode, 1_800_000_000_000);
        while result.is_pending() {
            result = realm.resume(1_800_000_000_000);
        }
        let Poll::Ready(value) = result else {
            unreachable!()
        };
        value.unwrap()
    };
    eval(Mode::Browser, "");
    eval(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],[4,3,"a",[["id","doc"],["href","/read"]],""],[5,3,"details",[],""],[6,3,"select",[],""],[7,6,"option",[["value","a"]],""]],"https://example.test/",[390,804,true,true,false,"en"],[],0]"#,
    );
    eval(Mode::Message, "[2]");
    eval
}

#[test]
fn adopting_the_active_root_hides_its_layout_and_pending_resources() {
    let mut eval = page();
    eval(
        Mode::Message,
        r#"[3,1,[390,804,true,true,false,"en"],[[4,[5,100,40,12,0,0,40,12]]],null,null]"#,
    );
    eval(
        Mode::Script,
        r#"
        const other=document.implementation.createHTMLDocument(), link=document.links[0];
        if(document.elementFromPoint(6,101)!==link) throw Error("missing initial geometry");
        const host=document.body.appendChild(document.createElement("div"));
        const shadow=host.attachShadow({mode:"closed"});
        const input=shadow.appendChild(document.createElement("input"));
        input.value="private";
        input.focus();
        other.replaceChild(document.documentElement,other.documentElement);
        const script=document.createElement("script");
        script.src="/hidden.js";
        other.body.append(script);
        if(document.documentElement || document.head || document.body || document.activeElement ||
           shadow.activeElement || input.ownerDocument!==other || !input.isConnected ||
           link.getClientRects().length || document.elementFromPoint(6,101) || window.doc===link)
            throw Error("adopted node still visible");
        link.scrollIntoView();
        let visible=null, width=0;
        new IntersectionObserver(([e])=>visible=e.isIntersecting).observe(link);
        new ResizeObserver(([e])=>width=e.contentRect.width).observe(link);
        "#,
    );
    assert_eq!(eval(Mode::Value, "[visible,width].join()"), "false,0");
    let change = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(change.scripts.is_empty() && change.values.is_empty() && change.scroll.is_none());
    assert_eq!(change.tree.unwrap().nodes.len(), 3);
}

#[test]
fn xml_cdata_is_character_data_and_reaches_the_active_page_only_as_text() {
    let mut eval = page();
    eval(Mode::Script, include_str!("cdata.js"));
    let read = |message: &str| super::super::Change::decode(message).unwrap();
    let idle = read(&eval(Mode::Value, "__orbita.flush()"));
    assert!(idle.tree.is_none() && idle.scripts.is_empty() && idle.fetch.is_empty());
    eval(
        Mode::Script,
        "document.body.append(document.adoptNode(cdataNonMarkup))",
    );
    let active = read(&eval(Mode::Value, "__orbita.flush()"));
    assert!(active.scripts.is_empty() && active.fetch.is_empty());
    let tree = active.tree.unwrap();
    let row = tree.nodes.last().unwrap();
    assert_eq!(row.tag, "#text");
    assert_eq!(row.text, "<script>bad()</script>&");
}

#[test]
fn processing_instructions_keep_dom_identity_without_emitting_text_or_requests() {
    let mut eval = page();
    eval(Mode::Script, include_str!("processing_instruction.js"));
    let read = |message: &str| super::super::Change::decode(message).unwrap();
    let idle = read(&eval(Mode::Value, "__orbita.flush()"));
    assert!(idle.tree.is_none() && idle.scripts.is_empty() && idle.fetch.is_empty());
    eval(
        Mode::Script,
        r#"document.body.append("left",document.adoptNode(inertInstruction),"right")"#,
    );
    let active = read(&eval(Mode::Value, "__orbita.flush()"));
    assert!(active.scripts.is_empty() && active.fetch.is_empty());
    let rows = active.tree.unwrap().nodes;
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[7].text, "left");
    assert_eq!(rows[8].text, "right");
    eval(
        Mode::Script,
        r#"inertInstruction.data="<script>bad()</script>""#,
    );
    let updated = read(&eval(Mode::Value, "__orbita.flush()"));
    assert!(updated.tree.is_none() && updated.scripts.is_empty() && updated.fetch.is_empty());
}

#[test]
fn no_cookie_mode_still_supports_guards_links_and_open_state() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        'use strict';
        document.cookie="key=value; path=/";
        const key=document.cookie.split(';').find(field=>field.startsWith('key='));
        const link=document.links[0];
        let pressed=0;
        link.addEventListener("click",e=>{e.preventDefault();pressed++});
        if(link instanceof HTMLAnchorElement) link.click();
        const svg=document.createElementNS("http://www.w3.org/2000/svg","a");
        const details=document.querySelector("details");
        details.open=true;
        if(!(details instanceof HTMLDetailsElement) || !details.hasAttribute("open")) throw Error("open");
        details.removeAttribute("open");
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            r#"[navigator.cookieEnabled,document.cookie,key,
        link.href,pressed,svg instanceof HTMLAnchorElement,
        document.createElement('a') instanceof HTMLAnchorElement,details.open].join('|')"#
        ),
        "false|||https://example.test/read|1|false|true|false"
    );
}

#[test]
fn filters_keep_live_options_selection_order_and_duplicate_values() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const view=document.querySelector("select"), all=view.options, selected=view.selectedOptions;
        if(!(view instanceof HTMLSelectElement) || !(all instanceof HTMLOptionsCollection) ||
           !(selected instanceof HTMLCollection) || !(all[0] instanceof HTMLOptionElement)) throw Error("types");
        if(view.selectedIndex!==0 || selected[0]!==all[0]) throw Error("initial");
        for(let i=all.length-1;i>=0;--i) all.remove(i);
        view.multiple=true;
        for(const [label,value,enabled] of [["Arm","a",true],["x86","x",false],["Also Arm","a",true]])
            all.add(new Option(label,value,enabled,enabled));
        const chosen=Array.from(view.selectedOptions,o=>o.label);
        const extra=new Option(" English  label ");
        extra.id="extra";
        all.add(extra,1);
        const names=all.item(1)===all.namedItem("extra") && all[1].value==="English label";
        all[3].selected=false;
        const defaults=all[3].defaultSelected;
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[chosen.join('/'),all.length,selected.length,names,defaults].join('|')"
        ),
        "Arm/Also Arm|4|1|true|true"
    );
    eval(
        Mode::Script,
        r#"
        view.multiple=false;
        all.selectedIndex=3;
        if(view.value!=="a" || view.selectedIndex!==3 || selected[0]!==all[3]) throw Error("duplicate");
        view.value="x";
        if(!all[2].selected || selected.length!==1 || selected[0].index!==2) throw Error("write");
        view.value="missing";
        let rejected=false;
        try { all.add(document.createElement("div")); } catch(e) { rejected=e instanceof TypeError; }
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[view.selectedIndex,selected.length,view.value,rejected].join('|')"
        ),
        "-1|0||true"
    );
}

#[test]
fn tab_links_expose_fragments_and_resolve_after_a_change_of_base() {
    let mut eval = page();
    eval(
        Mode::Script,
        r##"
        const link=document.links[0], area=document.createElement("area");
        if (link.hash !== "" || area.hash !== "" || !(area instanceof HTMLAreaElement))
            throw Error("default fragment");
        link.href="project?q=1#files";
        if (link.hash.slice(1)!=="files" || link.pathname!=="/project" ||
            link.origin!=="https://example.test" || link.search!=="?q=1") throw Error("parts");
        const base=document.createElement("base");
        base.href="/packages/";
        document.head.append(base);
        if(link.pathname!=="/packages/project") throw Error("new base");
        link.hash="file list";
        area.href="#content";
        const clone=area.cloneNode(true);
        const div=document.createElement("div");
        div.innerHTML='<a href="#description">details</a>';
        if(div.hash!==undefined || div.firstChild.hash!=="#description" ||
            clone.hash!=="#content") throw Error("creation");
        "##,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[link.hash,String(link),area.hostname].join('|')"
        ),
        "#file%20list|https://example.test/packages/project?q=1#file%20list|example.test"
    );
}

#[test]
fn blob_url_reads_remain_local_and_distinct_from_live_sources() {
    let mut eval = page();
    eval(Mode::Script, include_str!("blob_urls.js"));
    assert_eq!(eval(Mode::Value, "globalThis.fileCheck"), "ok");
    let change = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(change.fetch.is_empty() && change.source.is_none() && change.redirect.is_none());
}

#[test]
fn media_object_urls_are_local_data_without_navigation_or_base_authority() {
    let mut eval = page();
    eval(
        Mode::Script,
        r##"
        window.origin = "https://foreign.test";
        const stream = new MediaSource(), id = URL.createObjectURL(stream);
        const media = document.createElement("video"), before = document.baseURI;
        media.src = id;
        const url = new URL(media.currentSrc);
        if (url.href !== id || url.protocol !== "blob:" || url.origin !== location.origin ||
            url.host || url.hostname || url.port || url.pathname !== id.slice(5) ||
            new URL("#part", url).href !== id+"#part") throw Error("object URL fields");
        url.pathname = "other";
        url.host = "foreign.test";
        url.search = "q=two words";
        url.searchParams.set("n", 3);
        if (url.href !== id+"?q=two+words&n=3") throw Error("opaque media path");
        const base = document.createElement("base");
        base.href = id;
        document.head.appendChild(base);
        if (document.baseURI !== before || URL.canParse("next", id) ||
            URL.canParse(id,"blob:"+location.origin+"/bad") ||
            URL.canParse(id,"https://example.test.foreign.test/") ||
            URL.canParse(id,location.origin+"/bad\\path") ||
            URL.canParse(id.replace("example.test","foreign.test")) ||
            URL.canParse(id.slice(0,-1)) || URL.canParse(id+"extra"))
            throw Error("invalid media address");
        URL.revokeObjectURL(new URL(id+"#part"));
        for (let i = 0; i < 12; ++i) {
            const other = URL.createObjectURL(stream);
            URL.revokeObjectURL(other+"#tag");
            URL.revokeObjectURL(other+"#again");
        }
        document.body.append(media);
        if (!URL.canParse(id) || media.src !== id) throw Error("revocation changed syntax");
        let denied = false;
        try { history.pushState({},"",id); } catch(error) { denied=error.name==="SecurityError"; }
        location.assign(id);
        if (!denied) throw Error("blob navigation");
        "##,
    );
    let change = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(change.redirect.is_none() && change.routes.is_empty() && change.source.is_none());
}

#[test]
fn revoked_object_url_keeps_its_live_stream_but_cannot_reconnect() {
    let mut eval = page();
    eval(
        Mode::Script,
        r##"
        const stream = new MediaSource(), video = document.createElement("video");
        const id = URL.createObjectURL(stream), alias = URL.createObjectURL(stream);
        URL.revokeObjectURL(alias);
        URL.revokeObjectURL(id+"?query#part");
        video.src = id;
        document.body.append(video);
        "##,
    );
    let first = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(first.source.is_some());
    eval(Mode::Message, "[3,1,null,null,null,null,null,null,null,[1,1,0,0,0,0]]");
    eval(Mode::Script, "URL.revokeObjectURL(id);");
    assert_eq!(eval(Mode::Value, "stream.readyState"), "open");
    let active = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(active.source.is_none());
    assert_eq!(eval(Mode::Value, "stream.readyState"), "open");
    eval(Mode::Script, "video.remove()");
    eval(Mode::Value, "__orbita.flush()");
    assert_eq!(eval(Mode::Value, "stream.readyState"), "closed");
    eval(Mode::Script, "document.body.append(video)");
    let again = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(again.source.is_none());
}

#[test]
fn client_router_urls_are_data_without_network_or_history_authority() {
    let mut eval = page();
    eval(
        Mode::Script,
        r##"
        const empty = new URL("a://"), opaque = new URL("a:");
        if (empty.href!=="a://" || empty.pathname || opaque.href!=="a:" || opaque.pathname)
            throw Error("empty route");
        if (empty.origin!=="null" || opaque.origin!=="null" || new URL("#one",opaque).href!=="a:#one")
            throw Error("unknown origins");
        if (URL.canParse("next",opaque) || URL.canParse("bundle://site:65536/path") ||
            URL.canParse("bundle://:80") || URL.canParse("bundle://host:bad/path"))
            throw Error("invalid address");
        const route = new URL("../r%20s?q=0#top","Demo+App://Books:080/list/2026/index");
        const params = route.searchParams;
        params.set("q",2);
        if (route.hostname!=="Books" || route.port!=="80" || route.pathname!=="/list/r%20s")
            throw Error("hierarchy");
        route.protocol="https:";
        opaque.host="example.test";
        opaque.pathname="ignored";
        opaque.search="q=1";
        if (new URL("../next","parts:/one/two").href!=="parts:/next" ||
            new URL("./file","a://").href!=="a:///file" || opaque.href!=="a:?q=1")
            throw Error("authority");
        for (const value of ["file:///private","javascript:void(0)","data:,test","orbita:home"])
            if(URL.canParse(value)) throw Error("reserved scheme");
        let denied = false;
        try { history.pushState({},"",route); } catch(error) { denied=error.name==="SecurityError"; }
        location.assign(route);
        location.replace(opaque);
        "##,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[route.href,route.origin,denied,history.length,location.href].join('|')"
        ),
        "demo+app://Books:80/list/r%20s?q=2#top|null|true|1|https://example.test/"
    );
    let change = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(change.redirect.is_none() && change.routes.is_empty());
}

#[test]
fn router_selection_uses_live_dom_text_offsets_and_never_crosses_documents() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const box=document.createElement('div'), strong=document.createElement('strong');
        const from=document.createTextNode('One '), mid=document.createTextNode('Two'),
              to=document.createTextNode(' three');
        strong.append(mid);
        box.append(from,strong,document.createComment('hidden'),to);
        document.body.append(box);
        const selected=document.getSelection();
        if(selected!==getSelection() || selected.type!=='None') throw Error('identity');
        let changes=0;
        document.addEventListener('selectionchange',()=>changes++);
        selected.setBaseAndExtent(to,3,from,2);
        const range=selected.getRangeAt(0);
        if(selected.anchorNode!==to || selected.focusNode!==from || selected.type!=='Range' ||
           range.commonAncestorContainer!==box || !selected.containsNode(strong) ||
           !selected.containsNode(to,true) || selected.containsNode(to) ||
           String(selected)!=='e Two th') throw Error('backwards');
        const clone=range.cloneRange();
        clone.selectNodeContents(strong);
        if(String(clone)!=='Two' || !range.intersectsNode(strong)) throw Error('node');
        let caught=false;
        try{range.setStart(mid,42)}catch(e){caught=e.name==='IndexSizeError'}
        if(!caught) throw Error('offset');
        selected.removeAllRanges();
        const detached=document.createRange();
        detached.selectNodeContents(document.createTextNode('detached'));
        selected.addRange(detached);
        if(selected.rangeCount!==0) throw Error('outside');
        selected.addRange(clone);
        selected.collapse(to,2);
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[changes,selected.type,selected.focusOffset,selected.isCollapsed,String(selected)].join('|')"
        ),
        "1|Caret|2|true|"
    );
}

#[test]
fn form_and_svg_link_prototypes_survive_cloning_and_reflect_attributes() {
    let mut eval = page();
    eval(
        Mode::Script,
        r##"
        const form=document.createElement('form');
        const copy=HTMLFormElement.prototype.cloneNode.call(form,true);
        if(!(copy instanceof HTMLFormElement) || copy.method!=='get')throw Error("form");
        copy.method="POST";
        const link=document.createElementNS('http://www.w3.org/2000/svg','a');
        link.href.baseVal='/news';
        link.target.baseVal='_blank';
        const svg=link.cloneNode(true);
        if(!(svg instanceof SVGAElement) || svg instanceof HTMLAnchorElement ||
           svg.href!==svg.href || svg.target.animVal!=='_blank')throw Error("svg");
        svg.setAttribute('href','#test');
    "##,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[copy.method,link.href.baseVal,svg.href.animVal,document.contentType,document.hasFocus()].join('|')"
        ),
        "post|/news|#test|text/html|true"
    );
}

#[test]
fn catalog_numbers_and_utc_dates_follow_the_requested_ui_language() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const en=new Intl.NumberFormat("en-US"),ru=new Intl.NumberFormat("ru-RU");
        const asNumber=en.format;
        const d=Date.UTC(2026,11,26);
        const date=new Intl.DateTimeFormat("en-US",{dateStyle:"medium",timeZone:"UTC"});
        const russian=new Intl.DateTimeFormat("ru-RU",{dateStyle:"long",timeZone:"UTC"});
        const text=(7).toLocaleString("ru",{minimumFractionDigits:1,maximumFractionDigits:1});
        const decimal=new Intl.NumberFormat("en",{maximumFractionDigits:2});
        if (asNumber!==en.format || text!=="7,0" || ru.format(12345.6)!=="12\u00A0345,6" ||
            en.formatToParts(12345.6).map(p=>p.value).join("")!=="12,345.6")throw Error("numbers");
        if (Intl.NumberFormat.supportedLocalesOf(["ru-ru","fr","EN"]).join("|")!=="ru-RU|en")
            throw Error("available locales");
        if (date.formatToParts(d).map(x=>x.value).join("")!==date.format(d))throw Error("parts");
        let denied=0;
        try{new Intl.NumberFormat("en",{minimumFractionDigits:12,maximumFractionDigits:3})}
        catch(e){denied+=Number(e instanceof RangeError)}
        try{date.format(NaN)}catch(e){denied+=Number(e instanceof RangeError)}
    "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[asNumber(9132456789),date.format(d),russian.format(d),denied].join('|')"
        ),
        "9,132,456,789|Dec 26, 2026|26 декабря 2026 г.|2"
    );
}

#[test]
fn building_disconnected_templates_preserves_the_live_base_and_document_indexes() {
    let mut eval = page();
    eval(
        Mode::Script,
        r##"
        const original=document.getElementById("doc");
        let added=0;
        const observer=new MutationObserver(rows=>added+=rows.length);
        observer.observe(document.documentElement,{childList:true,subtree:true,attributes:true});
        const t=document.createElement("template");
        t.innerHTML='<section><a ID="doc" id="duplicate" href="more">A &amp; B</a><!--anchor--></section>';
        const first=t.content.firstChild,copy=t.content.cloneNode(true);
        const a=copy.firstChild.firstChild;
        if(!(a instanceof HTMLAnchorElement) || a.id!=="doc" || a.textContent!=="A & B" ||
           a.href!=="https://example.test/more" || first.lastChild.nodeType!==8 ||
           first.firstChild===a || a.parentNode!==copy.firstChild || a.isConnected ||
           document.getElementById("doc")!==original)throw Error("fragment");
        a.id="link";
        document.body.appendChild(copy);
        if(!a.isConnected || copy.childNodes.length || document.getElementById("link")!==a)
            throw Error("insertion");
    "##,
    );
    assert_eq!(
        eval(Mode::Value, "[added,first.firstChild.id,a.id].join('|')"),
        "1|doc|link"
    );
}

#[test]
fn template_references_use_html5_case_longest_match_and_attribute_rules() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const host = document.createElement("template");
        host.innerHTML = '<p title="&reg=1&amp;mode=2 &copys &copy &eacute;">'
            +'community&rsquo;s &NotEqualTilde; &Afr; &COPY; &copys &notin; '
            +'&CounterClockwiseContourIntegral; &unknown; &toString; &amp;lt;'
            +'</p>';
        const p = host.content.firstChild;
        "#,
    );
    assert_eq!(
        eval(Mode::Value, "p.textContent"),
        "community’s ≂\u{338} 𝔄 © ©s ∉ ∳ &unknown; &toString; &lt;"
    );
    assert_eq!(
        eval(Mode::Value, "p.getAttribute('title')"),
        "&reg=1&mode=2 &copys © é"
    );
}

#[test]
fn numeric_references_translate_legacy_bytes_and_replace_invalid_code_points() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const host = document.createElement("template");
        host.innerHTML = "&#128; &#X1F4E6; &#0; &#xD800; &#x110000; &#65! &#x3C; &#no;";
        "#,
    );
    assert_eq!(
        eval(Mode::Value, "host.content.textContent"),
        "€ 📦 � � � A! < &#no;"
    );
}

#[test]
fn query_construction_never_enters_an_uninitialized_subclass() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        class ReactiveQuery extends URLSearchParams {
            #calls=0;
            append(k,v){this.#calls++;super.append(k,v)}
            get calls(){return this.#calls}
        }
        const query=new ReactiveQuery("?q=slow+query&lang=ru&lang=en&key=a=b");
        const copy=new ReactiveQuery(query);
        const record=new ReactiveQuery({size:10});
        if(query.calls || copy.calls || record.calls || record.get("size")!=="10")
            throw Error("constructor called a public setter");
        copy.append("source","local");
        copy.delete("lang","ru");
        if (!copy.has("lang","en") || copy.has("lang","ru") || query.size!==4)
            throw Error("value-aware lookup or removal");
        for(const row of [[1],[1,2,3],null]) {
            let rejected=false;
            try { new ReactiveQuery([row]); } catch(e) { rejected=e instanceof TypeError; }
            if(!rejected) throw Error("invalid pair accepted");
        }
        "#,
    );
    assert_eq!(
        eval(Mode::Value, "copy.calls+'|'+copy.toString()"),
        "1|q=slow+query&lang=en&key=a%3Db&source=local"
    );
}

#[test]
fn native_selection_bypasses_an_author_installed_value_tracker() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const select=document.querySelector("select");
        select.options.add(new Option("B","b"));
        const value=Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,"value");
        let writes=0, observed="";
        Object.defineProperty(select,"value",{
            get:value.get,
            set(v) { writes++; value.set.call(this,v); }
        });
        select.value="a";
        select.addEventListener("input",event=>{
            observed=[event.isTrusted,select.value,select.selectedIndex,writes].join("/");
        });"#,
    );
    let change = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert_eq!(change.values, [(6, String::from("a"), false)]);
    eval(
        Mode::Message,
        r#"[3,1,null,null,["input",6,"b",null],null]"#,
    );
    assert_eq!(eval(Mode::Value, "observed"), "true/b/1/1");
    let change = super::super::Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(change.values.is_empty());
}

#[test]
fn form_handlers_reflect_listener_values_and_keep_inline_code_in_the_active_document() {
    let mut eval = page();
    eval(
        Mode::Script,
        r#"
        const field=document.createElement("input"), other=document.implementation.createHTMLDocument();
        document.body.append(field);
        for(const target of [field,document,other,window]) {
            if(!("oninput" in target) || target.oninput!==null || target.onchange!==null)
                throw Error("event handler missing");
        }
        const log=[];
        window.oninput=function(e){log.push(this===window && e.currentTarget===window?"window":"bad")};
        document.oninput=e=>log.push(e.target===field?"document":"bad");
        field.oninput=e=>{log.push(e.type);return false;};
        const accepted=field.dispatchEvent(new Event("input",{bubbles:true,cancelable:true}));
        const code="this.setAttribute('stamp',event.type)";
        field.setAttribute("onchange",code);
        const fn=field.onchange;
        if(typeof fn!=="function" || fn!==field.onchange) throw Error("unstable handler");
        field.onchange=null;
        field.dispatchEvent(new Event("change"));
        if(field.hasAttribute("stamp")) throw Error("cleared handler");
        field.setAttribute("onchange",code);
        if(!field.onchange) throw Error("handler not restored");
        other.adoptNode(field);
        field.dispatchEvent(new Event("change"));
        if(field.onchange!==null || field.hasAttribute("stamp")) throw Error("inert handler");
        document.adoptNode(field);
        field.dispatchEvent(new Event("change"));
        field.removeAttribute("onchange");
        field.oninput=42;
        "#,
    );
    assert_eq!(
        eval(
            Mode::Value,
            "[accepted,...log,field.getAttribute('stamp'),field.onchange===null,field.oninput===null].join('/')"
        ),
        "false/input/document/window/change/true/true"
    );
}
