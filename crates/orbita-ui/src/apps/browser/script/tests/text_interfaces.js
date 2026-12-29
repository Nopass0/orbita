((group) => {
    "use strict";
    const types=[
        ["separators","br","HTMLBRElement",["clear"]],
        ["separators","hr","HTMLHRElement",["align","color","size","width"],"noShade"],
        ["values","data","HTMLDataElement",["value"]],
        ["values","time","HTMLTimeElement",["dateTime"]],
        ["values","dl","HTMLDListElement",[],"compact"],
        ["edits","ins","HTMLModElement",["dateTime","cite"]],
        ["edits","del","HTMLModElement",["dateTime","cite"]],
        ["quotes","q","HTMLQuoteElement",["cite"]],
        ["quotes","blockquote","HTMLQuoteElement",["cite"]]
    ];
    const fails=fn=>{try{fn();}catch(e){return e instanceof TypeError;}return false;};
    const inert=document.implementation.createHTMLDocument();
    const other=document.createElement("div");
    for(const [category,tag,name,strings,boolean] of types) {
        if(group && category!==group) continue;
        const C=window[name], proto=C.prototype;
        const d=Object.getOwnPropertyDescriptor(window,name);
        if(C.name!==name || !fails(()=>new C()) || !fails(()=>C()) || d.enumerable ||
            !d.configurable || !d.writable || Object.getPrototypeOf(proto)!==HTMLElement.prototype)
            return "constructor";
        const initial=document.querySelector(tag), made=document.createElement(tag.toUpperCase());
        other.innerHTML="<"+tag+">"+(tag==="hr"||tag==="br"?"":"</"+tag+">");
        for(const el of [initial,initial.cloneNode(true),made,other.firstChild,
                inert.createElement(tag),inert.importNode(initial,true)]) {
            if(!(el instanceof C) || !(el instanceof HTMLElement) || Object.getPrototypeOf(el)!==proto ||
                Object.prototype.toString.call(el)!=="[object "+name+"]") return "prototype";
        }
        if(document.createElementNS("http://www.w3.org/2000/svg",tag) instanceof C ||
            document.createElementNS("urn:test",tag) instanceof C || other instanceof C) return "namespace";
        Object.defineProperty(proto,"fixture",{value:42,configurable:true});
        window[name]=undefined;
        try {
            if(initial.fixture!==42 || document.createElement(tag).fixture!==42 ||
                !("fixture" in made) || "fixture" in other) return "shared";
        } finally { delete proto.fixture; window[name]=C; }
        for(const key of boolean?[...strings,boolean]:strings) {
            const attr=key.toLowerCase(), p=Object.getOwnPropertyDescriptor(proto,key);
            let converted=false;
            if(!p.enumerable || !p.configurable || !fails(()=>p.get.call(other)) ||
                !fails(()=>p.set.call(other,{toString(){converted=true;}})) || converted)
                return "brand";
            if(boolean===key) {
                if(made[key]!==false) return "boolean-default";
                made.setAttribute(attr,"false");
                if(made[key]!==true) return "boolean-present";
                made[key]=1;
                if(made.getAttribute(attr)!=="") return "boolean-rewrite";
                made[key]=null;
                if(made.hasAttribute(attr)) return "boolean-remove";
                continue;
            }
            if(made[key]!=="" || !fails(()=>{made[key]=Symbol();})) return "string";
            if(key==="cite") {
                made.cite="note";
                if(made.getAttribute(attr)!=="note" || made.cite!==new URL("note",document.URL).href)
                    return "cite";
                const base=document.createElement("base");
                base.href="/relative/";
                document.head.append(base);
                made.setAttribute(attr,"source");
                if(made.cite!==new URL("/relative/source",document.URL).href) return "base";
                base.remove();
                made.cite="\ud83d\uddbc\ud800";
                if(made.getAttribute(attr)!=="\ud83d\uddbc\ufffd") return "scalar";
            } else {
                made[key]=null;
                if(made.getAttribute(attr)!=="null") return "null";
                made.setAttribute(attr,"A 12");
                if(made[key]!=="A 12" || made.cloneNode(false)[key]!=="A 12") return "reflect";
            }
            made.removeAttribute(attr);
            if(made[key]!=="") return "remove";
        }
        if(tag==="time") initial.dateTime="2026-12-01";
        if(tag==="data") initial.value="42";
    }
    return "ok";
})
