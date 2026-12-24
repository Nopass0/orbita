// Network responses, input, layout and time only advance when the host
// grants a new slice. There is no loop that waits on a device here.
let now=0, serial=0, focus=null, nextLocation=null, prevented=false;
let geometry=new Map(), handles=new Map(), env=[];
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
    set(k,v) { this._m.set(string(k).toLowerCase(),string(v)); }
    has(k) { return this._m.has(string(k).toLowerCase()); }
    get(k) { return this._m.get(string(k).toLowerCase()) ?? null; }
    delete(k) { this._m.delete(string(k).toLowerCase()); }
    entries() { return this._m.entries(); }
    keys() { return this._m.keys(); }
    values() { return this._m.values(); }
    [Symbol.iterator]() { return this.entries(); }
}
class Response {
    constructor(body="",init={}) {
        this.status=init.status ?? 200;
        this.ok=this.status>=200 && this.status<300;
        this.url=init.url || "";
        this.headers=new Headers(init.headers);
        this.bodyUsed=false;
        this._text=body;
    }
    async text() {
        if (this.bodyUsed) throw TypeError("Already read");
        this.bodyUsed=true;
        return this._text;
    }
    async json() { return JSON.parse(await this.text()); }
    clone() {
        if (this.bodyUsed) throw TypeError("Already read");
        return new Response(this._text,this);
    }
}
function fetch(resource, init={}) {
    return new Promise((resolve,reject)=>{
        const path=string(resource?.url ?? resource);
        if (string(init.method ?? resource?.method ?? "GET").toUpperCase() !== "GET" ||
            init.body != null || init.headers && Array.from(new Headers(init.headers)).length ||
            pending.size >= 16 || path.length > 2048)
            throw TypeError("Unsupported request");
        const id=++serial;
        pending.set(id,{resolve,reject});
        requests.push([id,path]);
    });
}
function receive([id,status,url,mime,text]) {
    const p=pending.get(id);
    if (!p) return;
    pending.delete(id);
    if (status) p.resolve(new Response(text,{status,url,headers:{"content-type":mime}}));
    else p.reject(TypeError("Network error"));
}
class XMLHttpRequest extends EventTarget {
    constructor() { super(); this.readyState=0; this.status=0; this.responseText=""; this.responseType=""; }
    _ready(n) { this.readyState=n; this.dispatchEvent(new Event("readystatechange")); }
    open(method,url,async=true) {
        if (!async || method.toUpperCase()!=="GET") throw Error("NotSupportedError");
        this._url=url; this._ready(1);
    }
    send(data) {
        if (data != null || this.readyState !== 1) throw Error("InvalidStateError");
        this._aborted=false;
        fetch(this._url).then(async response=>{
            if (this._aborted) return;
            this.status=response.status; this.responseURL=response.url; this._headers=response.headers;
            this._ready(2); this._ready(3);
            this.responseText=await response.text();
            this.response=this.responseType==="json"?safe(()=>JSON.parse(this.responseText))??null:this.responseText;
            this._ready(4); this.dispatchEvent(new Event("load"));
        },()=>{
            if (this._aborted) return;
            this._ready(4); this.dispatchEvent(new Event("error"));
        }).finally(()=>{if(!this._aborted)this.dispatchEvent(new Event("loadend"));});
    }
    getResponseHeader(k) { return this._headers?.get(k) ?? null; }
    abort() {
        this._aborted=true; this.status=0; this._ready(0);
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
    append(k,v) { this._items.push([string(k),string(v)]); }
    delete(k) { this._items=this._items.filter(([key])=>key!==string(k)); }
    set(k,v) { this.delete(k); this.append(k,v); }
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
    const change = env.length && env.some((n,i)=>n!==view[i]);
    env=view;
    geometry=new Map(rects);
    win.innerWidth=view[0]; win.innerHeight=view[1];
    win.outerWidth=view[0]; win.outerHeight=view[1];
    win.screen={width:view[0],height:view[1],availWidth:view[0],availHeight:view[1]};
    win.navigator={userAgent:"Mozilla/5.0 (Orbita) Orbita/1.0",language:view[5],languages:[view[5]],
        platform:"Orbita",maxTouchPoints:view[3]?5:0};
    if (change) win.dispatchEvent(new Event("resize"));
}
function matchMedia(q) {
    q=string(q);
    const result=new EventTarget();
    result.media=q;
    result.matches=q.split(",").some(group=>group.toLowerCase().split(/\s+and\s+/).every(part=>{
        const match=/\(\s*([\w-]+)\s*:\s*([\w.-]+)\s*\)/.exec(part);
        if (!match) return /^(all|screen)$/.test(part.trim());
        const [,key,v]=match;
        if (key==="prefers-color-scheme") return (env[2]?"dark":"light")===v;
        if (key==="prefers-reduced-motion") return (env[4]?"reduce":"no-preference")===v;
        if (key==="pointer") return (env[3]?"coarse":"fine")===v;
        if (key==="orientation") return (env[0]>env[1]?"landscape":"portrait")===v;
        if (/^(min|max)-(width|height)$/.test(key)) {
            const n=env[key.endsWith("width")?0:1];
            return key.startsWith("min")?n>=parseFloat(v):n<=parseFloat(v);
        }
        return false;
    }));
    return result;
}
function address(href) {
    const [_,protocol,host,pathname,search,hash]=/^(\w+:)\/\/([^/?#]+)([^?#]*)(\?[^#]*)?(#.*)?$/.exec(href) || [];
    const go=v=>{nextLocation=string(v);};
    let current=protocol?href:"about:blank";
    const location={
        protocol:protocol||"about:",host:host||"",hostname:host?.replace(/:\d+$/,"")||"",
        origin:protocol?protocol+"//"+host:"null",port:host?.match(/:(\d+)$/)?.[1]||"",
        pathname:pathname||"/",search:search||"",hash:hash||"",
        get href(){return current;},set href(v){go(v);},assign:go,replace:go,toString:()=>current
    };
    for (const target of [win,doc]) Object.defineProperty(target,"location",{get:()=>location,set:go});
    win.origin=location.origin;
}
Object.assign(win, {
    setTimeout:(fn,ms,...args)=>schedule(fn,ms,false,false,args),
    setInterval:(fn,ms,...args)=>schedule(fn,ms,true,false,args),
    requestAnimationFrame:fn=>schedule(fn,16,false,true,[]),
    clearTimeout:cancel,clearInterval:cancel,cancelAnimationFrame:cancel,
    queueMicrotask:enqueueMicrotask, performance:{now:()=>now}, devicePixelRatio:1,
    fetch, Headers, Response, XMLHttpRequest, URLSearchParams, FormData, matchMedia,
    console:{log(){},info(){},debug(){},warn(){},error(){errors++;}}
});
