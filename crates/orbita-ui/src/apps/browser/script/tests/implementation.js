(() => {
    const api=document.implementation;
    function rejects(name,fn) {
        try { fn(); } catch(e) { return e.name===name; }
        return false;
    }
    if(!(api instanceof DOMImplementation) || api!==document.implementation ||
        !api.hasFeature("unknown","0") || !document.body.isSupported("unknown","0") ||
        Reflect.set(document,"implementation",null) || !rejects("TypeError",()=>new DOMImplementation()) ||
        !rejects("TypeError",()=>api.createHTMLDocument.call({}))) return "factory";
    const other=api.createHTMLDocument("A <b>B</b>"), root=other.documentElement;
    if(!(other instanceof HTMLDocument) || !(other instanceof Document) || other.implementation===api ||
        other.ownerDocument!==null || other.defaultView!==null || other.location!==null ||
        other.URL!=="about:blank" || other.readyState!=="complete" || other.currentScript!==null ||
        other.createRange().startContainer!==other || other.fullscreenEnabled || other.pictureInPictureEnabled ||
        root!==other.querySelector(":root") || root.firstChild!==other.head || root.lastChild!==other.body ||
        other.title!=="A <b>B</b>" || other.head.querySelector("b") ||
        api.createHTMLDocument().head.firstChild || !api.createHTMLDocument("").head.firstChild)
        return "document";
    const type=other.doctype, copy=api.createDocumentType("x:catalog","catalog","about:blank");
    if(!(type instanceof DocumentType) || type!==other.firstChild || type.nextSibling!==root ||
        type.name!=="html" || type.publicId!=="" || type.systemId!=="" || type.textContent!==null ||
        type.ownerDocument!==other || type.nodeType!==Node.DOCUMENT_TYPE_NODE ||
        copy.ownerDocument!==document || copy.name!=="x:catalog" || copy.cloneNode().publicId!=="catalog" ||
        !rejects("InvalidCharacterError",()=>api.createDocumentType("bad name","","")) ||
        !rejects("TypeError",()=>api.createDocumentType("short")) ||
        !rejects("TypeError",()=>api.createHTMLDocument(Symbol())) ||
        !rejects("HierarchyRequestError",()=>other.append(copy)) || copy.parentNode ||
        !rejects("HierarchyRequestError",()=>other.body.append(type)) || type.parentNode!==other)
        return "doctype";
    other.replaceChild(copy,type);
    if(other.doctype!==copy || copy.ownerDocument!==other || type.isConnected) return "replace";
    let calls=0;
    customElements.define("quiet-box",class extends HTMLElement { constructor(){super();calls++;} });
    other.body.innerHTML='<quiet-box></quiet-box><a href="/local"><b id="leaf">x</b></a><input>';
    const link=other.links[0], leaf=other.getElementById("leaf"), input=other.querySelector("input");
    input.value="private";
    input.focus();
    input.setAttribute("onclick","this.value='activated'");
    input.click();
    const script=other.createElement("script"), image=other.createElement("img");
    script.src="/never-request.js";
    image.src="/never-request.png";
    other.body.append(script,image,other.createElement("quiet-box"));
    if(calls || input.value!=="private" || !leaf.isConnected || leaf.firstChild.ownerDocument!==other ||
        link.href!=="/local" || leaf.baseURI!=="about:blank" || link.cloneNode(true).firstChild.ownerDocument!==other ||
        document.getElementById("leaf") || document.activeElement===input || document.scripts.includes(script))
        return "isolation";
    const imported=document.importNode(link,true), moved=document.adoptNode(link);
    if(imported===link || imported.firstChild.firstChild.ownerDocument!==document ||
        imported.href!==location.origin+"/local" || moved!==link || moved.isConnected ||
        leaf.ownerDocument!==document || other.getElementById("leaf")) return "adoption";
    const fragment=other.createDocumentFragment();
    fragment.append(moved,other.createTextNode("ok"));
    other.body.appendChild(fragment);
    return leaf.ownerDocument===other && leaf.isConnected && !fragment.firstChild &&
        fragment.ownerDocument===other && other.getElementById("leaf")===leaf ? "ok" : "fragment";
})()
