// Asynchronous, same-origin GETs use exactly the fetch queue. Each instance
// owns its abort token, so reopening in a listener cannot expose a stale reply.
(() => {
  "use strict";
  class ProgressEvent extends Event {
    constructor(type,init={}){
      super(type,init);
      this.lengthComputable=!!init.lengthComputable;
      this.loaded=Number(init.loaded)||0;
      this.total=Number(init.total)||0;
    }
  }
  class XMLHttpRequest extends EventTarget {
    constructor(){
      super();
      this.readyState=0;
      this.timeout=0;
      this.withCredentials=false;
      this.responseType="";
      this._clear();
    }
    _clear(){
      this.status=0;
      this.statusText="";
      this.responseURL="";
      this._headers=new Headers();
      this._text="";
      this.response=null;
    }
    _state(n){
      this.readyState=n;
      this.dispatchEvent(new Event("readystatechange"));
    }
    _progress(type,bytes){
      this.dispatchEvent(new ProgressEvent(type,{
        lengthComputable:bytes!==undefined,loaded:bytes,total:bytes
      }));
    }
    _cancel(){
      const c=this._pending;
      this._pending=null;
      c?.abort();
    }
    _check(){
      if(this.readyState!==1 || this._pending)
        throw new DOMException("Expected an opened request","InvalidStateError");
    }
    get responseText(){
      if(this.responseType!=="" && this.responseType!=="text")
        throw new DOMException("Expected text response","InvalidStateError");
      return this._text;
    }
    open(method,url,async=true,user=null,password=null){
      if(!async || String(method).toUpperCase()!=="GET" || user!=null || password!=null)
        throw new DOMException("Only asynchronous GET is supported","NotSupportedError");
      const next=new URL(url,document.baseURI);
      this._cancel();
      this._clear();
      this._url=next;
      this._state(1);
    }
    getResponseHeader(name){return this._headers.get(name);}
    getAllResponseHeaders(){
      let out="";
      for(const [key,value] of this._headers)out+=key+": "+value+"\r\n";
      return out;
    }
    setRequestHeader(){
      this._check();
      throw new DOMException("Custom request headers are not supported","NotSupportedError");
    }
    abort(){
      const active=this._pending;
      this._cancel();
      this._clear();
      if(active){
        this._state(4);
        this._progress("abort");
        this._progress("loadend");
      }
      this.readyState=0;
    }
    send(body=null){
      this._check();
      if(body!=null || this.withCredentials || !["","text","json","arraybuffer"].includes(this.responseType))
        throw new DOMException("Unsupported request options","NotSupportedError");
      const pending=this._pending=new AbortController();
      this._progress("loadstart");
      if(this._pending===pending)this._read(pending);
    }
    async _read(pending){
      let timer;
      if(this.timeout>0)timer=setTimeout(()=>pending.abort(),this.timeout);
      const fresh=()=>this._pending===pending;
      try{
        const reply=await fetch(this._url,{signal:pending.signal});
        if(!fresh())return;
        this.status=reply.status;
        this.statusText=reply.statusText;
        this.responseURL=reply.url;
        this._headers=reply.headers;
        this._state(2);
        if(!fresh())return;
        const bytes=await reply.bytes();
        if(!fresh())return;
        if(this.responseType==="arraybuffer")this.response=bytes.buffer;
        else{
          this._text=new TextDecoder().decode(bytes);
          if(this.responseType==="json"){
            try{this.response=JSON.parse(this._text);}catch{this.response=null;}
          }else this.response=this._text;
        }
        this._state(3);
        if(!fresh())return;
        this._progress("progress",bytes.length);
        if(!fresh())return;
        this._pending=null;
        this._state(4);
        this._progress("load",bytes.length);
        this._progress("loadend",bytes.length);
      }catch{
        if(!fresh())return;
        this._pending=null;
        this._clear();
        this._state(4);
        this._progress(pending.signal.aborted?"timeout":"error");
        this._progress("loadend");
      }finally{
        if(timer!==undefined)clearTimeout(timer);
      }
    }
  }
  for(const [name,value] of Object.entries({UNSENT:0,OPENED:1,HEADERS_RECEIVED:2,LOADING:3,DONE:4})){
    Object.defineProperty(XMLHttpRequest,name,{value});
    Object.defineProperty(XMLHttpRequest.prototype,name,{value});
  }
  Object.assign(globalThis,{XMLHttpRequest,ProgressEvent});
})();
