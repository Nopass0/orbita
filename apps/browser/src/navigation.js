// Document history lives in this realm. The native worker separately checks
// every published URL and reserves cross-document requests for user actions.
(() => {
  "use strict";
  const win=globalThis, doc=win.document, URL=win.URL;
  const clone=win.structuredClone, later=win.setTimeout;
  const request=win.__requestLocation;
  delete win.__requestLocation;
  const token=Symbol(), limit=64;
  let here=new URL(doc.URL);
  const origin=here.origin;
  const entries=[{href:here.href,state:null}];
  let index=0, state=null, restoration="auto";

  class HashChangeEvent extends Event {
    constructor(type, options={}) {
      super(type,options);
      this.oldURL=String(options.oldURL ?? "");
      this.newURL=String(options.newURL ?? "");
    }
  }
  class PopStateEvent extends Event {
    constructor(type, options={}) {
      super(type,options);
      this.state=options.state ?? null;
      this.hasUAVisualTransition=false;
    }
  }
  function valid(url, sameOrigin=false) {
    if (!url || !["http:","https:"].includes(url.protocol) ||
        url.username || url.password || url.href.length>4096 ||
        (sameOrigin && url.origin!==origin))
      throw new DOMException("Invalid history URL","SecurityError");
    return url;
  }
  function store(url, value, replace) {
    const next={href:url.href,state:clone(value)};
    const copy=clone(next.state);
    if (replace) entries[index]=next;
    else {
      entries.length=index+1;
      if (entries.length===limit) entries.shift();
      entries.push(next);
      index=entries.length-1;
    }
    state=copy;
    here=url;
  }
  function dispatchHash(oldURL,newURL) {
    win.dispatchEvent(new HashChangeEvent("hashchange",{oldURL,newURL}));
  }
  function move(by) {
    const to=index+by;
    if (to<0 || to>=entries.length || to===index) return;
    const prev=here, target=entries[to];
    const restored=clone(target.state);
    here=new URL(target.href);
    index=to;
    state=restored;
    const next=here;
    win.dispatchEvent(new PopStateEvent("popstate",{state}));
    if (prev.hash!==next.hash) dispatchHash(prev.href,next.href);
  }
  function setLocation(url,replace,fragmentOnly=false) {
    valid(url);
    if ((fragmentOnly || url.href.includes("#")) &&
        url.href.split("#")[0]===here.href.split("#")[0]) {
      if (url.href===here.href) return;
      const oldURL=here.href, newURL=url.href;
      store(url,null,replace);
      later(()=>dispatchHash(oldURL,newURL),0);
      return;
    }
    request(url.href,replace);
  }
  class Location {
    constructor(key) { if(key!==token)throw new TypeError("Illegal constructor"); }
    assign(value){ setLocation(new URL(value,doc.baseURI),false); }
    replace(value){ setLocation(new URL(value,doc.baseURI),true); }
    reload(){ request(here.href,true); }
    toString(){ return here.href; }
    get origin(){return here.origin;}
    get href(){return here.href;}
    set href(value){this.assign(value);}
  }
  for (const key of ["protocol","host","hostname","port","pathname","search","hash"])
    Object.defineProperty(Location.prototype,key,{
      enumerable:true,
      get(){return here[key];},
      set(value){
        const url=new URL(here.href);
        url[key]=value;
        setLocation(url,false,key==="hash");
      }
    });
  class History {
    constructor(key) { if(key!==token)throw new TypeError("Illegal constructor"); }
    get length(){return entries.length;}
    get state(){return state;}
    get scrollRestoration(){return restoration;}
    set scrollRestoration(v){if(v==="auto" || v==="manual")restoration=v;}
    pushState(value,unused,url) {
      if (arguments.length<2) throw new TypeError("Missing argument");
      store(valid(new URL(url==null || url===""?here.href:url,doc.baseURI),true),value,false);
    }
    replaceState(value,unused,url) {
      if (arguments.length<2) throw new TypeError("Missing argument");
      store(valid(new URL(url==null || url===""?here.href:url,doc.baseURI),true),value,true);
    }
    back(){this.go(-1);}
    forward(){this.go(1);}
    go(delta=0) {
      const by=Number(delta)|0;
      if (!by) request(here.href,true);
      else if (Math.abs(by)<limit) later(()=>move(by),0);
    }
  }
  const location=new Location(token), history=new History(token);
  for (const target of [doc,win])
    Object.defineProperty(target,"location",{
      get:()=>location,set:value=>location.assign(value),enumerable:true
    });
  for (const key of ["URL","documentURI"])
    Object.defineProperty(doc,key,{get:()=>here.href,enumerable:true});
  Object.defineProperty(win,"history",{get:()=>history,enumerable:true});
  Object.defineProperty(win,"origin",{get:()=>origin,enumerable:true});
  for (const type of [Location,History,HashChangeEvent,PopStateEvent])
    Object.defineProperty(type.prototype,Symbol.toStringTag,{value:type.name});
  Object.assign(win,{Location,History,HashChangeEvent,PopStateEvent});
  win.__traverse=move;
  win.__historyInfo=()=>Number(index>0)+""+Number(index+1<entries.length)+" "+here.href;
})();
