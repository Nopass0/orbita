// Orbita's document realm. Only bounded serialized data crosses the interpreter
// boundary. Scripts receive no native objects or desktop API.
(() => {
  "use strict";
  const win = globalThis;
  const source = String(win.__html || "");
  delete win.__html;
  const {check,attributeType,inlineHandlers}=win.__sinks || {
    check:(_,input)=>input,attributeType:()=>null,inlineHandlers:true
  };
  delete win.__sinks;
  const href = String(win.__url || "about:blank");
  const htmlNS = "http://www.w3.org/1999/xhtml";
  const empty = new Set("area base br col embed hr img input link meta param source track wbr".split(" "));
  const rawText = new Set(["script", "style", "noscript", "iframe", "xmp", "noembed", "noframes"]);
  const raw = new Set([...rawText, "title", "textarea"]);
  const startedScripts = new WeakSet();
  let loadScript;
  win.__installScriptLoader=fn=>{loadScript=fn;};
  function connectedScript(node) {
    if (node.localName !== "script" || startedScripts.has(node) ||
        !node.hasAttribute("src") || !doc.contains(node) || !loadScript) return;
    startedScripts.add(node);
    loadScript(node);
  }
  const CAP = 262144;
  let doc, dirty = false, created = 0, subscriptions = 0;
  const limit = () => { throw new RangeError("document budget"); };
  const inputCap = Math.min(1536 * 1024, Math.max(CAP, source.length));
  const text = s => { const value = String(s); return value.length <= inputCap ? value : limit(); };
  // Feature detection often writes to detached nodes. Return unchanged HTML
  // unless a mutation actually affects the active document.
  const changed = n => { if (!dirty && doc?.contains(n)) dirty = true; };
  const escape = s => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const entities = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0" };
  const entityParser = win.__parseWeb, names = new Map();
  const decode = s => s.replace(/&(#(?:[xX][\da-fA-F]+|\d+)|[a-zA-Z][a-zA-Z0-9]{0,31});/g, (match, key) => {
    if (key[0] !== "#") {
      if (Object.hasOwn(entities,key)) return entities[key];
      if (names.has(key)) return names.get(key);
      if (names.size >= 256 || !entityParser) return match;
      const value = entityParser("entity\n",match) ?? match;
      names.set(key,value);
      return value;
    }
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
      this.composed = !!options.composed;
      this.defaultPrevented = false;
      this.eventPhase = 0;
      this.target = null;
      this.currentTarget = null;
      this.cancelBubble = false;
      this.timeStamp = win.performance?.now?.() || 0;
      Object.defineProperty(this,"isTrusted",{value:false,enumerable:true});
    }
    initEvent(type, bubbles=false, cancelable=false) {
      if(this.eventPhase)return;
      this.type=String(type);
      this.bubbles=!!bubbles;
      this.cancelable=!!cancelable;
      this.defaultPrevented=this.cancelBubble=this._stop=this._uninitialized=false;
      this.target=this.currentTarget=null;
    }
    get srcElement(){return this.target;}
    get returnValue(){return !this.defaultPrevented;}
    set returnValue(value){if(!value)this.preventDefault();}
    composedPath(){return [];}
    preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
    stopPropagation() { this.cancelBubble = true; }
    stopImmediatePropagation() { this.stopPropagation(); this._stop = true; }
  }
  class CustomEvent extends Event {
    constructor(type, opts) { super(type, opts); this.detail = opts?.detail ?? null; }
    initCustomEvent(type,bubbles=false,cancelable=false,detail=null) {
      if(this.eventPhase)return;
      this.initEvent(type,bubbles,cancelable);
      this.detail=detail;
    }
  }
  for(const [name,n] of Object.entries({NONE:0,CAPTURING_PHASE:1,AT_TARGET:2,BUBBLING_PHASE:3})) {
    Object.defineProperty(Event,name,{value:n,enumerable:true});
    Object.defineProperty(Event.prototype,name,{value:n,enumerable:true});
  }
  function invoke(fn, owner, args) {
    try {
      if (typeof fn === "function") return fn.apply(owner, args);
      else if (fn && typeof fn.handleEvent === "function") fn.handleEvent(args[0]);
    } catch (e) {
      // One failed listener must not prevent the remaining load events.
      win.__lastError = String(e).slice(0, 240);
      win.console?.error(win.__lastError);
    }
  }
  class EventTarget {
    addEventListener(type, listener, options) {
      if (!listener || subscriptions >= 2048 || options?.signal?.aborted) return;
      const handlers = (this._events ||= new Map());
      const key = (options===true || options?.capture ? "+" : "-")+type;
      if (!handlers.has(key)) handlers.set(key,new Map());
      if (handlers.get(key).has(listener)) return;
      subscriptions++;
      handlers.get(key).set(listener, !!options?.once);
      if(options?.signal) {
        const capture=!!options.capture;
        options.signal.addEventListener("abort",()=>this.removeEventListener(type,listener,capture),{once:true});
      }
    }
    removeEventListener(type, listener, options) {
      const key = (options===true || options?.capture ? "+" : "-")+type;
      if (this._events?.get(key)?.delete(listener)) subscriptions--;
    }
    dispatchEvent(e) {
      if(e._uninitialized || e.eventPhase)
        throw definitionError("InvalidStateError","Event must be initialized and idle");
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
          if (!fn && inline && win.__interactive && inlineHandlers) {
            try { fn=Function("event", inline); } catch (_) { return; }
          }
          if(target===win && e.type==="error" && typeof e.message==="string"){
            if(invoke(fn,target,[e.message,e.filename,e.lineno,e.colno,e.error])===true)e.preventDefault();
          }else if (invoke(fn,target,[e])===false) e.preventDefault();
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
      e.cancelBubble=e._stop=false;
      delete e.composedPath;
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
      if (pseudo === "enabled" && (n.disabled || !["input","textarea","button","select","option"].includes(n.localName))) return false;
      s = s.slice(token[0].length);
    }
    return true;
  }

  // Only observers with live targets take part in notification. Deliver a
  // microtask batch after script execution, never inside the mutating method.
  const observers=new Set();
  let notification=false;
  class MutationObserver {
    constructor(callback){
      if(typeof callback!=="function")throw new TypeError("Expected a callback");
      this._callback=callback;
      this._targets=new Map();
      this._records=[];
    }
    observe(target,options={}){
      if(!(target instanceof Node))throw new TypeError("Expected a node");
      if(observers.size>=64 && !observers.has(this))limit();
      if(this._targets.size>=64 && !this._targets.has(target))limit();
      const config={...options};
      if(config.attributeFilter)config.attributeFilter=Array.from(config.attributeFilter,String);
      config.attributes??=!!(config.attributeFilter || config.attributeOldValue);
      config.characterData??=!!config.characterDataOldValue;
      if(!(config.childList || config.attributes || config.characterData) ||
        (!config.attributes && (config.attributeOldValue || config.attributeFilter)) ||
        (!config.characterData && config.characterDataOldValue))
        throw new TypeError("Invalid observation options");
      this._targets.set(target,config);
      observers.add(this);
    }
    takeRecords(){return this._records.splice(0);}
    disconnect(){this._targets.clear();this._records.length=0;observers.delete(this);}
  }
  function publish(target,type,detail) {
    for(const observer of observers){
      if(observer._records.length>=256)continue;
      let matched=false,old=false;
      for(const [node,options] of observer._targets){
        if(!options[type] || (target!==node && (!options.subtree || !node.contains(target))))continue;
        if(type==="attributes" && options.attributeFilter &&
          !options.attributeFilter.includes(detail.attributeName))continue;
        matched=true;
        old ||= type==="attributes"?options.attributeOldValue:options.characterDataOldValue;
      }
      if(!matched)continue;
      observer._records.push({
        type,target,attributeName:null,attributeNamespace:null,previousSibling:null,nextSibling:null,
        ...detail,addedNodes:list(detail.addedNodes||[]),removedNodes:list(detail.removedNodes||[]),
        oldValue:old?detail.oldValue??null:null
      });
      if(!notification){
        notification=true;
        Promise.resolve().then(()=>{
          notification=false;
          for(const observer of [...observers]){
            const records=observer.takeRecords();
            if(records.length)invoke(observer._callback,observer,[records,observer]);
          }
        });
      }
    }
  }

  // A detached HTML document has no browsing context. Transfer ownership
  // recursively only when the root actually crosses a document boundary.
  const owners=new WeakMap();
  function own(node, owner) {
    if (owners.get(node)===owner) return node;
    const stack=[node];
    for(let i=0;i<stack.length;i++){
      if(i>=3500)limit();
      const current=stack[i];
      owners.set(current,owner);
      if(current instanceof HTMLTemplateElement)stack.push(current.content);
      for(const child of current.childNodes)stack.push(child);
    }
    return node;
  }
  class Node extends EventTarget {
    constructor(type, name) {
      super();
      if (++created > 3500) limit();
      this.nodeType = type;
      this.nodeName = name;
      owners.set(this,type===9 ? null : doc || null);
      this.parentNode = null;
      this.childNodes = [];
    }
    get ownerDocument() { return owners.get(this); }
    get baseURI() { return (this.ownerDocument || this).URL || href; }
    isSameNode(other){return this===other;}
    get parentElement() { return this.parentNode?.nodeType === 1 ? this.parentNode : null; }
    get isConnected() { return this.getRootNode()?.nodeType===9; }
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
    normalize() {
      // Merge maximal runs in one data mutation. Comments break a run.
      const parents=[this];
      for (let at=0; at<parents.length; at++) {
        if (at>=3500) limit();
        const parent=parents[at], children=parent.childNodes.slice();
        for (let i=0; i<children.length; i++) {
          const node=children[i];
          if (node.nodeType!==3) {
            if (node.childNodes.length) parents.push(node);
            continue;
          }
          if (!node.length) { node.remove(); continue; }
          const start=i+1;
          let extra="";
          while(children[i+1]?.nodeType===3) extra=text(extra+children[++i].data);
          if (extra) node.appendData(extra);
          for(let j=start; j<=i; j++) children[j].remove();
        }
      }
    }
    insertBefore(n, before) {
      if (this instanceof CharacterData)
        throw definitionError("HierarchyRequestError","Character data has no children");
      if (!(n instanceof Node) || n.contains(this) || (before != null && before.parentNode !== this))
        throw new TypeError("Invalid insertion");
      if (n.nodeType===9 || (n.nodeType===10 && this.nodeType!==9))
        throw definitionError("HierarchyRequestError","Invalid document child");
      if (n === before) return n;
      if (n.nodeType === 11) {
        for (const child of n.childNodes.slice()) this.insertBefore(child, before);
        return n;
      }
      n.remove();
      own(n,this.ownerDocument || this);
      if (before == null) this.childNodes.push(n);
      else this.childNodes.splice(this.childNodes.indexOf(before), 0, n);
      n.parentNode = this;
      changed(this);
      if(observers.size)publish(this,"childList",{addedNodes:[n],
        previousSibling:n.previousSibling,nextSibling:n.nextSibling});
      if(definitions.size && n.nodeType===1 && doc.contains(n))react(n,"attach");
      if (loadScript && n.nodeType===1) {
        if (n.localName==="script") connectedScript(n);
        else if (n.childNodes.length && n.isConnected) visit(n,connectedScript);
      }
      return n;
    }
    appendChild(n) { return this.insertBefore(n, null); }
    removeChild(n) {
      const i = this.childNodes.indexOf(n);
      if (i < 0) throw new TypeError("Not a child");
      this.childNodes.splice(i, 1);
      n.parentNode = null;
      changed(this);
      if(observers.size)publish(this,"childList",{removedNodes:[n],
        previousSibling:this.childNodes[i-1]||null,nextSibling:this.childNodes[i]||null});
      if(definitions.size && n.nodeType===1)react(n,"detach");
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
      const removed=definitions.size?this.childNodes.slice():null;
      for (const child of this.childNodes) child.parentNode = null;
      if (this.childNodes.length) {
        changed(this);
        if(observers.size)publish(this,"childList",{removedNodes:this.childNodes.slice()});
      }
      this.childNodes.length = 0;
      if(removed)for(const child of removed)react(child,"detach");
      this.append(...values);
    }
    cloneNode(deep) { return this._copy(this.ownerDocument || doc,deep); }
    _copy(owner,deep) {
      const n = this.nodeType === 1 ? owner.createElementNS(this.namespaceURI,this.localName) :
        this.nodeType === 11 ? owner.createDocumentFragment() :
        this.nodeType === 3 ? owner.createTextNode(this.data) :
        this.nodeType === 4 ? own(new CDATASection(xmlFactory,this.data),owner) :
        this.nodeType === 7 ? owner.createProcessingInstruction(this.target,this.data) :
        this.nodeType === 8 ? owner.createComment(this.data) :
        this.nodeType === 10 ? owner.implementation.createDocumentType(this.name,this.publicId,this.systemId) :
        new Node(this.nodeType,this.nodeName);
      if (this._attrs) n._attrs = Object.assign(Object.create(null),this._attrs);
      if(startedScripts.has(this))startedScripts.add(n);
      if(deep && this instanceof HTMLTemplateElement){
        for(const child of this.content.childNodes)n.content.appendChild(child._copy(owner,true));
      }
      if (deep) for (const c of this.childNodes) n.appendChild(c._copy(owner,true));
      return n;
    }
    get textContent() {
      let out = "";
      visit(this, n => { if (n instanceof Text) out = text(out + n.nodeValue); });
      return out;
    }
    set textContent(s) {
      if(this.localName==="script")s=check("TrustedScript",s??"","HTMLScriptElement textContent");
      if (s == null || s === "") this.replaceChildren(); else this.replaceChildren(text(s));
    }
    get innerText() { return this.textContent; }
    set innerText(s) { this.textContent = s; }
    get innerHTML() { return serialize(this, false); }
    set innerHTML(s) { this.replaceChildren(parse(text(check("TrustedHTML",s??"","Element innerHTML")),false,this.ownerDocument||this)); }
    get outerHTML() { return serialize(this, true); }
    set outerHTML(s) { this.replaceWith(parse(text(check("TrustedHTML",s??"","Element outerHTML")),false,this.ownerDocument||this)); }
    querySelector(s) { return visit(this, n => matches(n,String(s))); }
    querySelectorAll(s) {
      const out = [];
      visit(this, n => { if (matches(n,String(s))) out.push(n); });
      return list(out);
    }
    getElementsByTagName(name) { return this.querySelectorAll(String(name)); }
    getElementsByClassName(name) { return this.querySelectorAll("." + String(name).trim().split(/\s+/).join(".")); }
  }
  Object.assign(Node, {ELEMENT_NODE:1,TEXT_NODE:3,CDATA_SECTION_NODE:4,PROCESSING_INSTRUCTION_NODE:7,
    COMMENT_NODE:8,DOCUMENT_NODE:9,DOCUMENT_TYPE_NODE:10,DOCUMENT_FRAGMENT_NODE:11});
  const asNode = v => v instanceof Node ? v : doc.createTextNode(v);
  function offsetIn(node, value) {
    const offset=value>>>0;
    if(offset>node.length)throw definitionError("IndexSizeError","Offset exceeds the data length");
    return offset;
  }
  class CharacterData extends Node {
    constructor(type, s) {
      if(new.target===CharacterData)throw new TypeError("Illegal constructor");
      super(type, type === 3 ? "#text" : "#comment");
      this._value = text(s);
    }
    get data() { return this._value; }
    set data(s) {
      const next = text(s);
      if (this._value !== next) {
        const oldValue=this._value;
        this._value=next;changed(this);
        if(observers.size)publish(this,"characterData",{oldValue});
      }
    }
    get textContent() { return this.data; }
    set textContent(s) { this.data = s ?? ""; }
    get nodeValue() { return this.data; }
    set nodeValue(s) { this.data = s ?? ""; }
    get length() { return this.data.length; }
    substringData(offset,count) {
      const start=offsetIn(this,offset);
      return this.data.slice(start,start+(count>>>0));
    }
    replaceData(offset,count,value) {
      const start=offsetIn(this,offset);
      this.data=this.data.slice(0,start)+text(value)+this.data.slice(start+(count>>>0));
    }
    appendData(value) { this.replaceData(this.length,0,value); }
    insertData(offset,value) { this.replaceData(offset,0,value); }
    deleteData(offset,count) { this.replaceData(offset,count,""); }
  }
  class Comment extends CharacterData { constructor(s="") { super(8,s); } }
  class Text extends CharacterData {
    constructor(s="") { super(3,s); }
    splitText(offset) {
      const start=offsetIn(this,offset), tail=this.ownerDocument.createTextNode(this.data.slice(start));
      this.parentNode?.insertBefore(tail,this.nextSibling);
      this.deleteData(start,this.length-start);
      return tail;
    }
    get wholeText() {
      let first=this;
      while(first.previousSibling instanceof Text) first=first.previousSibling;
      let out="";
      for(let node=first;node instanceof Text;node=node.nextSibling) out=text(out+node.data);
      return out;
    }
  }
  const xmlFactory=Symbol();
  class CDATASection extends Text {
    constructor(key,value) {
      if(key!==xmlFactory)throw new TypeError("Illegal constructor");
      super(value);
      this.nodeType=4;
      this.nodeName="#cdata-section";
    }
  }
  class ProcessingInstruction extends CharacterData {
    constructor(key,target,value) {
      if(key!==xmlFactory)throw new TypeError("Illegal constructor");
      super(7,value);
      this.target=this.nodeName=target;
    }
  }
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
      const v = text(check(attributeType(this.localName,k),s,"Element setAttribute "+k));
      if (attrs[k] !== v) {
        const oldValue=attrs[k];
        attrs[k]=v;changed(this);
        if(observers.size)publish(this,"attributes",{attributeName:k,oldValue});
        if (k==="src") connectedScript(this);
        if(k==="src" && this instanceof HTMLImageElement)refreshImage(this);
        if(definitions.size)customAttribute(this,k,oldValue,v);
      }
    }
    hasAttribute(name) { return this.getAttribute(name) !== null; }
    removeAttribute(name) {
      if(this.hasAttribute(name)){
        const key=String(name).toLowerCase();
        const oldValue=this._attrs[key];
        delete this._attrs[key];changed(this);
        if(key==="src" && this instanceof HTMLImageElement)refreshImage(this);
        if(observers.size)publish(this,"attributes",{attributeName:key,oldValue});
        if(definitions.size)customAttribute(this,key,oldValue,null);
      }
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
      this._adjacent(where,parse(text(check("TrustedHTML",html,"Element insertAdjacentHTML")),false,this.ownerDocument));
    }
    insertAdjacentText(where, value) { this._adjacent(where,doc.createTextNode(value)); }
    insertAdjacentElement(where, node) {
      if(!(node instanceof Element))throw new TypeError("Expected an element");
      return this._adjacent(where,node);
    }
    _adjacent(where,n) {
      where=String(where).toLowerCase();
      if(!this.parentNode && (where==="beforebegin" || where==="afterend"))return null;
      if (where==="beforeend") this.append(n);
      else if (where==="afterbegin") this.prepend(n);
      else if (where==="beforebegin") this.before(n);
      else if (where==="afterend") this.after(n);
      else throw definitionError("SyntaxError","Invalid insertion position");
      return n;
    }
    focus() {
      if(doc.activeElement===this || !doc.contains(this) || this.disabled)return;
      doc.activeElement?.blur();
      doc.activeElement=this;
      this.dispatchEvent(new Event("focus"));
      this.dispatchEvent(new Event("focusin",{bubbles:true}));
    }
    blur() {
      if(doc.activeElement!==this)return;
      doc.activeElement=doc.body;
      this.dispatchEvent(new Event("blur"));
      this.dispatchEvent(new Event("focusout",{bubbles:true}));
    }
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
  // Definitions belong to this document and die with its realm. A name
  // index keeps a long list of definitions from rescanning the whole DOM.
  const definitions=new Map(), byConstructor=new WeakMap(), waiting=new Map();
  const missing=new Map(), constructing=[], instances=new WeakMap();
  const forbiddenNames=new Set(["annotation-xml","color-profile","font-face",
    "font-face-src","font-face-uri","font-face-format","font-face-name","missing-glyph"]);
  function customName(name) {
    return /^[a-z][0-9a-z._-]*-[0-9a-z._-]*$/.test(name) && !forbiddenNames.has(name);
  }
  function definitionError(name,message) {
    if(win.DOMException)return new win.DOMException(message,name);
    const err=new Error(message);
    err.name=name;
    return err;
  }
  function customAttribute(node,key,oldValue,value) {
    const entry=instances.get(node);
    if(entry?.definition?.observed.has(key)) {
      invoke(entry.definition.attribute,node,[key,oldValue??null,value,null]);
    }
  }
  function connected(entry,node) {
    if(entry.connected || !doc.contains(node)) return;
    entry.connected=true;
    invoke(entry.definition.connect,node,[]);
  }
  function upgrade(node,definition) {
    if(instances.has(node))return;
    // Use the existing element, preserving identity, descendants and listeners.
    const frame={node,definition,adopted:false};
    const attrs=Object.entries(node._attrs||{});
    constructing.push(frame);
    instances.set(node,{});
    try {
      Object.setPrototypeOf(node,definition.ctor.prototype);
      const result=Reflect.construct(definition.ctor,[]);
      if(result!==node || !frame.adopted)throw new TypeError("Invalid custom element constructor");
    } catch(error) {
      win.__reportError?.(error);
      return;
    } finally {
      constructing.pop();
    }
    const entry={definition,connected:false};
    instances.set(node,entry);
    for(const [key,value] of attrs)customAttribute(node,key,null,value);
    connected(entry,node);
  }
  function react(root,action) {
    if(!definitions.size)return;
    const elements=[];
    function collect(node){
      if(node.nodeType===1 && node.namespaceURI===htmlNS && definitions.has(node.localName))
        elements.push(node);
    }
    collect(root);
    if(root.childNodes.length)visit(root,collect);
    for(const node of elements){
      const entry=instances.get(node);
      if(action==="detach"){
        if(entry?.connected && !node.isConnected){
          entry.connected=false;
          invoke(entry.definition.disconnect,node,[]);
        }
      }else if(!entry)upgrade(node,definitions.get(node.localName));
      else if(entry.definition && action==="attach")connected(entry,node);
    }
  }
  class HTMLElement extends Element {
    constructor(name){
      const definition=byConstructor.get(new.target);
      const frame=constructing.at(-1);
      if(definition && frame?.definition===definition && !frame.adopted) {
        frame.adopted=true;
        return frame.node;
      }
      super(definition?definition.name:name);
      if(definition)instances.set(this,{definition,connected:false});
    }
  }
  class CustomElementRegistry {
    define(name,ctor,options={}) {
      name=String(name);
      if(!customName(name))throw definitionError("SyntaxError","Invalid custom element name");
      if(typeof ctor!=="function" || !(ctor.prototype instanceof HTMLElement))
        throw new TypeError("Expected an HTMLElement constructor");
      if(definitions.has(name) || byConstructor.has(ctor) || options?.extends!=null)
        throw definitionError("NotSupportedError","Duplicate definition or unsupported customized builtin");
      if(definitions.size>=512)limit();
      const prototype=ctor.prototype;
      const attribute=prototype.attributeChangedCallback;
      const definition={name,ctor,attribute,connect:prototype.connectedCallback,disconnect:prototype.disconnectedCallback,
        observed:new Set(attribute?Array.from(ctor.observedAttributes||[],String):[])};
      definitions.set(name,definition);
      byConstructor.set(ctor,definition);
      const candidates=missing.get(name)||[];
      missing.delete(name);
      for(const node of candidates)if(doc.contains(node))upgrade(node,definition);
      const task=waiting.get(name);
      waiting.delete(name);
      task?.resolve(ctor);
    }
    get(name){return definitions.get(String(name))?.ctor;}
    getName(ctor){return byConstructor.get(ctor)?.name??null;}
    whenDefined(name) {
      name=String(name);
      if(!customName(name))return Promise.reject(definitionError("SyntaxError","Invalid custom element name"));
      if(definitions.has(name))return Promise.resolve(this.get(name));
      if(!waiting.has(name)){
        if(waiting.size>=512)limit();
        let resolve;
        const promise=new Promise(done=>{resolve=done;});
        waiting.set(name,{promise,resolve});
      }
      return waiting.get(name).promise;
    }
    upgrade(root){
      if(!(root instanceof Node))throw new TypeError("Expected a node");
      react(root,"upgrade");
    }
  }
  const registry=new CustomElementRegistry();
  Object.assign(win,{CustomElementRegistry,customElements:registry});
  class HTMLIFrameElement extends HTMLElement {}
  class HTMLScriptElement extends HTMLElement {
    get text(){return this.textContent;}
    set text(v){this.textContent=v;}
    static supports(kind){return kind==="classic" || kind==="module";}
  }
  for (const key of ["integrity","crossOrigin","referrerPolicy","nonce"]) {
    Object.defineProperty(HTMLScriptElement.prototype,key,{
      get(){return this.getAttribute(key)||"";},set(v){this.setAttribute(key,v);}
    });
  }
  for (const key of ["async","defer","noModule"]) {
    Object.defineProperty(HTMLScriptElement.prototype,key,{
      get(){return this.hasAttribute(key);},set(v){this.toggleAttribute(key,!!v);}
    });
  }
  win.HTMLScriptElement=HTMLScriptElement;
  // The edited value is not an HTML attribute. Scripts can read or update
  // defaultValue independently, even after the user has changed the field.
  const areaValues = new WeakMap();
  class HTMLTextAreaElement extends HTMLElement {
    get type(){return "textarea";}
    get value(){return areaValues.get(this) ?? this.defaultValue;}
    set value(v){
      areaValues.set(this,text(v ?? "").replace(/\r\n?/g,"\n"));
      changed(this);
    }
    get defaultValue(){return this.textContent;}
    set defaultValue(v){this.textContent=text(v);}
    get textLength(){return this.value.length;}
  }
  win.HTMLTextAreaElement=HTMLTextAreaElement;
  class HTMLTemplateElement extends HTMLElement {
    constructor(name) {
      super(name);
      Object.defineProperty(this,"content",{value:new DocumentFragment()});
    }
    get innerHTML(){return serialize(this.content,false);}
    set innerHTML(html){
      const value=check("TrustedHTML",html??"","HTMLTemplateElement innerHTML");
      this.content.replaceChildren(parse(text(value),false,this.ownerDocument));
    }
  }
  win.HTMLTemplateElement=HTMLTemplateElement;
  const decodedImages=new WeakMap();
  let scheduleImage;
  win.__installImageLoader=fn=>{scheduleImage=fn;};
  function imageError(){
    return definitionError("EncodingError","Image unavailable or unsupported");
  }
  function refreshImage(node){
    if(node.ownerDocument!==doc)return;
    const previous=decodedImages.get(node);
    if(previous)for(const waiter of previous.waiters)waiter.reject(imageError());
    const state={width:0,height:0,complete:!node.getAttribute("src"),waiters:[]};
    decodedImages.set(node,state);
    if(state.complete || !scheduleImage)return;
    scheduleImage(node,(width,height)=>{
      if(decodedImages.get(node)!==state)return;
      state.width=width;
      state.height=height;
      state.complete=true;
      for(const waiter of state.waiters.splice(0)){
        if(width)waiter.resolve();else waiter.reject(imageError());
      }
      node.dispatchEvent(new Event(width?"load":"error"));
    });
  }
  class HTMLImageElement extends HTMLElement{
    get naturalWidth(){return decodedImages.get(this)?.width||0;}
    get naturalHeight(){return decodedImages.get(this)?.height||0;}
    get width(){return Number(this.getAttribute("width")??this.naturalWidth)||0;}
    get height(){return Number(this.getAttribute("height")??this.naturalHeight)||0;}
    set width(value){this.setAttribute("width",Number(value)>>>0);}
    set height(value){this.setAttribute("height",Number(value)>>>0);}
    get complete(){return decodedImages.get(this)?.complete??!this.getAttribute("src");}
    get currentSrc(){return this.src||"";}
    get alt(){return this.getAttribute("alt")||"";}
    set alt(value){this.setAttribute("alt",value);}
    decode(){
      if(!decodedImages.has(this))refreshImage(this);
      const state=decodedImages.get(this);
      if(state.complete || state.waiters.length>=64)
        return state.width?Promise.resolve():Promise.reject(imageError());
      return new Promise((resolve,reject)=>state.waiters.push({resolve,reject}));
    }
  }
  function Image(width,height){
    if(!new.target)throw new TypeError("Use new Image()");
    const node=doc.createElement("img");
    if(width!==undefined)node.width=width;
    if(height!==undefined)node.height=height;
    return node;
  }
  Image.prototype=HTMLImageElement.prototype;
  Object.assign(win,{Image,HTMLImageElement});
  const canvas=win.__installCanvas?.(HTMLElement,changed,definitionError,entityParser);
  delete win.__installCanvas;
  class SVGElement extends Element {}
  class DocumentType extends Node {
    constructor(name,publicId,systemId) {
      super(10,name);
      this.name=name;this.publicId=publicId;this.systemId=systemId;
    }
  }
  class DOMImplementation {
    constructor(owner) { this._document=owner; }
    createDocument(namespace,name="",doctype=null) {
      const owner=new XMLDocument(), ns=namespace==null ? null : text(namespace) || null;
      owner.contentType=ns===htmlNS ? "application/xhtml+xml" :
          ns==="http://www.w3.org/2000/svg" ? "image/svg+xml" : "application/xml";
      if(doctype!==null && !(doctype instanceof DocumentType))
        throw new TypeError("Expected a DocumentType");
      const root=name ? owner.createElementNS(ns,text(name)) : null;
      if(doctype)owner.appendChild(doctype);
      if(root)owner.documentElement=owner.appendChild(root);
      return owner;
    }
    createDocumentType(name,publicId="",systemId="") {
      name=text(name);
      if (!name || !validName(name)) throw definitionError("InvalidCharacterError","Invalid document type");
      return own(new DocumentType(name,text(publicId),text(systemId)),this._document);
    }
    createHTMLDocument(title) {
      const owner=new Document();
      owner.appendChild(owner.implementation.createDocumentType("html"));
      owner.documentElement=owner.appendChild(owner.createElement("html"));
      owner.head=owner.documentElement.appendChild(owner.createElement("head"));
      if(title!==undefined)owner.title=String(title);
      owner.body=owner.documentElement.appendChild(owner.createElement("body"));
      return owner;
    }
  }
  class Document extends Node {
    constructor() {
      super(9,"#document");
      this.implementation=new DOMImplementation(this);
      this.readyState=doc?"complete":"loading";
      this.defaultView=doc?null:win;
      this.URL=doc?"about:blank":href;
      this.contentType="text/html";
      this.location=null;
      this.currentScript=null;
      this.documentElement=this.head=this.body=null;
      if(doc)this.charset=this.characterSet=this.inputEncoding="UTF-8";
    }
    get doctype() { return this.childNodes.find(node=>node.nodeType===10) || null; }
    get documentURI() { return this.URL; }
    createCDATASection(value) {
      if(!(this instanceof XMLDocument))
        throw definitionError("NotSupportedError","CDATA requires an XML document");
      value=text(value);
      if(value.includes("]]>"))throw definitionError("InvalidCharacterError","Invalid CDATA");
      return own(new CDATASection(xmlFactory,value),this);
    }
    createProcessingInstruction(target,data) {
      target=text(target); data=text(data);
      if(!/^[A-Za-z_:][\w:.-]*$/.test(target) || data.includes("?>"))
        throw definitionError("InvalidCharacterError","Invalid processing instruction");
      return own(new ProcessingInstruction(xmlFactory,target,data),this);
    }
    createTextNode(s) { return own(new Text(s),this); }
    createComment(s) { return own(new Comment(s),this); }
    createElement(name) {
      name=String(name).toLowerCase();
      if (name==="textarea") return own(new HTMLTextAreaElement(name),this);
      if (name==="template") return own(new HTMLTemplateElement(name),this);
      if (name==="img") return own(new HTMLImageElement(name),this);
      if (name==="canvas" && canvas) return own(canvas.create(),this);
      if (name==="script") return own(new HTMLScriptElement(name),this);
      const node=own(name==="iframe" ? new HTMLIFrameElement(name) : new HTMLElement(name),this);
      if(this===doc && name.includes("-") && customName(name)){
        const definition=definitions.get(name);
        if(definition)upgrade(node,definition);
        else{
          if(!missing.has(name))missing.set(name,[]);
          missing.get(name).push(node);
        }
      }
      return node;
    }
    createElementNS(ns,name) { return ns===htmlNS ? this.createElement(name) : own(new SVGElement(name,ns),this); }
    createDocumentFragment() { return own(new DocumentFragment(),this); }
    adoptNode(node) {
      if(!(node instanceof Node))throw new TypeError("Expected a node");
      if(node.nodeType===9)throw definitionError("NotSupportedError","Cannot adopt a document");
      node.remove();
      return own(node,this);
    }
    importNode(node,deep=false) {
      if(!(node instanceof Node))throw new TypeError("Expected a node");
      if(node.nodeType===9)throw definitionError("NotSupportedError","Cannot import a document");
      return node._copy(this,!!deep);
    }
    getElementById(id) { return visit(this,n=>n.nodeType===1 && n.getAttribute("id")===String(id)); }
    get scripts() { return this.getElementsByTagName("script"); }
    get links() { return this.querySelectorAll("a[href]"); }
    get title() { return this.head?.querySelector("title")?.textContent||""; }
    set title(v) {
      if(!this.head)return;
      let title=this.head.querySelector("title");
      if (!title) this.head.appendChild(title=this.createElement("title"));
      title.textContent=v;
    }
    write(...parts) {
      const fragment=parse(text(parts.map(v=>check("TrustedHTML",v,"Document write")).join("")),false,this);
      if (this.currentScript?.parentNode) this.currentScript.after(fragment);
      else this.body.appendChild(fragment);
    }
    writeln(...parts) { this.write(...parts); this.body.append("\n"); }
  }

  class XMLDocument extends Document {
    constructor() {super(); this.contentType="application/xml";}
    createElement(name) {return this.createElementNS(null,name);}
    createElementNS(namespace,name) {
      const ns=namespace==null ? null : text(namespace) || null;
      name=text(name);
      if(!/^[A-Za-z_][\w.-]*(?::[A-Za-z_][\w.-]*)?$/.test(name))
        throw definitionError("InvalidCharacterError","Invalid qualified name");
      if(!ns && name.includes(":"))throw definitionError("NamespaceError","Prefix without namespace");
      const node=ns==="http://www.w3.org/2000/svg" ? new SVGElement(name,ns) : new Element(name,ns);
      return own(node,this);
    }
  }

  const parsedScripts=[];
  function parse(input,initial=false,owner=doc) {
    const root = owner.createDocumentFragment();
    const stack = [root];
    let at = 0;
    const tags = /<(\/?)([a-zA-Z][\w:.-]*)\b/y;
    const attr = /([^\s"'<>/=]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;
    while (at < input.length) {
      const top=stack.at(-1);
      const parent=top instanceof HTMLTemplateElement ? top.content : top;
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
        parent.appendChild(owner.createComment(input.slice(at+4,close)));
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
      const node=owner.createElement(name);
      // Initial sources were handled by the parser. A script parsed inside
      // innerHTML must remain inert if its container is connected later.
      if (name==="script") {
        startedScripts.add(node);
        if(initial)parsedScripts.push(node);
      }
      const attrs=input.slice(tags.lastIndex,end);
      attr.lastIndex=0;
      let a, count=0;
      while ((a=attr.exec(attrs)) && count++<64) {
        if (validName(a[1]) && !node.hasAttribute(a[1])) {
          // Attributes of already parsed HTML belong to the parser. DOM
          // setters above validate user-provided values before invoking it.
          const values=node._attrs ||= Object.create(null);
          const key=a[1].toLowerCase();
          values[key]=text(decode(a[2]??a[3]??a[4]??""));
          if(definitions.size)customAttribute(node,key,null,values[key]);
        }
      }
      parent.appendChild(node);
      if (raw.has(name)) {
        const close=new RegExp("</"+name+"\\s*>","ig");
        close.lastIndex=at;
        const endTag=close.exec(input);
        const content=input.slice(at,endTag ? endTag.index : input.length);
        node.append(rawText.has(name) ? content :
          decode(name==="textarea" ? content.replace(/^\r?\n/,"") : content));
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
        add(rawText.has(n.parentNode?.localName) ? n.data : escape(n.data));
      } else if (n.nodeType===4) {
        add(snapshot ? escape(n.data) : "<![CDATA["+n.data+"]]>");
      } else if (n.nodeType===7) {
        if(!snapshot)add("<?"+n.target+(n.data ? " "+n.data : "")+"?>");
      } else if (n.nodeType===8) {
        if (!snapshot) add("<!--"+n.data+"-->");
      } else if (n.nodeType===1) {
        const name=n.localName;
        // The reader resolves inline and embedded CSS together, after mutations.
        if (snapshot && (name==="script" || name==="noscript" || name==="template" || n.hidden)) return;
        // The live DOM and outerHTML keep the real canvas and fallback
        // children. Only the reader snapshot carries an embedded bitmap.
        const raster=snapshot && name==="canvas" && canvas?.encode(n);
        add(raster ? '<img src="'+raster+'"' : "<"+name);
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
          if (raster && (key==="src" || key==="srcset" || key==="integrity")) continue;
          add(" "+key+'="'+escape(n.getAttribute(key)).replace(/"/g,"&quot;")+'"');
        }
        add(">");
        if (!raster && !empty.has(name)) {
          if (snapshot && name==="textarea") add(escape(n.value));
          else for (const c of (n instanceof HTMLTemplateElement?n.content:n).childNodes) write(c,depth+1);
          add("</"+name+">");
        }
      }
    }
    if (outer) write(root,0); else for(const n of root.childNodes) write(n,0);
    return parts.join("");
  }

  doc=new Document();
  if(/^\s*<!doctype\s+html[\s>]/i.test(source))doc.appendChild(doc.implementation.createDocumentType("html"));
  const parsed=parse(source,true);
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
  Object.defineProperty(win,"__scriptAt",{value:index=>{
    doc.currentScript=parsedScripts[index] || null;
  }});
  dirty=false;

  // A browser turn advances by elapsed monotonic time. Standalone DOM
  // snapshots may still request a bounded virtual second without waiting.
  const liveClock=win.__liveClock===true;
  // Navigation timings are measured by the HTTP client. All getters retain
  // the original document time origin, including on later browser turns.
  const [requestStart,responseStart,responseEnd,decodedBodySize]=win.__timing||[0,0,0,source.length];
  delete win.__timing;
  const timeOrigin=Date.now()-responseEnd;
  let latest=responseEnd;
  function stamp(){
    latest=Math.max(latest,now,Date.now()-timeOrigin);
    return latest;
  }
  const phases={domInteractive:0,domContentLoadedEventStart:0,domContentLoadedEventEnd:0,
    domComplete:0,loadEventStart:0,loadEventEnd:0};
  const navigation={entryType:"navigation",name:href,type:"navigate",startTime:0,
    fetchStart:0,requestStart,responseStart,responseEnd,decodedBodySize,
    get duration(){return phases.loadEventEnd;}};
  const timing={navigationStart:timeOrigin,fetchStart:timeOrigin,requestStart:timeOrigin+requestStart,
    responseStart:timeOrigin+responseStart,responseEnd:timeOrigin+responseEnd};
  for(const key of Object.keys(phases)){
    Object.defineProperty(navigation,key,{enumerable:true,get(){return phases[key];}});
    Object.defineProperty(timing,key,{enumerable:true,get(){return phases[key]?timeOrigin+phases[key]:0;}});
  }
  Object.freeze(navigation);
  const observations=[];
  const addEntry=entry=>{
    if(observations.length>=256) observations.shift();
    observations.push(Object.freeze(entry));
    return entry;
  };
  const markTime=key=>{
    if(typeof key==="number"){
      if(!Number.isFinite(key) || key<0)throw new TypeError("Invalid start time");
      return key;
    }
    for(let i=observations.length-1;i>=0;--i){
      const entry=observations[i];
      if(entry.entryType==="mark" && entry.name===String(key))return entry.startTime;
    }
    if(Object.hasOwn(timing,key) && timing[key])return timing[key]-timeOrigin;
    throw definitionError("SyntaxError","Unknown performance mark");
  };
  function clearEntries(type,name){
    for(let i=observations.length-1;i>=0;--i){
      const entry=observations[i];
      if(entry.entryType===type && (name===undefined || entry.name===String(name)))observations.splice(i,1);
    }
  }
  const entries=()=>[navigation,...observations].sort((a,b)=>a.startTime-b.startTime);
  const performance={
    now:stamp,timeOrigin,timing:Object.freeze(timing),
    getEntries:entries,
    getEntriesByType:type=>entries().filter(e=>e.entryType===String(type)),
    getEntriesByName:(name,type)=>entries().filter(e=>e.name===String(name) &&
      (type===undefined || e.entryType===String(type))),
    mark(name,options={}){
      const startTime=options.startTime===undefined?stamp():markTime(Number(options.startTime));
      return addEntry({name:String(name),entryType:"mark",startTime,duration:0,detail:options.detail??null});
    },
    measure(name,start,end){
      const options=start && typeof start==="object"?start:{start,end};
      if(options.start!==undefined && options.end!==undefined && options.duration!==undefined)
        throw new TypeError("Overdetermined measure");
      const duration=options.duration===undefined?undefined:markTime(Number(options.duration));
      let from=options.start===undefined?0:markTime(options.start);
      let to=options.end===undefined?stamp():markTime(options.end);
      if(duration!==undefined){
        if(options.end!==undefined)from=to-duration;
        else if(options.start!==undefined)to=from+duration;
        else throw new TypeError("Measure requires start or end");
      }
      return addEntry({name:String(name),entryType:"measure",startTime:from,duration:to-from,detail:options.detail??null});
    },
    clearMarks:name=>clearEntries("mark",name),
    clearMeasures:name=>clearEntries("measure",name),
  };
  let now=responseEnd, id=0, remaining=96, phase=0;
  const timers=new Map(), deferred=[];
  // Use the engine's Promise job queue so a microtask never jumps ahead
  // of an already queued reaction. Carry excess work to the next turn.
  const enqueue=Promise.prototype.then.bind(Promise.resolve());
  function queueMicrotask(fn) {
    if(typeof fn!=="function") throw new TypeError("A callback is required");
    if(remaining>0) {
      remaining--;
      enqueue(()=>invoke(fn,undefined,[]));
    } else if(deferred.length<128) deferred.push(fn);
  }
  function timer(fn,delay,args,repeat) {
    if (typeof fn!=="function" || timers.size>=128) return 0;
    const ms=Math.min(2147483647,Math.max(0,Number(delay)||0));
    timers.set(++id,{fn,args,at:now+ms,repeat:repeat?Math.max(ms,1):0,ticks:0});
    return id;
  }
  const cancel = token => {timers.delete(token);};
  const match=href.match(/^([a-z]+:)\/\/([^/?#]+)([^?#]*)(\?[^#]*)?(#.*)?$/i);
  const location=Object.freeze({href,protocol:match?.[1]||"about:",host:match?.[2]||"",
    hostname:match?.[2].replace(/:\d+$/,"")||"",origin:match?match[1]+"//"+match[2]:"null",
    pathname:match?.[3]||"/",search:match?.[4]||"",hash:match?.[5]||"",toString(){return href;}});
  doc.location=location;
  const [clientAgent,clientLanguage,clientFallback]=win.__client||["OrbitaBrowser/1.0","ru","en"];
  delete win.__client;
  const charset=String(win.__charset||"UTF-8");
  delete win.__charset;
  for(const key of ["characterSet","charset","inputEncoding"])
    Object.defineProperty(doc,key,{value:charset,enumerable:true});
  class Window extends EventTarget {
    constructor(){throw new TypeError("Illegal constructor");}
    get [Symbol.toStringTag](){return "Window";}
  }
  Object.setPrototypeOf(win,Window.prototype);
  // Some JS hosts put an own "global" tag on the global object.
  if(Object.getOwnPropertyDescriptor(win, Symbol.toStringTag)?.configurable)
    delete win[Symbol.toStringTag];
  Object.assign(win,{
    window:win, self:win, top:win, parent:win, document:doc, location,
    Window,Node,Element,HTMLElement,SVGElement,HTMLIFrameElement,Document,HTMLDocument:Document,
    DocumentType,DOMImplementation,XMLDocument,DocumentFragment,CharacterData,Text,Comment,
    CDATASection,ProcessingInstruction,
    Event,CustomEvent,EventTarget,MutationObserver,
    navigator:{userAgent:clientAgent,language:clientLanguage,
      languages:Object.freeze([clientLanguage,clientFallback])},
    performance,
    addEventListener:EventTarget.prototype.addEventListener.bind(win),
    removeEventListener:EventTarget.prototype.removeEventListener.bind(win),
    dispatchEvent:EventTarget.prototype.dispatchEvent.bind(win),
    queueMicrotask,
    setTimeout:(fn,ms,...args)=>timer(fn,ms,args,false),
    setInterval:(fn,ms,...args)=>timer(fn,ms,args,true),
    requestAnimationFrame:fn=>timer(()=>fn(now),16,[],false),
    clearTimeout:cancel,clearInterval:cancel,cancelAnimationFrame:cancel,
    getComputedStyle:node=>node.style,
  });
  const records=[], counts=new Map(), starts=new Map();
  function describe(value) {
    if (value instanceof Error) return String(value);
    if (value?.nodeType===1) return "<"+value.localName+(value.id?"#"+value.id:"")+">";
    if (value && typeof value==="object") {
      try {return JSON.stringify(value).slice(0,300);} catch (_) {}
    }
    try {return String(value).slice(0,300);} catch (_) {return "[object]";}
  }
  function record(level, values) {
    const text = values.slice(0,12).map(describe).join(" ").slice(0,420).replace(/[\x00-\x1f]/g," ");
    if(records.length>=96) records.shift();
    records.push(level+"  "+text);
  }
  if (liveClock || !win.console) win.console={
    log(...args){record("log",args);},debug(...args){record("debug",args);},
    info(...args){record("info",args);},warn(...args){record("warn",args);},
    error(...args){record("error",args);},trace(...args){record("trace",args);},
    table(data){record("table",[data]);},dir(value){record("dir",[value]);},
    assert(test,...args){if(!test)record("error",["Assertion failed",...args]);},
    count(label="default"){if(counts.size<64 || counts.has(label)) counts.set(label,(counts.get(label)||0)+1);record("count",[label,counts.get(label)]);},
    countReset(label="default"){counts.delete(label);},
    time(label="default"){if(starts.size<64) starts.set(label,now);},
    timeEnd(label="default"){if(starts.has(label)) record("time",[label,now-starts.get(label),"ms"]);starts.delete(label);},
    clear(){records.length=0;},
  };
  class ErrorEvent extends Event {
    constructor(type,init={}) {
      super(type, init);
      this.message=String(init.message||"");this.filename=String(init.filename||"");
      this.error=init.error;this.lineno=Number(init.lineno)||0;this.colno=Number(init.colno)||0;
    }
  }
  win.ErrorEvent=ErrorEvent;
  win.__reportError=(error,filename="")=>{
    const message=describe(error);
    // Report coordinates, not arbitrary stack strings containing query data.
    let lineno=0,colno=0;
    try {
      if(typeof error?.stack==="string")for(const line of error.stack.slice(0,2048).split("\n",6)){
        const m=line.match(/:(\d{1,8})(?::(\d{1,8}))?\)?\s*$/);
        if(m){lineno=Number(m[1]);colno=Number(m[2]||0);break;}
      }
    }catch(_){}
    const event=new ErrorEvent("error",{message,error,filename,lineno,colno,cancelable:true});
    if(win.dispatchEvent(event)){
      const position=lineno?":"+lineno+(colno?":"+colno:""):"";
      record("error",[message,String(filename).split(/[?#]/)[0]+position]);
    }
  };
  win.__readConsole=()=>records.splice(0).join("\x1e");
  // A script can run without changing the DOM. Keep the original tokenizer
  // output when there are no event handlers that need a retained document.
  win.__listeners=()=>{
    const active=n=>["click","input","change","submit","keydown"].some(name=>
      n._events?.get("+"+name)?.size || n._events?.get("-"+name)?.size ||
      typeof n["on"+name]==="function" || n.hasAttribute?.("on"+name));
    return active(win) || active(doc) || !!visit(doc,n=>n.nodeType===1 && active(n));
  };
  let until=liveClock?now:now+1000;
  win.__advance=()=>{
    remaining=96;
    until=liveClock?now:now+1000;
    while(deferred.length && remaining>0) queueMicrotask(deferred.shift());
  };
  win.__setTime=elapsed=>{
    if(liveClock) now+=Math.max(0,Math.min(Number(elapsed)||0,3600000));
    win.__advance();
  };
  win.__nextDelay=()=>{
    if(deferred.length)return 1;
    let delay=Infinity;
    for(const t of timers.values()) delay=Math.min(delay,t.at-now);
    return Number.isFinite(delay)?Math.max(1,Math.ceil(delay)):0;
  };
  win.__dirty=()=>dirty;
  // The native driver drains Promise reactions after every individual
  // task. Return true when it should ask for another ready task.
  win.__runTask=()=>{
    if (phase===0) {
      phase=1;
      doc.currentScript=null;
      phases.domInteractive=stamp();
      doc.readyState="interactive";
      doc.dispatchEvent(new Event("readystatechange"));
      phases.domContentLoadedEventStart=stamp();
      doc.dispatchEvent(new Event("DOMContentLoaded",{bubbles:true}));
      phases.domContentLoadedEventEnd=stamp();
      return true;
    }
    if(phase===1) {
      phase=2;
      phases.domComplete=stamp();
      doc.readyState="complete";
      doc.dispatchEvent(new Event("readystatechange"));
      phases.loadEventStart=stamp();
      win.dispatchEvent(new Event("load"));
      phases.loadEventEnd=stamp();
      return true;
    }
    if(remaining>0 && timers.size) {
      let selected=null, key;
      for (const [k,t] of timers) if (!selected || t.at<selected.at) {key=k;selected=t;}
      if (selected.at>until) return false;
      remaining--;
      if (!liveClock) now=selected.at;
      if (selected.repeat && (liveClock || ++selected.ticks<4)) selected.at=now+selected.repeat;
      else timers.delete(key);
      invoke(selected.fn,win,selected.args);
      return true;
    }
    return false;
  };
  win.__render=(force=false)=>{
    if (!dirty && !force) return "";
    const result=serialize(doc,false,true);
    dirty=false;
    return result;
  };
})();
