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
// A fresh parser/clone tree is private until the operation returns.
// Linking nodes directly avoids per-token mutation delivery, connectivity
// walks and invalidating the live document's base URL and ID index. Custom
// element constructors can expose nodes, so they still use DOM insertion.
function fragmentText(value,comment=false) {
    return { __proto__:comment?Comment.prototype:Text.prototype, _key:nextKey++,
        nodeName:comment?"#comment":"#text",nodeType:comment?8:3,
        parentNode:null,childNodes:list([]),_raw:value };
}
function fragmentElement(tag,ns,attrs) {
    return initialNode(nextKey++,null,tag,attrs,"",ns);
}
function appendNewNode(parent,node,inert) {
    if(!inert && definitions.size) return parent.appendChild(node);
    node.parentNode=parent;
    parent.childNodes.push(node);
}
function parseFragment(markup,inert=false) {
    const root=new DocumentFragment(),stack=[root];
    const pattern=/<!--[\s\S]*?-->|<[!?][^>]*>|<\/?[\w:-]+(?:[^<>"']|"[^"]*"|'[^']*')*>|[^<]+|</g;
    let depth=0, count=0;
    const input=string(markup);
    let result;
    while((result=pattern.exec(input))!==null) {
        const token=result[0];
        if(++count>16384 || stack.length>96) throw new DOMException("Fragment limit","QuotaExceededError");
        const current=stack.at(-1), p=current instanceof HTMLTemplateElement?current.content:current;
        if(token.startsWith("<!--")) appendNewNode(p,fragmentText(token.slice(4,-3),true),inert);
        else if(token.startsWith("<?") || token.startsWith("<!"))
            appendNewNode(p,fragmentText(token.slice(token[1]==="!"?2:1,-1),true),inert);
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
            const ns=tag==="svg" || current.namespaceURI===svgNS && current.localName!=="foreignobject"?
                1:tag==="math" || current.namespaceURI===mathNS?2:0;
            const node=ns===0 && (tag==="script" || tag==="audio" || tag==="video" || tag==="template" || definitions.size)?
                plainElement(tag):fragmentElement(tag,ns);
            const attributes=token.slice(tag.length+1,-1);
            if(attributes) {
                const attr=/([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;
                let m;
                while((m=attr.exec(attributes))!==null) {
                    const name=m[1].toLowerCase(),value=m[2]??m[3]??m[4]??"";
                    if(!node._attrs.has(name))
                        node._attrs.set(name,value.includes("&")?decode(value,true):value);
                }
            }
            if(!inert && !depth && definitions.size) upgrade(node);
            appendNewNode(p,node,inert);
            if(!empty.has(tag) && !token.endsWith("/>")) {
                if(node instanceof HTMLTemplateElement) depth++;
                stack.push(node);
            }
        } else appendNewNode(p,fragmentText(token.includes("&")?decode(token):token),inert);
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
            if(k==="class") classVersion++;
            mark(this,k);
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
            if(k==="class") classVersion++;
            mark(this,k);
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
        const accepts=selectorPlan(s);
        for(let n=this;n;n=n.parentElement) if(accepts(n)) return n;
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
    focus(options) {
        if (focusedNode===this) return;
        const shadow=hasShadow?shadows.get(this):null;
        if(shadow?.delegatesFocus) {
            const first=shadow.querySelector('input:enabled,button:enabled,textarea:enabled,select:enabled,[tabindex]');
            if(first) return first.focus(options);
        }
        focusedNode?.blur();
        focusedNode=this;
        doc.activeElement=hasShadow?retarget(this,doc):this;
        // Keep keyboard ownership separate from revealing the focused box.
        // A tab panel often has tabindex=-1 and is taller than the viewport.
        focus=options?.preventScroll?[this._key,true]:this._key;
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
        if (this.localName === "option") return this.getAttribute("value") ?? this.text;
        if (this.localName === "select") return (this.querySelector("option[selected]") || this.querySelector("option"))?.value || "";
        return this.getAttribute("value") ?? (this.type === "checkbox" || this.type === "radio" ? "on" : "");
    }
    set defaultValue(v) {
        if (this.localName === "textarea") this.textContent=v;
        else this.setAttribute("value",v);
    }
    get value() {
        if (this.localName==="select") return this.selectedOptions[0]?.value??"";
        return this._value ?? this.defaultValue;
    }
    set value(v) {
        const text=string(v??"");
        if(this.localName==="option") { this.setAttribute("value",text); return; }
        if(this.localName==="select") {
            this.selectedIndex=optionList(this).findIndex(el=>el.value===text);
            return;
        }
        this._value=text;
        field(this);
    }
    get checked() { return this._checked ?? this.hasAttribute("checked"); }
    set checked(v) { this._checked=!!v; field(this); }
    get options() {
        if (this.localName!=="select") return undefined;
        return this._options??=new HTMLOptionsCollection(this);
    }
    get selectedOptions() {
        if (this.localName!=="select") return undefined;
        return this._selection??=new HTMLCollection(this);
    }
    get selectedIndex() {
        const options=optionList(this);
        return options.indexOf(chosen(this,options)[0]);
    }
    set selectedIndex(i) {
        i=Number(i)|0;
        const options=optionList(this);
        for(let j=0;j<options.length;j++) options[j]._selected=i===j;
        this._empty=!options[i];
        this._value=undefined;
        field(this);
    }
    get selected() {
        if(this.localName!=="option") return false;
        const owner=selectOwner(this);
        return owner?chosen(owner,optionList(owner)).includes(this):this._selected??this.defaultSelected;
    }
    set selected(v) {
        if(this.localName!=="option") return;
        const owner=selectOwner(this);
        this._selected=!!v;
        if(!owner) return;
        if(v && !owner.multiple)
            for(const item of optionList(owner)) if(item!==this) item._selected=false;
        owner._empty=false;
        owner._value=undefined;
        field(owner);
    }
    get defaultSelected() { return this.hasAttribute("selected"); }
    set defaultSelected(v) { this.toggleAttribute("selected",!!v); }
    get label() { return this.getAttribute("label")??this.text; }
    set label(text) { this.setAttribute("label",text); }
    get text() { return this.textContent.replace(/[\t\n\r\f ]+/g," ").trim(); }
    set text(value) { this.textContent=value; }
    get index() {
        const owner=selectOwner(this);
        return owner?optionList(owner).indexOf(this):0;
    }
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
            if (value!=null && name==="href" && this.localName!=="base")
                return linkAddress(this,value)?.href??value;
            if (value!=null && (name==="src" || name==="href" || name==="action"))
                return URL.parse(value,this.localName==="base"?doc.URL:doc.baseURI)?.href??value;
            return value??"";
        },
        set(v) { this.setAttribute(attr,v); }, configurable:true
    });
}
for (const name of ["disabled","hidden","required","readOnly","multiple","open"]) {
    Object.defineProperty(Element.prototype,name,{
        get() { return this.hasAttribute(name); },
        set(v) { this.toggleAttribute(name,!!v); }, configurable:true
    });
}
const svgNS="http://www.w3.org/2000/svg", mathNS="http://www.w3.org/1998/Math/MathML";
class SVGElement extends Element {
    constructor(tag,key) {
        super(tag,key);
        this.namespaceURI=svgNS;
        if(this.localName==="a") Object.setPrototypeOf(this,SVGAElement.prototype);
    }
}
class SVGAnimatedString {
    constructor(owner,attr) {
        if(!(owner instanceof SVGElement)) throw TypeError("Illegal constructor");
        this._owner=owner;
        this._attr=attr;
    }
    get baseVal() {
        return this._owner.getAttribute(this._attr)??
            (this._attr==="href"?this._owner.getAttribute("xlink:href"):null)??"";
    }
    set baseVal(value) { this._owner.setAttribute(this._attr,value); }
    get animVal() { return this.baseVal; }
}
class SVGAElement extends SVGElement {
    constructor() { throw TypeError("Illegal constructor"); }
    get href() { return this._svgHref??=new SVGAnimatedString(this,"href"); }
    get target() { return this._svgTarget??=new SVGAnimatedString(this,"target"); }
}
class MathMLElement extends Element {
    constructor(tag,key){super(tag,key);this.namespaceURI=mathNS;}
}
// Native snapshots, createElement and innerHTML all share Element's
// prototype. Test the HTML namespace to avoid accepting SVG links.
function htmlTag(node,tag) {
    return node instanceof Element && node.localName===tag &&
        node.namespaceURI==="http://www.w3.org/1999/xhtml";
}
class HTMLFormElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    static [Symbol.hasInstance](n){return htmlTag(n,"form");}
    get method() {
        const value=(this.getAttribute("method")||"").toLowerCase();
        return value==="post" || value==="dialog" ? value : "get";
    }
    set method(value) { this.setAttribute("method",value); }
}
class HTMLAnchorElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    static [Symbol.hasInstance](n){return htmlTag(n,"a");}
}
class HTMLAreaElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    static [Symbol.hasInstance](n){return htmlTag(n,"area");}
}
// Keep the native URL parser authoritative. Relative links must observe
// edits to <base> and pushState, even after their first property read.
const linkAddresses=new WeakMap();
function linkAddress(el,raw=el.getAttribute("href")) {
    if(raw===null) return null;
    const base=doc.baseURI, old=linkAddresses.get(el);
    if(old && old.raw===raw && old.base===base) return old.url;
    const url=URL.parse(raw,base);
    linkAddresses.set(el,{raw,base,url});
    return url;
}
for(const type of [HTMLAnchorElement,HTMLAreaElement]) {
    for(const key of ["origin","protocol","host","hostname","port","pathname","search","hash"]) {
        Object.defineProperty(type.prototype,key,{
            configurable:true,enumerable:true,
            get(){return linkAddress(this)?.[key] ?? (key==="protocol"?":":"");},
            set:key==="origin"?undefined:function(value) {
                const url=linkAddress(this);
                if(!url) return;
                // Convert before reading the URL again in case toString
                // calls a setter on the same link.
                const str=string(value), next=linkAddress(this);
                if(!next) return;
                try { next[key]=str; } catch { return; }
                this.setAttribute("href",next.href);
            }
        });
    }
    type.prototype.toString=function(){return this.href;};
}
class HTMLDetailsElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    static [Symbol.hasInstance](n){return htmlTag(n,"details");}
}
class HTMLSelectElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    static [Symbol.hasInstance](n){return htmlTag(n,"select");}
}
class HTMLOptionElement extends Element {
    constructor(text="",value,defaultSelected=false,selected=false) {
        super("option");
        this.text=text;
        if(arguments.length>=2) this.value=value;
        if(defaultSelected) this.defaultSelected=true;
        this._selected=!!selected;
    }
    static [Symbol.hasInstance](n){return htmlTag(n,"option");}
}
function selectOwner(item) {
    const group=item.parentElement;
    const owner=group?.localName==="optgroup"?group.parentElement:group;
    return owner instanceof HTMLSelectElement?owner:null;
}
function optionList(owner) {
    const result=[];
    for(const node of owner.childNodes) {
        if(node instanceof HTMLOptionElement) result.push(node);
        else if(htmlTag(node,"optgroup"))
            for(const item of node.childNodes) if(item instanceof HTMLOptionElement) result.push(item);
    }
    return result;
}
function chosen(owner,options) {
    // A native input event supplies the current value. Later programmatic
    // writes use option identity, so duplicate values stay distinguishable.
    if(owner._value!==undefined) return options.filter(n=>n.value===owner._value).slice(0,1);
    const active=options.filter(n=>n._selected??n.defaultSelected);
    if(owner.multiple) return active;
    if(active.length) return active.slice(-1);
    if(owner._empty || Number(owner.getAttribute("size"))>1) return [];
    const first=options.find(n=>!n.disabled && !n.parentElement?.disabled);
    return first?[first]:[];
}
class HTMLCollection {
    constructor(owner) {
        this.owner=owner;
        return new Proxy(this,{get(target,key,receiver) {
            if(typeof key==="string" && /^(0|[1-9][0-9]*)$/.test(key)) return target.items()[key];
            return Reflect.get(target,key,receiver);
        }});
    }
    items() { return chosen(this.owner,optionList(this.owner)); }
    get length() { return this.items().length; }
    item(index) { return this.items()[Number(index)>>>0]??null; }
    namedItem(name) {
        name=string(name);
        return (name && this.items().find(n=>n.id===name||n.getAttribute("name")===name))||null;
    }
    [Symbol.iterator]() { return this.items()[Symbol.iterator](); }
}

// Document and element collections follow insertions, removals and class
// changes. The query result is a snapshot, so invalidate on the version
// of the underlying tree rather than retaining all matching wrappers.
class MatchingElements extends HTMLCollection {
    constructor(root,value,classes) {
        super(root);
        this.byClass=classes;
        if(classes) {
            const names=string(value).match(/[^\t\n\f\r ]+/g) || [];
            if(names.length && names.every(s=>/^[\w-]+$/.test(s)))
                this.selector="."+names.join(".");
            else if(names.length) this.accept=el=>names.every(n=>el.classList.contains(n));
        } else {
            const tag=string(value).toLowerCase();
            if(tag==="*" || /^[\w-]+$/.test(tag)) this.selector=tag;
            else if(tag) this.accept=el=>el.localName===tag;
        }
    }
    items() {
        if(this.version!==baseVersion || this.byClass && this.classes!==classVersion) {
            let found;
            if(this.selector) found=this.owner.querySelectorAll(this.selector);
            else {
                found=[];
                if(this.accept) selectWithin(this.owner,this.accept,null,found);
            }
            this.snapshot=found;
            this.version=baseVersion;
            this.classes=classVersion;
        }
        return this.snapshot;
    }
    [Symbol.iterator]() {return Array.prototype.values.call(this);}
}
class HTMLOptionsCollection extends HTMLCollection {
    items() {return optionList(this.owner);}
    get selectedIndex(){return this.owner.selectedIndex;}
    set selectedIndex(i){this.owner.selectedIndex=i;}
    add(item,before=null) {
        if(!(item instanceof HTMLOptionElement) && !htmlTag(item,"optgroup"))
            throw TypeError("Expected an option or optgroup");
        if(before!=null && !(before instanceof Element)) before=this.item(before);
        if(before && !this.owner.contains(before)) throw new DOMException("Not in select","NotFoundError");
        const parent=before?.parentNode??this.owner;
        parent.insertBefore(item,before);
        this.owner._value=undefined;
        this.owner._empty=false;
        field(this.owner);
    }
    remove(i) {
        const node=this.item(i);
        if(!node) return;
        node.remove();
        this.owner._value=undefined;
        this.owner._empty=false;
        field(this.owner);
    }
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
function setEventModifiers(event,ctrl,alt,shift,meta) {
    event.ctrlKey=!!ctrl;
    event.altKey=!!alt;
    event.shiftKey=!!shift;
    event.metaKey=!!meta;
}
MouseEvent.prototype.getModifierState=KeyboardEvent.prototype.getModifierState;
Object.defineProperty(MouseEvent.prototype,"which",{configurable:true,get(){return this.button+1;}});
MouseEvent.prototype.initMouseEvent=function initMouseEvent(type,bubbles=false,cancelable=false,
        view=null,detail=0,screenX=0,screenY=0,clientX=0,clientY=0,
        ctrl=false,alt=false,shift=false,meta=false,button=0,relatedTarget=null) {
    if(!(this instanceof MouseEvent) || !arguments.length) throw TypeError("Expected mouse event and type");
    // Finish Web IDL conversions first. A failed conversion must leave a new
    // event uninitialized and an existing event unchanged.
    type=`${type}`;
    if(view!==null && view!==win) throw TypeError("Expected a window");
    detail|=0;
    screenX|=0;
    screenY|=0;
    clientX|=0;
    clientY|=0;
    button=button<<16>>16;
    if(relatedTarget!==null && relatedTarget!==win && !(relatedTarget instanceof EventTarget))
        throw TypeError("Expected an event target");
    if(eventRoutes.has(this)) return;
    UIEvent.prototype.initUIEvent.call(this,type,bubbles,cancelable,view,detail);
    this.screenX=screenX;
    this.screenY=screenY;
    this.clientX=this.x=clientX;
    this.clientY=this.y=clientY;
    this.pageX=clientX+(view?.scrollX||0);
    this.pageY=clientY+(view?.scrollY||0);
    this.button=button;
    this.buttons=0;
    this.relatedTarget=relatedTarget;
    setEventModifiers(this,ctrl,alt,shift,meta);
};
KeyboardEvent.prototype.initKeyboardEvent=function initKeyboardEvent(type,bubbles=false,cancelable=false,
        view=null,keyIdentifier="",location=0,ctrl=false,alt=false,shift=false,meta=false) {
    if(!(this instanceof KeyboardEvent) || !arguments.length) throw TypeError("Expected keyboard event and type");
    type=`${type}`;
    if(view!==null && view!==win) throw TypeError("Expected a window");
    // Convert the obsolete identifier without changing the modern key or code.
    void `${keyIdentifier}`;
    location>>>=0;
    if(eventRoutes.has(this)) return;
    UIEvent.prototype.initUIEvent.call(this,type,bubbles,cancelable,view,0);
    this.location=location;
    this.repeat=false;
    setEventModifiers(this,ctrl,alt,shift,meta);
};
const documents=new WeakSet();
class Document extends Node {
    constructor() {
        super("#document",9,0);
        documents.add(this);
        this.readyState="loading";
        this.defaultView=win;
        this.activeElement=null;
        this.visibilityState="visible";
        this.hidden=false;
        this.compatMode="CSS1Compat";
        this.characterSet="UTF-8";
    }
    // The browser advertises navigator.cookieEnabled=false. Code using the
    // standard document.cookie.split(...) path still needs a string.
    get cookie() { return ""; }
    set cookie(value) { string(value); }
    get contentType() { return "text/html"; }
    hasFocus() { return this===doc && !this.hidden; }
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
    createEvent(type) {
        if(!(this instanceof Document) || !arguments.length) throw TypeError("Expected document and event interface");
        // The argument names an interface. The event type is set by init*Event.
        // Use the realm's constructors even when a page replaces a window property.
        const name=`${type}`;
        let Ctor;
        switch(/^[A-Za-z]+$/.test(name)?name.toLowerCase():"") {
            case "event": case "events": case "htmlevents": Ctor=Event; break;
            case "customevent": Ctor=CustomEvent; break;
            case "uievent": case "uievents": Ctor=UIEvent; break;
            case "mouseevent": case "mouseevents": Ctor=MouseEvent; break;
            case "keyboardevent": case "keyboardevents": Ctor=KeyboardEvent; break;
            case "focusevent": Ctor=FocusEvent; break;
            case "hashchangeevent": Ctor=HashChangeEvent; break;
            case "messageevent": Ctor=MessageEvent; break;
            case "storageevent": Ctor=StorageEvent; break;
            default: throw new DOMException("Unsupported event interface","NotSupportedError");
        }
        const event=new Ctor("");
        uninitializedEvents.add(event);
        return event;
    }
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
// Navigation supplies no referring URL. Never derive one from the current
// address, history or another tab.
Object.defineProperty(Document.prototype,"referrer",{
    get(){
        if(!documents.has(this)) throw TypeError("Illegal invocation");
        return "";
    },enumerable:true,configurable:true
});
Object.assign(win, {
    window:win, self:win, top:win, parent:win,
    Node, Element, HTMLElement:Element, SVGElement, MathMLElement, HTMLIFrameElement, HTMLImageElement, Image:HTMLImageElement,
    HTMLFormElement, SVGAElement, SVGAnimatedString,
    HTMLAnchorElement, HTMLAreaElement, HTMLDetailsElement, HTMLSelectElement, HTMLCollection,
    HTMLOptionsCollection, HTMLOptionElement, Option:HTMLOptionElement,
    Text, Comment, Document, DocumentFragment,
    Event, NodeList, UIEvent, FocusEvent, KeyboardEvent, MouseEvent, CustomEvent, EventTarget, CSSStyleDeclaration, DOMTokenList,
    getComputedStyle: el => new Proxy(new ComputedStyle(el),styleProxy)
});
