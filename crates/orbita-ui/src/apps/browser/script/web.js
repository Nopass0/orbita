// URL normalization is a pure use of the native parser. Scripts may
// construct cross-origin hyperlinks without gaining the right to fetch them.
const parseURL=win.__orbitaURL;
delete win.__orbitaURL;
class URL {
    constructor(value,base) { this._parse(value,base); }
    _parse(value,base) {
        const raw=string(value), index=raw.indexOf("#");
        const target=index<0?raw:raw.slice(0,index);
        const origin=base===undefined?"":string(base);
        const canonical=parseURL(target || origin,origin);
        const [_,protocol,host,path,query]=/^(https?:)\/\/([^/?#]+)([^?#]*)(\?[^#]*)?$/.exec(canonical);
        this._protocol=protocol; this._host=host; this._path=path||"/";
        this._query=query||"";
        this._fragment=index<0?"":raw.slice(index).replace(/ /g,"%20");
        const params=new URLSearchParams(this._query);
        if (!this._params) {
            this._params=params;
            params._change=()=>{
                const q=params.toString();
                this._query=q?"?"+q:"";
            };
        } else this._params._items=params._items;
    }
    get href() { return this.origin+this.pathname+this.search+this.hash; }
    set href(value) { this._parse(value); }
    get origin() { return this.protocol+"//"+this.host; }
    get protocol() { return this._protocol; }
    set protocol(value) { this._parse(string(value).replace(/:$/,"")+"://"+this.host+this.pathname+this.search+this.hash); }
    get host() { return this._host; }
    set host(value) { this._parse(this.protocol+"//"+value+this.pathname+this.search+this.hash); }
    get hostname() { return this.host.replace(/:\d+$/,""); }
    set hostname(value) { this.host=string(value)+(this.port?":"+this.port:""); }
    get port() { return this.host.match(/:(\d+)$/)?.[1]||""; }
    set port(value) { this.host=this.hostname+(string(value)?":"+value:""); }
    get pathname() { return this._path; }
    set pathname(value) { this._parse(this.origin+"/"+string(value).replace(/^\//,"").replace(/\?/g,"%3F").replace(/#/g,"%23")+this.search+this.hash); }
    get search() { return this._query; }
    set search(value) {
        const q=string(value).replace(/^\?/,"").replace(/#/g,"%23");
        this._parse(this.origin+this.pathname+(q?"?"+q:"")+this.hash);
    }
    get searchParams() { return this._params; }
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

class DOMException extends Error {
    constructor(message="",name="Error") { super(string(message)); this.name=string(name); }
}
class AbortSignal extends EventTarget {
    constructor() { super(); this.aborted=false; this.reason=undefined; }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    _cancel(reason) {
        if (this.aborted) return;
        this.reason=reason===undefined?new DOMException("Aborted","AbortError"):reason;
        this.aborted=true;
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
