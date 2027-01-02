// Network responses, input, layout and time only advance when the host
// grants a new slice. There is no loop that waits on a device here.
let now=0, serial=0, focus=null, nextLocation=null, prevented=false;
let geometry=new Map(), geometryOrigin=0, handles=new Map(), env=[];
let anchors=new Map(), levels=new Map(), paintOrder=[];
const timers=new Map(), pending=new Map(), requests=[];
const enqueueMicrotask=fn => Promise.resolve().then(fn);
// Console messages and expressions stay in this one sandbox. Never invoke
// toJSON or user getters just to display a value. No host handles, file
// access or UI commands can be represented by a console entry.
const globalEval = eval, consoleLines = [], consoleTimes = new Map();
function inspectValue(value,depth=0) {
    try {
        if(value === null) return "null";
        switch(typeof value) {
            case "string": return value.slice(0,252);
            case "bigint": return string(value).slice(0,240)+"n";
            case "symbol": return string(value).slice(0,246);
            case "function": return "ƒ()";
            case "undefined": return "undefined";
            case "object": {
                if(value instanceof Element) {
                    const name = Object.getOwnPropertyDescriptor(value,"localName")?.value;
                    return typeof name==="string" ? "<"+name.slice(0,40)+">" : "<element>";
                }
                if(value instanceof Error) {
                    const message=Object.getOwnPropertyDescriptor(value,"message")?.value;
                    return typeof message==="string"?"Error: "+message.slice(0,240):"Error";
                }
                if(value instanceof Promise) return "Promise";
                const array=Array.isArray(value);
                if(depth>0) return array?"[…]":"{…}";
                const parts=[];
                for(const key in value) {
                    if(parts.length===6){parts.push("…");break;}
                    const prop=Object.getOwnPropertyDescriptor(value,key);
                    if(prop) parts.push((array?"":key.slice(0,36)+": ")+
                        (("value" in prop)?inspectValue(prop.value,1).slice(0,60):"Getter"));
                }
                return (array?"[":"{")+parts.join(", ")+(array?"]":"}");
            }
            default:return string(value);
        }
    } catch { return "…"; }
}
function recordConsole(level,args) {
    if(consoleLines.length>=16) return;
    try {
        let line="";
        for(let i=0;i<args.length && i<12 && line.length<248;i++){
            if(i) line+=" ";
            line+=inspectValue(args[i]);
        }
        // Avoid a lone surrogate at the truncation boundary.
        if(line.length>250) line=line.slice(0,250)+"…";
        line=line.replace(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g,"�");
        consoleLines.push([level,line]);
    } catch {}
}
function inspectExpression(code,selected) {
    // Indirect eval in the inspected document's global scope only.
    // Author code already has ordinary eval, without any host privileges.
    if(typeof code!=="string" || code.length>2048) return;
    if(selected && handles.has(selected)) {
        try { Object.defineProperty(win,"$0",{value:handles.get(selected),configurable:true}); } catch {}
    }
    try {
        const result=globalEval(code);
        recordConsole(5,[result]);
    } catch(e) { recordConsole(4,[e]); }
}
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
        safe(()=>t.fn.apply(win,t.frame?[now]:t.args),3);
        if (--quota===0) break;
    }
}
// Preserve Web IDL's visible string while distinguishing an optional
// JS value that was never supplied from literal text chosen by the page.
const absentAuthorization=new WeakMap();
class Headers {
    constructor(values=[]) {
        this._m=new Map();
        for (const [k,v] of (values[Symbol.iterator]?values:Object.entries(values))) this.append(k,v);
        const missing=absentAuthorization.get(values);
        if(missing!==undefined && this._m.get("authorization")===missing)
            absentAuthorization.set(this,missing);
    }
    set(k,v) {
        const key=string(k).toLowerCase(),value=string(v);
        if (!key || /[^!#$%&'*+.^_~0-9a-z-]/.test(key) || /[\r\n\0]/.test(value))
            throw rejectedRequest(19,TypeError("Invalid HTTP header"));
        // HTTP optional whitespace is only SP / HTAB. In particular a
        // non-breaking space cannot turn a rejected field into an empty one.
        let start=0,end=value.length;
        while (start<end && (value[start]===" " || value[start]==="\t")) start++;
        while (end>start && (value[end-1]===" " || value[end-1]==="\t")) end--;
        this._m.set(key,value.slice(start,end));
        if(key==="authorization") {
            if(v===null || v===undefined) absentAuthorization.set(this,value);
            else absentAuthorization.delete(this);
        }
    }
    append(k,v) { this.set(k,this.has(k)?this.get(k)+", "+v:v); }
    forEach(fn,scope) { for(const [k,v] of this) fn.call(scope,v,k,this); }
    has(k) { return this._m.has(string(k).toLowerCase()); }
    get(k) { return this._m.get(string(k).toLowerCase()) ?? null; }
    delete(k) {
        const key=string(k).toLowerCase();
        if(key==="authorization") absentAuthorization.delete(this);
        this._m.delete(key);
    }
    entries() { return this._m.entries(); }
    keys() { return this._m.keys(); }
    values() { return this._m.values(); }
    [Symbol.iterator]() { return this.entries(); }
}
class Response {
    constructor(body=null,init={}) {
        this.status=init.status ?? 200;
        this.statusText=string(init.statusText??"");
        this.type=init.type??"default";
        this.ok=this.status>=200 && this.status<300;
        this.url=init.url || "";
        this.headers=new Headers(init.headers);
        this._body=null;
        if(body instanceof ReadableStream) {
            if(body.locked || body._used) throw TypeError("Body already used");
            this._body=body;
        } else if(body!=null) {
            this._body=memoryStream(typeof body==="string"?body:dataPart(body).slice());
        }
        if (!this.headers.has("content-type")) {
            if (typeof body==="string") this.headers.set("content-type","text/plain;charset=UTF-8");
            else if(blobBytes.has(body) && body.type) this.headers.set("content-type",body.type);
        }
    }
    get body(){return this._body;}
    get bodyUsed(){return !!this._body?._used;}
    async _collect(text,report) {
        if(!this.body) return text?"":new Uint8Array();
        if(this.bodyUsed || this.body.locked) throw TypeError("Already read");
        const chunks=[],decoder=text?new TextDecoder():null,reader=this.body.getReader();
        let size=0;
        try{
            for(;;) {
                const item=await reader.read();
                if(item.done) break;
                if(!(item.value instanceof Uint8Array)) throw TypeError("Expected bytes");
                size+=item.value.byteLength;
                if(size>2*1024*1024 || chunks.length>=128) throw RangeError("Response limit");
                chunks.push(text?decoder.decode(item.value,{stream:true}):item.value);
                if(report) report(size);
            }
        }catch(e) {
            try{ await reader.cancel(e); }catch(_){}
            throw e;
        }finally{reader.releaseLock();}
        if(text) return chunks.join("")+decoder.decode();
        if(chunks.length===1 && chunks[0].byteLength===chunks[0].buffer.byteLength) return chunks[0];
        const output=new Uint8Array(size);
        let at=0;
        for(const bytes of chunks) {output.set(bytes,at);at+=bytes.length;}
        return output;
    }
    text(){return this._collect(true);}
    bytes(){return this._collect(false);}
    async arrayBuffer() { return (await this.bytes()).buffer; }
    async blob() {
        const value=new Blob([],{type:this.headers.get("content-type")??""});
        blobBytes.set(value,await this.bytes());
        return value;
    }
    async json() { return JSON.parse(await this.text()); }
    clone() {
        if(this.bodyUsed || this.body?.locked) throw TypeError("Already read");
        let copy=null;
        if(this.body) [this._body,copy]=this.body.tee();
        return new Response(copy,this);
    }
    static json(data,init={}) {
        const body=JSON.stringify(data);
        if (body===undefined) throw TypeError("Value is not JSON");
        const headers=new Headers(init.headers);
        if(!headers.has("content-type")) headers.set("content-type","application/json");
        return new Response(body,{...init,headers});
    }
}
// Reading the optional stream never replaces the private body snapshot.
// Text stays a string. Buffer sources are copied at Request construction,
// before the page can reuse or detach the backing store.
const wellFormedRequest=Function.call.bind(String.prototype.toWellFormed);
function checkedRequestText(value) {
    // At most three UTF-8 bytes per UTF-16 code unit. For larger bodies
    // V8 counts the actual bytes without materializing an escaped string.
    // Normalize lone surrogates once so the reader and wire bytes agree.
    const raw=string(value);
    if(raw.length<=12288) {
        const body=wellFormedRequest(raw);
        if(body.length<=4096) return body;
        const bytes=codec(7,body)??encodeBytes(body).length;
        if(bytes>=body.length && bytes<=12288) return body;
    }
    throw rejectedRequest(8,RangeError("Request body too large"));
}
const requestBodies=new WeakMap(),copyRequestBody=Symbol();
const collectRequestBody=Response.prototype._collect;
function bodyInfo(owner) {
    const info=requestBodies.get(owner);
    if(!info) throw TypeError("Illegal invocation");
    return info;
}
function bodyRead(info) {
    return info.used || disturbedStreams.has(info.stream);
}
function checkRequestBody(info) {
    if(bodyRead(info) || info.stream?.locked) throw TypeError("Already read");
}
function lockTransferred(stream) {
    // Keep the reader attached. A transferred body is disturbed and locked.
    stream.getReader().cancel().catch(()=>{});
}
function transferRequestBody(info) {
    checkRequestBody(info);
    if(info.text===null) return;
    info.used=true;
    if(info.stream) lockTransferred(info.stream);
}
function requestStream(info) {
    if(info.text===null) return null;
    if(!info.stream) {
        info.stream=memoryStream(info.text);
        if(info.used) lockTransferred(info.stream);
    }
    return info.stream;
}
async function readRequestBody(owner,text) {
    const info=bodyInfo(owner);
    return collectRequestBody.call({body:requestStream(info),bodyUsed:bodyRead(info)},text);
}
class Request {
    constructor(resource, init={}, copy) {
        if(requestCounters) countRequest(2);
        const raw=string(resource?.url ?? resource);
        const local=/^[\x00-\x20]*blob:/i.test(raw);
        const target=URL.parse(local?raw.trim():raw,doc.baseURI);
        this.url=target?.href ?? raw;
        const file=local?localFileRequest(this.url,requestBodies.get(resource)?.file):undefined;
        this.method=string(init.method ?? resource?.method ?? "GET").toUpperCase();
        this.headers=new Headers(init.headers ?? resource?.headers);
        const original=requestBodies.get(resource),replacement=init.body;
        let body=replacement ?? (original?original.text:resource?.body ?? null);
        this.signal=init.signal ?? resource?.signal ?? null;
        const cancellation=this.signal===null?null:signalState(this.signal);
        this.credentials=init.credentials??resource?.credentials??"same-origin";
        this.mode=init.mode??resource?.mode??"cors";
        const foreign=!!target && target.origin!==doc.location.origin;
        // With no ambient credentials the two policies have the same
        // effect on a local web request. Never grant CORS for "include":
        // even if URL or headers change, native admission checks it again.
        const localOnly=this.credentials==="include" && !foreign &&
            (target?.protocol==="https:" || target?.protocol==="http:" ||
                (target?.protocol==="blob:" && !!file));
        if((!localOnly && !["omit","same-origin"].includes(this.credentials)) ||
            !["cors","same-origin"].includes(this.mode))
            throw rejectedRequest(3,TypeError("Unsupported fetch policy"));
        if (this.url.length>2048 || !["GET","POST"].includes(this.method))
            throw rejectedRequest(4,TypeError("Unsupported request"));
        if (this.method==="GET") {
            if (body!==null) throw rejectedRequest(7,TypeError("GET has no request body"));
        } else {
            const reused=original && replacement==null && original.text!==null;
            const encoded=body instanceof URLSearchParams && !(body instanceof FormData);
            const blob=blobBytes.get(body);
            if(blob || ArrayBuffer.isView(body) || body instanceof ArrayBuffer) {
                if(!reused) {
                    const view=blob??webView(body);
                    if(!(view.buffer instanceof ArrayBuffer)) throw rejectedRequest(7,TypeError("Shared buffer"));
                    if(view.byteLength>12288) throw rejectedRequest(8,RangeError("Request body too large"));
                    if(blob && !this.headers.has("content-type") && body.type) this.headers.set("content-type",body.type);
                    body=new Uint8Array(view);
                }
            } else {
                if(!encoded && body!==null && typeof body!=="string")
                    throw rejectedRequest(7,TypeError("Unsupported request body"));
                if(!this.headers.has("content-type")) this.headers.set("content-type",encoded?
                    "application/x-www-form-urlencoded;charset=UTF-8":"text/plain;charset=UTF-8");
                if(!reused) body=checkedRequestText(body??"");
            }
        }
        if(original && replacement==null && copy!==copyRequestBody) transferRequestBody(original);
        const cors=this.mode==="cors" && !localOnly;
        const secure=target?.protocol==="https:" && doc.location.origin.startsWith("https://");
        requestBodies.set(this,{text:body,stream:null,used:false,foreign,cors,cancellation,secure,file});
    }
    get body(){return requestStream(bodyInfo(this));}
    get bodyUsed(){return bodyRead(bodyInfo(this));}
    text(){return readRequestBody(this,true);}
    bytes(){return readRequestBody(this,false);}
    async arrayBuffer(){return (await this.bytes()).buffer;}
    async blob() {
        const value=new Blob([],{type:this.headers.get("content-type")??""});
        blobBytes.set(value,await this.bytes());
        return value;
    }
    async json(){return JSON.parse(await this.text());}
    async formData() {
        const type=this.headers.get("content-type")?.split(";",1)[0].trim().toLowerCase();
        const text=await this.text();
        if(type!=="application/x-www-form-urlencoded") throw TypeError("Unsupported form");
        const result=new FormData();
        for(const [key,value] of new URLSearchParams("?"+text)) result.append(key,value);
        return result;
    }
    clone() {
        checkRequestBody(bodyInfo(this));
        return new Request(this,{},copyRequestBody);
    }
}
Object.defineProperty(Request.prototype,Symbol.toStringTag,{value:"Request",configurable:true});
// Preparing and cloning a Request does not grant transport rights. Validate
// a new header snapshot for every dispatch, including edits and overrides.
// Reject ordinary mistakes locally, before queuing an operation or consuming
// the body. The native FetchHeaders parser enforces these rules independently.
function authorizationRefusal(value,req) {
    if(!bodyInfo(req).secure) return 6;
    if(value.length>768) return 3;
    // Do not convert a missing JS credential into a token or a retry.
    // The observer sees only a category, never a field or token value.
    if(value==="undefined" || value==="null") return 4;
    if(/^(?:Bearer|OAuth)$/i.test(value)) return 7;
    return /^(?:Bearer|OAuth) +[a-z0-9._~+\/-]+=*$/i.test(value)?0:1;
}
// Only a value explicitly supplied by the script is eligible. Never
// source identity from hardware, cookies, storage, or a previous request.
function pageId(name) {
    return name==="device-id" || name==="x-device-id" || name==="client-session-id";
}
function requestField(name,value) {
    if(!value || value.length>128 || /[^ -~]/.test(value)) return false;
    const weight=/^(?:0(?:\.[0-9]{0,3})?|1(?:\.0{0,3})?)$/;
    const token=/^[!#$%&'*+.^_|~A-Za-z0-9-]+$/;
    const language=/^[A-Za-z]{2,3}(?:-[A-Za-z0-9]{1,8})*$/;
    switch(name) {
        case "accept":
            return value.split(",").every(part=>{
                const [media,...params]=part.split(";").map(s=>s.trim());
                const [type,sub,...rest]=media.split("/");
                return sub && !rest.length && token.test(type) && token.test(sub) &&
                    (type!=="*" || sub==="*") && params.every(pair=>{
                        const [k,v,...extra]=pair.split("=");
                        return v && !extra.length && token.test(k) &&
                            (k.toLowerCase()==="q"?weight:token).test(v);
                    });
            });
        case "accept-language":
            return value.split(",").every(s=>{
                const [tag,q,...extra]=s.split(";").map(v=>v.trim());
                return !extra.length && (tag==="*" || language.test(tag)) &&
                    (q===undefined || (/^[qQ]=/.test(q) && weight.test(q.slice(2))));
            });
        case "content-language":return value.split(",").every(v=>language.test(v.trim()));
        case "cache-control": {
            // Headers.append joins values with commas. Accept at most one
            // occurrence of each of the three existing cache directives.
            let seen=0;
            for(const part of value.split(",")) {
                const key=part.trim().toLowerCase();
                const bit=key==="no-cache"?1:key==="no-store"?2:key==="max-age=0"?4:0;
                if(!bit || (seen&bit)) return false;
                seen|=bit;
            }
            return true;
        }
        case "pragma":return value.toLowerCase()==="no-cache";
        case "device-id":case "x-device-id":case "client-session-id":
        case "client-id":case "client-version":case "x-api-version":
        case "x-client-id":case "x-client-version":case "x-request-id":case "x-requested-with":
            return /^[a-zA-Z0-9._-]+$/.test(value);
        default:return false;
    }
}
function requestPayload(req) {
    let range=null,kind=null,fields=null,bytes=0;
    for(const [name,value] of req.headers) {
        if(name==="accept" && value==="*/*") continue;
        // No ambient credentials or authorization retries. Only a genuine
        // nullish JS input may omit its placeholder on an HTTPS request.
        if(name==="authorization" && (value==="" ||
            (bodyInfo(req).secure && (value==="undefined" || value==="null") &&
             absentAuthorization.get(req.headers)===value))) continue;
        // Elide a restatement of the default. Native code limits an
        // anonymous language override to the primary subtag too.
        if(name==="accept-language") {
            const primary=languages[languages.length-1];
            const normal=bodyInfo(req).foreign || languages.length===1?
                primary:languages[0]+","+primary+";q=0.9";
            if(value===normal) continue;
        }
        if(name==="range" && req.method==="GET") {
            const m=/^bytes=(\d+)-(\d*)$/i.exec(value);
            if(!m || value.length>128 || !Number.isSafeInteger(+m[1]) ||
                (m[2] && (!Number.isSafeInteger(+m[2]) || +m[2]<+m[1])))
                throw rejectedHeader(name,TypeError("Invalid byte range"));
            range=value;
        } else if(name==="content-type" && req.method==="POST") {
            kind=value;
        } else {
            // Record the branch that actually denied this request. Do not
            // inspect subsequent names or re-read any value for diagnostics.
            const invalid=name==="authorization"?authorizationRefusal(value,req):
                pageId(name) && !bodyInfo(req).secure?6:
                requestField(name,value)?0:(name==="range" || name==="content-type"?4:1);
            const denied=invalid || (fields && fields.length>=8?2:(bytes+=name.length+value.length+4)>768?3:0);
            if(denied) throw rejectedHeader(name,TypeError("Unsupported request header"),denied);
            (fields??=[]).push([name,value]);
        }
    }
    if(req.method==="POST") {
        const body=bodyInfo(req).text, binary=typeof body!=="string";
        const allowed=kind===null?binary:kind.length<=96 && (
            /^(text\/plain|application\/json|application\/x-www-form-urlencoded)(\s*;\s*charset\s*=\s*utf-8)?$/i.test(kind) ||
            /^application\/(octet-stream|protobuf|x-protobuf)$/i.test(kind));
        if(!allowed) throw rejectedRequest(6,TypeError("Unsupported request media type"));
        // The one-string tuple distinguishes bytes from literal Base64 text.
        return [kind,binary?[body.length?codec(6,body):""]:body,fields];
    }
    if(fields) return [range,null,fields];
    const cors=bodyInfo(req).cors;
    return range!==null || cors?[range,cors]:null;
}
function fetch(resource, init={}) {
    if(requestCounters) countRequest(0);
    return new Promise((resolve,reject)=>{
        const req=new Request(resource,init,copyRequestBody);
        const info=bodyInfo(req), signal=info.cancellation;
        // Blob reads never reserve a native ID, send headers or queue I/O,
        // including invalid, revoked, foreign and MediaSource addresses.
        if(info.file!==undefined) return resolve(localFileResponse(req,info.file,signal));
        const payload=requestPayload(req);
        if (pending.size>=16 || requests.length>=16) {
            noteRequest(29,"request queue full");
            throw rejectedRequest(9,TypeError("Request limit"));
        }
        const original=requestBodies.get(resource);
        if(original) {
            try {transferRequestBody(original);}
            catch(error) {throw rejectedRequest(10,error);}
        }
        // Use private abort algorithms, never a page-supplied event
        // method while delivering a native response or removing a hook.
        if(signal?.aborted) throw signal.reason;
        const id=++serial;
        const stop=()=>{
            if (!pending.delete(id)) return;
            const index=requests.findIndex(row=>row[0]===id);
            if(index!==-1) requests.splice(index,1);
            else requests.push([id]);
            reject(signal.reason);
        };
        signal?.steps.set(stop,stop);
        pending.set(id,{resolve,reject,signal,stop});
        const args=[id,req.url];
        if(payload) args.push(payload[0],payload[1]);
        // Never put a page-provided Origin or preflight decision on the wire.
        // A six-field operation includes policy plus typed name/value pairs.
        const cors=info.cors && (req.method==="GET" || info.foreign);
        if(payload?.length===3 && payload[2]) args.push(cors,payload[2]);
        else if(req.method==="POST" && cors) args.push(true);
        requests.push(args);
        if(requestCounters) countRequest(11);
    });
}
const receiving=new Map();
function deferredBody(id,signal,total) {
    let controller,resolve,left=total;
    const clear=()=>{
        receiving.delete(id);
        signal?.steps.delete(stop);
        resolve?.();
        resolve=null;
    };
    const stop=()=>{
        if(!receiving.has(id)) return;
        if(signal?.aborted) controller.error(signal.reason);
        const i=requests.findIndex(row=>row[0]===id);
        if(i>=0) requests.splice(i,1);
        if(requests.length<32) requests.push([id]);
        clear();
    };
    const accept=(status,data)=>{
        try {
            if(!resolve || !status) throw TypeError("Network error");
            const buf=base64(data,5);
            if(!buf.length || buf.length>left) throw TypeError("Truncated response");
            left-=buf.length;
            controller.enqueue(buf);
            if(!left) {controller.close();clear();}
            else {resolve();resolve=null;}
        } catch(e){controller.error(e);stop();}
    };
    return new ReadableStream({
        type:"bytes",
        start(c) {
            controller=c;
            receiving.set(id,accept);
            signal?.steps.set(stop,stop);
            if(signal?.aborted) stop();
        },
        pull() {
            if(!receiving.has(id)) return;
            if(requests.length>=16) {stop();throw rejectedRequest(9,TypeError("Request limit"));}
            requests.push([id,false]);
            return new Promise(done=>{resolve=done;});
        },
        cancel:stop
    });
}
function receive([id,status,url,mime,text,binary=false,range=null,total=null,foreign=false,wire=null]) {
    const p=pending.get(id);
    if(!p) {receiving.get(id)?.(status,text);return;}
    pending.delete(id);
    p.signal?.steps.delete(p.stop);
    if (!status) return p.reject(TypeError("Network error"));
    try {
        const headers={"content-type":mime};
        if(range) headers["content-range"]=range;
        if(wire!=null) headers["content-length"]=string(wire);
        const data=status===204 || status===304?null:
            total>0 && text===""?deferredBody(id,p.signal,total):
            binary?base64(text,5):text;
        p.resolve(new Response(data,{status,url,headers,type:foreign?"cors":"basic"}));
    } catch(e) { p.reject(e); }
}
class XMLHttpRequest extends EventTarget {
    constructor() { super(); this.readyState=0; this.status=0; this.responseText=""; this.responseType=""; }
    _ready(n) { this.readyState=n; this.dispatchEvent(new Event("readystatechange")); }
    open(method,url,async=true) {
        const verb=string(method).toUpperCase();
        if (!async || !["GET","POST"].includes(verb)) throw rejectedRequest(12,Error("NotSupportedError"));
        this._run?.controller.abort();
        this._run={method:verb,headers:new Headers(),sent:false,controller:new AbortController()};
        this._url=string(url); this.status=0; this._headers=null;
        this.response=null; this.responseText=""; this.responseURL="";
        this._ready(1);
    }
    setRequestHeader(k,v) {
        if (!this._run || this._run.sent) throw rejectedRequest(13,Error("InvalidStateError"));
        this._run.headers.append(k,v);
    }
    send(data=null) {
        const run=this._run;
        if (!run || run.sent || this.readyState!==1) throw rejectedRequest(13,Error("InvalidStateError"));
        if(requestCounters) countRequest(1);
        run.sent=true;
        this.dispatchEvent(new Event("loadstart"));
        fetch(this._url,{credentials:this.withCredentials?"include":"same-origin",method:run.method,headers:run.headers,signal:run.controller.signal,body:run.method==="GET"?null:data})
          .then(async response=>{
            if (this._run!==run) return;
            this.status=response.status; this.responseURL=response.url; this._headers=response.headers;
            this._ready(2);
            if(this._run!==run) return;
            this._ready(3);
            const kind=this.responseType;
            const total=Number(response.headers.get("content-length"));
            const data=await response._collect(kind!=="arraybuffer" && kind!=="blob",loaded=>{
                if(this._run!==run) return;
                const event=new Event("progress");
                Object.assign(event,{lengthComputable:total>0 && total>=loaded,loaded,total:Math.max(total,0)});
                this.dispatchEvent(event);
            });
            let body=data;
            if(kind==="arraybuffer") body=data.buffer;
            if(kind==="blob"){
                body=new Blob([],{type:this._headers.get("content-type")??""});
                blobBytes.set(body,data);
            }
            if (this._run!==run) return;
            this.responseText=typeof body==="string"?body:"";
            this.response=kind==="json"?safe(()=>JSON.parse(body))??null:body;
            this._ready(4); this.dispatchEvent(new Event("load"));
        }).catch(()=>{
            if (this._run!==run) return;
            this.status=0; this._headers=null; this.response=null; this.responseText="";
            this._ready(4); this.dispatchEvent(new Event("error"));
        }).finally(()=>{if(this._run===run)this.dispatchEvent(new Event("loadend"));});
    }
    getAllResponseHeaders() {
        return this._headers?Array.from(this._headers,([k,v])=>k+": "+v+"\r\n").join(""):"";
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
        // A subclass may override append() and use private fields that
        // are only initialized after super() returns. Populate the list
        // directly, without a virtual call or a premature URL update.
        const items=this._items=[];
        if (src==null) return;
        if (typeof src!=="object" && typeof src!=="function") {
            for (const p of string(src).replace(/^\?/,"").split("&")) if (p) {
                const split=p.indexOf("=");
                items.push([formDecode(split<0?p:p.slice(0,split)),
                    split<0?"":formDecode(p.slice(split+1))]);
            }
        } else if (src[Symbol.iterator]!=null) {
            for (const pair of src) {
                if (pair==null || typeof pair[Symbol.iterator]!=="function")
                    throw new TypeError("Expected a pair");
                const values=Array.from(pair);
                if (values.length!==2) throw new TypeError("Expected a pair");
                items.push([string(values[0]),string(values[1])]);
            }
        } else for (const [k,v] of Object.entries(src)) items.push([k,string(v)]);
    }
    get size() { return this._items.length; }
    append(k,v) { this._items.push([string(k),string(v)]); this._change?.(); }
    delete(k,v) {
        const name=string(k),value=v===undefined?undefined:string(v);
        this._items=this._items.filter(([key,item])=>key!==name || value!==undefined && item!==value);
        this._change?.();
    }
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
    has(k,v) {
        const name=string(k),value=v===undefined?undefined:string(v);
        return this._items.some(([key,item])=>key===name && (value===undefined || item===value));
    }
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
function exposeInterface(type,members) {
    if(members) Object.defineProperties(type.prototype,Object.getOwnPropertyDescriptors(members));
    Object.defineProperty(type.prototype,Symbol.toStringTag,{value:type.name,configurable:true});
    Object.defineProperty(win,type.name,{value:type,writable:true,configurable:true});
}
function checkReceiver(receiver,expected) {
    if(receiver!==expected) throw TypeError("Illegal invocation");
}
// The document has no ancestor windows or inline PDF viewer. Its empty
// collections still have indexed property rules and Web IDL conversions.
function installEmptyCollections(navigator,location) {
    class Navigator { constructor(){throw TypeError("Illegal constructor");} }
    class PluginArray { constructor(){throw TypeError("Illegal constructor");} }
    class MimeTypeArray { constructor(){throw TypeError("Illegal constructor");} }
    class DOMStringList { constructor(){throw TypeError("Illegal constructor");} }
    const indexed={
        preventExtensions(){return false;},
        defineProperty(target,key,descriptor) {
            // No indexed setter. Non-index expandos remain ordinary properties.
            if(typeof key==="string" && key!=="4294967295" && String(key>>>0)===key) return false;
            return Reflect.defineProperty(target,key,descriptor);
        }
    };
    function collection(type) {
        const list=new Proxy(Object.create(type.prototype),indexed);
        const members={
            get length(){checkReceiver(this,list);return 0;},
            item(index) {
                checkReceiver(this,list);
                if(!arguments.length) throw TypeError("Missing index");
                void (index>>>0);
                return null;
            }
        };
        if(type===DOMStringList) Object.assign(members,{
            contains(value) {
                checkReceiver(this,list);
                if(!arguments.length) throw TypeError("Missing string");
                void `${value}`;
                return false;
            }
        });
        else Object.assign(members,{
            namedItem(name) {
                checkReceiver(this,list);
                if(!arguments.length) throw TypeError("Missing name");
                void `${name}`;
                return null;
            }
        });
        if(type===PluginArray) Object.assign(members,{refresh(){checkReceiver(this,list);}});
        exposeInterface(type,members);
        Object.defineProperty(type.prototype,Symbol.iterator,{
            value:Array.prototype.values,writable:true,configurable:true
        });
        return list;
    }
    const ancestors=collection(DOMStringList);
    Object.defineProperty(location,"ancestorOrigins",{
        get(){checkReceiver(this,location);return ancestors;},enumerable:true
    });
    const plugins=collection(PluginArray),mimeTypes=collection(MimeTypeArray);
    exposeInterface(Navigator,{
        get plugins(){checkReceiver(this,navigator);return plugins;},
        get mimeTypes(){checkReceiver(this,navigator);return mimeTypes;},
        get pdfViewerEnabled(){checkReceiver(this,navigator);return false;}
    });
    Object.setPrototypeOf(navigator,Navigator.prototype);
}
// One navigator per global. A resize or language change updates its backing
// state, not the identity observed by libraries that cache navigator.
let languages, handset=false;
const brands=Object.freeze([Object.freeze({brand:"Orbita",version:"1"})]);
const hints=Object.freeze({
    brands,
    get mobile(){return handset;},
    platform:"Orbita",
    toJSON(){return {brands,mobile:handset,platform:"Orbita"};},
    // No device model, architecture, build id or hardware identifiers.
    async getHighEntropyValues(keys) {
        if (!Array.isArray(keys)) throw new TypeError("Expected hints");
        return this.toJSON();
    }
});
function setClient(view) {
    const first=!languages;
    const lang=view[5] || "en", region=view[11];
    const primary=region ? lang+"-"+region : lang;
    handset=!!view[3];
    const changed=first || languages[0]!==primary;
    if (changed) {
        languages=Object.freeze(region?[primary,lang]:[lang]);
    }
    if (first) {
        const secure=installCrypto(win,DOMException,win.location);
        const navigator={
            get userAgent(){return "Mozilla/5.0 (Orbita OS; "+(handset?"Mobile":"Desktop")+") OrbitaWeb/1.0 Orbita/1.0";},
            get appVersion(){return this.userAgent.slice(8);},
            get language(){return languages[0];},
            get languages(){return languages;},
            get maxTouchPoints(){return handset?5:0;},
            platform:"Orbita",appCodeName:"Mozilla",appName:"Netscape",product:"Gecko",
            vendor:"Orbita",cookieEnabled:false,hardwareConcurrency:1,
            javaEnabled(){return false;}
        };
        installEmptyCollections(navigator,win.location);
        installMediaCapabilities(navigator,secure);
        if(secure) Object.defineProperty(navigator,"userAgentData",{value:hints,enumerable:true});
        if(secure && win.location.protocol==="https:")
            Object.defineProperty(navigator,"mediaDevices",{value:cameraDevices,enumerable:true});
        Object.defineProperty(win,"navigator",{value:navigator,enumerable:true});
    } else if(changed) win.dispatchEvent(new Event("languagechange"));
}
function resize(view, rects) {
    const change=env.length && env.slice(0,7).some((n,i)=>i!==5 && n!==view[i]);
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
    setClient(view);
    scheduleLayout(!rects && scrolled);
    if (scrolled) doc.dispatchEvent(new Event("scroll",{bubbles:true}));
    if (change) {
        win.dispatchEvent(new Event("resize"));
        for(const list of Array.from(observations)) safe(()=>list._check(),5);
    }
}
Object.assign(win, {
    setTimeout:(fn,ms,...args)=>schedule(fn,ms,false,false,args),
    setInterval:(fn,ms,...args)=>schedule(fn,ms,true,false,args),
    requestAnimationFrame:fn=>schedule(fn,16,false,true,[]),
    clearTimeout:cancel,clearInterval:cancel,cancelAnimationFrame:cancel,
    queueMicrotask:enqueueMicrotask, devicePixelRatio:1,
    URL, AbortController, AbortSignal, DOMException,
    fetch, Headers, Request, Response, XMLHttpRequest, URLSearchParams, FormData, matchMedia,
    alert(message=""){recordConsole(7,[String(message)]);},
    console:{
        log(...a){recordConsole(0,a);},info(...a){recordConsole(1,a);},
        debug(...a){recordConsole(2,a);},warn(...a){recordConsole(3,a);},
        error(...a){reportDomFailure(0);recordConsole(4,a);},dir(value){recordConsole(0,[value]);},
        clear(){consoleLines.length=queuedNotes=0;recordConsole(6,[]);},
        assert(ok,...a){if(!ok){reportDomFailure(1);recordConsole(4,["Assertion failed",...a]);}},
        time(id="default"){if(consoleTimes.size<16) consoleTimes.set(string(id).slice(0,48),now);},
        timeEnd(id="default"){
            id=string(id).slice(0,48);
            if(consoleTimes.has(id)){
                recordConsole(1,[id,(now-consoleTimes.get(id))+" ms"]);
                consoleTimes.delete(id);
            }
        }
    }
});
