(() => {
    "use strict";
    function check(ok,label) { if (!ok) throw Error(label); }
    function rejects(fn,name="TypeError") {
        try { fn(); } catch(e) { if(e.name===name) return; throw e; }
        throw Error("Expected "+name);
    }
    check(window.WheelEvent===WheelEvent && Object.getPrototypeOf(WheelEvent.prototype)===MouseEvent.prototype,"interface");
    const event=new WheelEvent("wheel",{
        bubbles:true,cancelable:true,clientX:90,clientY:4,ctrlKey:true,
        deltaX:"-1.25",deltaY:25.875,deltaZ:-0,deltaMode:4294967297.1
    });
    check(event instanceof UIEvent && event instanceof MouseEvent && !event.isTrusted,"parent");
    check(Object.prototype.toString.call(event)==="[object WheelEvent]","tag");
    check(event.clientX===90 && event.clientY===4 && event.ctrlKey,"mouse coordinates");
    check(event.deltaX===-1.25 && event.deltaY===25.875 && Object.is(event.deltaZ,-0) && event.deltaMode===1,"deltas");
    const defaults=new WheelEvent("",null);
    for (const key of ["deltaX","deltaY","deltaZ","deltaMode"]) {
        check(defaults[key]===0,"default");
        rejects(()=>{event[key]=3;});
        const d=Object.getOwnPropertyDescriptor(WheelEvent.prototype,key);
        check(!d.set && d.enumerable && d.configurable,"IDL");
        rejects(()=>d.get.call(new MouseEvent("wheel")));
    }
    for (const [i,key] of ["DOM_DELTA_PIXEL","DOM_DELTA_LINE","DOM_DELTA_PAGE"].entries()) {
        check(event[key]===i && WheelEvent[key]===i,"mode");
        for (const source of [WheelEvent,WheelEvent.prototype]) {
            const d=Object.getOwnPropertyDescriptor(source,key);
            check(d.enumerable && !d.configurable && !d.writable,"readonly mode");
        }
    }
    rejects(()=>new WheelEvent());
    rejects(()=>new WheelEvent("wheel",false));
    for (const bad of [NaN,Infinity,-Infinity,Symbol(),1n])
        rejects(()=>new WheelEvent("wheel",{deltaY:bad}));
    const target=document.body;
    let count=0;
    document.documentElement.addEventListener("wheel",e=>{
        check(e===event && e.target===target && e.deltaY===25.875 && !e.isTrusted,"bubble");
        ++count; e.preventDefault();
    },{once:true});
    check(!target.dispatchEvent(event) && count===1 && event.defaultPrevented,"cancel");
    const legacy=document.createEvent("WheelEvent");
    check(legacy instanceof WheelEvent && legacy.deltaX===0 && !legacy.type,"legacy");
    rejects(()=>target.dispatchEvent(legacy),"InvalidStateError");
    legacy.initEvent("wheel",false,false);
    check(target.dispatchEvent(legacy),"initEvent");
    return "ok";
})()
