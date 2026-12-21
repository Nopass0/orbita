// Document-only web APIs. The Rust caller checks and performs every request,
// only after QuickJS has returned a string. No OS callbacks enter the realm.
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
    append(key,v){this._entries.push([String(key),String(v)]);}
    get(key){return this._entries.find(x=>x[0]===String(key))?.[1]??null;}
    getAll(key){return this._entries.filter(x=>x[0]===String(key)).map(x=>x[1]);}
    has(key){return this.get(key)!==null;}
    delete(key){this._entries=this._entries.filter(x=>x[0]!==String(key));}
    set(key,v){
      const i=this._entries.findIndex(x=>x[0]===String(key));
      this.delete(key);
      this._entries.splice(i<0?this.size:i,0,[String(key),String(v)]);
    }
    *keys(){for(const [k] of this._entries) yield k;}
    *values(){for(const [,v] of this._entries) yield v;}
    *entries(){for(const [k,v] of this._entries) yield [k,v];}
    [Symbol.iterator](){return this.entries();}
    forEach(fn,owner){for(const [k,v] of this) fn.call(owner,v,k,this);}
    toString(){return this._entries.map(([k,v])=>encode(k)+"="+encode(v)).join("&");}
  }
  class FormData extends URLSearchParams {
    constructor(form, submitter) {
      super();
      if(!form) return;
      for(const item of form.querySelectorAll("input,button")) {
        if(!item.name || item.disabled || item.closest("form")!==form) continue;
        const type=item.type.toLowerCase() || (item.localName==="button"?"submit":"text");
        if(type==="submit" ? item!==submitter : !["text","search","hidden"].includes(type)) continue;
        this.append(item.name,item.value);
      }
    }
  }
  class MouseEvent extends Event {
    constructor(type,init={}) {
      super(type,init);
      this.button=0;
      this.buttons=0;
      this.detail=1;
      this.view=win;
    }
  }
  class SubmitEvent extends Event {
    constructor(type,init={}) {super(type,init); this.submitter=init.submitter||null;}
  }
  class InputEvent extends Event {
    constructor(type,init={}) {super(type,init); this.data=init.data??null;this.inputType="insertText";}
  }
  Object.defineProperties(Element.prototype,{
    form:{get(){return this.closest("form");}},
    elements:{get(){return this.querySelectorAll("input,button");}}
  });
  Object.defineProperty(Document.prototype,"forms",{get(){return this.querySelectorAll("form");}});
  const requests=[];
  class Response {
    constructor(text="",init={}) {
      this._text=String(text);
      this.status=init.status??200;
      this.ok=this.status>=200 && this.status<300;
      this.url=init.url||"";
      this.bodyUsed=false;
      this.headers={get:key=>String(key).toLowerCase()==="content-type" ? init.type||null : null};
    }
    async text() {
      if(this.bodyUsed) throw new TypeError("body already read");
      this.bodyUsed=true;
      return this._text;
    }
    async json(){return JSON.parse(await this.text());}
  }
  function fetch(input,options={}) {
    return new Promise((resolve,reject)=>{
      const url=String(input?.url??input);
      if (String(options.method||"GET").toUpperCase()!=="GET" || options.body!=null ||
          options.headers || options.credentials==="include" || options.integrity ||
          requests.length>=4 || url.length>4096 || /[\r\n\0]/.test(url))
        throw new TypeError("Only same-origin GET is available");
      requests.push({url,resolve,reject});
    });
  }
  win.__reply=(body,init)=>{
    const request=requests.shift();
    if(!request) return;
    if(!init) request.reject(new TypeError("Resource unavailable"));
    else request.resolve(new Response(body,init));
  };
  Object.assign(win,{URLSearchParams,FormData,Response,fetch,MouseEvent,SubmitEvent,InputEvent});
  // Keys survive mutations and changes of run index, but not navigation.
  const keys=new WeakMap(), targets=new Map();
  let next=1, navigation=null, interactive=false;
  win.__mark=n=>{
    if(!["input","button","a"].includes(n.localName) && n.getAttribute("role")!=="button" && !n.hasAttribute("onclick")) return;
    let id=keys.get(n);
    if(id==null) keys.set(n,id=next++);
    targets.set(id,n);
    return id;
  };
  const options={bubbles:true,cancelable:true};
  const setValue=Object.getOwnPropertyDescriptor(Element.prototype,"value").set;
  function submit(form,button) {
    if(!form.dispatchEvent(new SubmitEvent("submit",{...options,submitter:button}))) return;
    if((form.getAttribute("method")||"get").toLowerCase()!=="get") return;
    const action=form.getAttribute("action")||location.href;
    const data=new URLSearchParams(new FormData(form,button));
    navigation=action.split(/[?#]/)[0]+"?"+data;
  }
  win.__event=(id,fields)=>{
    win.__advance();
    const target=targets.get(id);
    if (!target?.isConnected || target.disabled) return;
    for (const [key,text] of fields) {
      const n=targets.get(key);
      if(n?.localName!=="input" || n.disabled || !["","text","search"].includes(n.type.toLowerCase()) || n.value===text) continue;
      setValue.call(n,text);
      n.dispatchEvent(new InputEvent("input",{bubbles:true,data:text}));
      n.dispatchEvent(new Event("change",{bubbles:true}));
    }
    if (!target.isConnected || target.disabled) return;
    target.focus();
    const kind=target.type.toLowerCase();
    if(target.localName==="input" && ["","text","search"].includes(kind)) {
      const key=new Event("keydown",options);
      Object.assign(key,{key:"Enter",code:"Enter",keyCode:13,which:13});
      if(target.dispatchEvent(key) && target.form) submit(target.form,null);
      return;
    }
    if(!target.dispatchEvent(new MouseEvent("click",options))) return;
    if(target.localName==="a" && target.hasAttribute("href")) navigation=target.href;
    else if(target.form && (kind==="submit" || (!kind && target.localName==="button"))) submit(target.form,target);
  };
  win.__tick=()=>{
    if(navigation!=null) {
      const next=navigation;
      navigation=null;
      return "go\n"+next;
    }
    if(requests.length) return "fetch\n"+requests[0].url;
    targets.clear();
    interactive ||= win.__listeners();
    return "page\n"+win.__render(interactive,true);
  };
})();
