// URL normalization is a pure use of the native parser. Scripts may
// construct cross-origin hyperlinks without gaining the right to fetch them.
const parseURL=win.__orbitaURL;
delete win.__orbitaURL;
// Non-special addresses are plain data for client routers. They have no
// network origin, and no scheme here is a document navigation capability.
const nonApplicationScheme=/^(?:https?|ftp|wss?|file|blob|data|about|javascript|vbscript|orbita):/i;
const applicationScheme=/^[a-z][a-z0-9+.-]*:/i;
const applicationParts=/^([a-z][a-z0-9+.-]*:)(?:\/\/([a-z0-9._~-]*(?::\d+)?)(?=\/|\?|$)|(?!\/\/))([^?]*)(\?.*)?$/i;
function applicationURL(target,base,fragment) {
    if(target.length>2048 || base.length>2048 || nonApplicationScheme.test(target)) return null;
    if(!applicationScheme.test(target)) {
        if(!base || nonApplicationScheme.test(base)) return null;
        const parent=applicationParts.exec(base.split("#",1)[0]);
        if(!parent) return null;
        const [,protocol,host,pathname,search=""]=parent;
        if(host===undefined && !pathname.startsWith("/") && (target || !fragment)) return null;
        if(target.startsWith("//")) target=protocol+target;
        else {
            const path=!target ? pathname+search : target[0]==="?" ? pathname+target :
                target[0]==="/" ? target : (pathname.slice(0,pathname.lastIndexOf("/")+1)||"/")+target;
            target=protocol+(host===undefined?"":"//"+host)+path;
        }
    }
    if(target.length>2048 || /[\x00-\x1f\x7f\\]/.test(target)) return null;
    const match=applicationParts.exec(target);
    if(!match) return null;
    const [,protocol,host="",pathname,search=""]=match;
    if(host.startsWith(":")) return null;
    const port=host.match(/:(\d+)$/);
    if(port && Number(port[1])>65535) return null;
    const authority=port?host.slice(0,-port[1].length)+Number(port[1]):host;
    const encode=s=>s.replace(/[ "<>]/g,c=>"%"+c.charCodeAt(0).toString(16).toUpperCase());
    let path=pathname;
    if(path.startsWith("/")) {
        const parts=[],segments=path.slice(1).split("/");
        for(let i=0;i<segments.length;i++) {
            const key=segments[i].replace(/%2e/gi,".");
            if(key==="." || key==="..") {
                if(key==="..") parts.pop();
                if(i+1===segments.length) parts.push("");
            } else parts.push(segments[i]);
        }
        path="/"+encode(parts.join("/"));
    }
    return [null,protocol.toLowerCase(),authority,path,encode(search),match[2]===undefined];
}

const webParts=/^((?:https?|wss?):)\/\/([^/?#]+)([^?#]*)(\?[^#]*)?$/;
class URL {
    constructor(value,base) { this._parse(value,base); }
    _parse(value,base) {
        const raw=string(value), index=raw.indexOf("#");
        const target=index<0?raw:raw.slice(0,index);
        const origin=base===undefined?"":string(base);
        const local=target.startsWith("blob:") || (!target && index>=0 && origin.startsWith("blob:"));
        const app=local?mediaObjectAddress(target,origin):applicationURL(target,origin,index>=0);
        if(local && !app) throw TypeError("Invalid media URL");
        // Keep native URL validation on every web input. Most addresses
        // are only compared, so split fields and query pairs on demand.
        // WS and WSS have the same URL grammar and default ports as HTTP
        // and HTTPS. Keep their schemes distinct after native validation.
        const socket=/^wss?:/i.test(target) ||
            (!applicationScheme.test(target) && /^wss?:/i.test(origin));
        if(app) this._address=app[1]+(app[5]?"":"//"+app[2])+app[3]+app[4];
        else if(socket || /^wss?:/i.test(origin)) {
            const http=s=>s.replace(/^ws(s?):/i,"http$1:");
            const canonical=parseURL(http(target||origin),http(origin));
            this._address=socket?canonical.replace(/^http/,"ws"):canonical;
        }else this._address=parseURL(target || origin,origin);
        this._fragment=index<0?"":raw.slice(index).replace(/ /g,"%20");
        this._fields=app;
        if(this._params) this._params._items=new URLSearchParams(this.search)._items;
    }
    get _parts() { return this._fields ||= webParts.exec(this._address); }
    get _prefix() { return this.protocol+(this._parts[5]?"":"//"+this.host); }
    get href() { return this._address+this._fragment; }
    set href(value) { this._parse(value); }
    get origin() {
        if(this.protocol==="blob:") return this._parts[6];
        return /^(?:https?|wss?):$/.test(this.protocol)?this.protocol+"//"+this.host:"null";
    }
    get protocol() { return this._parts[1]; }
    set protocol(value) {
        const protocol=string(value).replace(/:$/,"").toLowerCase()+":";
        if(!/^[a-z][a-z0-9+.-]*:$/.test(protocol)) return;
        if(/^(?:https?|wss?):$/.test(this.protocol)!==/^(?:https?|wss?):$/.test(protocol)) return;
        if(nonApplicationScheme.test(protocol) && !/^(?:https?|wss?):$/.test(protocol)) return;
        this._parse(protocol+this.href.slice(this.protocol.length));
    }
    get host() { return this._parts[2]; }
    set host(value) { if(!this._parts[5]) this._parse(this.protocol+"//"+value+this.pathname+this.search+this.hash); }
    get hostname() { return this.host.replace(/:\d+$/,""); }
    set hostname(value) { this.host=string(value)+(this.port?":"+this.port:""); }
    get port() { return this.host.match(/:(\d+)$/)?.[1]||""; }
    set port(value) { this.host=this.hostname+(string(value)?":"+value:""); }
    get pathname() { return this._parts[3]; }
    set pathname(value) {
        if(this._parts[5] && !this.pathname.startsWith("/")) return;
        this._parse(this._prefix+"/"+string(value).replace(/^\//,"").replace(/\?/g,"%3F").replace(/#/g,"%23")+this.search+this.hash);
    }
    get search() { return this._parts[4]||""; }
    set search(value) {
        const q=string(value).replace(/^\?/,"").replace(/#/g,"%23");
        this._parse(this._prefix+this.pathname+(q?"?"+q:"")+this.hash);
    }
    get searchParams() {
        if(!this._params) {
            const params=this._params=new URLSearchParams(this.search);
            params._change=()=>{
                const q=params.toString();
                const query=q?"?"+q:"";
                this._address=this._prefix+this.pathname+query;
                this._parts[4]=query;
            };
        }
        return this._params;
    }
    get hash() { return this._fragment; }
    set hash(value) {
        const fragment=string(value).replace(/^#/,"").replace(/ /g,"%20");
        this._fragment=fragment?"#"+fragment:"";
    }
    toJSON() { return this.href; }
    toString() { return this.href; }
    static parse(value,base) { try { return new URL(value,base); } catch { return null; } }
    static canParse(value,base) { return !!URL.parse(value,base); }
}

const exceptionNames=["","IndexSize","DOMStringSize","HierarchyRequest","WrongDocument",
    "InvalidCharacter","NoDataAllowed","NoModificationAllowed","NotFound","NotSupported",
    "InUseAttribute","InvalidState","Syntax","InvalidModification","Namespace","InvalidAccess",
    "Validation","TypeMismatch","Security","Network","Abort","URLMismatch","QuotaExceeded",
    "Timeout","InvalidNodeType","DataClone"];
class DOMException extends Error {
    constructor(message="",name="Error") {
        super(string(message));
        this.name=string(name);
        const code=this.name.endsWith("Error")?exceptionNames.indexOf(this.name.slice(0,-5)):0;
        Object.defineProperty(this,"code",{value:code>0?code:0,enumerable:true});
    }
}
for(let value=1;value<exceptionNames.length;value++) {
    const key=exceptionNames[value].replace(/^DOMString/,"Domstring").replace(/^InUse/,"Inuse")
        .replace(/^URL/,"Url").replace(/([a-z])([A-Z])/g,"$1_$2").toUpperCase()+"_ERR";
    for(const target of [DOMException,DOMException.prototype])
        Object.defineProperty(target,key,{value,enumerable:true});
}
class AbortSignal extends EventTarget {
    constructor() {
        super();
        this.aborted=false;
        this.reason=undefined;
        abortListeners.set(this,new Map());
    }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    _cancel(reason) {
        if (this.aborted) return;
        this.reason=reason===undefined?new DOMException("Aborted","AbortError"):reason;
        this.aborted=true;
        for(const remove of abortListeners.get(this).values()) remove();
        this.dispatchEvent(new Event("abort"));
    }
    static abort(reason) {
        const signal=new AbortSignal();
        signal._cancel(reason);
        return signal;
    }
    static timeout(ms) {
        const signal=new AbortSignal();
        win.setTimeout(()=>signal._cancel(new DOMException("Timed out","TimeoutError")),ms);
        return signal;
    }
    static any(signals) {
        const result=new AbortSignal();
        for(const signal of signals) {
            if (signal.aborted) { result._cancel(signal.reason); break; }
            signal.addEventListener("abort",()=>result._cancel(signal.reason),{once:true});
        }
        return result;
    }
}
class AbortController {
    constructor() { this.signal=new AbortSignal(); }
    abort(reason) { this.signal._cancel(reason); }
}
