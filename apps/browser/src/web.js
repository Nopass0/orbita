// Document-only web APIs. The Rust caller checks and performs every request,
// only after the engine has returned a string. No OS callbacks enter the realm.
(() => {
  "use strict";
  const win=globalThis;
  win.__interactive=true;
  const encode=s=>encodeURIComponent(s).replace(/%20/g,"+").replace(/[!'()~]/g,c=>"%"+c.charCodeAt(0).toString(16).toUpperCase());
  function decode(s) {
    s=s.replace(/\+/g," ");
    try {return decodeURIComponent(s);} catch {return s;}
  }
  class URLSearchParams {
    constructor(input="") {
      this._entries=[];
      if (typeof input==="string") {
        for(const item of input.replace(/^\?/,"").split("&")) if(item) {
          const eq=item.indexOf("=");
          this.append(decode(eq<0?item:item.slice(0,eq)),decode(eq<0?"":item.slice(eq+1)));
        }
      } else {
        for (const [key,v] of input[Symbol.iterator]?input:Object.entries(input)) this.append(key,v);
      }
    }
    get size(){return this._entries.length;}
    append(key,v){this._entries.push([String(key),String(v)]);this._update?.();}
    get(key){return this._entries.find(x=>x[0]===String(key))?.[1]??null;}
    getAll(key){return this._entries.filter(x=>x[0]===String(key)).map(x=>x[1]);}
    has(key,value){return value===undefined?this.get(key)!==null:this.getAll(key).includes(String(value));}
    delete(key,value){
      this._entries=this._entries.filter(x=>x[0]!==String(key) || (value!==undefined && x[1]!==String(value)));
      this._update?.();
    }
    set(key,v){
      const i=this._entries.findIndex(x=>x[0]===String(key));
      this._entries=this._entries.filter(x=>x[0]!==String(key));
      this._entries.splice(i<0?this.size:i,0,[String(key),String(v)]);
      this._update?.();
    }
    sort(){this._entries.sort(([a],[b])=>a<b?-1:a>b?1:0);this._update?.();}
    *keys(){for(const [k] of this._entries) yield k;}
    *values(){for(const [,v] of this._entries) yield v;}
    *entries(){for(const [k,v] of this._entries) yield [k,v];}
    [Symbol.iterator](){return this.entries();}
    forEach(fn,owner){for(const [k,v] of this) fn.call(owner,v,k,this);}
    toString(){return this._entries.map(([k,v])=>encode(k)+"="+encode(v)).join("&");}
  }
  const textTypes=["","text","search","email","number","url","tel"];
  const toggles=["radio","checkbox"];
  const editable=node=>node?.localName==="textarea" ||
    (node?.localName==="input" && textTypes.includes(node.type.toLowerCase()));
  const disabled=item=>item.disabled || !!item.closest("fieldset[disabled],optgroup[disabled]");
  const choices=select=>select.querySelectorAll("option");
  const activeOption=select=>{
    const items=choices(select);
    const i=items.findLastIndex(o=>o.selected);
    return i>=0 || select.multiple ? i : items.findIndex(o=>!disabled(o));
  };
  const singleValue=Object.getOwnPropertyDescriptor(Element.prototype,"value");
  const itemValue=item=>{
    if (item.localName==="select") return choices(item)[activeOption(item)]?.value??"";
    if (item.localName==="option" && !item.hasAttribute("value")) return item.textContent.trim();
    if (item.localName==="input" && toggles.includes(item.type.toLowerCase()) && !item.hasAttribute("value")) return "on";
    return singleValue.get.call(item);
  };
  class FormData extends URLSearchParams {
    constructor(form, submitter) {
      super();
      if(!form) return;
      for(const item of form.elements) {
        if(!item.name || disabled(item) || item.form!==form) continue;
        if(item.localName==="textarea"){this.append(item.name,item.value);continue;}
        if(item.localName==="select"){
          const current=item.selectedIndex;
          item.options.forEach((o,i)=>{
            if((item.multiple?o.selected:i===current) && !disabled(o)) this.append(item.name,o.value);
          });
          continue;
        }
        const type=item.type.toLowerCase() || (item.localName==="button"?"submit":"text");
        if(toggles.includes(type)) { if(!item.checked) continue; }
        else if(type==="submit" ? item!==submitter : type!=="hidden" && !textTypes.includes(type)) continue;
        this.append(item.name,type==="hidden" && item.name.toLowerCase()==="_charset_"?"UTF-8":item.value);
      }
    }
  }
  class UIEvent extends Event {
    constructor(type,init={}) {
      super(type,init);this.detail=Number(init.detail)||0;this.view=init.view??null;
    }
    initUIEvent(type,bubbles=false,cancelable=false,view=null,detail=0) {
      if(this.eventPhase)return;
      this.initEvent(type,bubbles,cancelable);
      this.view=view;this.detail=Number(detail)||0;
    }
  }
  class FocusEvent extends UIEvent {
    constructor(type,init={}) {super(type,init);this.relatedTarget=init.relatedTarget??null;}
  }
  function modifiers(event,init){
    for(const key of ["altKey","ctrlKey","metaKey","shiftKey"])event[key]=!!init[key];
  }
  function modifier(key){
    const field={Alt:"altKey",Control:"ctrlKey",Meta:"metaKey",Shift:"shiftKey"}[key];
    return typeof field==="string" && !!this[field];
  }
  class MouseEvent extends UIEvent {
    constructor(type,init={}) {
      super(type,init);
      for(const field of ["clientX","clientY","screenX","screenY","button","buttons"])
        this[field]=Number(init[field])||0;
      this.relatedTarget=init.relatedTarget??null;
      modifiers(this,init);
    }
    get x(){return this.clientX;}
    get y(){return this.clientY;}
    get pageX(){return this.clientX;}
    get pageY(){return this.clientY;}
    initMouseEvent(type,bubbles,cancelable,view,detail,screenX,screenY,clientX,clientY,
                   ctrlKey,altKey,shiftKey,metaKey,button,relatedTarget){
      if(this.eventPhase)return;
      this.initUIEvent(type,bubbles,cancelable,view,detail);
      for(const [name,value] of Object.entries({screenX,screenY,clientX,clientY,button}))
        this[name]=Number(value)||0;
      this.relatedTarget=relatedTarget??null;
      modifiers(this,{ctrlKey,altKey,shiftKey,metaKey});
    }
  }
  class WheelEvent extends MouseEvent {
    constructor(type,init={}){
      super(type,init);
      for(const key of ["deltaX","deltaY","deltaZ","deltaMode"])this[key]=Number(init[key])||0;
    }
  }
  for(const [key,n] of Object.entries({DOM_DELTA_PIXEL:0,DOM_DELTA_LINE:1,DOM_DELTA_PAGE:2})){
    Object.defineProperty(WheelEvent,key,{value:n});
    Object.defineProperty(WheelEvent.prototype,key,{value:n});
  }
  class SubmitEvent extends Event {
    constructor(type,init={}) {super(type,init); this.submitter=init.submitter||null;}
  }
  class InputEvent extends UIEvent {
    constructor(type,init={}) {
      super(type,init); this.data=init.data??null;
      this.inputType=init.inputType||"insertText";this.isComposing=!!init.isComposing;
    }
  }
  class KeyboardEvent extends UIEvent {
    constructor(type,init={}){
      super(type,init);
      this.key=String(init.key||""); this.code=String(init.code||"");
      this.keyCode=Number(init.keyCode)||0; this.which=this.keyCode;
      this.location=Number(init.location)||0;
      modifiers(this,init);
      for(const key of ["repeat","isComposing"])this[key]=!!init[key];
    }
  }
  KeyboardEvent.prototype.getModifierState=MouseEvent.prototype.getModifierState=modifier;
  const legacyEvents=new Map([
    ["event",Event],["events",Event],["htmlevents",Event],["customevent",CustomEvent],
    ["uievent",UIEvent],["uievents",UIEvent],["mouseevent",MouseEvent],["mouseevents",MouseEvent],
    ["keyboardevent",KeyboardEvent],["focusevent",FocusEvent],["wheelevent",WheelEvent]
  ]);
  Document.prototype.createEvent=function(type){
    const Ctor=legacyEvents.get(String(type).toLowerCase());
    if(!Ctor)throw new DOMException("Unsupported event interface","NotSupportedError");
    const event=new Ctor("");
    event._uninitialized=true;
    return event;
  };
  Object.defineProperties(Element.prototype,{
    form:{get(){return this.closest("form");}},
    elements:{get(){return this.querySelectorAll("input,textarea,button,select");}},
    options:{get(){return choices(this);}},
    selectedIndex:{
      get(){return activeOption(this);},
      set(i){choices(this).forEach((o,index)=>o.selected=index===Number(i));}
    },
    value:{
      configurable:true,
      get(){return itemValue(this);},
      set(v){
        if(this.localName==="select") this.selectedIndex=choices(this).findIndex(o=>o.value===String(v));
        else singleValue.set.call(this,v);
      }
    }
  });
  Object.defineProperty(Document.prototype,"forms",{get(){return this.querySelectorAll("form");}});
  class DOMException extends Error {
    constructor(message="",name="Error"){super(message);this.name=String(name);}
  }
  class AbortSignal extends EventTarget {
    constructor(){super();this.aborted=false;this.reason=undefined;}
    throwIfAborted(){if(this.aborted)throw this.reason;}
    static abort(reason){const c=new AbortController();c.abort(reason);return c.signal;}
    static timeout(ms) {
      ms=Number(ms);
      if(!Number.isFinite(ms) || ms<0 || ms>2147483647)throw new RangeError("Invalid timeout");
      const c=new AbortController();
      setTimeout(()=>c.abort(new DOMException("The operation timed out","TimeoutError")),ms);
      return c.signal;
    }
    static any(signals) {
      const list=Array.from(signals);
      if(list.some(s=>!(s instanceof AbortSignal)))throw new TypeError("Expected AbortSignal");
      const direct=list.find(s=>s.aborted);
      if(direct)return AbortSignal.abort(direct.reason);
      const c=new AbortController();
      const onAbort=e=>{
        for(const item of list)item.removeEventListener("abort",onAbort);
        c.abort(e.target.reason);
      };
      for(const item of list)item.addEventListener("abort",onAbort);
      return c.signal;
    }
  }
  class AbortController {
    constructor(){this.signal=new AbortSignal();}
    abort(reason=new DOMException("The operation was aborted","AbortError")){
      if(this.signal.aborted)return;
      this.signal.reason=reason;
      this.signal.aborted=true;
      this.signal.dispatchEvent(new Event("abort"));
    }
  }
  function fieldName(name){
    const key=String(name).toLowerCase();
    if(!/^[a-z\d!#$%&'*+.^_|~-]+$/.test(key))throw new TypeError("Invalid header name");
    return key;
  }
  function fieldValue(value){
    const s=String(value);
    if(/[\n\r\0]/.test(s))throw new TypeError("Invalid header value");
    return s.trim();
  }
  class Headers {
    constructor(init=[]){
      this._map=new Map();
      for(const pair of (init[Symbol.iterator] ? init : Object.entries(init))) {
        const values=Array.from(pair);
        if(values.length!==2)throw new TypeError("Invalid header pair");
        this.append(...values);
      }
    }
    append(key,v){
      key=fieldName(key);
      const value=fieldValue(v);
      this._map.set(key,this._map.has(key)?this._map.get(key)+", "+value:value);
    }
    set(key,v){this._map.set(fieldName(key),fieldValue(v));}
    get(key){return this._map.get(fieldName(key))??null;}
    has(key){return this._map.has(fieldName(key));}
    delete(key){this._map.delete(fieldName(key));}
    *keys(){yield* [...this._map.keys()].sort();}
    *values(){for(const key of this.keys())yield this._map.get(key);}
    *entries(){for(const key of this.keys())yield [key,this._map.get(key)];}
    [Symbol.iterator](){return this.entries();}
    forEach(fn,owner){for(const [key,value] of this)fn.call(owner,value,key,this);}
  }
  class Request {
    constructor(input,init={}){
      const prev=input instanceof Request?input:null;
      const url=new URL(prev?.url??input,document.baseURI);
      if(url.username || url.password)throw new TypeError("Credentials in request URL");
      this.url=url.href;
      this.method=String(init.method??prev?.method??"GET").toUpperCase();
      this.credentials=init.credentials??prev?.credentials??"same-origin";
      this.mode=init.mode??prev?.mode??"cors";
      this.headers=new Headers(init.headers??prev?.headers);
      this.integrity=init.integrity??prev?.integrity??"";
      this.signal=init.signal??prev?.signal??new AbortSignal();
      if(!(this.signal instanceof AbortSignal))throw new TypeError("Expected AbortSignal");
      if(this.method!=="GET" || init.body!=null)throw new TypeError("Only HTTP GET is available");
      this.body=null;this.bodyUsed=false;
    }
    clone(){return new Request(this);}
  }
  class Response {
    constructor(text="",init={}) {
      if(init.binary){
        this._bytes=new Uint8Array(text.length);
        for(let i=0;i<text.length;i++)this._bytes[i]=text.charCodeAt(i);
      } else if(text instanceof ArrayBuffer || ArrayBuffer.isView(text)) {
        this._bytes=new Uint8Array(text.buffer||text,text.byteOffset||0,text.byteLength).slice();
      } else this._text=String(text??"");
      this.status=Number(init.status??200);
      if(!Number.isInteger(this.status) || this.status<200 || this.status>599)
        throw new RangeError("Invalid response status");
      this.statusText=String(init.statusText||"");
      this.ok=this.status>=200 && this.status<300;
      this.url=init.url||"";
      this.redirected=!!init.redirected;
      this.type=this.url?"basic":"default";
      this.bodyUsed=false;
      this.headers=new Headers(init.headers);
      if(!this.headers.has("content-type") && !this._bytes && text!=null)
        this.headers.set("content-type",init.type||"text/plain;charset=UTF-8");
    }
    async text() {
      if(this.bodyUsed) throw new TypeError("body already read");
      this.bodyUsed=true;
      return this._bytes?new TextDecoder().decode(this._bytes):this._text;
    }
    async json(){return JSON.parse(await this.text());}
    async bytes(){
      if(this.bodyUsed)throw new TypeError("body already read");
      this.bodyUsed=true;
      return this._bytes?.slice()??new TextEncoder().encode(this._text);
    }
    async arrayBuffer(){return (await this.bytes()).buffer;}
    clone(){
      if(this.bodyUsed)throw new TypeError("body already read");
      return new Response(this._bytes??this._text,this);
    }
    static json(value,init={}){
      const headers=new Headers(init.headers);
      if(!headers.has("content-type"))headers.set("content-type","application/json");
      return new Response(JSON.stringify(value),{...init,headers});
    }
  }
  const requests=[];
  function fetch(input,options={}) {
    return new Promise((resolve,reject)=>{
      const req=new Request(input,options);
      req.signal.throwIfAborted();
      if (req.headers._map.size || req.credentials==="include" || req.integrity ||
          requests.length>=4 || !/^https?:/.test(req.url) || req.url.length>4096)
        throw new TypeError("Only same-origin GET is available");
      const pending={url:req.url,resolve,reject,signal:req.signal};
      pending.cancel=()=>{
        const i=requests.indexOf(pending);
        if(i>=0 && !pending.sent)requests.splice(i,1);
        reject(req.signal.reason);
      };
      req.signal.addEventListener("abort",pending.cancel,{once:true});
      requests.push(pending);
    });
  }
  win.__reply=(body,init)=>{
    const request=requests.shift();
    if(!request)return;
    request.signal.removeEventListener("abort",request.cancel);
    if(request.signal.aborted)return;
    try{
      if(!init)throw new TypeError("Resource unavailable");
      request.resolve(new Response(body,init));
    }catch(error){request.reject(error);}
  };
  Object.assign(win,{URLSearchParams,FormData,Response,Request,Headers,fetch,DOMException,
    AbortController,AbortSignal,UIEvent,MouseEvent,SubmitEvent,InputEvent,KeyboardEvent,FocusEvent,WheelEvent});
  const loading=[];
  const images=[];
  win.__installImageLoader((node,done)=>{
    const previous=images.findIndex(item=>!item.sent && item.node===node);
    if(previous>=0)images.splice(previous,1);
    const value=node.getAttribute("src");
    const url=/^data:image\//i.test(value)?value:URL.parse(value,document.baseURI)?.href;
    if(!url || url.length>262144 || images.length>=12){
      queueMicrotask(()=>done(0,0));
      return;
    }
    images.push({node,url,done});
  });
  delete win.__installImageLoader;
  win.__imageLoaded=(width,height)=>images.shift()?.done(width,height);
  win.__installScriptLoader(node=>{
    const type=node.type.trim().toLowerCase();
    if (node.noModule || !["","text/javascript","application/javascript","text/ecmascript",
        "application/ecmascript","module"].includes(type)) return;
    const url=URL.parse(node.getAttribute("src"),document.baseURI);
    if (!url || !node.getAttribute("src").trim() || loading.length>=12 ||
        node.integrity.length>1024 || /[\r\n\0]/.test(node.integrity)) {
      queueMicrotask(()=>node.dispatchEvent(new Event("error")));
      return;
    }
    loading.push({node,url:url.href,module:type==="module",integrity:node.integrity});
  });
  delete win.__installScriptLoader;
  win.__resourceLoaded=ok=>{
    const task=loading.shift();
    document.currentScript=null;
    if (task) task.node.dispatchEvent(new Event(ok?"load":"error"));
  };
  // Keys survive mutations and changes of run index, but not navigation.
  const keys=new WeakMap(), targets=new Map();
  let next=1, navigation=null, interactive=false, published=false;
  let activated=false, lastRoute="";
  win.__requestLocation=(url,replace)=>{
    if (activated) navigation={url,replace};
    else console.warn("Location change requires a user action");
  };
  win.__mark=n=>{
    if(n.localName==="select" && n.multiple) return;
    if(!["input","textarea","button","a","select"].includes(n.localName) && n.getAttribute("role")!=="button" && !n.hasAttribute("onclick")) return;
    let id=keys.get(n);
    if(id==null) keys.set(n,id=next++);
    targets.set(id,n);
    return id;
  };
  const options={bubbles:true,cancelable:true};
  const setValue=Object.getOwnPropertyDescriptor(Element.prototype,"value").set;
  const setChecked=Object.getOwnPropertyDescriptor(Element.prototype,"checked").set;
  function submit(form,button) {
    if (form.ownerDocument!==document) return;
    if(!form.dispatchEvent(new SubmitEvent("submit",{...options,submitter:button}))) return;
    if((button?.getAttribute("formmethod")||form.getAttribute("method")||"get").toLowerCase()!=="get") return;
    const action=button?.getAttribute("formaction")||form.getAttribute("action")||location.href;
    const data=new URLSearchParams(new FormData(form,button));
    // Keep legacy GET search hints consistent with the UTF-8 query. Do
    // not rewrite ordinary links, script-created URLs or existing queries.
    if(data.has("q") && data.getAll("ie").length===1 &&
        data.get("ie").toLowerCase()===document.characterSet.toLowerCase() &&
        form.elements.some(e=>e.name==="ie" && e.type.toLowerCase()==="hidden" && !disabled(e)))
      data.set("ie","UTF-8");
    const hash=action.indexOf("#");
    navigation=action.split(/[?#]/)[0]+"?"+data+(hash<0?"":action.slice(hash));
  }
  function changed(target) {
    target.dispatchEvent(new Event("input",{bubbles:true}));
    target.dispatchEvent(new Event("change",{bubbles:true}));
  }
  function activate(target) {
    if(disabled(target)) return;
    const kind=target.type.toLowerCase();
    if(target.localName==="input" && toggles.includes(kind)) {
      // A click listener sees the proposed value. Cancelling restores the
      // previous group and suppresses the input/change pair.
      const old=target.checked;
      const others=kind==="radio" && target.name ? document.querySelectorAll("input").filter(n=>
        n!==target && n.checked && n.type.toLowerCase()==="radio" && n.name===target.name && n.form===target.form) : [];
      for(const n of others) setChecked.call(n,false);
      setChecked.call(target,kind==="radio" || !old);
      if(!target.dispatchEvent(new MouseEvent("click",{...options,view:win,detail:1}))) {
        for(const n of others) setChecked.call(n,true);
        setChecked.call(target,old);
      } else if(old!==target.checked && target.isConnected) changed(target);
      return;
    }
    if(!target.dispatchEvent(new MouseEvent("click",{...options,view:win,detail:1}))) return;
    if(target.localName==="select" && !target.multiple) {
      const list=choices(target), old=target.selectedIndex;
      for(let i=1;i<=list.length;i++) {
        const index=(old+i)%list.length;
        if(index===old || disabled(list[index]) || list[index].hidden) continue;
        target.selectedIndex=index;
        changed(target);
        break;
      }
    } else if(target.localName==="a" && target.hasAttribute("href")) navigation=target.href;
    else if(target.form && (kind==="submit" || (!kind && target.localName==="button"))) submit(target.form,target);
  }
  const clicking=new WeakSet();
  Element.prototype.click=function(){
    if(clicking.has(this) || this.ownerDocument!==document) return;
    clicking.add(this);
    try {activate(this);} finally {clicking.delete(this);}
  };
  Element.prototype.requestSubmit=function(button=null){
    if(button && button.form!==this) throw new TypeError("Different form");
    if(this.localName==="form") submit(this,button);
  };
  const edited=new WeakSet();
  function edit(node,text) {
    if(!editable(node) || disabled(node) || node.hasAttribute("readonly") || node.value===text) return;
    node.focus();
    const old=node.value;
    let start=0,tail=0;
    while(start<old.length && old[start]===text[start])start++;
    while(start+tail<Math.min(old.length,text.length) && old.at(-1-tail)===text.at(-1-tail))tail++;
    const data=text.slice(start,text.length-tail);
    const props={bubbles:true,data:data||null,inputType:data?"insertText":"deleteContentBackward"};
    if(!node.dispatchEvent(new InputEvent("beforeinput",{...props,cancelable:true})))return;
    if(node.localName==="textarea")node.value=text;
    else setValue.call(node,text);
    edited.add(node);
    node.dispatchEvent(new InputEvent("input",props));
  }
  win.__input=(id,text)=>{
    const node=targets.get(id);
    if(node?.isConnected)edit(node,text);
  };
  win.__event=(id,fields)=>{
    win.__advance();
    const target=targets.get(id);
    if (!target?.isConnected || disabled(target)) return;
    activated=true;
    for (const [key,text] of fields) {
      const n=targets.get(key);
      if(!n?.isConnected)continue;
      edit(n,text);
      if(edited.delete(n)) n.dispatchEvent(new Event("change",{bubbles:true}));
    }
    if (!target.isConnected || disabled(target)) return;
    target.focus();
    const kind=target.type.toLowerCase();
    if(editable(target)) {
      const enter={...options,key:"Enter",code:"Enter",keyCode:13};
      const key=new KeyboardEvent("keydown",enter);
      if(target.dispatchEvent(key) && target.form) {
        const button=target.form.elements.find(n=>!disabled(n) &&
          (n.type.toLowerCase()==="submit" || (!n.type && n.localName==="button")));
        if(button) activate(button); else submit(target.form,null);
      }
      if(target.isConnected)target.dispatchEvent(new KeyboardEvent("keyup",enter));
      return;
    }
    activate(target);
  };
  win.__tick=(pollNetwork=true)=>{
    activated=false;
    if(navigation!=null) {
      const next=navigation;
      navigation=null;
      if (typeof next==="string") return "go\n"+next;
      return (next.replace?"replace\n":"go\n")+next.url;
    }
    if(pollNetwork && requests.length){
      requests[0].sent=true;
      return "fetch\n"+requests[0].url;
    }
    if(pollNetwork && loading.length) {
      const {node,url,module,integrity}=loading[0];
      document.currentScript=module?null:node;
      return "script\n"+(module?"module":"classic")+"\n"+integrity+"\n"+url;
    }
    if(pollNetwork && images.length){
      images[0].sent=true;
      return "image\n"+images[0].url;
    }
    const previous=interactive;
    interactive ||= win.__listeners() || !!document.querySelector("select,textarea") ||
      document.querySelectorAll("input").some(n=>{
        const type=n.type.toLowerCase();
        return toggles.includes(type) || (textTypes.includes(type) &&
          (n.hasAttribute("value") || !["","text","search"].includes(type)));
      });
    const route=win.__historyInfo(), moved=published && route!==lastRoute;
    lastRoute=route;
    const changed=!published || previous!==interactive || moved || win.__dirty();
    if (changed) targets.clear();
    const html=changed?win.__render(interactive || moved):"";
    published=true;
    const delay=requests.length || loading.length || images.length ? 1 : win.__nextDelay();
    return "page\n"+delay+"\n"+route+"\n"+win.__readConsole()+"\n"+html;
  };
})();
