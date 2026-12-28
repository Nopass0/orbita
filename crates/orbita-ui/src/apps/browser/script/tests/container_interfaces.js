((group) => {
    "use strict";
    const groups={
        containers: [
            ["html","HTMLHtmlElement"],["head","HTMLHeadElement"],["body","HTMLBodyElement"],
            ["div","HTMLDivElement"],["span","HTMLSpanElement"],["p","HTMLParagraphElement"]
        ],
        headings: [
            ["h1","HTMLHeadingElement"],["h2","HTMLHeadingElement"],["h3","HTMLHeadingElement"],
            ["h4","HTMLHeadingElement"],["h5","HTMLHeadingElement"],["h6","HTMLHeadingElement"]
        ],
        metadata: [
            ["title","HTMLTitleElement"],["meta","HTMLMetaElement"],["base","HTMLBaseElement"]
        ],
        properties: []
    };
    const interfaces=group===undefined ? Object.values(groups).flat() : groups[group];
    const fails=fn=>{
        try { fn(); } catch(error) { return error instanceof TypeError; }
        return false;
    };
    const holder=document.createElement("main"), inert=document.implementation.createHTMLDocument();
    for(const [tag,name] of interfaces) {
        // A framework collecting constructors by name eagerly reads
        // C.prototype even when the page has no element of that type yet.
        const C=window[name], proto=C.prototype;
        const global=Object.getOwnPropertyDescriptor(window,name);
        if(C.name!==name || global.enumerable || !global.configurable || !global.writable ||
            !fails(()=>new C()) || !fails(()=>C()) || Object.getPrototypeOf(proto)!==HTMLElement.prototype)
            return "interface";
        const node=document.createElement(tag), nodes=[node,node.cloneNode(false),
            inert.createElement(tag),inert.importNode(node,true)];
        if(!["meta","base","title"].includes(tag)) nodes.push(document.querySelector(tag));
        if(!["html","head","body"].includes(tag)) {
            holder.innerHTML="<"+tag+"></"+tag+">";
            nodes.push(holder.firstChild);
        }
        for(const el of nodes)
            if(!(el instanceof C) || !(el instanceof HTMLElement) || el.constructor!==C ||
                Object.getPrototypeOf(el)!==proto || Object.prototype.toString.call(el)!=="[object "+name+"]")
                return "prototype";
        for(const ns of [null,"urn:other","http://www.w3.org/2000/svg","http://www.w3.org/1998/Math/MathML"]) {
            const other=document.createElementNS(ns,tag);
            if(other instanceof C || other.cloneNode(true) instanceof C ||
                inert.importNode(other,false) instanceof C) return "namespace";
        }
    }
    if(group!==undefined && group!=="properties") return "ok";
    const div=document.querySelector("div"), align=Object.getOwnPropertyDescriptor(HTMLDivElement.prototype,"align");
    if(!align.enumerable || !align.configurable || !fails(()=>align.get.call(holder)) ||
        !fails(()=>align.set.call(Object.create(HTMLDivElement.prototype),"left")) ||
        !fails(()=>align.get.call(document.createElementNS(null,"div"))) ||
        !fails(()=>align.set.call(div,Symbol()))) return "descriptor";
    align.set.call(div,"right");
    if(div.getAttribute("align")!=="right" || div.cloneNode().align!=="right") return "set";
    div.removeAttribute("align");
    if(div.align!=="") return "remove";
    const meta=document.createElement("meta");
    meta.httpEquiv="content-type";
    meta.content="text/html";
    meta.setAttribute("name","description");
    if(meta.getAttribute("http-equiv")!=="content-type" || meta.name!=="description" ||
        meta.getAttribute("content")!=="text/html") return "meta";
    const title=inert.createElement("title"), nested=inert.createElement("span");
    nested.textContent="hidden";
    title.text="A";
    title.append(nested,inert.createComment("ignored"),"B");
    inert.head.append(title);
    if(title.text!=="AB" || inert.title!=="AB") return "text";
    title.text="<b>plain</b>";
    if(title.childNodes.length!==1 || title.firstChild.nodeType!==3 || inert.title!==title.text)
        return "replace";
    inert.body.bgColor=null;
    inert.body.vLink="#123456";
    if(inert.body.getAttribute("bgcolor")!=="" || inert.body.getAttribute("vlink")!=="#123456")
        return "body";
    const base=document.createElement("base");
    if(base.href!==document.URL) return "fallback";
    base.href="/first/";
    document.head.append(base);
    const copy=document.createElement("base");
    copy.href="second/";
    if(document.baseURI!==new URL("/first/",document.URL).href ||
        copy.href!==new URL("second/",document.URL).href) return "base";
    base.remove();
    let writes=0;
    Object.defineProperty(HTMLDivElement.prototype,"localName",{
        configurable:true,set(){writes++;}
    });
    try {
        holder.innerHTML="<div></div><svg><div></div></svg>";
        if(writes || holder.firstChild.localName!=="div" ||
            holder.lastChild.firstChild instanceof HTMLDivElement) return "setter";
    } finally { delete HTMLDivElement.prototype.localName; }
    const original=HTMLDivElement;
    try {
        window.HTMLDivElement=class {};
        if(document.createElement("div").constructor!==original || div.cloneNode().constructor!==original)
            return "replacement";
    } finally { window.HTMLDivElement=original; }
    return "ok";
})
