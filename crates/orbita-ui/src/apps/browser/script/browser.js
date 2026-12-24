// Network responses, input, layout and time only advance when the host
// grants a new slice. There is no loop that waits on a device here.
let now=0, serial=0, focus=null, nextLocation=null, prevented=false;
let geometry=new Map(), geometryOrigin=0, handles=new Map(), env=[];
let anchors=new Map(), levels=new Map(), paintOrder=[];
const timers=new Map(), pending=new Map(), requests=[];
const enqueueMicrotask=fn => Promise.resolve().then(fn);
function schedule(fn, delay, repeat, frame, args) {
    if (timers.size >= 96) throw RangeError("Timer limit");
    if (typeof fn !== "function") fn=Function(string(fn));
    const ms=Math.min(2147483647,Math.max(frame?16:4,Number(delay)||0));
    const id=++serial;
    timers.set(id,{fn,at:now+ms,ms,repeat,frame,args});
    return id;
}
const cancel=id=>{timers.delete(id);};
function runTimers() {
    let quota=16;
    for (const [id,t] of timers) {
        if (now<t.at) continue;
        if (t.repeat) t.at=now+t.ms;
        else timers.delete(id);
        safe(()=>t.fn.apply(win,t.frame?[now]:t.args));
        if (--quota===0) break;
    }
}
class Headers {
    constructor(values=[]) {
        this._m=new Map();
        for (const [k,v] of (values[Symbol.iterator]?values:Object.entries(values))) this.set(k,v);
    }
    set(k,v) {
        const key=string(k).toLowerCase(),value=string(v);
        if (!key || /[^!#$%&'*+.^_~0-9a-z-]/.test(key) || /[\r\n\0]/.test(value))
            throw TypeError("Invalid HTTP header");
        this._m.set(key,value.trim());
    }
    append(k,v) { this.set(k,this.has(k)?this.get(k)+", "+v:v); }
    forEach(fn,scope) { for(const [k,v] of this) fn.call(scope,v,k,this); }
    has(k) { return this._m.has(string(k).toLowerCase()); }
    get(k) { return this._m.get(string(k).toLowerCase()) ?? null; }
    delete(k) { this._m.delete(string(k).toLowerCase()); }
    entries() { return this._m.entries(); }
    keys() { return this._m.keys(); }
    values() { return this._m.values(); }
    [Symbol.iterator]() { return this.entries(); }
}
class Response {
    constructor(body=null,init={}) {
        this.status=init.status ?? 200;
        this.statusText=string(init.statusText??"");
        this.ok=this.status>=200 && this.status<300;
        this.url=init.url || "";
        this.headers=new Headers(init.headers);
        this.bodyUsed=false;
        this._empty=body==null;
        this._text=body==null?"":typeof body==="string"?body:null;
        this._bytes=this._text===null?dataPart(body).slice():null;
        if (!this.headers.has("content-type")) {
            if (typeof body==="string") this.headers.set("content-type","text/plain;charset=UTF-8");
            else if(blobBytes.has(body) && body.type) this.headers.set("content-type",body.type);
        }
    }
    _consume() {
        if (this.bodyUsed) throw TypeError("Already read");
        if (!this._empty) this.bodyUsed=true;
    }
    async text() {
        this._consume();
        if (this._text!==null) return this._text.replace(/^\uFEFF/,"");
        return new TextDecoder().decode(this._bytes);
    }
    async bytes() {
        this._consume();
        return this._bytes===null?encodeBytes(this._text):this._bytes.slice();
    }
    async arrayBuffer() { return (await this.bytes()).buffer; }
    async blob() {
        const value=new Blob([],{type:this.headers.get("content-type")??""});
        blobBytes.set(value,await this.bytes());
        return value;
    }
    async json() { return JSON.parse(await this.text()); }
    clone() {
        if (this.bodyUsed) throw TypeError("Already read");
        return new Response(this._empty?null:this._bytes??this._text,this);
    }
    static json(data,init={}) {
        const body=JSON.stringify(data);
        if (body===undefined) throw TypeError("Value is not JSON");
        const headers=new Headers(init.headers);
        if(!headers.has("content-type")) headers.set("content-type","application/json");
        return new Response(body,{...init,headers});
    }
}
class Request {
    constructor(resource, init={}) {
        const raw=string(resource?.url ?? resource);
        this.url=URL.parse(raw,doc.baseURI)?.href ?? raw;
        this.method=string(init.method ?? resource?.method ?? "GET").toUpperCase();
        this.headers=new Headers(init.headers ?? resource?.headers);
        this.body=init.body ?? resource?.body ?? null;
        this.bodyUsed=false;
        this.signal=init.signal ?? resource?.signal ?? null;
        if (this.url.length>2048 || !["GET","POST"].includes(this.method))
            throw TypeError("Unsupported request");
        for (const [name,value] of this.headers) {
            if (name==="accept" && value==="*/*") continue;
            if (name!=="content-type" || this.method!=="POST")
                throw TypeError("Unsupported request header");
        }
        if (this.method==="GET") {
            if (this.body!==null) throw TypeError("GET has no request body");
            return;
        }
        const encoded=this.body instanceof URLSearchParams && !(this.body instanceof FormData);
        if (!encoded && this.body!==null && typeof this.body!=="string")
            throw TypeError("Expected text or URLSearchParams");
        if (!this.headers.has("content-type")) this.headers.set("content-type",encoded?
            "application/x-www-form-urlencoded;charset=UTF-8":"text/plain;charset=UTF-8");
        const kind=this.headers.get("content-type");
        if (kind.length>96 || !/^(text\/plain|application\/json|application\/x-www-form-urlencoded)(\s*;\s*charset\s*=\s*utf-8)?$/i.test(kind))
            throw TypeError("Unsupported request media type");
        this.body=string(this.body??"");
        if (this.body.length>12288 || encodeURIComponent(this.body).replace(/%../g,".").length>12288)
            throw RangeError("Request body too large");
    }
    clone() {
        if (this.bodyUsed) throw TypeError("Already read");
        return new Request(this);
    }
}
function fetch(resource, init={}) {
    return new Promise((resolve,reject)=>{
        const req=new Request(resource,init);
        if (pending.size>=16 || requests.length>=16) throw TypeError("Request limit");
        if (resource instanceof Request && resource.body!==null) {
            if (resource.bodyUsed) throw TypeError("Already read");
            resource.bodyUsed=true;
        }
        const signal=req.signal;
        signal?.throwIfAborted();
        const id=++serial;
        const stop=()=>{
            if (!pending.delete(id)) return;
            const index=requests.findIndex(row=>row[0]===id);
            if(index!==-1) requests.splice(index,1);
            else requests.push([id]);
            reject(signal.reason);
        };
        signal?.addEventListener("abort",stop,{once:true});
        pending.set(id,{resolve,reject,signal,stop});
        const args=[id,req.url];
        if (req.method==="POST") args.push(req.headers.get("content-type"),req.body);
        requests.push(args);
    });
}
function receive([id,status,url,mime,text,binary=false]) {
    const p=pending.get(id);
    if (!p) return;
    pending.delete(id);
    p.signal?.removeEventListener("abort",p.stop);
    if (!status) return p.reject(TypeError("Network error"));
    try {
        const data=binary?base64(text,5):text;
        p.resolve(new Response(data,{status,url,headers:{"content-type":mime}}));
    } catch(e) { p.reject(e); }
}
class XMLHttpRequest extends EventTarget {
    constructor() { super(); this.readyState=0; this.status=0; this.responseText=""; this.responseType=""; }
    _ready(n) { this.readyState=n; this.dispatchEvent(new Event("readystatechange")); }
    open(method,url,async=true) {
        const verb=string(method).toUpperCase();
        if (!async || !["GET","POST"].includes(verb)) throw Error("NotSupportedError");
        this._run?.controller.abort();
        this._run={method:verb,headers:new Headers(),sent:false,controller:new AbortController()};
        this._url=string(url); this.status=0; this._headers=null; this._ready(1);
    }
    setRequestHeader(k,v) {
        if (!this._run || this._run.sent) throw Error("InvalidStateError");
        this._run.headers.set(k,v);
    }
    send(data=null) {
        const run=this._run;
        if (!run || run.sent || this.readyState!==1) throw Error("InvalidStateError");
        run.sent=true;
        this.dispatchEvent(new Event("loadstart"));
        fetch(this._url,{method:run.method,headers:run.headers,signal:run.controller.signal,body:run.method==="GET"?null:data})
          .then(async response=>{
            if (this._run!==run) return;
            this.status=response.status; this.responseURL=response.url; this._headers=response.headers;
            this._ready(2); this._ready(3);
            const kind=this.responseType;
            const body=kind==="arraybuffer"?await response.arrayBuffer():
                kind==="blob"?await response.blob():await response.text();
            if (this._run!==run) return;
            this.responseText=typeof body==="string"?body:"";
            this.response=kind==="json"?safe(()=>JSON.parse(body))??null:body;
            this._ready(4); this.dispatchEvent(new Event("load"));
        }).catch(()=>{
            if (this._run!==run) return;
            this._ready(4); this.dispatchEvent(new Event("error"));
        }).finally(()=>{if(this._run===run)this.dispatchEvent(new Event("loadend"));});
    }
    getResponseHeader(k) { return this._headers?.get(k) ?? null; }
    abort() {
        this._run?.controller.abort();
        this._run=null; this.status=0; this._ready(0);
        this.dispatchEvent(new Event("abort"));
    }
}
const formDecode=s=>decodeURIComponent(s.replace(/\+/g," "));
const formEncode=s=>encodeURIComponent(s).replace(/%20/g,"+").replace(/[!'()~]/g,c=>"%"+c.charCodeAt(0).toString(16).toUpperCase());
class URLSearchParams {
    constructor(src="") {
        this._items=[];
        if (typeof src === "string") {
            for (const p of src.replace(/^\?/,"").split("&")) if (p) {
                const [key,...rest]=p.split("=");
                this.append(formDecode(key),formDecode(rest.join("=")));
            }
        } else for (const [k,v] of src[Symbol.iterator]?src:Object.entries(src)) this.append(k,v);
    }
    get size() { return this._items.length; }
    append(k,v) { this._items.push([string(k),string(v)]); this._change?.(); }
    delete(k) { this._items=this._items.filter(([key])=>key!==string(k)); this._change?.(); }
    set(k,v) {
        const name=string(k);
        const at=this._items.findIndex(row=>row[0]===name);
        this._items=this._items.filter(([key])=>key!==name);
        this._items.splice(at<0?this._items.length:at,0,[name,string(v)]);
        this._change?.();
    }
    sort() {
        this._items.sort(([a],[b])=>a<b?-1:a>b?1:0);
        this._change?.();
    }
    getAll(k) { return this._items.filter(([key])=>key===string(k)).map(x=>x[1]); }
    get(k) { return this.getAll(k)[0] ?? null; }
    has(k) { return this.get(k) !== null; }
    entries() { return this._items[Symbol.iterator](); }
    keys() { return this._items.map(([k])=>k)[Symbol.iterator](); }
    values() { return this._items.map(([,v])=>v)[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    forEach(fn,ctx) { for (const [k,v] of this) fn.call(ctx,v,k,this); }
    toString() { return this._items.map(a=>a.map(formEncode).join("=")).join("&"); }
}
class FormData extends URLSearchParams {
    constructor(form) {
        super();
        if (form) for (const n of form.elements) {
            if (!n.name || n.disabled || n.localName==="button" || /^(button|file|reset|submit)$/i.test(n.type)) continue;
            if ((n.type==="checkbox" || n.type==="radio") && !n.checked) continue;
            this.append(n.name,n.value);
        }
    }
}
function resize(view, rects) {
    const change=env.length && env.slice(0,7).some((n,i)=>n!==view[i]);
    const scrolled=env.length && (env[7]||0)!==(view[7]||0);
    win.scrollX=win.pageXOffset=0;
    win.scrollY=win.pageYOffset=view[7]||0;
    env=view;
    win.devicePixelRatio=(view[6] || 100)/100;
    if(rects) {
        if (rects[0]==="geometry") {
            geometry=new Map(rects[1]);
            anchors=new Map(rects[2]);
            levels=new Map(rects[3]);
            paintOrder=rects[4];
        } else {
            geometry=new Map(rects);
            anchors=new Map();
            levels=new Map();
            paintOrder=[];
        }
        geometryOrigin=win.scrollY;
    }
    win.innerWidth=view[0]; win.innerHeight=view[1];
    win.outerWidth=view[0]; win.outerHeight=view[1];
    if (!win.screen || change) {
        win.screen={width:view[0],height:view[1],availWidth:view[0],availHeight:view[1]};
        win.navigator={userAgent:"Mozilla/5.0 (Orbita) Orbita/1.0",language:view[5],languages:[view[5]],
            platform:"Orbita",maxTouchPoints:view[3]?5:0};
    }
    scheduleLayout(!rects && scrolled);
    if (scrolled) doc.dispatchEvent(new Event("scroll",{bubbles:true}));
    if (change) {
        win.dispatchEvent(new Event("resize"));
        for(const list of Array.from(observations)) safe(()=>list._check());
    }
}
Object.assign(win, {
    setTimeout:(fn,ms,...args)=>schedule(fn,ms,false,false,args),
    setInterval:(fn,ms,...args)=>schedule(fn,ms,true,false,args),
    requestAnimationFrame:fn=>schedule(fn,16,false,true,[]),
    clearTimeout:cancel,clearInterval:cancel,cancelAnimationFrame:cancel,
    queueMicrotask:enqueueMicrotask, performance:{now:()=>now}, devicePixelRatio:1,
    URL, AbortController, AbortSignal, DOMException,
    fetch, Headers, Request, Response, XMLHttpRequest, URLSearchParams, FormData, matchMedia,
    console:{log(){},info(){},debug(){},warn(){},error(){errors++;}}
});
