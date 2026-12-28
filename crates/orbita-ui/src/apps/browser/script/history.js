// Each active document has its own session history. The native tab owns
// the entries and enforces the origin and traversal boundary again. State
// remains serialized in memory and is never placed in the visit index.
// A document owns one top-level window. An iframe element alone does not
// create a browsing context. The name survives same-document navigation
// but is never included in a host message or restored into another realm.
function installTopLevelWindow() {
    let name="";
    function check(receiver) {
        if(receiver!=null && receiver!==win) throw TypeError("Illegal invocation");
    }
    // The two [Replaceable] properties can be shadowed by author data.
    function replaceable(key,initial) {
        return {
            get(){check(this);return initial;},
            set(value){
                check(this);
                Object.defineProperty(win,key,{value,writable:true,enumerable:true,configurable:true});
            },
            enumerable:true,configurable:true
        };
    }
    Object.defineProperties(win,{
        name:{
            get(){check(this);return name;},
            set(value){check(this);name=`${value}`;},
            enumerable:true,configurable:true
        },
        frames:replaceable("frames",win),
        length:replaceable("length",0),
        frameElement:{get(){check(this);return null;},enumerable:true,configurable:true}
    });
}
installTopLevelWindow();

// No child window handle or cross-realm references are passed to the
// opener. An actual host click is independently checked on the Rust side.
let childURL=null;
Object.assign(win,{
    opener:null,
    open(raw="",target="_blank") {
        if(!mediaGesture || childURL || pictureWrite || fullWrite || !raw) return null;
        const url=URL.parse(string(raw),doc.baseURI);
        if(!url || !/^https?:$/.test(url.protocol) || url.href.length>2048) return null;
        if(["_self","_parent","_top"].includes(string(target).toLowerCase())){
            win.location.assign(url.href);
        }else if(url.origin===win.location.origin) childURL=url.href;
        return null;
    }
});
const routes=[];
let receiveRoute;
let activeFragment="";
function fragmentTarget() {
    if(!activeFragment) return null;
    const match=doc.getElementById(activeFragment);
    if(match || !activeFragment.includes("%")) return match;
    try { return doc.getElementById(decodeURIComponent(activeFragment)); }
    catch { return null; }
}
class PopStateEvent extends Event {
    constructor(type,init={}) {
        super(type,init);
        this.state=init.state ?? null;
    }
}
class HashChangeEvent extends Event {
    constructor(type,init={}) {
        super(type,init);
        this.oldURL=init.oldURL || "";
        this.newURL=init.newURL || "";
    }
}
function address(href) {
    let current=URL.parse(href), state=null, length=1, index=0;
    const origin=current?.origin;
    windowMessageOrigin??=origin || "null";
    activeFragment=current?.hash.slice(1)||"";
    const here=()=>current?.href ?? "about:blank";
    const limit=()=>{throw new DOMException("History limit","QuotaExceededError");};
    const append=row=>{
        if(routes.length>=16) limit();
        routes.push(row);
    };
    // Accept only state that can be exchanged as a bounded JSON string.
    // This also disconnects mutable caller data from the saved copy.
    function edit(kind,value,target) {
        const next=target==null || target===""?current:URL.parse(target,doc.baseURI);
        if (!origin || next?.origin!==origin)
            throw new DOMException("Invalid document URL","SecurityError");
        if (next.href.length>2048 || /[\x00-\x1f\x7f]/.test(next.href)) limit();
        let json;
        try { json=stringify(value ?? null); }
        catch { throw new DOMException("Expected JSON data","DataCloneError"); }
        if (!json || json.length>4096 || encodeURIComponent(json).replace(/%../g,".").length>4096) limit();
        append([kind,next.href,json]);
        if(kind===0 || kind===2) {
            index=Math.min(index+1,63);
            length=index+1;
        }
        current=next;
        state=JSON.parse(json);
    }
    function traverse(delta) {
        const n=Math.trunc(Number(delta));
        if (n && index+n>=0 && index+n<length) append([3,n]);
    }
    const history={
        get length(){return length;},
        get state(){return state;},
        pushState:(value,title,url)=>edit(0,value,url),
        replaceState:(value,title,url)=>edit(1,value,url),
        go:traverse,back:()=>traverse(-1),forward:()=>traverse(1)
    };
    function navigate(value,replace=false) {
        const url=URL.parse(value,doc.baseURI);
        if (!current || !url || !/^https?:$/.test(url.protocol)) return;
        const dest=url.href;
        if(url.origin===origin && url.pathname===current.pathname && url.search===current.search &&
            (url.hash!==current.hash || dest.includes("#"))) {
            if(dest===here()) return;
            const oldURL=here();
            edit(replace?4:2,null,url);
            // pushState/replaceState alone do not change :target.
            activeFragment=url.hash.slice(1);
            enqueueMicrotask(()=>win.dispatchEvent(new HashChangeEvent("hashchange",{oldURL,newURL:dest})));
        } else nextLocation=dest;
    }
    const assign=value=>navigate(value);
    const location={
        get href(){return here();},set href(v){assign(v);},
        get origin(){return origin || "null";},
        assign,replace:v=>navigate(v,true),toString:here
    };
    for (const key of ["protocol","host","hostname","port","pathname","search","hash"]) {
        Object.defineProperty(location,key,{
            enumerable:true,
            get:()=>current?.[key] ?? (key==="protocol"?"about:":""),
            set:value=>{
                if (!current) return;
                const next=new URL(here());
                next[key]=value;
                assign(next);
            }
        });
    }
    for (const target of [win,doc]) Object.defineProperty(target,"location",{get:()=>location,set:assign});
    Object.defineProperty(win,"history",{value:history});
    win.origin=location.origin;
    receiveRoute=encoded=>{
        const [url,json,count,position,pop]=JSON.parse(encoded);
        const oldURL=here();
        const next=new URL(url);
        if(next.origin!==origin) return;
        const changed=current.hash!==next.hash;
        current=next;
        if(changed) activeFragment=next.hash.slice(1);
        state=json?JSON.parse(json):null;
        length=count;
        index=position;
        if(pop) win.dispatchEvent(new PopStateEvent("popstate",{state}));
        if(changed) win.dispatchEvent(new HashChangeEvent("hashchange",{oldURL,newURL:url}));
    };
}
Object.assign(win,{PopStateEvent,HashChangeEvent});
