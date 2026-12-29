(group=>{
    const names=["HTMLUnknownElement","HTMLParamElement"];
    for(let i=0;i<names.length;++i){const C=window[names[i]];
        const proto=Object.create(C.prototype);
        if(!(proto instanceof C) || C===HTMLElement || Object.getPrototypeOf(C.prototype)!==HTMLElement.prototype)
            return "inheritance";
        try { new C();return "constructor"; }
        catch(error) { if(!(error instanceof TypeError)) return "type"; }
    }
    const owner=document.implementation.createHTMLDocument("inert");
    const make=tag=>document.createElement(tag);
    const box=make("div");
    box.innerHTML="<orbunknown></orbunknown><param><orb-later></orb-later>";
    if(!group || group==="unknown") {
        const C=HTMLUnknownElement, original=document.querySelector("orbunknown");
        for(const el of [original,original.cloneNode(true),owner.importNode(original,true),
            make("ORBUNKNOWN"),box.firstChild,owner.createElement("orbunknown"),
            make("font-face"),make("annotation-xml"),make("constructor"),make("__proto__")]) {
            if(Object.getPrototypeOf(el)!==C.prototype || !(el instanceof HTMLElement) ||
                Object.prototype.toString.call(el)!=="[object HTMLUnknownElement]") return "unknown";
        }
        for(const tag of ["article","main","aside","nav","section","summary","kbd","code","wbr",
            "mark","form","a","iframe","audio","slot","dialog","fieldset","meter","object","progress"])
            if(make(tag) instanceof C) return "known";
        for(const ns of ["urn:foreign",null,"http://www.w3.org/2000/svg","http://www.w3.org/1998/Math/MathML"]) {
            const el=owner.createElementNS(ns,"orbunknown");
            if(el instanceof C || el.cloneNode(true) instanceof C || el.namespaceURI!==ns) return "namespace";
        }
        window.HTMLUnknownElement=undefined;
        try { if(!(make("orbunknown") instanceof C)) return "registry"; }
        finally { window.HTMLUnknownElement=C; }
    }
    if(!group || group==="param") {
        const C=HTMLParamElement, original=document.querySelector("param");
        if(original.name!=="v" || original.value!=="42") return "attributes";
        for(const el of [original,original.cloneNode(true),owner.importNode(original,true),
            make("PARAM"),box.querySelector("param")]) {
            if(Object.getPrototypeOf(el)!==C.prototype || el instanceof HTMLUnknownElement)
                return "param";
            for(const name of ["name","type","value","valueType"]) {
                const attr=name.toLowerCase();
                el[name]=123;
                if(el.getAttribute(attr)!=="123") return "write";
                el.setAttribute(attr,"ok");
                if(el[name]!=="ok") return "read";
                el.removeAttribute(attr);
                if(el[name]!=="") return "remove";
            }
        }
        const access=Object.getOwnPropertyDescriptor(C.prototype,"value");
        try { access.get.call(Object.create(C.prototype)); return "brand"; }
        catch(error) { if(!(error instanceof TypeError)) return "getter"; }
        try { access.set.call(box,"v");return "brand"; }
        catch(error) { if(!(error instanceof TypeError)) return "setter"; }
        if(owner.createElementNS("urn:foreign","param") instanceof C) return "param namespace";
    }
    if(!group || group==="custom") {
        const original=document.querySelector("orb-later"), fresh=make("orb-later");
        for(const el of [original,fresh,box.lastChild,make("x-"),make("orb-имя")])
            if(Object.getPrototypeOf(el)!==HTMLElement.prototype || el instanceof HTMLUnknownElement)
                return "candidate";
        class Later extends HTMLElement {}
        customElements.define("orb-later",Later);
        customElements.upgrade(fresh);
        if(!(original instanceof Later) || !(fresh instanceof Later) || !(make("orb-later") instanceof Later)
            || original!==document.querySelector("orb-later")) return "upgrade";
    }
    return "ok";
})
