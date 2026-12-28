(() => {
    "use strict";
    const descriptor=Object.getOwnPropertyDescriptor;
    const rejects=(run,name="TypeError")=>{
        try { run(); }
        catch(error) { if(error.name===name) return; throw error; }
        throw Error("Expected "+name);
    };
    for(const [type,object] of [[Window,window],[Screen,screen],[Location,location],[History,history]]) {
        const global=descriptor(window,type.name),tag=descriptor(type.prototype,Symbol.toStringTag);
        if(global.value!==type || global.enumerable || !global.configurable || !global.writable ||
            !(object instanceof type) || Object.getPrototypeOf(object)!==type.prototype ||
            object.constructor!==type || tag.value!==type.name || tag.enumerable || tag.writable ||
            !tag.configurable || Object.prototype.toString.call(object)!=="[object "+type.name+"]")
            return type.name+" identity";
        rejects(()=>new type());
        rejects(()=>type());
    }
    if(!(window instanceof EventTarget) || document.defaultView!==window || globalThis!==window ||
        !descriptor(window,"location").enumerable || descriptor(window,"location").configurable ||
        descriptor(window,"top").configurable || descriptor(window,"window").configurable ||
        descriptor(window,"document").configurable || window.addEventListener!==Window.prototype.addEventListener ||
        descriptor(window,"history").set || Reflect.set(window,"history",{})) return "global";
    const calls=[];
    function notify(e) { calls.push(this===window && e.target===window && e.currentTarget===window); }
    Window.prototype.addEventListener.call(window,"probe",notify);
    addEventListener("probe",notify);
    dispatchEvent(new Event("probe"));
    EventTarget.prototype.removeEventListener.call(window,"probe",notify);
    Window.prototype.dispatchEvent.call(window,new Event("probe"));
    if(calls.join()!=="true") return "window listeners";
    rejects(()=>Window.prototype.addEventListener.call(Object.create(Window.prototype),"probe",notify));
    if(!(screen instanceof EventTarget) || screen.width!==innerWidth || screen.height!==innerHeight ||
        screen.availWidth!==screen.width || screen.availHeight!==screen.height ||
        screen.pixelDepth!==24 || screen.colorDepth!==24) return "screen";
    for(const [type,object,keys] of [[Screen,screen,["width","height","availWidth","availHeight","pixelDepth","colorDepth"]],
                                   [History,history,["length","state"]]]) {
        for(const key of keys) {
            const d=descriptor(type.prototype,key);
            if(!d.enumerable || !d.configurable || d.set || d.get.call(object)!==object[key] ||
                Reflect.set(object,key,0)) return key;
            rejects(()=>d.get.call(Object.create(type.prototype)));
        }
    }
    const here=location;
    for(const key of ["href","origin","protocol","host","hostname","port","pathname","search","hash"]) {
        const d=descriptor(here,key);
        if(!d.enumerable || d.configurable || d.get.call(here)!==here[key] ||
            (key==="origin")!==!d.set) return "location "+key;
        rejects(()=>d.get.call(Object.create(Location.prototype)));
        if(d.set) rejects(()=>d.set.call({},"#ignored"));
    }
    for(const key of ["assign","replace","toString"]) {
        const d=descriptor(here,key);
        if(!d.enumerable || d.configurable || d.writable) return "location "+key;
        rejects(()=>d.value.call({},"#ignored"));
    }
    rejects(()=>here.assign());
    rejects(()=>here.replace());
    rejects(()=>here.assign(Symbol()));
    for(const key of ["pushState","replaceState","go","back","forward"]) {
        const d=descriptor(History.prototype,key);
        if(!d.enumerable || !d.configurable || !d.writable || d.value!==history[key] ||
            d.value.length!==(key.endsWith("State")?2:0)) return "history "+key;
        rejects(()=>d.value.call(Object.create(History.prototype),null,""));
    }
    rejects(()=>history.pushState(null));
    rejects(()=>history.replaceState(null,Symbol()));
    rejects(()=>history.go(1n));
    const data={section:7};
    History.prototype.pushState.call(history,data,"","/book/?page=2");
    data.section=9;
    if(history.state.section!==7 || history.length!==2 || here.pathname!=="/book/" ||
        here.search!=="?page=2" || here!==document.location || String(here)!==document.URL)
        return "push";
    const original=URL.parse,origin=descriptor(URL.prototype,"origin");
    try {
        URL.parse=()=>({origin:here.origin,href:"https://foreign.test/forged"});
        Object.defineProperty(URL.prototype,"origin",{get(){return here.origin;}});
        for(const url of ["https://foreign.test/", "//example.test:444", "http://example.test/",
                          "file:///private", "orbita:home", "demo:client", "#a\\b"])
            rejects(()=>history.replaceState(null,"",url),"SecurityError");
        rejects(()=>history.pushState(null,"","#"+"\u96ea".repeat(700)),"QuotaExceededError");
        rejects(()=>history.replaceState("\u96ea".repeat(1400),"","/large"),"QuotaExceededError");
        if(history.length!==2 || history.state.section!==7 || here.pathname!=="/book/") return "authority";
    } finally {
        URL.parse=original;
        Object.defineProperty(URL.prototype,"origin",origin);
    }
    here.assign("#one");
    here.replace("#two");
    if(here.hash!=="#two" || history.length!==3 || history.state!==null) return "fragment";
    document.location="#three";
    location.hash="four";
    return history.length===5 && location===here && location.href===document.documentURI &&
        here.hash==="#four" ? "ok" : "location identity";
})()
