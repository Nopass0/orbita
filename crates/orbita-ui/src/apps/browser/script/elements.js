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
function layoutBox(el) {
    return nodeDocument(el)===doc?geometry.get(el._key):undefined;
}
class ComputedStyle extends CSSStyleDeclaration {
    getPropertyValue(key) {
        const id=this.el._key, box=layoutBox(this.el), layer=levels.get(id);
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
    const node={ __proto__:comment?Comment.prototype:Text.prototype, _key:nextKey++,
        nodeName:comment?"#comment":"#text",nodeType:comment?8:3,
        childNodes:list([]),_raw:value };
    setParent(node,null);
    return node;
}
function fragmentElement(tag,ns,attrs) {
    return initialNode(nextKey++,null,tag,attrs,"",ns);
}
function appendNewNode(parent,node,inert) {
    if(!inert && definitions.size) return parent.appendChild(node);
    setParent(node,parent);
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
        case 4: return documents.get(nodeDocument(n))==="text/html"?
            escape(n.data):"<![CDATA["+n.data+"]]>";
        case 7: {
            const start="<?"+instructionTarget(n), data=n._raw;
            if(documents.get(nodeDocument(n))==="text/html") return start+" "+data+">";
            return start+(data?" "+data:"")+"?>";
        }
        case 8: return "<!--"+n.data+"-->";
        case 1: return n.outerHTML;
        default: return n.childNodes.map(html).join("");
    }
}
function field(el) {
    if(nodeDocument(el)===doc) fields.set(el._key,[el._key,el.value,el.checked]);
}
// The native DOM stores plain name/value pairs. Keep that fast path for
// normal reads and writes. Only materialize attribute identities on demand.
// Namespaced entries must never become native HTML handlers or resource URLs.
const attrLists=new WeakMap(), attrNodes=new WeakMap(), attrMaps=new WeakMap(), attrToken={};
const namespacedElements=new WeakSet(), liveAttributes=new WeakMap();
function attributeList(el) {
    let entries=attrLists.get(el);
    if(!entries) {
        entries=Array.from(el._attrs,([name,value])=>attributeEntry(name,value,el));
        attrLists.set(el,entries);
    }
    return entries;
}
function attributeEntry(name,value,ownerElement=null,namespaceURI=null,prefix=null,localName=name) {
    return {name,value,ownerElement,namespaceURI,prefix,localName,node:null};
}
function htmlAttributeName(key) {
    return /[^\x00-\x7f]/.test(key)?key.replace(/[A-Z]/g,s=>s.toLowerCase()):key.toLowerCase();
}
function attributeKey(el,key) {
    return el.namespaceURI==="http://www.w3.org/1999/xhtml" && nodeDocument(el) instanceof HTMLDocument?
        htmlAttributeName(key):key;
}
function readAttribute(el,key) {
    // A namespace collision needs the first matching qualified name.
    if(namespacedElements.has(el)) return attrLists.get(el).find(a=>a.name===key)?.value??null;
    return el._attrs.get(key)??null;
}
function attrNamespace(ns) { return ns==null?null:`${ns}`||null; }
function qualifiedAttribute(ns,name,value) {
    const parts=name.split(":",3);
    if(parts.length>2 || !parts.every(p=>namePart.test(p)))
        throw new DOMException("Invalid attribute name","InvalidCharacterError");
    const prefix=parts.length===2?parts[0]:null;
    if((prefix && !ns) || (prefix==="xml" && ns!=="http://www.w3.org/XML/1998/namespace") ||
       ((name==="xmlns" || prefix==="xmlns") !== (ns==="http://www.w3.org/2000/xmlns/")))
        throw new DOMException("Invalid attribute namespace","NamespaceError");
    return attributeEntry(name,value,null,ns,prefix,parts.at(-1));
}
function byNamespace(entries,namespaceURI,localName) {
    return entries.find(a=>a.namespaceURI===namespaceURI && a.localName===localName);
}
function attributeData(node) {
    const entry=attrNodes.get(node);
    if(!entry) throw TypeError("Expected an attribute");
    return entry;
}
function attributeNode(entry,owner) {
    if(!entry) return null;
    if(!entry.node) entry.node=owned(new Attr(attrToken,entry),owner??nodeDocument(entry.ownerElement));
    return entry.node;
}
class Attr extends Node {
    constructor(token,entry) {
        if(token!==attrToken) throw TypeError("Illegal constructor");
        super(entry.name,2);
        attrNodes.set(this,entry);
    }
    get namespaceURI(){return attributeData(this).namespaceURI;}
    get prefix(){return attributeData(this).prefix;}
    get localName(){return attributeData(this).localName;}
    get name(){return attributeData(this).name;}
    get ownerElement(){return attributeData(this).ownerElement;}
    get specified(){attributeData(this);return true;}
    get value(){return attributeData(this).value;}
    set value(v){
        const entry=attributeData(this), value=`${v}`;
        if(entry.ownerElement) changeAttribute(entry.ownerElement,entry.name,value,entry);
        else entry.value=value;
    }
}
exposeInterface(Attr);
function attributeChanged(el,key,old,value,entry) {
    const ns=entry?.namespaceURI??null, local=entry?.localName??key;
    if(ns!==null) namespacedElements.add(el);
    else {
        resetFormHandler(el,key);
        if(old!==value) {
            if(value===null) el._attrs.delete(key);
            else el._attrs.set(key,value);
            if(key==="id" && nodeDocument(el)===doc) {
                documentIds.delete(old);
                documentIds.delete(value);
            }
            if(key==="class") classVersion++;
            if(key==="id" || key==="for" || key==="type") labelVersion++;
            mark(el,key);
            if(hasShadow && (key==="slot" || key==="name")) invalidateSlots(el,key);
        }
    }
    mutation("attributes",el,local,old,null,null,null,null,ns);
    if(definitions.size) attributeReaction(el,local,old,value,ns);
}
function changeAttribute(el,key,value,entry) {
    const old=entry?entry.value:el._attrs.get(key);
    if(entry) entry.value=value;
    else attrLists.get(el)?.push(attributeEntry(key,value,el));
    attributeChanged(el,key,old,value,entry);
}
function setAttributeNode(el,node) {
    const entry=attributeData(node);
    if(!(el instanceof Element)) throw TypeError("Illegal invocation");
    if(entry.ownerElement===el) return node;
    if(entry.ownerElement) throw new DOMException("Attribute already attached","InUseAttributeError");
    const entries=attributeList(el), old=byNamespace(entries,entry.namespaceURI,entry.localName);
    const replaced=attributeNode(old);
    if(old) {
        old.ownerElement=null;
        entries[entries.indexOf(old)]=entry;
    } else entries.push(entry);
    entry.ownerElement=el;
    owned(node,nodeDocument(el));
    attributeChanged(el,entry.name,old?.value,entry.value,entry);
    return replaced;
}
function removeAttributeEntry(el,entry) {
    if(!entry || entry.ownerElement!==el)
        throw new DOMException("Attribute not found","NotFoundError");
    const entries=attrLists.get(el);
    entries.splice(entries.indexOf(entry),1);
    entry.ownerElement=null;
    attributeChanged(el,entry.name,entry.value,null,entry);
    return entry.node;
}
function attributeMapOwner(map) {
    const el=attrMaps.get(map);
    if(!el) throw TypeError("Illegal invocation");
    return el;
}
function attributeIndex(key) {
    return typeof key==="string" && /^(0|[1-9][0-9]*)$/.test(key) && +key<4294967295;
}
function mapEntry(target,key) {
    if(typeof key!=="string" || key in target) return;
    const el=attributeMapOwner(target), entries=attrLists.get(el);
    if(attributeIndex(key)) return entries[key];
    if(attributeKey(el,key)===key) return entries.find(a=>a.name===key);
}
const attributeProperties={
    get(target,key,receiver) {
        const entry=mapEntry(target,key);
        return entry?attributeNode(entry):Reflect.get(target,key,receiver);
    },
    has(target,key){return key in target || !!mapEntry(target,key);},
    ownKeys(target) {
        const el=attributeMapOwner(target), entries=attrLists.get(el);
        const keys=new Set(entries.map((_,i)=>String(i)));
        for(const {name} of entries)
            if(!(name in target) && !attributeIndex(name) && attributeKey(el,name)===name) keys.add(name);
        return [...keys,...Reflect.ownKeys(target)];
    },
    getOwnPropertyDescriptor(target,key) {
        const entry=mapEntry(target,key);
        return entry?{value:attributeNode(entry),enumerable:attributeIndex(key),configurable:true,writable:false}:
            Reflect.getOwnPropertyDescriptor(target,key);
    },
    defineProperty(target,key,desc) {
        return !attributeIndex(key) && !mapEntry(target,key) && Reflect.defineProperty(target,key,desc);
    },
    deleteProperty(target,key){return !mapEntry(target,key) && Reflect.deleteProperty(target,key);},
    preventExtensions(){return false;}
};
class NamedNodeMap {
    constructor(token,el) {
        if(token!==attrToken) throw TypeError("Illegal constructor");
        const proxy=new Proxy(this,attributeProperties);
        attrMaps.set(this,el);
        attrMaps.set(proxy,el);
        return proxy;
    }
    get length(){return attrLists.get(attributeMapOwner(this)).length;}
    item(index){
        const el=attributeMapOwner(this);
        if(!arguments.length) throw TypeError("Expected index");
        return attributeNode(attrLists.get(el)[+index>>>0]);
    }
    getNamedItem(name){
        if(!arguments.length) throw TypeError("Expected attribute name");
        const el=attributeMapOwner(this), key=attributeKey(el,`${name}`);
        return attributeNode(attrLists.get(el).find(a=>a.name===key));
    }
    getNamedItemNS(ns,local){
        if(arguments.length<2) throw TypeError("Expected namespace and attribute name");
        const el=attributeMapOwner(this);
        return attributeNode(byNamespace(attrLists.get(el),attrNamespace(ns),`${local}`));
    }
    setNamedItem(node){return setAttributeNode(attributeMapOwner(this),node);}
    setNamedItemNS(node){return setAttributeNode(attributeMapOwner(this),node);}
    removeNamedItem(name){
        if(!arguments.length) throw TypeError("Expected attribute name");
        const el=attributeMapOwner(this), key=attributeKey(el,`${name}`);
        const entry=attrLists.get(el).find(a=>a.name===key);
        attributeNode(entry);
        return removeAttributeEntry(el,entry);
    }
    removeNamedItemNS(ns,local){
        if(arguments.length<2) throw TypeError("Expected namespace and attribute name");
        const el=attributeMapOwner(this);
        const entry=byNamespace(attrLists.get(el),attrNamespace(ns),`${local}`);
        attributeNode(entry);
        return removeAttributeEntry(el,entry);
    }
    [Symbol.iterator](){attributeMapOwner(this);return Array.prototype.values.call(this);}
}
exposeInterface(NamedNodeMap);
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
    get attributes() {
        if(!liveAttributes.has(this)) {
            attributeList(this);
            liveAttributes.set(this,new NamedNodeMap(attrToken,this));
        }
        return liveAttributes.get(this);
    }
    getAttributeNames() { return attrLists.get(this)?.map(a=>a.name)??Array.from(this._attrs.keys()); }
    hasAttributes() { return (attrLists.get(this)?.length??this._attrs.size)!==0; }
    getAttributeNode(k) {
        if(!arguments.length) throw TypeError("Expected attribute name");
        const key=attributeKey(this,`${k}`);
        return attributeNode(attributeList(this).find(a=>a.name===key));
    }
    getAttributeNodeNS(ns,k) {
        if(arguments.length<2) throw TypeError("Expected namespace and attribute name");
        ns=attrNamespace(ns); k=`${k}`;
        return attributeNode(byNamespace(attributeList(this),ns,k));
    }
    setAttributeNode(node) { return setAttributeNode(this,node); }
    setAttributeNodeNS(node) { return setAttributeNode(this,node); }
    removeAttributeNode(node) { return removeAttributeEntry(this,attributeData(node)); }
    hasAttribute(k) { return readAttribute(this,attributeKey(this,`${k}`))!==null; }
    getAttribute(k) { return readAttribute(this,attributeKey(this,`${k}`)); }
    setAttribute(k,v) {
        k=`${k}`; v=`${v}`;
        const key=attributeKey(this,k);
        changeAttribute(this,key,v,attrLists.get(this)?.find(a=>a.name===key));
    }
    getAttributeNS(ns,k) {
        ns=attrNamespace(ns); k=`${k}`;
        if(ns===null) return this._attrs.get(k)??null;
        const entries=attrLists.get(this);
        return entries?byNamespace(entries,ns,k)?.value??null:null;
    }
    hasAttributeNS(ns,k) { return this.getAttributeNS(ns,k)!==null; }
    setAttributeNS(ns,k,v) {
        const entry=qualifiedAttribute(attrNamespace(ns),`${k}`,`${v}`);
        const entries=attributeList(this), old=byNamespace(entries,entry.namespaceURI,entry.localName);
        if(old) changeAttribute(this,old.name,entry.value,old);
        else {
            entries.push(entry);
            entry.ownerElement=this;
            attributeChanged(this,entry.name,undefined,entry.value,entry);
        }
    }
    removeAttribute(k) {
        const key=attributeKey(this,`${k}`), entries=attrLists.get(this);
        if(entries) {
            const entry=entries.find(a=>a.name===key);
            if(entry) removeAttributeEntry(this,entry);
        } else if(this._attrs.has(key)) attributeChanged(this,key,this._attrs.get(key),null);
    }
    removeAttributeNS(ns,k) {
        ns=attrNamespace(ns); k=`${k}`;
        const entries=attrLists.get(this);
        if(entries) {
            const entry=byNamespace(entries,ns,k);
            if(entry) removeAttributeEntry(this,entry);
        } else if(ns===null && this._attrs.has(k)) attributeChanged(this,k,this._attrs.get(k),null);
    }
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
        else this.replaceChildren(parseFragment(v,nodeDocument(this)!==doc));
    }
    get outerHTML() {
        const xml=documents.get(nodeDocument(this))!=="text/html";
        const name=xml && this.prefix?this.prefix+":"+this.localName:this.localName;
        let s="<"+name;
        const entries=attrLists.get(this);
        if(entries) for(const {name,value} of entries) s+=" "+name+'="'+escape(value)+'"';
        else for(const [k,v] of this._attrs) s+=" "+k+'="'+escape(v)+'"';
        s+=">";
        return !xml && empty.has(name) ? s : s+this.innerHTML+"</"+name+">";
    }
    set outerHTML(markup) { this.replaceWith(parseFragment(markup,nodeDocument(this)!==doc)); }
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
    insertAdjacentHTML(where,markup) { this.insertAdjacentElement(where,parseFragment(markup,nodeDocument(this)!==doc)); }
    focus(options) {
        if (focusedNode===this || nodeDocument(this)!==doc) return;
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
        const rect=layoutBox(this);
        if(!rect) return new DOMRect();
        const [x,y,width,height]=rect;
        const scroll=env[7]||0;
        const pin=anchors.get(this._key);
        const dy=pin?Math.max(pin[1],Math.min(pin[2],scroll-pin[0])):0;
        return new DOMRect(x,y+geometryOrigin-scroll+dy,width,height);
    }
    getClientRects() { return list(layoutBox(this)?[this.getBoundingClientRect()]:[]); }
    get scrollTop() { return this===doc.documentElement || this===doc.body?win.scrollY:0; }
    set scrollTop(v) { if(this===doc.documentElement || this===doc.body) scrollRequest(v,false); }
    get scrollLeft() { return 0; }
    get scrollWidth() { return this.clientWidth; }
    get scrollHeight() {
        return this===doc.documentElement || this===doc.body?
            Math.max(win.innerHeight,env[9]||0):this.clientHeight;
    }
    scrollIntoView(options={}) {
        if (!this.isConnected || !layoutBox(this)) return;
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
            !layoutBox(this)) return null;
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
                return URL.parse(value,this.localName==="base"?nodeDocument(this).URL:this.baseURI)?.href??value;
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
    const base=el.baseURI, old=linkAddresses.get(el);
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
// Direct construction, inert fragments and lazily wrapped HTML tokens
// must use the same prototypes. Frameworks read the original accessors
// from the interface before installing per-node value tracking.
const htmlTypes=Object.create(null), htmlBrands=new WeakMap();
// Reserve the plain HTML tags and the interfaces constructed directly by
// plainElement/initialNode. Unimplemented specialized tags stay recognized.
// The table never grows with page input or consults a Window property.
for(const tag of (
    "a abbr acronym address area article aside audio b bdi bdo big canvas center cite code "+
    "dd dfn dialog dt em embed fieldset figcaption figure font footer form frame frameset "+
    "header hgroup i iframe img kbd link main mark marquee meter nav nobr noembed noframes "+
    "noscript object output plaintext progress rb rp rt rtc ruby s samp script search section "+
    "selectedcontent slot small strong style sub summary sup template track tt u var video wbr"
).split(" ")) htmlTypes[tag]=null;
class HTMLUnknownElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
exposeInterface(HTMLUnknownElement);
function htmlElementType(tag) {
    const type=htmlTypes[tag];
    if(type!==undefined) return type;
    return validName(tag)?null:HTMLUnknownElement;
}
function specializeElement(el,tag) {
    const type=htmlElementType(tag);
    if(type) {
        htmlBrands.set(el,type);
        Object.setPrototypeOf(el,type.prototype);
    }
    return el;
}
function htmlInterface(tags,type,keys=[],reflected=[]) {
    for(const tag of tags.split(" ")) htmlTypes[tag]=type;
    exposeInterface(type);
    const proto=type.prototype;
    function check(el) {
        if(htmlBrands.get(el)!==type) throw TypeError("Illegal invocation");
    }
    for(const key of reflected) {
        const attr=key==="httpEquiv"?"http-equiv":key.toLowerCase();
        const emptyNull=type===HTMLBodyElement;
        Object.defineProperty(proto,key,{
            enumerable:true,configurable:true,
            get(){check(this);return this.getAttribute(attr)??"";},
            set(value){check(this);this.setAttribute(attr,emptyNull && value===null?"":`${value}`);}
        });
    }
    for(const key of keys) {
        const {get,set}=Object.getOwnPropertyDescriptor(proto,key) ||
            Object.getOwnPropertyDescriptor(Element.prototype,key);
        Object.defineProperty(proto,key,{
            enumerable:true,configurable:true,
            get(){check(this);return get.call(this);},
            set:set?function(value){check(this);set.call(this,value);}:undefined
        });
    }
}
// A page can read or patch each prototype independently. Do not alias a
// missing interface to HTMLElement or consult a replaceable Window property.
class HTMLHtmlElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLHeadElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLParamElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLBodyElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get background(){
        const value=this.getAttribute("background");
        return value===null?"":URL.parse(value,this.baseURI)?.href??value;
    }
    set background(value){this.setAttribute("background",`${value}`);}
}
class HTMLDivElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLSpanElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLParagraphElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLHeadingElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLMetaElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLBaseElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get href(){
        // A base element resolves against the document's fallback URL,
        // even if another base element currently controls relative links.
        const value=this.getAttribute("href"), fallback=nodeDocument(this).URL;
        return value===null?fallback:URL.parse(value,fallback)?.href??value;
    }
    set href(value){this.setAttribute("href",`${value}`);}
}
// The initial snapshot may store text directly on the title token.
// DOM edits append actual Text children. Ignore comments and descendants.
function titleText(node) {
    let content=node._raw;
    for(const child of node.childNodes) if(isText(child)) content+=child._raw;
    return content;
}
class HTMLTitleElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get text(){return titleText(this);}
    set text(value){this.textContent=`${value}`;}
}
htmlInterface("html",HTMLHtmlElement,[],["version"]);
htmlInterface("head",HTMLHeadElement);
htmlInterface("param",HTMLParamElement,[],["name","value","type","valueType"]);
htmlInterface("body",HTMLBodyElement,["background"],["text","link","vLink","aLink","bgColor"]);
htmlInterface("div",HTMLDivElement,[],["align"]);
htmlInterface("span",HTMLSpanElement);
htmlInterface("p",HTMLParagraphElement,[],["align"]);
htmlInterface("h1 h2 h3 h4 h5 h6",HTMLHeadingElement,[],["align"]);
htmlInterface("meta",HTMLMetaElement,[],["name","httpEquiv","content","media","scheme"]);
htmlInterface("base",HTMLBaseElement,["href"],["target"]);
htmlInterface("title",HTMLTitleElement,["text"]);
class HTMLBRElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLDataElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLTimeElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLHRElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get noShade(){return this.hasAttribute("noshade");}
    set noShade(value){
        if(value) this.setAttribute("noshade","");
        else this.removeAttribute("noshade");
    }
}
class HTMLDListElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get compact(){return this.hasAttribute("compact");}
    set compact(value){
        if(value) this.setAttribute("compact","");
        else this.removeAttribute("compact");
    }
}
// ins/del and q/blockquote have distinct prototypes but share the cite
// URL reflection rules. Resolving an attribute never requests a resource.
function citation(node) {
    const raw=node.getAttribute("cite");
    return raw===null?"":URL.parse(raw,node.baseURI)?.href??raw;
}
function setCitation(node,value) {
    node.setAttribute("cite",`${value}`.replace(/[\uD800-\uDFFF]/gu,"\uFFFD"));
}
class HTMLModElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get cite(){return citation(this);}
    set cite(value){setCitation(this,value);}
}
class HTMLQuoteElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get cite(){return citation(this);}
    set cite(value){setCitation(this,value);}
}
htmlInterface("br",HTMLBRElement,[],["clear"]);
htmlInterface("hr",HTMLHRElement,["noShade"],["align","color","size","width"]);
htmlInterface("data",HTMLDataElement,[],["value"]);
htmlInterface("time",HTMLTimeElement,[],["dateTime"]);
htmlInterface("dl",HTMLDListElement,["compact"]);
htmlInterface("ins del",HTMLModElement,["cite"],["dateTime"]);
htmlInterface("q blockquote",HTMLQuoteElement,["cite"]);

// Integer HTML attributes accept an ASCII space prefix and stop at the
// first non-digit. Their IDL setters instead convert to a signed long.
function signedAttribute(node,name,fallback) {
    const digits=/^[\t\n\f\r ]*([+-]?\d+)/.exec(node.getAttribute(name)??"");
    if(!digits) return fallback;
    const value=Number(digits[1]);
    return value>=-2147483648 && value<=2147483647?value||0:fallback;
}
function presenceAttribute(type,key) {
    const attr=key.toLowerCase();
    Object.defineProperty(type.prototype,key,{
        configurable:true,
        get(){return this.hasAttribute(attr);},
        set(value){
            if(value) this.setAttribute(attr,"");
            else this.removeAttribute(attr);
        }
    });
}
class HTMLLIElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get value(){return signedAttribute(this,"value",0);}
    set value(value){this.setAttribute("value",value>>0);}
}
class HTMLOListElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get start(){return signedAttribute(this,"start",1);}
    set start(value){this.setAttribute("start",value>>0);}
}
class HTMLUListElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLMenuElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLDirectoryElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
class HTMLPreElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get width(){return signedAttribute(this,"width",0);}
    set width(value){this.setAttribute("width",value>>0);}
}
for(const type of [HTMLOListElement,HTMLUListElement,HTMLMenuElement,HTMLDirectoryElement])
    presenceAttribute(type,"compact");
presenceAttribute(HTMLOListElement,"reversed");
htmlInterface("li",HTMLLIElement,["value"],["type"]);
htmlInterface("ol",HTMLOListElement,["start","reversed","compact"],["type"]);
htmlInterface("ul",HTMLUListElement,["compact"],["type"]);
htmlInterface("menu",HTMLMenuElement,["compact"]);
htmlInterface("dir",HTMLDirectoryElement,["compact"]);
htmlInterface("pre listing xmp",HTMLPreElement,["width"]);

// The collection identity belongs to its element. Reuse the live
// HTMLCollection methods and filter by namespace as well as local name.
const descendantCollections=new WeakMap();
function htmlDescendants(owner,tag) {
    let view=descendantCollections.get(owner);
    if(!view) {
        view=new HTMLCollection(owner);
        Object.defineProperty(view,"items",{value(){
            const out=[];
            selectWithin(owner,node=>htmlTag(node,tag),null,out);
            return out;
        }});
        descendantCollections.set(owner,view);
    }
    return view;
}
class HTMLDataListElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get options(){return htmlDescendants(this,"option");}
}
class HTMLMapElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get areas(){return htmlDescendants(this,"area");}
}
class HTMLOptGroupElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
presenceAttribute(HTMLOptGroupElement,"disabled");
htmlInterface("datalist",HTMLDataListElement,["options"]);
htmlInterface("map",HTMLMapElement,["areas"],["name"]);
htmlInterface("optgroup",HTMLOptGroupElement,["disabled"],["label"]);

// Labels resolve the first ID in their own tree, even when that ID is
// duplicated or is not labelable. A missing target never falls back to
// a descendant when the for attribute is present.
function treeElementById(node,id) {
    if(!id) return null;
    const root=node.getRootNode();
    return root.nodeType===1 && root.id===id?root:root.getElementById(id);
}
function labelable(node) {
    if(!(node instanceof Element) || node.namespaceURI!=="http://www.w3.org/1999/xhtml") return false;
    switch(node.localName) {
        case "button":case "meter":case "output":case "progress":
        case "select":case "textarea":return true;
        case "input":return node.type!=="hidden";
        default:return false;
    }
}
function associatedForm(node) {
    if(!node) return null;
    const id=node.getAttribute("form");
    if(id!==null) {
        const target=treeElementById(node,id);
        return htmlTag(target,"form")?target:null;
    }
    for(let parent=node.parentElement;parent;parent=parent.parentElement)
        if(htmlTag(parent,"form")) return parent;
    return null;
}
class HTMLLabelElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get htmlFor(){return this.getAttribute("for")??"";}
    set htmlFor(value){this.setAttribute("for",`${value}`);}
    get control(){
        const id=this.getAttribute("for");
        if(id===null) return selectWithin(this,labelable);
        const target=treeElementById(this,id);
        return labelable(target)?target:null;
    }
    get form(){
        const control=this.control;
        return htmlTag(control,"progress") || htmlTag(control,"meter")?null:associatedForm(control);
    }
}
class HTMLLegendElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get form(){
        const owner=this.parentElement;
        return htmlTag(owner,"fieldset")?associatedForm(owner):null;
    }
}
htmlInterface("label",HTMLLabelElement,["htmlFor","control","form"]);
htmlInterface("legend",HTMLLegendElement,["form"],["align"]);
// The live label list stays inside the control's tree, including a shadow
// tree or a detached fragment. Tree order and attribute changes both matter.
const labelLists=new WeakMap();
let labelVersion=0;
function associatedLabels(control) {
    if(labelLists.has(control)) return labelLists.get(control);
    let structure=-1,attributes=-1,cache;
    function items() {
        if(structure===baseVersion && attributes===labelVersion) return cache;
        const root=control.getRootNode(), id=control.getAttribute("id");
        const addressable=id && treeElementById(control,id)===control;
        const match=label=>{
            if(!htmlTag(label,"label")) return false;
            const target=label.getAttribute("for");
            if(target!==null) return addressable && id===target;
            return label.contains(control) && selectWithin(label,labelable)===control;
        };
        const nodes=match(root)?[root]:[];
        selectWithin(root,match,null,nodes);
        cache=nodes;
        structure=baseVersion;
        attributes=labelVersion;
        return nodes;
    }
    const index=key=>typeof key==="string" && /^(?:0|[1-9][0-9]*)$/.test(key);
    const list=new Proxy(Object.create(NodeList.prototype),{
        get(target,key,receiver) {
            if(key==="length" || index(key)) return items()[key];
            if(key===Symbol.toStringTag) return "NodeList";
            return Reflect.get(target,key,receiver);
        },
        has(target,key){return index(key)?Number(key)<items().length:Reflect.has(target,key);},
        ownKeys(target){return [...Object.keys(items()),...Reflect.ownKeys(target)];},
        getOwnPropertyDescriptor(target,key) {
            if(index(key) && Number(key)<items().length)
                return {value:items()[key],enumerable:true,configurable:true,writable:false};
            return Reflect.getOwnPropertyDescriptor(target,key);
        },
        defineProperty(target,key,descriptor) {
            return !index(key) && key!=="length" && Reflect.defineProperty(target,key,descriptor);
        },
        preventExtensions(){return false;}
    });
    labelLists.set(control,list);
    return list;
}
// Parse the initial decimal number as HTML does. JavaScript Number(raw)
// alone would accept hexadecimal numbers and convert empty strings to 0.
function gaugeNumber(node,key,fallback) {
    const raw=node.getAttribute(key);
    if(raw===null) return fallback;
    const part=/^[\t\n\f\r ]*([+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)/.exec(raw);
    if(!part) return fallback;
    const value=Number(part[1]);
    return Number.isFinite(value)?value:fallback;
}
function gaugeSet(node,key,input,positive=false) {
    const value=+input;
    if(!Number.isFinite(value)) throw TypeError("Expected a finite number");
    if(!positive || value>0) node.setAttribute(key,String(value));
}
function progressMax(node) {
    const limit=gaugeNumber(node,"max",1);
    return limit>0?limit:1;
}
function progressValue(node,max) {
    return Math.max(0,Math.min(max,gaugeNumber(node,"value",0)));
}
class HTMLProgressElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get max(){return progressMax(this);}
    set max(input){gaugeSet(this,"max",input,true);}
    get value(){return progressValue(this,progressMax(this));}
    set value(input){gaugeSet(this,"value",input);}
    get position(){
        if(!this.hasAttribute("value")) return -1;
        const max=progressMax(this);
        return progressValue(this,max)/max;
    }
    get labels(){return associatedLabels(this);}
}
htmlInterface("progress",HTMLProgressElement,["max","value","position","labels"]);
function meterNumber(node,key) {
    const min=gaugeNumber(node,"min",0);
    if(key==="min") return min;
    const max=Math.max(min,gaugeNumber(node,"max",1));
    if(key==="max") return max;
    const within=(value,start=min)=>Math.max(start,Math.min(max,value));
    if(key==="value") return within(gaugeNumber(node,key,0));
    if(key==="optimum") {
        const midpoint=Number.isFinite(min+max)?(min+max)/2:min/2+max/2;
        return within(gaugeNumber(node,key,midpoint));
    }
    const low=within(gaugeNumber(node,"low",min));
    return key==="low"?low:within(gaugeNumber(node,key,max),low);
}
class HTMLMeterElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get labels(){return associatedLabels(this);}
}
const meterFields=["value","min","max","low","high","optimum"];
for(const key of meterFields) Object.defineProperty(HTMLMeterElement.prototype,key,{
    configurable:true,
    get(){return meterNumber(this,key);},
    set(input){gaugeSet(this,key,input);}
});
htmlInterface("meter",HTMLMeterElement,[...meterFields,"labels"]);

// Resource selection stays in the native picture and media loaders. Expose
// the same attributes to scripts without fetching or trusting a candidate.
class HTMLPictureElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
function sourceSize(value) {
    // HTML non-negative integer parsing uses ASCII whitespace and permits
    // a leading plus sign. Neither exponents nor decimal suffixes are read.
    const n=Number(/^[\t\n\f\r ]*\+?([0-9]+)/.exec(value)?.[1]);
    return n<=2147483647?n:0;
}
function sourceDimension(value) {
    const n=value>>>0;
    return n<=2147483647?n:0;
}
class HTMLSourceElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get src(){
        const raw=this.getAttribute("src");
        return raw===null?"":URL.parse(raw,this.baseURI)?.href??raw;
    }
    set src(value){this.setAttribute("src",`${value}`.replace(/[\uD800-\uDFFF]/gu,"\uFFFD"));}
    get srcset(){return this.getAttribute("srcset")??"";}
    set srcset(value){this.setAttribute("srcset",`${value}`.replace(/[\uD800-\uDFFF]/gu,"\uFFFD"));}
    get width(){return sourceSize(this.getAttribute("width"));}
    set width(value){this.setAttribute("width",sourceDimension(value));}
    get height(){return sourceSize(this.getAttribute("height"));}
    set height(value){this.setAttribute("height",sourceDimension(value));}
}
htmlInterface("picture",HTMLPictureElement);
htmlInterface("source",HTMLSourceElement,["src","srcset","width","height"],["type","media","sizes"]);

const inputTypes=new Set(("button checkbox color date datetime-local email file hidden image month number "+
    "password radio range reset search submit tel text time url week").split(" "));
class HTMLInputElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get type() {
        const type=(this.getAttribute("type")||"").toLowerCase();
        return inputTypes.has(type)?type:"text";
    }
    set type(value) {this.setAttribute("type",value);}
    get defaultChecked() {return this.hasAttribute("checked");}
    set defaultChecked(v) {this.toggleAttribute("checked",!!v);}
    get defaultValue() {return this.getAttribute("value")??"";}
    set defaultValue(v) {this.setAttribute("value",v);}
    get value() {
        const type=this.type;
        if(type==="radio" || type==="checkbox") return this.getAttribute("value")??"on";
        return this._value??this.defaultValue;
    }
    set value(v) {
        const type=this.type;
        if(type==="radio" || type==="checkbox") {
            this.setAttribute("value",v??"");
            field(this);
        } else super.value=v;
    }
}
class HTMLTextAreaElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get type() {return "textarea";}
    get textLength() {return this.value.length;}
}
class HTMLButtonElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get type() {
        const type=(this.getAttribute("type")||"").toLowerCase();
        return type==="button" || type==="reset"?type:"submit";
    }
    set type(v) {this.setAttribute("type",v);}
    get value() {return this.getAttribute("value")??"";}
    set value(v) {this.setAttribute("value",v);}
}
class HTMLDetailsElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
}
class HTMLSelectElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get type(){return this.multiple?"select-multiple":"select-one";}
}
class HTMLOptionElement extends Element {
    constructor(text="",value,defaultSelected=false,selected=false) {
        super("option");
        htmlBrands.set(this,HTMLOptionElement);
        this.text=text;
        if(arguments.length>=2) this.value=value;
        if(defaultSelected) this.defaultSelected=true;
        this._selected=!!selected;
    }
}
const controlFields=["disabled","form","name","type","value"];
htmlInterface("input",HTMLInputElement,[...controlFields,"defaultValue","checked","defaultChecked",
    "required","readOnly","multiple","placeholder"]);
htmlInterface("textarea",HTMLTextAreaElement,[...controlFields,"defaultValue","textLength",
    "required","readOnly","placeholder"]);
htmlInterface("button",HTMLButtonElement,controlFields);
htmlInterface("select",HTMLSelectElement,[...controlFields,"selectedIndex","options","selectedOptions",
    "multiple","required"]);
htmlInterface("option",HTMLOptionElement,["disabled","form","value","selected","defaultSelected",
    "index","label","text"]);
htmlInterface("details",HTMLDetailsElement,["open","name"]);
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
        const parent=parentOf(before)??this.owner;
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
        if (this.complete || nodeDocument(this)!==doc || !this.isConnected)
            return this.naturalWidth?Promise.resolve():Promise.reject(failure());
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
// Document kind is a private brand. Neither an assigned contentType nor
// a page-defined prototype can make the active document an XML document.
const documents=new WeakMap(), implementations=new WeakMap();
const xmlNames=new WeakMap();
function setXmlName(el,parts) {
    const {name,localName,namespaceURI,prefix}=parts;
    el.nodeName=el.tagName=name;
    el.localName=localName;
    el.namespaceURI=namespaceURI;
    el.prefix=prefix;
    xmlNames.set(el,parts);
    return el;
}
function xmlElement(owner,parts) {
    const {namespaceURI:ns,localName:name}=parts;
    // Creating a detached XML tree never registers a fresh page script.
    const el=ns===svgNS?new SVGElement(name):ns===mathNS?new MathMLElement(name):
        ns==="http://www.w3.org/1999/xhtml" && name===name.toLowerCase()?
            plainElement(name):new Element(name);
    return owned(setXmlName(el,parts),owner);
}
const documentToken=Symbol(), activeDocumentToken=Symbol();
class DocumentType extends Node {
    constructor(token,owner,name,publicId,systemId) {
        if(token!==documentToken) throw TypeError("Illegal constructor");
        super(name,10);
        Object.defineProperties(this,{
            name:{value:name,enumerable:true}, publicId:{value:publicId,enumerable:true},
            systemId:{value:systemId,enumerable:true}
        });
        owned(this,owner);
    }
    get [Symbol.toStringTag]() { return "DocumentType"; }
}
// XML NameStartChar and NameChar, excluding ':' inside the two QName parts.
const xmlNameStart="A-Z_a-z\\xC0-\\xD6\\xD8-\\xF6\\xF8-\\u02FF\\u0370-\\u037D\\u037F-\\u1FFF"+
    "\\u200C\\u200D\\u2070-\\u218F\\u2C00-\\u2FEF\\u3001-\\uD7FF\\uF900-\\uFDCF\\uFDF0-\\uFFFD\\u{10000}-\\u{EFFFF}";
const namePart=new RegExp("^["+xmlNameStart+"][-.0-9\\xB7\\u0300-\\u036F\\u203F\\u2040"+xmlNameStart+"]*$","u");
const attributeName=new RegExp("^[:"+xmlNameStart+"][-.:0-9\\xB7\\u0300-\\u036F\\u203F\\u2040"+xmlNameStart+"]*$","u");
class DOMImplementation {
    #owner;
    constructor(token,owner) {
        if(token!==documentToken) throw TypeError("Illegal constructor");
        this.#owner=owner;
    }
    get [Symbol.toStringTag]() { return "DOMImplementation"; }
    hasFeature() {
        // DOM's legacy feature probe always returns true, ignoring arguments.
        void this.#owner;
        return true;
    }
    createDocumentType(name,publicId,systemId) {
        const owner=this.#owner;
        if(arguments.length<3) throw TypeError("Expected name and public and system identifiers");
        name=`${name}`; publicId=`${publicId}`; systemId=`${systemId}`;
        const parts=name.split(":",3);
        if(parts.length>2 || !parts.every(p=>namePart.test(p)))
            throw new DOMException("Invalid document type","InvalidCharacterError");
        return new DocumentType(documentToken,owner,name,publicId,systemId);
    }
    createDocument(namespace,qualifiedName,doctype=null) {
        void this.#owner;
        if(arguments.length<2) throw TypeError("Expected namespace and qualified name");
        const ns=attrNamespace(namespace), name=qualifiedName===null?"":`${qualifiedName}`;
        if(doctype!==null && !(doctype instanceof DocumentType)) throw TypeError("Expected a document type");
        // Validate before moving the doctype out of its existing document.
        const parts=name!==""?qualifiedAttribute(ns,name,""):null;
        const owner=new XMLDocument(documentToken,ns);
        const root=parts && xmlElement(owner,parts);
        if(doctype) owner.appendChild(doctype);
        if(root) owner.appendChild(root);
        return owner;
    }
    createHTMLDocument(title=undefined) {
        void this.#owner;
        if(title!==undefined) title=`${title}`;
        const owner=new HTMLDocument(documentToken);
        owner.appendChild(new DocumentType(documentToken,owner,"html","",""));
        const root=owner.appendChild(owner.createElement("html"));
        const head=root.appendChild(owner.createElement("head"));
        if(title!==undefined)
            head.appendChild(owner.createElement("title")).appendChild(owner.createTextNode(title));
        root.appendChild(owner.createElement("body"));
        return owner;
    }
}
class Document extends Node {
    constructor(token) {
        const active=token===activeDocumentToken;
        super("#document",9,active?0:undefined);
        documents.set(this,"application/xml");
        this.readyState=active?"loading":"complete";
        this.defaultView=active?win:null;
        this.activeElement=null;
        this.visibilityState=active?"visible":"hidden";
        this.hidden=!active;
        this.compatMode="CSS1Compat";
        this.characterSet=this.charset=this.inputEncoding="UTF-8";
        if(!active) Object.defineProperty(this,"location",{value:null});
    }
    get documentElement() { return this.childNodes.find(n=>n.nodeType===1)||null; }
    get head() { return this.documentElement?.childNodes.find(n=>htmlTag(n,"head"))||null; }
    get body() {
        return this.documentElement?.childNodes.find(n=>htmlTag(n,"body") || htmlTag(n,"frameset"))||null;
    }
    set body(node) {
        if(!this.documentElement || !(htmlTag(node,"body") || htmlTag(node,"frameset")))
            throw new DOMException("Invalid document body","HierarchyRequestError");
        const previous=this.body;
        if(previous) previous.replaceWith(node);
        else this.documentElement.appendChild(node);
    }
    get implementation() {
        if(!documents.has(this)) throw TypeError("Illegal invocation");
        if(!implementations.has(this)) implementations.set(this,new DOMImplementation(documentToken,this));
        return implementations.get(this);
    }
    get doctype() { return this.childNodes.find(n=>n.nodeType===10)||null; }
    get documentURI() { return this.URL; }
    // The browser advertises navigator.cookieEnabled=false. Code using the
    // standard document.cookie.split(...) path still needs a string.
    get cookie() { return ""; }
    set cookie(value) { string(value); }
    get contentType() { return documents.get(this); }
    hasFocus() { return this===doc && !this.hidden; }
    get scrollingElement() { return this.documentElement; }
    get forms() { return this.querySelectorAll("form"); }
    get links() { return this.querySelectorAll("a[href]"); }
    get scripts() { return this.querySelectorAll("script"); }
    get images() { return this.querySelectorAll("img"); }
    get title() {
        const title=this.head?.querySelector("title"), value=title?titleText(title):"";
        return value.replace(/[\t\n\f\r ]+/g," ").replace(/^ | $/g,"");
    }
    set title(v) {
        const head=this.head;
        if(!head) return;
        let title=head.querySelector("title");
        if (!title) head.appendChild(title=this.createElement("title"));
        title.textContent=v;
    }
    get URL() { return this===doc?this.location.href:"about:blank"; }
    get baseURI() {
        const address=this.URL;
        if(this._baseVersion===baseVersion && this._baseAddress===address) return this._base;
        const raw=this.querySelector("base[href]")?.getAttribute("href")?.trim();
        const next=raw?URL.parse(raw,this===doc?address:undefined):null;
        this._baseVersion=baseVersion;
        this._baseAddress=address;
        if(next && next.protocol!=="blob:" && (this!==doc || next.origin===this.location.origin)) {
            next.hash="";
            return this._base=next.href;
        }
        return this._base=address;
    }
    createElement(tag) {
        const kind=documents.get(this);
        if(kind!=="text/html") {
            if(!kind || !arguments.length) throw TypeError("Expected a document and name");
            tag=`${tag}`;
            if(!attributeName.test(tag)) throw new DOMException("Invalid element name","InvalidCharacterError");
            const ns=kind==="application/xhtml+xml"?"http://www.w3.org/1999/xhtml":null;
            return xmlElement(this,attributeEntry(tag,"",null,ns,null,tag));
        }
        tag=string(tag).toLowerCase();
        return this===doc?scriptElement(tag):owned(plainElement(tag),this);
    }
    createAttribute(name) {
        if(!documents.has(this) || !arguments.length) throw TypeError("Expected document and attribute name");
        name=`${name}`;
        if(!attributeName.test(name)) throw new DOMException("Invalid attribute name","InvalidCharacterError");
        if(this instanceof HTMLDocument) name=htmlAttributeName(name);
        return attributeNode(attributeEntry(name,""),this);
    }
    createAttributeNS(ns,name) {
        if(!documents.has(this) || arguments.length<2) throw TypeError("Expected namespace and attribute name");
        return attributeNode(qualifiedAttribute(attrNamespace(ns),`${name}`,""),this);
    }
    createTreeWalker(root,show,filter) { return new TreeWalker(root,show,filter); }
    importNode(node,deep=false) {
        if(!(node instanceof Node)) throw TypeError("Expected a node");
        if(roots.has(node)) throw new DOMException("Cannot import a shadow root","NotSupportedError");
        return owned(clone(node,!!deep,this!==doc),this);
    }
    adoptNode(node) {
        if(!(node instanceof Node) || node.nodeType===9 || roots.has(node)) throw new DOMException("Cannot adopt node","NotSupportedError");
        if(node.nodeType===2) {
            const entry=attributeData(node);
            if(entry.ownerElement) removeAttributeEntry(entry.ownerElement,entry);
        } else node.remove();
        return owned(node,this);
    }
    createElementNS(ns,tag) {
        if(documents.get(this)!=="text/html") {
            if(!documents.has(this) || arguments.length<2) throw TypeError("Expected namespace and name");
            return xmlElement(this,qualifiedAttribute(attrNamespace(ns),`${tag}`,""));
        }
        if(ns===svgNS) return owned(new SVGElement(tag),this);
        if(ns===mathNS) return owned(new MathMLElement(tag),this);
        // A non-HTML namesake never acquires the specialized HTML interface.
        const n=ns!=="http://www.w3.org/1999/xhtml"?
            owned(new Element(tag),this):this.createElement(tag);
        n.namespaceURI=ns; return n;
    }
    createTextNode(value) { return owned(new Text(value),this); }
    createCDATASection(data) {
        if(!documents.has(this) || !arguments.length) throw TypeError("Expected document and data");
        data=`${data}`;
        if(documents.get(this)==="text/html")
            throw new DOMException("CDATA is unavailable in HTML","NotSupportedError");
        if(data.includes("]]>")) throw new DOMException("Invalid CDATA terminator","InvalidCharacterError");
        return owned(new CDATASection(characterToken,data),this);
    }
    createProcessingInstruction(target,data) {
        if(!documents.has(this) || arguments.length<2) throw TypeError("Expected target and data");
        target=`${target}`; data=`${data}`;
        // XML Name permits colons. This is not a namespace-qualified element.
        if(!attributeName.test(target) || data.includes("?>"))
            throw new DOMException("Invalid processing instruction","InvalidCharacterError");
        return owned(new ProcessingInstruction(characterToken,target,data),this);
    }
    createComment(value) { return owned(new Comment(value),this); }
    createDocumentFragment() { return owned(new DocumentFragment(),this); }
    createEvent(type) {
        if(!(this instanceof Document) || !arguments.length) throw TypeError("Expected document and event interface");
        // The argument names an interface. The event type is set by init*Event.
        // Use the realm's constructors even when a page replaces a window property.
        const name=`${type}`;
        let Ctor;
        switch(/^[A-Za-z]+$/.test(name)?name.toLowerCase():"") {
            case "event": case "events": case "htmlevents": Ctor=Event; break;
            case "animationevent": Ctor=AnimationEvent; break;
            case "transitionevent": Ctor=TransitionEvent; break;
            case "customevent": Ctor=CustomEvent; break;
            case "uievent": case "uievents": Ctor=UIEvent; break;
            case "mouseevent": case "mouseevents": Ctor=MouseEvent; break;
            case "wheelevent": Ctor=WheelEvent; break;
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
        if (nodeDocument(this)!==doc || !Number.isFinite(x) || !Number.isFinite(y) || x<0 || y<0 ||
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
class XMLDocument extends Document {
    constructor(token=null,namespace) {
        if(token!==documentToken) throw TypeError("Illegal constructor");
        super();
        if(namespace===svgNS) documents.set(this,"image/svg+xml");
        if(namespace==="http://www.w3.org/1999/xhtml") documents.set(this,"application/xhtml+xml");
    }
    get [Symbol.toStringTag]() { return "XMLDocument"; }
}
class HTMLDocument extends Document {
    constructor(token) {
        if(token!==documentToken && token!==activeDocumentToken) throw TypeError("Illegal constructor");
        super(token);
        documents.set(this,"text/html");
    }
    get [Symbol.toStringTag]() { return "HTMLDocument"; }
}
// Detection and delivery use the same handler property. An explicit
// assignment (including null) masks an inline attribute until its next
// mutation. Never compile or reuse an inline handler in an inert document.
const formEvents={oninput:new WeakMap(),onchange:new WeakMap(),
    onpointerdown:new WeakMap(),onpointerup:new WeakMap(),onpointercancel:new WeakMap(),
    onmousedown:new WeakMap(),onmouseup:new WeakMap(),onauxclick:new WeakMap()};
function resetFormHandler(node,key) {
    if(Object.hasOwn(formEvents,key)) formEvents[key].delete(node);
}
function installFormHandlers(target,accept) {
    function receiver(node) {
        if(target===win && node==null) node=win;
        if(!accept(node)) throw TypeError("Illegal invocation");
        return node;
    }
    for(const [key,slots] of Object.entries(formEvents)) {
        Object.defineProperty(target,key,{
            enumerable:true,configurable:true,
            get(){
                const node=receiver(this), slot=slots.get(node);
                if(slot && !slot.inline) return slot.fn;
                if(!(node instanceof Element) || nodeDocument(node)!==doc) return null;
                if(slot) return slot.fn;
                const source=node._attrs.get(key);
                if(source===undefined) return null;
                const fn=safe(()=>Function("event",source))??null;
                slots.set(node,{inline:true,fn});
                return fn;
            },
            set(value){
                slots.set(receiver(this),{inline:false,fn:typeof value==="function"?value:null});
            }
        });
    }
}
installFormHandlers(win,node=>node===win);
installFormHandlers(Document.prototype,node=>documents.has(node));
installFormHandlers(Element.prototype,node=>node instanceof Element && node._attrs instanceof Map);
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
    HTMLAnchorElement, HTMLAreaElement, HTMLCollection, HTMLOptionsCollection, Option:HTMLOptionElement,
    Text, CDATASection, ProcessingInstruction, Comment, Document, HTMLDocument, XMLDocument, DocumentType, DOMImplementation, DocumentFragment,
    Event, NodeList, UIEvent, FocusEvent, KeyboardEvent, MouseEvent, WheelEvent, PointerEvent, CustomEvent,
    AnimationEvent, TransitionEvent, EventTarget, CSSStyleDeclaration, DOMTokenList,
    getComputedStyle: el => new Proxy(new ComputedStyle(el),styleProxy)
});
