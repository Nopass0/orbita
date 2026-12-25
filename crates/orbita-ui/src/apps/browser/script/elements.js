class DOMTokenList {
    constructor(el) { this.el=el; }
    get value() { return this.el.className; }
    set value(s) { this.el.className=s; }
    _tokens() {
        const value=this.el._attrs.get("class")||"";
        if(this._last!==value) {
            this._last=value;
            this._items=words(value);
        }
        return this._items;
    }
    get length() { return this._tokens().length; }
    item(i) { return this._tokens()[i] || null; }
    [Symbol.iterator]() { return this._tokens()[Symbol.iterator](); }
    contains(s) { return this._tokens().includes(string(s)); }
    add(...a) {
        const names=this._tokens().slice();
        for(const v of a) { const n=string(v);if(!names.includes(n))names.push(n); }
        this.value=names.join(" ");
    }
    remove(...a) { this.value=this._tokens().filter(s=>!a.includes(s)).join(" "); }
    toggle(name,force) {
        const state = force === undefined ? !this.contains(name) : !!force;
        if (state) this.add(name); else this.remove(name);
        return state;
    }
    replace(old,next) {
        if (!this.contains(old)) return false;
        this.value=words(this.value).map(s=>s===old?next:s).join(" ");
        return true;
    }
    toString() { return this.value; }
}
function cssName(name) {
    name=string(name).trim();
    return name.startsWith("--")?name:name.toLowerCase();
}
class CSSStyleDeclaration {
    constructor(el) { this.el=el; }
    get cssText() { return this.el.getAttribute("style") || ""; }
    set cssText(value) { this.el.setAttribute("style",value); }
    entries() {
        const entries=new Map();
        const text=this.cssText;
        const parts=/["'(){}\\/]/.test(text)?cssPieces(text):text.split(";");
        for (const part of parts) {
            const i=part.indexOf(":");
            if(i<=0) continue;
            const name=cssName(part.slice(0,i)), value=part.slice(i+1).trim();
            if(!name || !value) continue;
            if(/!\s*important\s*$/i.test(entries.get(name)||"") && !/!\s*important\s*$/i.test(value)) continue;
            entries.set(name,value);
        }
        return entries;
    }
    item(i) { return Array.from(this.entries().keys())[i] || ""; }
    get length() { return this.entries().size; }
    [Symbol.iterator](){return this.entries().keys();}
    getPropertyValue(k) { return (this.entries().get(cssName(k))||"").replace(/\s*!\s*important\s*$/i,""); }
    getPropertyPriority(k) { return /!\s*important\s*$/i.test(this.entries().get(cssName(k))||"")?"important":""; }
    setProperty(k,v,priority="") {
        const entries=this.entries();
        k=cssName(k);
        priority=string(priority).toLowerCase();
        if(!k || /[:;{}\s]/.test(k)) return;
        if(v == null || v === "") entries.delete(k);
        else {
            if(priority && priority!=="important") return;
            const value=string(v);
            try { if(/[;"'(){}\\\/\[\]]/.test(value) && cssPieces(value,false,true).length!==1) return; }
            catch {return;}
            entries.set(k,value + (priority==="important" ? " !important" : ""));
        }
        this.cssText=Array.from(entries,([a,b])=>a+": "+b+";").join(" ");
    }
    removeProperty(k) { const old=this.getPropertyValue(k); this.setProperty(k,""); return old; }
}
class ComputedStyle extends CSSStyleDeclaration {
    getPropertyValue(key) {
        const id=this.el._key, box=geometry.get(id), layer=levels.get(id);
        if (box) switch (key) {
            case "position": return ["static","relative","absolute","fixed","sticky"][layer?.[0]||0];
            case "z-index": return string(layer?.[1]??"auto");
            case "display": return ["block","flex","grid"][layer?.[2]||0];
            case "pointer-events": return layer?.[3]?"none":"auto";
            case "width": return box[6]+"px";
            case "height": return box[7]+"px";
        }
        return super.getPropertyValue(key);
    }
    get cssText() { return super.cssText; }
    set cssText(_) { throw new DOMException("Computed style is read-only","NoModificationAllowedError"); }
}
const styleProxy = {
    get(o,k) {
        if(k in o || typeof k!=="string")return o[k];
        if(/^(?:0|[1-9]\d*)$/.test(k))return o.item(+k)||undefined;
        return o.getPropertyValue(k==="cssFloat"?"float":dashed(k));
    },
    set(o,k,v) {
        if (k in o) o[k]=v;
        else o.setProperty(k==="cssFloat"?"float":dashed(k),v);
        return true;
    }
};
function dataset(el) {
    return new Proxy(Object.create(null),{
        get(_,k) { return typeof k === "string" ? el.getAttribute("data-"+dashed(k)) ?? undefined : undefined; },
        set(_,k,v) { el.setAttribute("data-"+dashed(k),v); return true; },
        deleteProperty(_,k) { el.removeAttribute("data-"+dashed(k)); return true; },
        has(_,k) { return el.hasAttribute("data-"+dashed(k)); },
        ownKeys() { return el.getAttributeNames().filter(k=>k.startsWith("data-")).map(k=>camel(k.slice(5))); },
        getOwnPropertyDescriptor() { return {enumerable:true,configurable:true}; }
    });
}
function parseFragment(markup,inert=false) {
    const root=new DocumentFragment(),stack=[root];
    const pattern=/<!--[\s\S]*?-->|<[!?][^>]*>|<\/?[\w:-]+(?:[^<>"']|"[^"]*"|'[^']*')*>|[^<]+|</g;
    let depth=0, count=0;
    for(const [token] of string(markup).matchAll(pattern)) {
        if(++count>16384 || stack.length>96) throw new DOMException("Fragment limit","QuotaExceededError");
        const current=stack.at(-1), p=current instanceof HTMLTemplateElement?current.content:current;
        if(token.startsWith("<!--")) p.appendChild(new Comment(token.slice(4,-3)));
        else if(token.startsWith("<?") || token.startsWith("<!"))
            p.appendChild(new Comment(token.slice(token[1]==="!"?2:1,-1)));
        else if(token.startsWith("</")) {
            const tag=token.slice(2,-1).trim().toLowerCase();
            for(let n=stack.length-1;n>0;--n) {
                if(stack[n].localName===tag) {
                    for(let i=n;i<stack.length;i++) if(stack[i] instanceof HTMLTemplateElement) depth--;
                    stack.length=n;
                    break;
                }
            }
        } else if(token.length>1 && token[0]==="<") {
            const tag=token.match(/^<([\w:-]+)/)[1].toLowerCase();
            const node=tag==="svg" || current.namespaceURI===svgNS && current.localName!=="foreignobject"?
                new SVGElement(tag):tag==="math" || current.namespaceURI===mathNS?
                new MathMLElement(tag):plainElement(tag);
            const attributes=token.slice(tag.length+1,-1);
            for(const m of attributes.matchAll(/([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g))
                node.setAttribute(m[1],decode(m[2] ?? m[3] ?? m[4] ?? ""));
            if(!inert && !depth && definitions.size) upgrade(node);
            p.appendChild(node);
            if(!empty.has(tag) && !token.endsWith("/>")) {
                if(node instanceof HTMLTemplateElement) depth++;
                stack.push(node);
            }
        } else p.append(decode(token));
    }
    return root;
}
function html(n) {
    switch (n.nodeType) {
        case 3: return escape(n.data);
        case 8: return "<!--"+n.data+"-->";
        case 1: return n.outerHTML;
        default: return n.childNodes.map(html).join("");
    }
}
function field(el) {
    fields.set(el._key,[el._key,el.value,el.checked]);
}
class Element extends Node {
    constructor(tag,key) {
        const def=byConstructor.size?byConstructor.get(new.target):null;
        if(def) {
            const pending=construction.at(-1);
            if(pending?.def===def && !pending.claimed) {
                pending.claimed=true;
                return pending.node;
            }
            tag=def.name;
        }
        tag=string(tag).toLowerCase();
        super(tag.toUpperCase(),1,key);
        if(def) definitionsFor.set(this,def);
        this.localName=tag;
        this.tagName=this.nodeName;
        this._attrs=new Map();
        this.namespaceURI="http://www.w3.org/1999/xhtml";
    }
    get classList() { return this._classes ||= new DOMTokenList(this); }
    get dataset() { return this._data ||= dataset(this); }
    get style() { return this._style ||= new Proxy(new CSSStyleDeclaration(this),styleProxy); }
    set style(value) { this.style.cssText=value; }
    get attributes() { return list(Array.from(this._attrs,([name,value])=>({name,value,nodeName:name,nodeValue:value}))); }
    getAttributeNames() { return Array.from(this._attrs.keys()); }
    hasAttributes() { return this._attrs.size!==0; }
    hasAttribute(k) { return this._attrs.has(string(k).toLowerCase()); }
    getAttribute(k) { return this._attrs.get(string(k).toLowerCase()) ?? null; }
    setAttribute(k,v) {
        k=string(k).toLowerCase(); v=string(v);
        const old=this._attrs.get(k);
        if (old!==v) {
            this._attrs.set(k,v);
            if(k==="id") {
                documentIds.delete(old);
                documentIds.delete(v);
            }
            mark(this);
            if(hasShadow && (k==="slot" || k==="name")) invalidateSlots(this,k);
        }
        mutation("attributes",this,k,old);
        if(definitions.size) attributeReaction(this,k,old,v);
    }
    getAttributeNS(ns,k) { return this.getAttribute(k); }
    hasAttributeNS(ns,k) { return this.hasAttribute(k); }
    setAttributeNS(ns,k,v) { this.setAttribute(k,v); }
    removeAttribute(k) {
        k=string(k).toLowerCase();
        const old=this._attrs.get(k);
        if (this._attrs.delete(k)) {
            if(k==="id") documentIds.delete(old);
            mark(this);
            if(hasShadow && (k==="slot" || k==="name")) invalidateSlots(this,k);
            mutation("attributes",this,k,old);
            if(definitions.size) attributeReaction(this,k,old,null);
        }
    }
    removeAttributeNS(ns,k) { this.removeAttribute(k); }
    toggleAttribute(k,force) {
        const active=force === undefined ? !this.hasAttribute(k) : !!force;
        if (active) this.setAttribute(k,""); else this.removeAttribute(k);
        return active;
    }
    matches(s) { return matches(this,s); }
    closest(s) {
        for (let n=this;n;n=n.parentElement) if (n.matches(s)) return n;
        return null;
    }
    get innerText() { return this.textContent; }
    set innerText(v) { this.textContent=v; }
    get innerHTML() { return this._raw + this.childNodes.map(html).join(""); }
    set innerHTML(v) {
        if (raw.has(this.localName)) this.textContent=v;
        else this.replaceChildren(parseFragment(v));
    }
    get outerHTML() {
        let s="<"+this.localName;
        for (const [k,v] of this._attrs) s+=" "+k+'="'+escape(v)+'"';
        s+=">";
        return empty.has(this.localName) ? s : s+this.innerHTML+"</"+this.localName+">";
    }
    set outerHTML(markup) { this.replaceWith(parseFragment(markup)); }
    insertAdjacentElement(where,n) {
        switch (where.toLowerCase()) {
            case "beforebegin": this.before(n); break;
            case "afterbegin": this.prepend(n); break;
            case "beforeend": this.append(n); break;
            case "afterend": this.after(n); break;
            default: throw Error("SyntaxError");
        }
        return n;
    }
    insertAdjacentText(where,s) { this.insertAdjacentElement(where,new Text(s)); }
    insertAdjacentHTML(where,markup) { this.insertAdjacentElement(where,parseFragment(markup)); }
    focus() {
        if (focusedNode===this) return;
        const shadow=hasShadow?shadows.get(this):null;
        if(shadow?.delegatesFocus) {
            const first=shadow.querySelector('input:enabled,button:enabled,textarea:enabled,select:enabled,[tabindex]');
            if(first) return first.focus();
        }
        focusedNode?.blur();
        focusedNode=this;
        doc.activeElement=hasShadow?retarget(this,doc):this;
        focus=this._key;
        this.dispatchEvent(new FocusEvent("focus",{composed:true}));
        if(focusedNode===this) this.dispatchEvent(new FocusEvent("focusin",{composed:true,bubbles:true}));
    }
    blur() {
        if (focusedNode!==this) {
            if(doc.activeElement===this) focusedNode?.blur();
            return;
        }
        doc.activeElement=focusedNode=null; focus=0;
        this.dispatchEvent(new FocusEvent("blur",{composed:true}));
        this.dispatchEvent(new FocusEvent("focusout",{composed:true,bubbles:true}));
    }
    click() {
        if (!this.disabled) this.dispatchEvent(new MouseEvent("click",{composed:true,cancelable:true,bubbles:true}));
    }
    get defaultValue() {
        if (this.localName === "textarea") return this.textContent;
        if (this.localName === "option") return this.getAttribute("value") ?? this.textContent;
        if (this.localName === "select") return (this.querySelector("option[selected]") || this.querySelector("option"))?.value || "";
        return this.getAttribute("value") ?? (this.type === "checkbox" || this.type === "radio" ? "on" : "");
    }
    set defaultValue(v) {
        if (this.localName === "textarea") this.textContent=v;
        else this.setAttribute("value",v);
    }
    get value() { return this._value ?? this.defaultValue; }
    set value(v) { this._value=string(v??""); field(this); }
    get checked() { return this._checked ?? this.hasAttribute("checked"); }
    set checked(v) { this._checked=!!v; field(this); }
    get options() { return this.querySelectorAll("option"); }
    get selectedIndex() { return this.options.findIndex(o => o.value===this.value); }
    set selectedIndex(i) { this.value=this.options[i]?.value ?? ""; }
    get form() { return this.closest("form"); }
    get elements() { return this.querySelectorAll("input,textarea,select,button"); }
    getBoundingClientRect() {
        const rect=geometry.get(this._key);
        if(!rect) return new DOMRect();
        const [x,y,width,height]=rect;
        const scroll=env[7]||0;
        const pin=anchors.get(this._key);
        const dy=pin?Math.max(pin[1],Math.min(pin[2],scroll-pin[0])):0;
        return new DOMRect(x,y+geometryOrigin-scroll+dy,width,height);
    }
    getClientRects() { return list(geometry.has(this._key)?[this.getBoundingClientRect()]:[]); }
    get scrollTop() { return this===doc.documentElement || this===doc.body?win.scrollY:0; }
    set scrollTop(v) { if(this===doc.documentElement || this===doc.body) scrollRequest(v,false); }
    get scrollLeft() { return 0; }
    get scrollWidth() { return this.clientWidth; }
    get scrollHeight() {
        return this===doc.documentElement || this===doc.body?
            Math.max(win.innerHeight,env[9]||0):this.clientHeight;
    }
    scrollIntoView(options={}) {
        if (!this.isConnected || !geometry.has(this._key)) return;
        const r=this.getBoundingClientRect(), block=options===false?"end":options?.block;
        if(block==="nearest" && r.top>=0 && r.bottom<=win.innerHeight) return;
        const delta=block==="center"?r.top+(r.height-win.innerHeight)*0.5:
            block==="end" || block==="nearest" && r.top>=0?r.bottom-win.innerHeight:r.top;
        scrollRequest(win.scrollY+delta,false);
    }
    get clientWidth() { return this.getBoundingClientRect().width; }
    get clientHeight() { return this.getBoundingClientRect().height; }
    get offsetParent() {
        if(this===doc.body || this===doc.documentElement || levels.get(this._key)?.[0]===3 ||
            !geometry.has(this._key)) return null;
        for(let p=this.parentElement;p;p=p.parentElement) {
            if(p===doc.body || levels.get(p._key)?.[0]) return p;
        }
        return null;
    }
    get offsetTop() {
        const p=this.offsetParent;
        return Math.round(this.getBoundingClientRect().y-(p?p.getBoundingClientRect().y:0));
    }
    get offsetLeft() {
        const p=this.offsetParent;
        return Math.round(this.getBoundingClientRect().x-(p?p.getBoundingClientRect().x:0));
    }
    get offsetWidth() { return this.clientWidth; }
    get offsetHeight() { return this.clientHeight; }
}
for (const name of ["id","className","name","slot","type","src","srcset","sizes","loading","href","title","alt","target","rel","placeholder","action","method","htmlFor"]) {
    const attr=({className:"class",htmlFor:"for"})[name] || name;
    Object.defineProperty(Element.prototype,name,{
        get() {
            const value=this.getAttribute(attr);
            if (value!=null && (name==="src" || name==="href" || name==="action"))
                return URL.parse(value,this.localName==="base"?doc.URL:doc.baseURI)?.href??value;
            return value??"";
        },
        set(v) { this.setAttribute(attr,v); }, configurable:true
    });
}
for (const name of ["disabled","hidden","required","readOnly","multiple","selected"]) {
    Object.defineProperty(Element.prototype,name,{
        get() { return this.hasAttribute(name); },
        set(v) { this.toggleAttribute(name,!!v); }, configurable:true
    });
}
const svgNS="http://www.w3.org/2000/svg", mathNS="http://www.w3.org/1998/Math/MathML";
class SVGElement extends Element {
    constructor(tag,key){super(tag,key);this.namespaceURI=svgNS;}
}
class MathMLElement extends Element {
    constructor(tag,key){super(tag,key);this.namespaceURI=mathNS;}
}
class HTMLImageElement extends Element {
    constructor(width,height) {
        super("img");
        if (width!=null) this.width=width;
        if (height!=null) this.height=height;
    }
    get complete(){ return this._ready ?? !(this.src || this.srcset); }
    get currentSrc(){ return this._chosen || this.src; }
    get naturalWidth(){ return this._naturalWidth || 0; }
    get naturalHeight(){ return this._naturalHeight || 0; }
    get width(){ return this.clientWidth || Number(this.getAttribute("width")) || this.naturalWidth; }
    set width(v){ this.setAttribute("width",Math.max(0,Math.trunc(v)||0)); }
    get height(){ return this.clientHeight || Number(this.getAttribute("height")) || this.naturalHeight; }
    set height(v){ this.setAttribute("height",Math.max(0,Math.trunc(v)||0)); }
    setAttribute(key,value) {
        if (/^(src|srcset|sizes)$/i.test(key) && this.getAttribute(key)!==string(value)) {
            this._ready=false;
            this._naturalWidth=this._naturalHeight=0;
            this._chosen=null;
        }
        super.setAttribute(key,value);
    }
    decode() {
        const failure=()=>new DOMException("The image could not be decoded","EncodingError");
        if (this.complete || !this.isConnected) return this.naturalWidth?Promise.resolve():Promise.reject(failure());
        return new Promise((resolve,reject)=>{
            const done=event=>{
                this.removeEventListener("load",done);
                this.removeEventListener("error",done);
                if (event.type==="load" && this.naturalWidth) resolve();
                else reject(failure());
            };
            this.addEventListener("load",done);
            this.addEventListener("error",done);
        });
    }
}
class HTMLIFrameElement extends Element {
    constructor(){super("iframe");}
    static [Symbol.hasInstance](n){return n instanceof Element && n.localName==="iframe";}
    get contentWindow(){return null;}
    get contentDocument(){return null;}
}
class Document extends Node {
    constructor() {
        super("#document",9,0);
        this.readyState="loading";
        this.defaultView=win;
        this.activeElement=null;
        this.visibilityState="visible";
        this.hidden=false;
        this.compatMode="CSS1Compat";
        this.characterSet="UTF-8";
    }
    get scrollingElement() { return this.documentElement; }
    get forms() { return this.querySelectorAll("form"); }
    get links() { return this.querySelectorAll("a[href]"); }
    get scripts() { return this.querySelectorAll("script"); }
    get images() { return this.querySelectorAll("img"); }
    get title() { return this.head.querySelector("title")?.textContent || ""; }
    set title(v) {
        let title=this.head.querySelector("title");
        if (!title) this.head.appendChild(title=new Element("title"));
        title.textContent=v;
    }
    get URL() { return this.location.href; }
    get baseURI() {
        const address=this.URL;
        if(this._baseVersion===baseVersion && this._baseAddress===address) return this._base;
        const raw=this.querySelector("base[href]")?.getAttribute("href")?.trim();
        const next=raw?URL.parse(raw,address):null;
        this._baseVersion=baseVersion;
        this._baseAddress=address;
        if(next && next.origin===this.location.origin) {
            next.hash="";
            return this._base=next.href;
        }
        return this._base=address;
    }
    createElement(tag) { return scriptElement(string(tag).toLowerCase()); }
    createTreeWalker(root,show,filter) { return new TreeWalker(root,show,filter); }
    importNode(node,deep=false) { return clone(node,!!deep,false); }
    adoptNode(node) {
        if(!(node instanceof Node) || node.nodeType===9 || roots.has(node)) throw new DOMException("Cannot adopt node","NotSupportedError");
        node.remove();
        return node;
    }
    createElementNS(ns,tag) {
        if(ns===svgNS) return new SVGElement(tag);
        if(ns===mathNS) return new MathMLElement(tag);
        const n=this.createElement(tag); n.namespaceURI=ns; return n;
    }
    createTextNode(value) { return new Text(value); }
    createComment(value) { return new Comment(value); }
    createDocumentFragment() { return new DocumentFragment(); }
    createEvent(type) { return new Event(type); }
    elementsFromPoint(x,y) {
        const result=[];
        if (!Number.isFinite(x) || !Number.isFinite(y) || x<0 || y<0 ||
            x>=win.innerWidth || y>=win.innerHeight) return result;
        const stack=paintOrder.length?paintOrder:Array.from(geometry.keys());
        for(let i=stack.length-1;i>=0;--i) {
            const k=stack[i],el=handles.get(k);
            if(!el || levels.get(k)?.[3]) continue;
            const r=el.getBoundingClientRect();
            if(x>=r.left && x<r.right && y>=r.top && y<r.bottom) {
                const hit=hasShadow?retarget(el,this):el;
                if(!hasShadow || !result.includes(hit)) result.push(hit);
            }
        }
        return result;
    }
    elementFromPoint(x,y) {return this.elementsFromPoint(x,y)[0] || null;}
    getElementsByName(name) { return list(this.querySelectorAll("[name]").filter(n=>n.name===name)); }
    write(...args) { this.body.insertAdjacentHTML("beforeend",args.join("")); }
    writeln(...args) { this.write(...args,"\n"); }
}
Object.assign(win, {
    window:win, self:win, top:win, parent:win,
    Node, Element, HTMLElement:Element, SVGElement, MathMLElement, HTMLIFrameElement, HTMLImageElement, Image:HTMLImageElement,
    Text, Comment, Document, DocumentFragment,
    Event, NodeList, FocusEvent, KeyboardEvent, MouseEvent, CustomEvent, EventTarget, CSSStyleDeclaration, DOMTokenList,
    getComputedStyle: el => new Proxy(new ComputedStyle(el),styleProxy)
});
