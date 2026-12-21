// Orbita's document realm. Only bounded serialized data crosses the interpreter
// boundary. Scripts receive no native objects or desktop API.
(() => {
  "use strict";
  const win = globalThis;
  const source = String(win.__html || "");
  const href = String(win.__url || "about:blank");
  const htmlNS = "http://www.w3.org/1999/xhtml";
  const empty = new Set("area base br col embed hr img input link meta param source track wbr".split(" "));
  const raw = new Set(["script", "style", "title", "textarea"]);
  const CAP = 262144;
  let doc, dirty = false, created = 0, subscriptions = 0;
  const limit = () => { throw new RangeError("document budget"); };
  const text = s => { const value = String(s); return value.length <= CAP ? value : limit(); };
  // Feature detection often writes to detached nodes. Return unchanged HTML
  // unless a mutation actually affects the active document.
  const changed = n => { if (!dirty && doc?.contains(n)) dirty = true; };
  const escape = s => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const entities = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0" };
  const decode = s => s.replace(/&(#(?:[xX][\da-fA-F]+|\d+)|[a-zA-Z]+);/g, (match, key) => {
    if (key[0] !== "#") return Object.hasOwn(entities, key) ? entities[key] : match;
    const n = key[1].toLowerCase() === "x" ? parseInt(key.slice(2), 16) : Number(key.slice(1));
    return n && n <= 0x10ffff && (n < 0xd800 || n > 0xdfff) ? String.fromCodePoint(n) : "\ufffd";
  });
  const validName = s => /^[^\0\s"'<>/=]+$/.test(s);
  const list = a => { a.item = i => a[i] || null; return a; };
  function visit(node, callback) {
    const stack = [node];
    let count = 0;
    while (stack.length) {
      const n = stack.pop();
      if (++count > 3600) limit();
      if (n !== node && callback(n)) return n;
      for (let i = n.childNodes.length - 1; i >= 0; i--) stack.push(n.childNodes[i]);
    }
    return null;
  }

  class Event {
    constructor(type, options = {}) {
      this.type = String(type);
      this.bubbles = !!options.bubbles;
      this.cancelable = !!options.cancelable;
      this.defaultPrevented = false;
    }
    preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
    stopPropagation() { this.cancelBubble = true; }
    stopImmediatePropagation() { this.stopPropagation(); this._stop = true; }
  }
  class CustomEvent extends Event {
    constructor(type, opts) { super(type, opts); this.detail = opts?.detail; }
  }
  function invoke(fn, owner, args) {
    try {
      if (typeof fn === "function") return fn.apply(owner, args);
      else if (fn && typeof fn.handleEvent === "function") fn.handleEvent(args[0]);
    } catch (e) {
      // One failed listener must not prevent the remaining load events.
      win.__lastError = String(e).slice(0, 240);
    }
  }
  class EventTarget {
    addEventListener(type, listener, options) {
      if (!listener || subscriptions >= 2048) return;
      const handlers = (this._events ||= new Map());
      const key = (options===true || options?.capture ? "+" : "-")+type;
      if (!handlers.has(key)) handlers.set(key,new Map());
      if (handlers.get(key).has(listener)) return;
      subscriptions++;
      handlers.get(key).set(listener, !!options?.once);
    }
    removeEventListener(type, listener, options) {
      const key = (options===true || options?.capture ? "+" : "-")+type;
      if (this._events?.get(key)?.delete(listener)) subscriptions--;
    }
    dispatchEvent(e) {
      e.target = this;
      const path=[];
      for(let n=this;n && path.length<84;n=n===doc?win:n.parentNode) path.push(n);
      e.composedPath=()=>path.slice();
      const dispatch=(target,capture)=>{
        e.currentTarget = target;
        e.eventPhase = target===this ? 2 : capture ? 1 : 3;
        const handlers = target._events?.get((capture ? "+" : "-")+e.type);
        if (handlers) for (const [fn, once] of Array.from(handlers)) {
          if (!handlers.has(fn)) continue;
          if (once) target.removeEventListener(e.type, fn, capture);
          invoke(fn, target, [e]);
          if (e._stop) break;
        }
        if (!capture && !e._stop) {
          let fn = target["on"+e.type];
          const inline=target.getAttribute?.("on"+e.type);
          if (!fn && inline && win.__interactive) {
            try { fn=Function("event", inline); } catch (_) { return; }
          }
          if (invoke(fn,target,[e])===false) e.preventDefault();
        }
      };
      for(let i=path.length-1;i>0 && !e.cancelBubble;i--) dispatch(path[i],true);
      if(!e.cancelBubble) {
        dispatch(this,true);
        if(!e._stop) dispatch(this,false);
      }
      for(let i=1;e.bubbles && !e.cancelBubble && i<path.length;i++) dispatch(path[i],false);
      e.eventPhase=0;
      e.currentTarget = null;
      return !e.defaultPrevented;
    }
  }

  // Compound selectors, descendant and direct-child combinators, selector lists.
  function matches(n, selector) {
    if (n?.nodeType !== 1 || selector.length > 512) return false;
    for (const fragment of selector.split(",")) {
      const parts = fragment.trim().replace(/\s*>\s*/g, " > ").split(/\s+/);
      let cur = n;
      if (!simple(cur, parts.pop())) continue;
      while (cur && parts.length) {
        const direct = parts.at(-1) === ">";
        if (direct) parts.pop();
        const value = parts.pop();
        cur = cur.parentElement;
        while (cur && !simple(cur, value)) {
          if (direct) { cur = null; break; }
          cur = cur.parentElement;
        }
      }
      if (cur) return true;
    }
    return false;
  }
  function simple(n, s) {
    if (!s) return false;
    const name = s.match(/^(\*|[\w-]+)/);
    if (name) {
      if (name[1] !== "*" && n.localName !== name[1].toLowerCase()) return false;
      s = s.slice(name[0].length);
    }
    while (s) {
      const token = s.match(/^(?:([.#])([\w-]+)|\[([\w:-]+)(?:=(?:"([^"]*)"|'([^']*)'|([^\]]+)))?\]|:(first-child|last-child|checked|disabled|enabled))/);
      if (!token) return false;
      const [, kind, value, key, dq, sq, bare, pseudo] = token;
      if (kind === "#" && n.id !== value) return false;
      if (kind === "." && !n.className.split(/\s+/).includes(value)) return false;
      if (key) {
        const expected = dq ?? sq ?? bare;
        if (!n.hasAttribute(key) || (expected !== undefined && n.getAttribute(key) !== expected)) return false;
      }
      if (pseudo === "first-child" && n.previousElementSibling) return false;
      if (pseudo === "last-child" && n.nextElementSibling) return false;
      if (pseudo === "checked" && !(n.checked || n.selected)) return false;
      if (pseudo === "disabled" && !n.disabled) return false;
      if (pseudo === "enabled" && (n.disabled || !["input","button","select","option"].includes(n.localName))) return false;
      s = s.slice(token[0].length);
    }
    return true;
  }

  class Node extends EventTarget {
    constructor(type, name) {
      super();
      if (++created > 3500) limit();
      this.nodeType = type;
      this.nodeName = name;
      this.ownerDocument = doc || null;
      this.parentNode = null;
      this.childNodes = [];
    }
    get baseURI() { return href; }
    get parentElement() { return this.parentNode?.nodeType === 1 ? this.parentNode : null; }
    get isConnected() { return doc.contains(this); }
    get firstChild() { return this.childNodes[0] || null; }
    get lastChild() { return this.childNodes.at(-1) || null; }
    get nextSibling() { const a = this.parentNode?.childNodes; return a?.[a.indexOf(this)+1] || null; }
    get previousSibling() { const a = this.parentNode?.childNodes; return a?.[a.indexOf(this)-1] || null; }
    get children() { return list(this.childNodes.filter(n => n.nodeType === 1)); }
    get childElementCount() { return this.children.length; }
    get firstElementChild() { return this.children[0] || null; }
    get lastElementChild() { return this.children.at(-1) || null; }
    get nextElementSibling() { const a = this.parentNode?.children; return a?.[a.indexOf(this)+1] || null; }
    get previousElementSibling() { const a = this.parentNode?.children; return a?.[a.indexOf(this)-1] || null; }
    getRootNode() { let n = this; for (let i=0; n.parentNode && i<80; i++) n=n.parentNode; return n; }
    contains(other) {
      for (let depth = 0; other && depth < 82; depth++, other = other.parentNode)
        if (other === this) return true;
      return false;
    }
    hasChildNodes() { return this.childNodes.length !== 0; }
    insertBefore(n, before) {
      if (!(n instanceof Node) || n.contains(this) || (before != null && before.parentNode !== this))
        throw new TypeError("Invalid insertion");
      if (n === before) return n;
      if (n.nodeType === 11) {
        for (const child of n.childNodes.slice()) this.insertBefore(child, before);
        return n;
      }
      n.remove();
      if (before == null) this.childNodes.push(n);
      else this.childNodes.splice(this.childNodes.indexOf(before), 0, n);
      n.parentNode = this;
      changed(this);
      return n;
    }
    appendChild(n) { return this.insertBefore(n, null); }
    removeChild(n) {
      const i = this.childNodes.indexOf(n);
      if (i < 0) throw new TypeError("Not a child");
      this.childNodes.splice(i, 1);
      n.parentNode = null;
      changed(this);
      return n;
    }
    replaceChild(n, old) { if (n !== old) { this.insertBefore(n, old); this.removeChild(old); } return old; }
    remove() { this.parentNode?.removeChild(this); }
    append(...values) { for (const v of values) this.appendChild(asNode(v)); }
    prepend(...values) { const first=this.firstChild; for (const v of values) this.insertBefore(asNode(v),first); }
    before(...values) { for (const v of values) this.parentNode?.insertBefore(asNode(v),this); }
    after(...values) { const next=this.nextSibling; for (const v of values) this.parentNode?.insertBefore(asNode(v),next); }
    replaceWith(...values) { this.before(...values); this.remove(); }
    replaceChildren(...values) {
      for (const child of this.childNodes) child.parentNode = null;
      if (this.childNodes.length) changed(this);
      this.childNodes.length = 0;
      this.append(...values);
    }
    cloneNode(deep) {
      const n = this.nodeType === 1 ? doc.createElementNS(this.namespaceURI,this.localName) :
        this.nodeType === 11 ? doc.createDocumentFragment() : new Data(this.nodeType,this.nodeValue);
      if (this._attrs) n._attrs = Object.assign(Object.create(null),this._attrs);
      if (deep) for (const c of this.childNodes) n.appendChild(c.cloneNode(true));
      return n;
    }
    get textContent() {
      let out = "";
      visit(this, n => { if (n.nodeType === 3) out = text(out + n.nodeValue); });
      return out;
    }
    set textContent(s) { if (s == null || s === "") this.replaceChildren(); else this.replaceChildren(text(s)); }
    get innerText() { return this.textContent; }
    set innerText(s) { this.textContent = s; }
    get innerHTML() { return serialize(this, false); }
    set innerHTML(s) { this.replaceChildren(parse(text(s ?? ""))); }
    get outerHTML() { return serialize(this, true); }
    set outerHTML(s) { this.replaceWith(parse(text(s))); }
    querySelector(s) { return visit(this, n => matches(n,String(s))); }
    querySelectorAll(s) {
      const out = [];
      visit(this, n => { if (matches(n,String(s))) out.push(n); });
      return list(out);
    }
    getElementsByTagName(name) { return this.querySelectorAll(String(name)); }
    getElementsByClassName(name) { return this.querySelectorAll("." + String(name).trim().split(/\s+/).join(".")); }
  }
  Object.assign(Node, {ELEMENT_NODE:1,TEXT_NODE:3,COMMENT_NODE:8,DOCUMENT_NODE:9,DOCUMENT_FRAGMENT_NODE:11});
  const asNode = v => v instanceof Node ? v : doc.createTextNode(v);
  class Data extends Node {
    constructor(type, s) { super(type, type === 3 ? "#text" : "#comment"); this._value = text(s); }
    get data() { return this._value; }
    set data(s) {
      const next = text(s);
      if (this._value !== next) { this._value = next; changed(this); }
    }
    get textContent() { return this.data; }
    set textContent(s) { this.data = s ?? ""; }
    get nodeValue() { return this.data; }
    set nodeValue(s) { this.data = s ?? ""; }
    get length() { return this.data.length; }
  }
  class Text extends Data { constructor(s="") { super(3,s); } }
  class DocumentFragment extends Node { constructor() { super(11, "#document-fragment"); } }
  const dash = s => s.replace(/[A-Z]/g, c => "-" + c.toLowerCase());
  class Element extends Node {
    constructor(name, ns = htmlNS) {
      if (!validName(name)) throw new TypeError("Invalid element");
      super(1, ns === htmlNS ? name.toUpperCase() : name);
      this.tagName = this.nodeName;
      this.localName = ns === htmlNS ? name.toLowerCase() : name;
      this.namespaceURI = ns;
    }
    get attributes() {
      return list(this.getAttributeNames().map(name => ({name,value:this.getAttribute(name)})));
    }
    getAttributeNames() { return Object.keys(this._attrs || {}); }
    getAttribute(name) { return this._attrs?.[String(name).toLowerCase()] ?? null; }
    setAttribute(name, s) {
      const k = String(name).toLowerCase();
      if (!validName(k)) throw new TypeError("Invalid attribute");
      const attrs = this._attrs ||= Object.create(null);
      const v = text(s);
      if (attrs[k] !== v) { attrs[k] = v; changed(this); }
    }
    hasAttribute(name) { return this.getAttribute(name) !== null; }
    removeAttribute(name) {
      if (this.hasAttribute(name)) { delete this._attrs[String(name).toLowerCase()]; changed(this); }
    }
    setAttributeNS(ns, k, v) { this.setAttribute(k,v); }
    removeAttributeNS(ns,k) { this.removeAttribute(k); }
    toggleAttribute(k, force = !this.hasAttribute(k)) { if (force) this.setAttribute(k,""); else this.removeAttribute(k); return !!force; }
    matches(s) { return matches(this, String(s)); }
    closest(s) { for (let n=this; n; n=n.parentElement) if (n.matches(s)) return n; return null; }
    get classList() {
      const e = this, read = () => new Set(e.className.split(/\s+/).filter(Boolean));
      return {
        contains: k => read().has(k),
        add(...names) { const a=read(); for (const k of names) a.add(k); e.className=[...a].join(" "); },
        remove(...names) { const a=read(); for (const k of names) a.delete(k); e.className=[...a].join(" "); },
        toggle(k, on = !this.contains(k)) { if(on) this.add(k); else this.remove(k); return !!on; }
      };
    }
    get dataset() {
      return new Proxy(Object.create(null), {
        get: (_,k) => this.getAttribute("data-"+dash(k)) ?? undefined,
        set: (_,k,v) => {this.setAttribute("data-"+dash(k),v);return true;}
      });
    }
    get style() {
      if (this._style) return this._style;
      const e=this;
      const declarations = () => {
        const out=new Map();
        for (const p of (e.getAttribute("style")||"").split(";")) {
          const i=p.indexOf(":");
          if (i>0) out.set(p.slice(0,i).trim(),p.slice(i+1).trim());
        }
        return out;
      };
      return this._style = new Proxy({
        getPropertyValue(k) {return declarations().get(k)||"";},
        setProperty(k,v) {
          const d=declarations();
          if(v==null||v==="") d.delete(k); else d.set(k,v);
          e.setAttribute("style",Array.from(d,([a,b])=>a+": "+b).join("; "));
        },
        removeProperty(k) {this.setProperty(k,"");}
      },{
        get: (t,k) => k in t ? t[k] : k==="cssText" ? e.getAttribute("style")||"" : t.getPropertyValue(dash(k)),
        set: (t,k,v) => {if(k==="cssText") e.setAttribute("style",v); else t.setProperty(dash(k),v);return true;}
      });
    }
    insertAdjacentHTML(where, html) {
      const n = parse(text(html));
      if (where==="beforeend") this.append(n);
      else if (where==="afterbegin") this.prepend(n);
      else if (where==="beforebegin") this.before(n);
      else if (where==="afterend") this.after(n);
    }
    focus() { doc.activeElement = this; }
    blur() { if (doc.activeElement===this) doc.activeElement=doc.body; }
    click() { this.dispatchEvent(new Event("click",{bubbles:true,cancelable:true})); }
  }
  for (const name of ["className","id","href","src","title","alt","target","name","type","value","htmlFor","rel","placeholder"]) {
    const key = name==="className" ? "class" : name==="htmlFor" ? "for" : name;
    Object.defineProperty(Element.prototype,name,{
      get(){ return this.getAttribute(key)||""; }, set(v){this.setAttribute(key,v);},configurable:true
    });
  }
  for (const key of ["hidden","disabled","checked","selected","multiple"]) {
    Object.defineProperty(Element.prototype,key,{
      get(){return this.hasAttribute(key);},set(v){this.toggleAttribute(key,!!v);},configurable:true
    });
  }
  class HTMLElement extends Element {}
  class HTMLIFrameElement extends HTMLElement {}
  class SVGElement extends Element {}
  class Document extends Node {
    constructor() { super(9,"#document"); this.readyState="loading"; this.defaultView=win; this.URL=href; }
    createTextNode(s) { return new Text(s); }
    createComment(s) { return new Data(8,s); }
    createElement(name) {
      name=String(name).toLowerCase();
      return name==="iframe" ? new HTMLIFrameElement(name) : new HTMLElement(name);
    }
    createElementNS(ns,name) { return ns===htmlNS ? this.createElement(name) : new SVGElement(name,ns); }
    createDocumentFragment() { return new DocumentFragment(); }
    getElementById(id) { return visit(this,n=>n.nodeType===1 && n.getAttribute("id")===String(id)); }
    get scripts() { return this.getElementsByTagName("script"); }
    get links() { return this.querySelectorAll("a[href]"); }
    get title() { return this.head.querySelector("title")?.textContent||""; }
    set title(v) {
      let title=this.head.querySelector("title");
      if (!title) this.head.appendChild(title=this.createElement("title"));
      title.textContent=v;
    }
    write(...parts) {
      const fragment=parse(text(parts.join("")));
      if (this.currentScript?.parentNode) this.currentScript.after(fragment);
      else this.body.appendChild(fragment);
    }
    writeln(...parts) { this.write(...parts,"\n"); }
  }

  function parse(input) {
    const root = doc.createDocumentFragment();
    const stack = [root];
    let at = 0;
    const tags = /<(\/?)([a-zA-Z][\w:.-]*)\b/y;
    const attr = /([^\s"'<>/=]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;
    while (at < input.length) {
      const parent=stack.at(-1);
      const i = input.indexOf("<",at);
      if (i !== at) {
        const end = i<0 ? input.length : i;
        parent.append(decode(input.slice(at,end)));
        at=end;
        continue;
      }
      if (input.startsWith("<!--",at)) {
        const close=input.indexOf("-->",at+4);
        if (close<0) break;
        parent.appendChild(doc.createComment(input.slice(at+4,close)));
        at=close+3;
        continue;
      }
      if (input.startsWith("<!",at) || input.startsWith("<?",at)) {
        const end=input.indexOf(">",at+2);
        if (end<0) break;
        at=end+1; continue;
      }
      tags.lastIndex=at;
      const t=tags.exec(input);
      if (!t || t.index!==at) { parent.append("<"); at++; continue; }
      let end=tags.lastIndex, quote="";
      for (;end<input.length;end++) {
        const c=input[end];
        if (quote) {if(c===quote) quote="";}
        else if(c==="'" || c==='"') quote=c;
        else if(c===">") break;
      }
      if (end>=input.length) {parent.append(input.slice(at));break;}
      at=end+1;
      const name=t[2].toLowerCase();
      if (t[1]) {
        for (let j=stack.length-1;j>0;j--) if(stack[j].localName===name){stack.length=j;break;}
        continue;
      }
      // Option end tags are optional in HTML.
      if (name==="option" && stack.at(-1).localName==="option") stack.pop();
      const node=doc.createElement(name);
      const attrs=input.slice(tags.lastIndex,end);
      attr.lastIndex=0;
      let a, count=0;
      while ((a=attr.exec(attrs)) && count++<64) {
        if (validName(a[1]) && !node.hasAttribute(a[1]))
          node.setAttribute(a[1],decode(a[2]??a[3]??a[4]??""));
      }
      parent.appendChild(node);
      if (raw.has(name)) {
        const close=new RegExp("</"+name+"\\s*>","ig");
        close.lastIndex=at;
        const endTag=close.exec(input);
        const content=input.slice(at,endTag ? endTag.index : input.length);
        node.append(name==="script"||name==="style" ? content : decode(content));
        at=endTag ? close.lastIndex : input.length;
      } else if (!empty.has(name) && !attrs.endsWith("/")) {
        if (stack.length>=80) limit();
        stack.push(node);
      }
    }
    return root;
  }

  function serialize(root, outer, snapshot=false) {
    const parts=[];
    let length=0, count=0;
    function add(s) {
      length+=s.length;
      if (length>CAP) limit();
      parts.push(s);
    }
    function write(n,depth) {
      if (depth>82 || ++count>3600) limit();
      if (n.nodeType===3) {
        add(["script","style"].includes(n.parentNode?.localName) ? n.data : escape(n.data));
      } else if (n.nodeType===8) {
        if (!snapshot) add("<!--"+n.data+"-->");
      } else if (n.nodeType===1) {
        const name=n.localName;
        // The reader resolves inline and embedded CSS together, after mutations.
        if (snapshot && (name==="script" || name==="noscript" || n.hidden)) return;
        add("<"+name);
        if (snapshot && win.__mark) {
          const id = win.__mark(n);
          if (id) add(' data-oid="'+id+'"');
          if (id && name==="select") {
            const option=n.options[n.selectedIndex];
            const caption=option?.getAttribute("label") || option?.textContent.trim() || "";
            add(' data-option="'+escape(caption.slice(0,256)).replace(/"/g,"&quot;")+'"');
          }
        }
        for (const key of n.getAttributeNames()) {
          if (snapshot && (key.startsWith("on") || key==="data-oid" || key==="data-option")) continue;
          add(" "+key+'="'+escape(n.getAttribute(key)).replace(/"/g,"&quot;")+'"');
        }
        add(">");
        if (!empty.has(name)) {
          for (const c of n.childNodes) write(c,depth+1);
          add("</"+name+">");
        }
      }
    }
    if (outer) write(root,0); else for(const n of root.childNodes) write(n,0);
    return parts.join("");
  }

  doc=new Document();
  const parsed=parse(source);
  const html=parsed.children.find(e=>e.localName==="html") || doc.createElement("html");
  doc.documentElement=html;
  doc.head=html.children.find(e=>e.localName==="head")||parsed.children.find(e=>e.localName==="head")||doc.createElement("head");
  doc.body=html.children.find(e=>e.localName==="body")||parsed.children.find(e=>e.localName==="body")||doc.createElement("body");
  for(const e of [...html.childNodes,...parsed.childNodes]) {
    if(e===doc.body||e===doc.head||e===html) continue;
    if(["meta","title","base","link"].includes(e.localName)) doc.head.appendChild(e);
    else doc.body.appendChild(e);
  }
  html.replaceChildren(doc.head,doc.body);
  doc.appendChild(html);
  doc.activeElement=doc.body;
  Object.defineProperty(doc.body,"onload",{get:()=>win.onload,set:fn=>{win.onload=fn;}});
  doc.currentScript=null;
  dirty=false;

  // Virtual time advances only while rendering. No real waits and no native
  // timer handles. Each UI interaction starts a bounded virtual time slice.
  let now=0, id=0, remaining=96, loaded=false;
  const timers=new Map(), micro=[];
  function timer(fn,delay,args,repeat) {
    if (typeof fn!=="function" || timers.size>=128) return 0;
    const ms=Math.max(0,Number(delay)||0);
    timers.set(++id,{fn,args,at:now+ms,repeat:repeat?Math.max(ms,1):0,ticks:0});
    return id;
  }
  function flush() {
    while (micro.length && remaining>0) {
      remaining--;
      invoke(micro.shift(),undefined,[]);
    }
  }
  const cancel = token => {timers.delete(token);};
  const match=href.match(/^([a-z]+:)\/\/([^/?#]+)([^?#]*)(\?[^#]*)?(#.*)?$/i);
  const location=Object.freeze({href,protocol:match?.[1]||"about:",host:match?.[2]||"",
    hostname:match?.[2].replace(/:\d+$/,"")||"",origin:match?match[1]+"//"+match[2]:"null",
    pathname:match?.[3]||"/",search:match?.[4]||"",hash:match?.[5]||"",toString(){return href;}});
  doc.location=location;
  Object.assign(win,{
    window:win, self:win, top:win, parent:win, document:doc, location,
    Node,Element,HTMLElement,SVGElement,HTMLIFrameElement,Document,DocumentFragment,Text,
    Event,CustomEvent,EventTarget,
    navigator:{userAgent:"OrbitaBrowser/1.0",language:"ru",languages:["ru","en"]},
    performance:{now:()=>now},
    addEventListener:EventTarget.prototype.addEventListener.bind(win),
    removeEventListener:EventTarget.prototype.removeEventListener.bind(win),
    dispatchEvent:EventTarget.prototype.dispatchEvent.bind(win),
    queueMicrotask(fn){if(typeof fn==="function"&&micro.length<128)micro.push(fn);},
    setTimeout:(fn,ms,...args)=>timer(fn,ms,args,false),
    setInterval:(fn,ms,...args)=>timer(fn,ms,args,true),
    requestAnimationFrame:fn=>timer(()=>fn(now),16,[],false),
    clearTimeout:cancel,clearInterval:cancel,cancelAnimationFrame:cancel,
    getComputedStyle:node=>node.style,
  });
  if (!win.console) win.console={log(){},warn(){},error(){},info(){},debug(){}};
  // A script can run without changing the DOM. Keep the original tokenizer
  // output when there are no event handlers that need a retained document.
  win.__listeners=()=>{
    const active=n=>["click","input","change","submit","keydown"].some(name=>
      n._events?.get("+"+name)?.size || n._events?.get("-"+name)?.size ||
      typeof n["on"+name]==="function" || n.hasAttribute?.("on"+name));
    return active(win) || active(doc) || !!visit(doc,n=>n.nodeType===1 && active(n));
  };
  let until=1000;
  win.__advance=()=>{remaining=96;until=now+1000;};
  win.__flush=()=>{
    flush();
    if (!loaded) {
      loaded=true;
      doc.currentScript=null;
      doc.readyState="interactive";
      doc.dispatchEvent(new Event("readystatechange"));
      doc.dispatchEvent(new Event("DOMContentLoaded",{bubbles:true}));
      flush();
      doc.readyState="complete";
      doc.dispatchEvent(new Event("readystatechange"));
      win.dispatchEvent(new Event("load"));
      flush();
    }
    while (remaining>0 && timers.size) {
      let selected=null, key;
      for (const [k,t] of timers) if (!selected || t.at<selected.at) {key=k;selected=t;}
      if (selected.at>until) break;
      remaining--;
      now=selected.at;
      if (selected.repeat && ++selected.ticks<4) selected.at+=selected.repeat;
      else timers.delete(key);
      invoke(selected.fn,win,selected.args);
      flush();
    }
  };
  win.__render=(force=false, flushed=false)=>{
    if (!flushed) win.__flush();
    if (!dirty && !force) return "";
    const result=serialize(doc,false,true);
    dirty=false;
    return result;
  };
})();
