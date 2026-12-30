// Inert fragments and autonomous elements share this document's realm.
// Definitions cannot register Rust controls or provide native callbacks.
const NodeFilter=Object.freeze({
    FILTER_ACCEPT:1, FILTER_REJECT:2, FILTER_SKIP:3, SHOW_ALL:0xffffffff,
    SHOW_ELEMENT:1, SHOW_ATTRIBUTE:2, SHOW_TEXT:4, SHOW_CDATA_SECTION:8,
    SHOW_ENTITY_REFERENCE:16, SHOW_ENTITY:32, SHOW_PROCESSING_INSTRUCTION:64,
    SHOW_COMMENT:128, SHOW_DOCUMENT:256, SHOW_DOCUMENT_TYPE:512,
    SHOW_DOCUMENT_FRAGMENT:1024, SHOW_NOTATION:2048
});
class TreeWalker {
    constructor(root,whatToShow=NodeFilter.SHOW_ALL,filter=null) {
        if(!(root instanceof Node)) throw TypeError("Expected a node");
        this.root=root;
        this.whatToShow=whatToShow>>>0;
        this.filter=filter;
        this.currentNode=root;
    }
    _accept(node) {
        if(!(this.whatToShow & (1<<(node.nodeType-1)))) return 3;
        if(!this.filter) return 1;
        if(this._active) throw new DOMException("Filter in progress","InvalidStateError");
        this._active=true;
        try {
            const filter=this.filter;
            return Number(typeof filter==="function"?filter(node):filter.acceptNode(node));
        } finally { this._active=false; }
    }
    _move(node) { if(node) this.currentNode=node; return node; }
    parentNode() {
        let n=this.currentNode;
        while(n!==this.root && (n=parentOf(n))) if(this._accept(n)===1) return this._move(n);
        return null;
    }
    _child(forward) {
        let n=forward?this.currentNode.firstChild:this.currentNode.lastChild;
        while(n) {
            const result=this._accept(n);
            if(result===1) return this._move(n);
            const child=forward?n.firstChild:n.lastChild;
            if(result!==2 && child) { n=child;continue; }
            for(;;) {
                const sibling=forward?n.nextSibling:n.previousSibling;
                if(sibling) { n=sibling;break; }
                if(!(n=parentOf(n)) || n===this.currentNode) return null;
            }
        }
        return null;
    }
    firstChild(){return this._child(true);}
    lastChild(){return this._child(false);}
    _sibling(forward) {
        let n=this.currentNode;
        while(n && n!==this.root) {
            let next=forward?n.nextSibling:n.previousSibling;
            while(next) {
                n=next;
                const result=this._accept(n);
                if(result===1) return this._move(n);
                const child=forward?n.firstChild:n.lastChild;
                next=result!==2 && child?child:forward?n.nextSibling:n.previousSibling;
            }
            n=parentOf(n);
            if(n && this._accept(n)===1) break;
        }
        return null;
    }
    nextSibling(){return this._sibling(true);}
    previousSibling(){return this._sibling(false);}
    nextNode() {
        let n=this.currentNode, visit=true;
        while(n) {
            if(visit && n.firstChild) n=n.firstChild;
            else {
                while(n && n!==this.root && !n.nextSibling) n=parentOf(n);
                if(!n || n===this.root) return null;
                n=n.nextSibling;
            }
            const result=this._accept(n);
            if(result===1) return this._move(n);
            visit=result!==2;
        }
        return null;
    }
    previousNode() {
        let n=this.currentNode;
        while(n && n!==this.root) {
            if(n.previousSibling) {
                n=n.previousSibling;
                let result=this._accept(n);
                while(result!==2 && n.lastChild) {
                    n=n.lastChild;
                    result=this._accept(n);
                }
                if(result===1) return this._move(n);
            } else {
                n=parentOf(n);
                if(n && this._accept(n)===1) return this._move(n);
            }
        }
        return null;
    }
}

class HTMLTemplateElement extends Element {
    constructor() { super("template"); }
    get content() {
        if(!this._content) {
            const content=this._source?parseFragment(this._source,true):new DocumentFragment();
            this._content=owned(content,nodeDocument(this));
            this._source="";
        }
        return this._content;
    }
    get innerHTML(){return this._content?html(this._content):this._source||"";}
    set innerHTML(value){
        const fragment=parseFragment(value??"",true);
        if(this._content) this._content.replaceChildren(fragment);
        else this._content=owned(fragment,nodeDocument(this));
        this._source="";
    }
}

function plainElement(tag) {
    switch(tag) {
        case "form":return Object.setPrototypeOf(new Element(tag),HTMLFormElement.prototype);
        case "a":return Object.setPrototypeOf(new Element(tag),HTMLAnchorElement.prototype);
        case "area":return Object.setPrototypeOf(new Element(tag),HTMLAreaElement.prototype);
        case "script":return new HTMLScriptElement();
        case "slot":return new HTMLSlotElement();
        case "img":return new HTMLImageElement();
        case "canvas":return canvasAPI.create();
        case "track":return new HTMLTrackElement();
        case "video":return new HTMLVideoElement();
        case "audio":return new HTMLAudioElement();
        case "style":return new HTMLStyleElement();
        case "link":return new HTMLLinkElement();
        case "template":return new HTMLTemplateElement();
        case "iframe":return new HTMLIFrameElement();
        default:return specializeElement(new Element(tag),tag);
    }
}
function cloneChildren(old,copy,inert) {
    for(const node of old.childNodes)
        appendNewNode(copy,clone(node,true,inert),inert);
    return copy;
}
function cloneAttributes(node,copy) {
    const entries=attrLists.get(node);
    if(!namespacedElements.has(node)) return;
    namespacedElements.add(copy);
    attrLists.set(copy,entries.map(a=>({...a,node:null,ownerElement:copy})));
}
function clone(node,deep,inert) {
    if(node.nodeType===2) return attributeNode({...attributeData(node),node:null,ownerElement:null},doc);
    if(node.nodeType===3) return fragmentText(node._raw);
    if(node.nodeType===4) return new CDATASection(characterToken,node._raw);
    if(node.nodeType===7) return new ProcessingInstruction(characterToken,instructionTarget(node),node._raw);
    if(node.nodeType===8) return fragmentText(node._raw,true);
    if(node.nodeType===10) return new DocumentType(documentToken,doc,node.name,node.publicId,node.systemId);
    if(node.nodeType===11) {
        const copy=new DocumentFragment();
        return deep?cloneChildren(node,copy,inert):copy;
    }
    if(node.nodeType!==1) throw new DOMException("Cannot clone this node","NotSupportedError");
    if(node instanceof HTMLTemplateElement) {
        const copy=new HTMLTemplateElement();
        copy._attrs=new Map(node._attrs);
        cloneAttributes(node,copy);
        if(deep) {
            if(node._content) copy._content=cloneChildren(node._content,new DocumentFragment(),true);
            else copy._source=node._source;
        }
        return copy;
    }
    const ns=node.namespaceURI===svgNS?1:node.namespaceURI===mathNS?2:0;
    const tag=node.localName;
    let copy;
    if(ns===0 && node.namespaceURI!=="http://www.w3.org/1999/xhtml") {
        copy=new Element(tag);
        copy.namespaceURI=node.namespaceURI;
        copy._attrs=new Map(node._attrs);
    }else if(ns===0 && (tag==="script" || tag==="audio" || tag==="video" || definitions.size)) {
        copy=plainElement(tag);
        if(node._attrs.size) copy._attrs=new Map(node._attrs);
    }else copy=fragmentElement(tag,ns,node._attrs);
    if(xmlNames.has(node)) setXmlName(copy,xmlNames.get(node));
    cloneAttributes(node,copy);
    if(!inert && definitions.size) upgrade(copy);
    if(deep) {
        copy._raw=node._raw;
        cloneChildren(node,copy,inert);
    }
    return copy;
}

const maxCustomDefinitions=2048;
let definingElement=false;
const definitions=new Map(),byConstructor=new Map(),pendingDefinitions=new Map();
const definitionsFor=new WeakMap(), construction=[];
const reserved=new Set("annotation-xml color-profile font-face font-face-src font-face-uri font-face-format font-face-name missing-glyph".split(" "));
function validName(name) {
    // HTML PotentialCustomElementName. An unregistered name keeps its
    // HTMLElement prototype until the registry upgrades that same object.
    return name.includes("-") && !reserved.has(name) &&
        /^[a-z][.0-9_a-z\u00b7\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u037d\u037f-\u1fff\u200c-\u200d\u203f-\u2040\u2070-\u218f\u2c00-\u2fef\u3001-\ud7ff\uf900-\ufdcf\ufdf0-\ufffd\u{10000}-\u{effff}-]*$/u.test(name);
}
function attributeReaction(node,name,old,value,namespace=null) {
    const def=definitionsFor.get(node);
    if(def?.observed.has(name))
        safe(()=>def.changed.call(node,name,old??null,value,namespace),4);
}
function upgrade(node) {
    if(node.nodeType!==1 || node.namespaceURI!=="http://www.w3.org/1999/xhtml" ||
       definitionsFor.has(node)) return false;
    const def=definitions.get(node.localName);
    if(!def) return false;
    // A definition may upgrade the exact object held by existing listeners.
    // super() inside the class returns that object once, preserving listeners
    // and parent links without reconstructing the surrounding document.
    definitionsFor.set(node,null);
    const attrs=def.observed.size?
        attrLists.get(node)?.map(a=>[a.localName,a.value,a.namespaceURI])??Array.from(node._attrs):[];
    construction.push({def,node,claimed:false});
    let ready=false;
    try {
        Object.setPrototypeOf(node,def.ctor.prototype);
        if(new def.ctor()!==node || !construction.at(-1).claimed) throw TypeError("Invalid constructor result");
        ready=true;
    } catch { reportDomFailure(4); }
    finally { construction.pop(); }
    if(!ready) return false;
    definitionsFor.set(node,def);
    for(const [name,value,ns] of attrs) attributeReaction(node,name,null,value,ns);
    if(node.isConnected && def.connect) safe(()=>def.connect.call(node),4);
    return true;
}
function connection(node,connected) {
    if(connected && upgrade(node)) return;
    const def=definitionsFor.get(node);
    const callback=connected?def?.connect:def?.disconnect;
    if(callback) safe(()=>callback.call(node),4);
}
function reactions(nodes,connected) {
    for(const root of nodes) {
        if(root.nodeType!==1) continue;
        const subtree=hasShadow?Array.from(withShadow(root)):[root,...descendants(root)];
        for(const n of subtree) if(n.nodeType===1) connection(n,connected);
    }
}
function registered(name) {
    const def=definitions.get(name);
    if(!def) return plainElement(name);
    const node=new def.ctor();
    if(definitionsFor.get(node)!==def) throw TypeError("Invalid custom element");
    return node;
}
// Defining a name upgrades only matching elements. Do not materialize a
// packed document full of unrelated siblings, or revisit the entire tree
// for every definition in a component library.
let pendingUpgrades=null;
function upgradeDocument(name) {
    if(!hasPageShadow && handles instanceof InitialTree && !handles.reordered.has(doc) &&
       name.length<=128 && /^[a-z][a-z0-9_.-]*$/.test(name)) {
        // The transport indexes complete tag names of up to 128 UTF-8
        // bytes. This is a literal name (including dots), not a selector.
        const keys=handles.index[":"+name];
        if(!keys) return;
        // Resolve the whole candidate list before any author constructor
        // can move a later element or change the transport slots.
        const nodes=[];
        for(const key of keys) nodes.push(handles.node(key));
        for(const n of nodes) upgrade(n);
        return;
    }
    // Keep shadow-including preorder after structural edits. Removal or
    // insertion drops the index before any lifecycle callback can reenter.
    if(!pendingUpgrades) {
        const index=new Map();
        for(const n of hasPageShadow?withShadow(doc):descendants(doc)) {
            if(n.nodeType!==1 || definitionsFor.has(n)) continue;
            const tag=n.localName;
            if(typeof tag!=="string" || !tag.includes("-")) continue;
            const bucket=index.get(tag);
            if(bucket) bucket.push(n);
            else index.set(tag,[n]);
        }
        pendingUpgrades=index;
    }
    const nodes=pendingUpgrades.get(name);
    if(!nodes) return;
    pendingUpgrades.delete(name);
    for(const n of nodes) upgrade(n);
}
class CustomElementRegistry {
    define(name,ctor,options) {
        name=string(name);
        if(!validName(name)) throw new DOMException("Invalid element name","SyntaxError");
        if(options?.extends!==undefined || definitions.has(name) || byConstructor.has(ctor) || definingElement)
            throw new DOMException("Unsupported or duplicate element","NotSupportedError");
        if(definitions.size>=maxCustomDefinitions) throw new DOMException("Definition limit","QuotaExceededError");
        // Prototype and attribute getters run page code. A nested define here
        // could overwrite a definition or claim the final slot twice.
        let def;
        definingElement=true;
        try {
            const proto=typeof ctor==="function" && ctor.prototype;
            if(!(proto instanceof Element)) throw TypeError("Expected HTMLElement subclass");
            const changed=proto.attributeChangedCallback, connect=proto.connectedCallback,
                disconnect=proto.disconnectedCallback;
            for(const callback of [changed,connect,disconnect])
                if(callback!==undefined && typeof callback!=="function") throw TypeError("Invalid callback");
            const observed=changed?new Set(Array.from(ctor.observedAttributes??[],string)):new Set();
            def={name,ctor,changed,connect,disconnect,observed};
        } finally {
            definingElement=false;
        }
        definitions.set(name,def);
        byConstructor.set(ctor,def);
        upgradeDocument(name);
        pendingDefinitions.get(name)?.resolve(ctor);
        pendingDefinitions.delete(name);
    }
    upgrade(root) {
        if(!(root instanceof Node)) throw TypeError("Expected a node");
        const candidates=[];
        if(!hasShadow && root.nodeType===1) candidates.push(root);
        for(const n of hasShadow?withShadow(root):descendants(root)) if(n.nodeType===1 && definitions.has(n.localName)) candidates.push(n);
        for(const n of candidates) upgrade(n);
    }
    get(name){return definitions.get(string(name))?.ctor;}
    getName(ctor){return byConstructor.get(ctor)?.name??null;}
    whenDefined(name) {
        name=string(name);
        if(!validName(name)) return Promise.reject(new DOMException("Invalid element name","SyntaxError"));
        const ctor=this.get(name);
        if(ctor) return Promise.resolve(ctor);
        let pending=pendingDefinitions.get(name);
        if(!pending) {
            if(pendingDefinitions.size>=maxCustomDefinitions) return Promise.reject(new DOMException("Definition limit","QuotaExceededError"));
            const item={};
            item.promise=new Promise(resolve=>{item.resolve=resolve;});
            pendingDefinitions.set(name,item);
            pending=item;
        }
        return pending.promise;
    }
}
const customElements=new CustomElementRegistry();
Object.assign(win,{NodeFilter,TreeWalker,HTMLTemplateElement,CustomElementRegistry,customElements});
