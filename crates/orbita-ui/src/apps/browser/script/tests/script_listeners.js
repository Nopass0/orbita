(() => {
    "use strict";
    const script=document.createElement("script");
    const load=()=>script.dispatchEvent(new Event("load"));
    let hits=0;
    function ready() { hits++; }
    const first=new AbortController(), duplicate=new AbortController();
    script.addEventListener("load",ready,{signal:first.signal});
    script.addEventListener("load",ready,{signal:duplicate.signal,once:true});
    duplicate.abort();
    load();
    if(hits!==1) return "duplicate";
    script.removeEventListener("load",ready);
    script.addEventListener("load",ready);
    first.abort();
    load();
    if(hits!==2) return "replacement";
    script.removeEventListener("load",ready);

    const during=new AbortController();
    during.signal.addEventListener("abort",e=>e.stopImmediatePropagation());
    script.addEventListener("load",()=>{
        during.abort();
        script.addEventListener("load",ready);
    },{once:true});
    script.addEventListener("load",ready,{signal:during.signal});
    load();
    if(hits!==2) return "snapshot";
    load();
    if(hits!==3) return "new listener";

    const once=new AbortController();
    let n=0;
    function callback() {
        if(++n===1) window.addEventListener("ready",callback);
    }
    window.addEventListener("ready",callback,{once:true,signal:once.signal});
    window.dispatchEvent(new Event("ready"));
    once.abort();
    window.dispatchEvent(new Event("ready"));
    window.removeEventListener("ready",callback);
    if(n!==2) return "once";

    const capture=new AbortController();
    const options={capture:true,signal:capture.signal};
    script.addEventListener("load",ready,options);
    options.capture=false;
    capture.abort();
    load();
    if(hits!==4) return "capture";
    return "ok";
})()
