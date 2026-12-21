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
    sort(){this._entries.sort(([a],[b])=>a<b?-1:a>b?1:0);}
    *keys(){for(const [k] of this._entries) yield k;}
    *values(){for(const [,v] of this._entries) yield v;}
    *entries(){for(const [k,v] of this._entries) yield [k,v];}
    [Symbol.iterator](){return this.entries();}
    forEach(fn,owner){for(const [k,v] of this) fn.call(owner,v,k,this);}
    toString(){return this._entries.map(([k,v])=>encode(k)+"="+encode(v)).join("&");}
  }
  const textTypes=["","text","search","email","number","url","tel"];
  const toggles=["radio","checkbox"];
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
    elements:{get(){return this.querySelectorAll("input,button,select");}},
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
    if(n.localName==="select" && n.multiple) return;
    if(!["input","button","a","select"].includes(n.localName) && n.getAttribute("role")!=="button" && !n.hasAttribute("onclick")) return;
    let id=keys.get(n);
    if(id==null) keys.set(n,id=next++);
    targets.set(id,n);
    return id;
  };
  const options={bubbles:true,cancelable:true};
  const setValue=Object.getOwnPropertyDescriptor(Element.prototype,"value").set;
  const setChecked=Object.getOwnPropertyDescriptor(Element.prototype,"checked").set;
  function submit(form,button) {
    if(!form.dispatchEvent(new SubmitEvent("submit",{...options,submitter:button}))) return;
    if((button?.getAttribute("formmethod")||form.getAttribute("method")||"get").toLowerCase()!=="get") return;
    const action=button?.getAttribute("formaction")||form.getAttribute("action")||location.href;
    const data=new URLSearchParams(new FormData(form,button));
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
      if(!target.dispatchEvent(new MouseEvent("click",options))) {
        for(const n of others) setChecked.call(n,true);
        setChecked.call(target,old);
      } else if(old!==target.checked && target.isConnected) changed(target);
      return;
    }
    if(!target.dispatchEvent(new MouseEvent("click",options))) return;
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
    if(clicking.has(this)) return;
    clicking.add(this);
    try {activate(this);} finally {clicking.delete(this);}
  };
  Element.prototype.requestSubmit=function(button=null){
    if(button && button.form!==this) throw new TypeError("Different form");
    if(this.localName==="form") submit(this,button);
  };
  win.__event=(id,fields)=>{
    win.__advance();
    const target=targets.get(id);
    if (!target?.isConnected || disabled(target)) return;
    for (const [key,text] of fields) {
      const n=targets.get(key);
      if(n?.localName!=="input" || disabled(n) || !textTypes.includes(n.type.toLowerCase()) || n.value===text) continue;
      setValue.call(n,text);
      n.dispatchEvent(new InputEvent("input",{bubbles:true,data:text}));
      n.dispatchEvent(new Event("change",{bubbles:true}));
    }
    if (!target.isConnected || disabled(target)) return;
    target.focus();
    const kind=target.type.toLowerCase();
    if(target.localName==="input" && textTypes.includes(kind)) {
      const key=new Event("keydown",options);
      Object.assign(key,{key:"Enter",code:"Enter",keyCode:13,which:13});
      if(target.dispatchEvent(key) && target.form) {
        const button=target.form.elements.find(n=>!disabled(n) &&
          (n.type.toLowerCase()==="submit" || (!n.type && n.localName==="button")));
        if(button) activate(button); else submit(target.form,null);
      }
      return;
    }
    activate(target);
  };
  win.__tick=()=>{
    if(navigation!=null) {
      const next=navigation;
      navigation=null;
      return "go\n"+next;
    }
    if(requests.length) return "fetch\n"+requests[0].url;
    targets.clear();
    interactive ||= win.__listeners() || !!document.querySelector("select") ||
      document.querySelectorAll("input").some(n=>{
        const type=n.type.toLowerCase();
        return toggles.includes(type) || (textTypes.includes(type) &&
          (n.hasAttribute("value") || !["","text","search"].includes(type)));
      });
    return "page\n"+win.__render(interactive,true);
  };
})();
