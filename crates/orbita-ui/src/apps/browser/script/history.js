// Each active document has its own session history. The native tab owns
// the entries and enforces the origin and traversal boundary again. State
// remains serialized in memory and is never placed in the visit index.
// A document owns one top-level window. An iframe element alone does not
// create a browsing context. The name survives same-document navigation
// but is never included in a host message or restored into another realm.
// [Replaceable] attributes can be shadowed by author data.
function replaceableWindowProperty(key,initial) {
    return {
        get(){checkReceiver(this??win,win);return initial;},
        set(value){
            checkReceiver(this??win,win);
            Object.defineProperty(win,key,{value,writable:true,enumerable:true,configurable:true});
        },
        enumerable:true,configurable:true
    };
}
function installTopLevelWindow() {
    let name="";
    // One screen per realm. The browser only discloses the tab's CSS
    // viewport. Both depth attributes count the RGB bits, excluding alpha.
    class Screen extends EventTarget {
        constructor(){throw TypeError("Illegal constructor");}
    }
    const screen=Object.create(Screen.prototype);
    exposeInterface(Screen,{
        get width(){checkReceiver(this,screen);return env[0];},
        get height(){checkReceiver(this,screen);return env[1];},
        get availWidth(){checkReceiver(this,screen);return env[0];},
        get availHeight(){checkReceiver(this,screen);return env[1];},
        get colorDepth(){checkReceiver(this,screen);return 24;},
        get pixelDepth(){checkReceiver(this,screen);return 24;}
    });
    Object.defineProperties(win,{
        window:{get(){checkReceiver(this??win,win);return win;},enumerable:true,configurable:false},
        top:{get(){checkReceiver(this??win,win);return win;},enumerable:true,configurable:false},
        self:replaceableWindowProperty("self",win),
        parent:replaceableWindowProperty("parent",win),
        screen:replaceableWindowProperty("screen",screen),
        name:{
            get(){checkReceiver(this??win,win);return name;},
            set(value){checkReceiver(this??win,win);name=`${value}`;},
            enumerable:true,configurable:true
        },
        frames:replaceableWindowProperty("frames",win),
        length:replaceableWindowProperty("length",0),
        frameElement:{get(){checkReceiver(this??win,win);return null;},enumerable:true,configurable:true}
    });
}
installTopLevelWindow();

// No child window handle or cross-realm references are passed to the
// opener. An actual host click is independently checked on the Rust side.
let childURL=null;
Object.assign(win,{
    opener:null,
    open(raw="",target="_blank") {
        checkReceiver(this??win,win);
        if(!mediaGesture || childURL || pictureWrite || fullWrite || !raw) return null;
        const url=routeAddress(`${raw}`,doc.baseURI);
        if(!url || url.origin!==win.location.origin) return null;
        if(["_self","_parent","_top"].includes(string(target).toLowerCase())){
            win.location.assign(url.href);
        }else childURL=url.href;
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
// A page can replace URL.parse and descriptors on URL.prototype. Resolve
// against the same native parser as the address bar and keep a private
// snapshot of its canonical HTTP(S) fields. Only the fragment stays local.
const routeParts=RegExp.prototype.exec.bind(webParts);
const invalidFragment=RegExp.prototype.exec.bind(/[\\\x00-\x1f\x7f-\x9f]/);
function routeAddress(raw,base="") {
    const split=raw.indexOf("#");
    const target=split<0?raw:raw.slice(0,split);
    const hash=split<0?"":raw.slice(split).split(" ").join("%20");
    if(invalidFragment(hash)) return null;
    let canonical;
    try { canonical=parseURL(target || base,base); }
    catch { return null; }
    const fields=routeParts(canonical);
    if(!fields) return null;
    const href=canonical+hash;
    if(href.length>2048 || storeLength(href)>2048)
        throw new DOMException("History limit","QuotaExceededError");
    const protocol=fields[1],host=fields[2],colon=host.indexOf(":");
    return {__proto__:null,href,hash,protocol,host,origin:protocol+"//"+host,
        hostname:colon<0?host:host.slice(0,colon),port:colon<0?"":host.slice(colon+1),
        pathname:fields[3],search:fields[4] || ""};
}
function address(href) {
    let current=routeAddress(href), state=null, length=1, index=0;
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
    const readState=JSON.parse;
    function edit(kind,value,next) {
        if (!origin || next?.origin!==origin)
            throw new DOMException("Invalid document URL","SecurityError");
        let json;
        try { json=stringify(value ?? null); }
        catch { throw new DOMException("Expected JSON data","DataCloneError"); }
        if (!json) throw new DOMException("Expected JSON data","DataCloneError");
        if (json.length>4096 || storeLength(json)>4096) limit();
        const copy=readState(json);
        append([kind,next.href,json]);
        if(kind===0 || kind===2) {
            index=Math.min(index+1,63);
            length=index+1;
        }
        current=next;
        state=copy;
    }
    function traverse(n) {
        if (n && index+n>=0 && index+n<length) append([3,n]);
    }
    class History { constructor(){throw TypeError("Illegal constructor");} }
    const history=Object.create(History.prototype);
    function update(receiver,kind,args) {
        checkReceiver(receiver,history);
        if(args.length<2) throw TypeError("Missing history arguments");
        void `${args[1]}`; // unused, still converted to DOMString
        const target=args.length<3 || args[2]==null?"":`${args[2]}`;
        edit(kind,args[0],target===""?current:routeAddress(target,doc.baseURI));
    }
    exposeInterface(History,{
        get length(){checkReceiver(this,history);return length;},
        get state(){checkReceiver(this,history);return state;},
        pushState(value,title){update(this,0,arguments);},
        replaceState(value,title){update(this,1,arguments);},
        go(delta=0){checkReceiver(this,history);traverse(delta|0);},
        back(){checkReceiver(this,history);traverse(-1);},
        forward(){checkReceiver(this,history);traverse(1);}
    });
    function navigate(value,replace=false) {
        const url=routeAddress(`${value}`,doc.baseURI);
        if (!current || url?.origin!==origin) return;
        const dest=url.href;
        if(url.pathname===current.pathname && url.search===current.search &&
            (url.hash!==current.hash || dest.includes("#"))) {
            if(dest===here()) return;
            const oldURL=here();
            edit(replace?4:2,null,url);
            // pushState/replaceState alone do not change :target.
            activeFragment=url.hash.slice(1);
            enqueueMicrotask(()=>win.dispatchEvent(new HashChangeEvent("hashchange",{oldURL,newURL:dest})));
        } else nextLocation=dest;
    }
    // Location members are [LegacyUnforgeable] own properties. The object
    // remains extensible, but author code cannot redirect its accessors.
    class Location { constructor(){throw TypeError("Illegal constructor");} }
    exposeInterface(Location);
    const location=Object.create(Location.prototype);
    const methods={
        assign(value) {
            checkReceiver(this,location);
            if(!arguments.length) throw TypeError("Missing URL");
            navigate(value);
        },
        replace(value) {
            checkReceiver(this,location);
            if(!arguments.length) throw TypeError("Missing URL");
            navigate(value,true);
        },
        toString(){checkReceiver(this,location);return here();}
    };
    for(const key of Object.keys(methods))
        Object.defineProperty(location,key,{value:methods[key],enumerable:true});
    Object.defineProperties(location,{
        href:{
            get(){checkReceiver(this,location);return here();},
            set(value){checkReceiver(this,location);navigate(value);},enumerable:true
        },
        origin:{get(){checkReceiver(this,location);return origin || "null";},enumerable:true},
        valueOf:{value:Object.prototype.valueOf},
        [Symbol.toPrimitive]:{value:undefined}
    });
    for (const key of ["protocol","host","hostname","port","pathname","search","hash"]) {
        Object.defineProperty(location,key,{
            enumerable:true,
            get(){checkReceiver(this,location);return current?.[key] ?? (key==="protocol"?"about:":"");},
            set(value){
                checkReceiver(this,location);
                const part=`${value}`;
                if (!current) return;
                const next=new URL(here());
                next[key]=part;
                navigate(next);
            }
        });
    }
    for (const target of [win,doc]) Object.defineProperty(target,"location",{
        get(){checkReceiver(this??win,target);return location;},
        set(value){checkReceiver(this??win,target);navigate(value);},
        enumerable:true,configurable:false
    });
    Object.defineProperties(win,{
        document:{get(){checkReceiver(this??win,win);return doc;},enumerable:true,configurable:false},
        history:{get(){checkReceiver(this??win,win);return history;},enumerable:true,configurable:true},
        origin:replaceableWindowProperty("origin",location.origin)
    });
    receiveRoute=encoded=>{
        const [url,json,count,position,pop]=readState(encoded);
        const oldURL=here();
        const next=routeAddress(url);
        if(!origin || next?.origin!==origin || !Number.isInteger(count) || count<1 || count>64 ||
            !Number.isInteger(position) || position<0 || position>=count) return;
        const restored=json?readState(json):null;
        const changed=current.hash!==next.hash;
        current=next;
        if(changed) activeFragment=next.hash.slice(1);
        state=restored;
        length=count;
        index=position;
        if(pop) win.dispatchEvent(new PopStateEvent("popstate",{state}));
        if(changed) win.dispatchEvent(new HashChangeEvent("hashchange",{oldURL,newURL:next.href}));
    };
}
Object.assign(win,{PopStateEvent,HashChangeEvent});
