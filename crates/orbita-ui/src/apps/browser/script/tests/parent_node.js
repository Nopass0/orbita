(() => {
    "use strict";
    const d=Object.getOwnPropertyDescriptor(Node.prototype,"parentNode");
    if(!d || !d.configurable || !d.enumerable || d.set || d.get.length!==0) return "descriptor";
    const parent=n=>d.get.call(n);
    const fails=fn=>{try{fn();}catch(e){return e instanceof TypeError;}return false;};
    if(!fails(()=>parent({})) || !fails(()=>parent(Object.create(Node.prototype))) ||
        !fails(()=>parent(window)) || parent(document)!==null) return "brand";
    // In a packed snapshot the deep child may be observed before its parent.
    const leaf=document.querySelector("em");
    if(Object.hasOwn(leaf,"parentNode") || !fails(()=>{leaf.parentNode=null;})) return "readonly";
    const article=parent(leaf), section=parent(article);
    if(leaf.parentNode!==article || article!==document.querySelector("article") ||
        section!==document.querySelector("section") || parent(section)!==document.body ||
        parent(document.documentElement)!==document || document.documentElement.parentElement!==null)
        return "initial";
    const frag=document.createDocumentFragment(), t=document.createTextNode("x");
    const holder=document.createElement("div");
    if(parent(frag)!==null || parent(t)!==null || parent(holder)!==null) return "new";
    frag.append(leaf,t);
    if(parent(leaf)!==frag || parent(t)!==frag || leaf.parentElement!==null ||
        article.contains(leaf) || Object.hasOwn(leaf,"parentNode")) return "fragment";
    holder.append(frag);
    if(parent(t)!==holder || holder.firstChild!==leaf || parent(leaf)!==holder ||
        leaf.parentElement!==holder || frag.firstChild) return "move";
    holder.replaceChild(document.createComment("comment"),t);
    if(parent(t)!==null || parent(holder.lastChild)!==holder) return "replace";
    const detached=holder.cloneNode(true);
    if(parent(detached)!==null || parent(detached.firstChild)!==detached) return "clone";
    const inert=document.implementation.createHTMLDocument();
    inert.body.append(leaf);
    if(parent(leaf)!==inert.body || leaf.ownerDocument!==inert) return "adopt";
    leaf.remove();
    if(parent(leaf)!==null) return "remove";
    holder.innerHTML="<span>Text<!--end--></span>";
    const span=holder.firstChild;
    if(parent(span.firstChild)!==span || parent(span.lastChild)!==span || parent(span)!==holder)
        return "parse";
    const attr=document.createAttribute("data-test");
    span.setAttributeNode(attr);
    if(parent(attr)!==null || attr.ownerElement!==span) return "attr";
    // Parent linkage, insertion guards, event paths and detachment must
    // still see the real tree when a library patches an exposed accessor.
    let traps=0,events=0;
    const bad={configurable:true,get(){traps++;return null;},set(){traps++;}};
    const from=document.createElement("div"), to=document.createElement("div");
    from.append(leaf);
    Object.defineProperty(leaf,"parentNode",bad);
    Object.defineProperty(Node.prototype,"parentNode",bad);
    try {
        to.addEventListener("test",()=>events++);
        to.appendChild(leaf);
        leaf.dispatchEvent(new Event("test",{bubbles:true}));
        if(parent(leaf)!==to || from.firstChild || !to.contains(leaf)) return "shadow";
        leaf.remove();
        if(to.firstChild || parent(leaf)!==null) return "unlink";
    } finally {
        Object.defineProperty(Node.prototype,"parentNode",d);
        delete leaf.parentNode;
    }
    return traps===0 && events===1 && leaf.parentNode===null?"ok":"interceptor";
})()
