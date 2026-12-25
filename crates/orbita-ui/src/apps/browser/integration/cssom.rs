//! Validate the JS rule model through the same native cascade as HTML styles.
use super::*;

fn render(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, width: u32) {
    for _ in 0..2 {
        frame(t, sys, ui, width, None, false);
        drain(t, sys);
    }
    frame(t, sys, ui, width, None, false);
    assert_eq!(t.session.fault, None, "{}", t.document.title);
    assert_eq!(t.session.errors, 0, "{}", t.document.title);
    assert_eq!(t.resources.failures, 0, "{:?}", sys.requests);
}

#[test]
fn live_lists_rule_identity_and_mutation_across_document_and_shadow_tree() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = start(
        r##"<script>globalThis.testSheets=()=>{
    const style=document.createElement("style");
    const old=document.styleSheets;
    const expect=x=>{if(!x)throw Error("Bad CSSOM")};
    const fails=(name,call)=>{let d;try{call()}catch(e){d=e.name} if(d!==name)throw Error("Expected "+name+" got "+d);};
    expect(style.sheet===null && style instanceof HTMLStyleElement);
    style.textContent='/* mark */ .old {color:blue;content:"a;b";background-image:url("data:image/svg+xml;x");} @media (max-width:350px){.test {color:red;}}';
    document.head.appendChild(style);
    const sheet=style.sheet,rules=sheet.cssRules;
    expect(old===document.styleSheets && old[0]===sheet && sheet.ownerNode===style);
    expect(rules.length===2 && rules[0].selectorText===".old" && rules[0].style.content==='"a;b"');
    expect(rules[1].type===CSSRule.MEDIA_RULE && rules[1].conditionText==="(max-width:350px)");
    expect(rules[0].style.backgroundImage==='url("data:image/svg+xml;x")');
    const original=rules[0];
    sheet.insertRule("button {color: orange;}",0);
    expect(rules[1]===original && original.parentStyleSheet===sheet);
    const styleRule=rules[0];
    styleRule.selectorText="#submit";
    styleRule.style.setProperty("WIDTH","164px","important");
    styleRule.style.color="white";
    styleRule.style.setProperty("--Tone","#116e5c");
    styleRule.style.backgroundColor="var(--Tone)";
    expect(styleRule.style.getPropertyPriority("width")==="important" && styleRule.style.width==="164px");
    expect(style.textContent.startsWith("/* mark */") && styleRule.cssText.includes("164px !important"));
    sheet.deleteRule(1);
    expect(rules.length===2 && !original.parentStyleSheet && old.length===1);
    fails("IndexSizeError",()=>sheet.deleteRule(2));
    fails("SyntaxError",()=>sheet.insertRule("a{} b{}"));
    fails("SyntaxError",()=>sheet.insertRule("a{color:red"));
    fails("HierarchyRequestError",()=>sheet.insertRule('@import url("https://remote.test/css");'));
    fails("NotAllowedError",()=>sheet.replaceSync("a{}"));
    const x=document.createElement("link");
    x.rel="stylesheet"; x.href="https://remote.test/style.css";document.head.append(x);
    expect(x.sheet.ownerNode===x && old.length===2);
    fails("SecurityError",()=>x.sheet.cssRules);
    x.remove();
    const root=document.createElement("section");
    document.body.append(root);
    const shadow=root.attachShadow({mode:"open"});
    const constructed=new CSSStyleSheet();
    constructed.replaceSync("button{width:24px;}");
    shadow.adoptedStyleSheets=[constructed];
    const rule=constructed.cssRules[0];
    rule.style.width="98px";
    expect(rule.style.width==="98px");
    const list=constructed.cssRules;
    constructed.replaceSync("button{width:101px;}");
    expect(list===constructed.cssRules && list[0]!==rule && !rule.parentStyleSheet);
    shadow.innerHTML='<button id="inside">Inside</button>';
    fails("TypeError",()=>shadow.adoptedStyleSheets.push(sheet));
    const btn=document.createElement("button");
    btn.id="submit";btn.textContent="Apply";document.body.append(btn);
    btn.addEventListener("click",()=>{
        styleRule.style.width="202px";
        constructed.disabled=true;
        document.title="Updated "+rules.length;
    });
    document.title="Rules "+rules.length;
};

    document.addEventListener("DOMContentLoaded",testSheets);
    </script>"##,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = true;
    render(&mut t, &mut sys, &mut ui, 390);
    assert_eq!(t.document.title, "Rules 2");
    let main = button(&t, &ui, "submit");
    assert_eq!(main.w, 164.);
    assert_eq!(button(&t, &ui, "inside").w, 101.);
    click(&mut t, &mut sys, &mut ui, 390, main.center());
    render(&mut t, &mut sys, &mut ui, 390);
    assert_eq!(t.document.title, "Updated 2");
    assert_eq!(button(&t, &ui, "submit").w, 202.);
    assert_ne!(button(&t, &ui, "inside").w, 101.);
    assert!(sys.requests.is_empty());
}

#[test]
fn production_emotion_rules_reflow_on_resize_and_after_click_without_duplicate_sheets() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = start(
        r##"<button id="card">Style</button><script src=/emotion.js></script><script>
    document.addEventListener("DOMContentLoaded",()=>{
        const list = document.styleSheets, card=document.getElementById("card");
        const normal=emotion.css({
            color:"red",width:188,":hover":{backgroundColor:"#112233"},
            "@media (min-width:510px)":{width:324}
        });
        function update(name) {
            const sheet=list[0];
            if(list.length!==1 || sheet.ownerNode.getAttribute("data-emotion")!=="css")
                throw Error("Incorrect sheet owner");
            card.className=name;
            document.title="Rules "+sheet.cssRules.length;
        }
        card.addEventListener("click",()=>update(card.className===normal?
            emotion.css({color:"green",width:262}):normal));
        update(normal);
    });
    </script>"##,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = true;
    render(&mut t, &mut sys, &mut ui, 390);
    assert_eq!(t.document.title, "Rules 3");
    assert_eq!(button(&t, &ui, "card").w, 188.);
    ui.touch = false;
    render(&mut t, &mut sys, &mut ui, 880);
    let main = button(&t, &ui, "card");
    assert_eq!(main.w, 324.);
    for (i, width) in [262., 324., 262.].into_iter().enumerate() {
        let p = button(&t, &ui, "card").center();
        click(&mut t, &mut sys, &mut ui, 880, p);
        render(&mut t, &mut sys, &mut ui, 880);
        assert_eq!(t.document.title, "Rules 4");
        assert_eq!(button(&t, &ui, "card").w, width, "click {i}");
    }
    assert_eq!(sys.requests.len(), 1);
    assert!(sys.requests[0].ends_with("/emotion.js"));
}

#[test]
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
fn source_buffers_only_pair_with_a_matching_container_before_first_append() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = start(
        r##"<video controls id='media'></video><script>
    document.addEventListener("DOMContentLoaded",()=>{
        const video=document.querySelector("video");
        const source=new MediaSource(), url=URL.createObjectURL(source);
        source.addEventListener("sourceopen",()=>{
            function denied(name,mime){
                try{source.addSourceBuffer(mime);}catch(e){if(e.name===name)return;}
                throw Error("Incorrect stream guard "+mime);
            }
            const web='video/webm; codecs="vp9"', opus='audio/webm; codecs="opus"';
            const mp4='video/mp4; codecs="avc1.42E01E"', aac='audio/mp4; codecs="mp4a.40.2"';
            let first=source.addSourceBuffer(web);
            denied("NotSupportedError",aac);
            const voice=source.addSourceBuffer(opus);
            denied("QuotaExceededError",opus);
            source.removeSourceBuffer(first);
            denied("NotSupportedError",mp4);
            denied("QuotaExceededError",'video/webm; codecs="vp9, opus"');
            source.removeSourceBuffer(voice);
            first=source.addSourceBuffer(mp4);
            denied("NotSupportedError",opus);
            source.addSourceBuffer(aac);
            document.title="Tracks "+source.sourceBuffers.length;
            URL.revokeObjectURL(url);
        });
        video.src=url;
    });
    </script>"##,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    render(&mut t, &mut sys, &mut ui, 390);
    assert_eq!(t.document.title, "Tracks 2");
    assert!(sys.requests.is_empty());
}

#[test]
fn non_css_stylesheets_are_inert_before_script_realm_creation() {
    let mut t = start(
        r##"<style type="text/less">@import "/bad.css";button{width:12px;}</style>
    <link rel="stylesheet" href="/less.css" type="text/less">
    <style type="TeXt/CSS">button{width:180px;}</style>
    <style disabled>@import "/other.css";#answer{width:12px;}</style>
    <button id="answer">Go</button>"##,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    render(&mut t, &mut sys, &mut ui, 390);
    assert_eq!(button(&t, &ui, "answer").w, 180.);
    assert!(sys.requests.is_empty());
}
