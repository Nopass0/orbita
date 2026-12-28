(() => {
    "use strict";
    const check=(ok,name)=>{ if(!ok) throw Error(name); };
    const rejects=(run,name)=>{
        try { run(); }
        catch(error) { if(error.name===name) return; throw error; }
        throw Error("Expected "+name);
    };
    const target=document.body, parent=document.documentElement;
    const event=document.createEvent("CustomEvent"), payload={answer:42};
    check(event instanceof CustomEvent && event instanceof Event &&
        event.type==="" && event.detail===null && !event.isTrusted,"custom factory");
    rejects(()=>target.dispatchEvent(event),"InvalidStateError");
    rejects(()=>event.initEvent(),"TypeError");
    rejects(()=>event.initCustomEvent(),"TypeError");
    rejects(()=>event.initCustomEvent(Symbol()),"TypeError");
    rejects(()=>target.dispatchEvent(event),"InvalidStateError");
    event.initCustomEvent("probe-ready",true,true,payload);
    const calls=[];
    target.addEventListener("probe-ready",e=>{
        rejects(()=>target.dispatchEvent(e),"InvalidStateError");
        e.initCustomEvent("blocked",false,false,null);
        e.initEvent("blocked");
        calls.push(e===event && e.detail===payload && e.type==="probe-ready" && e.target===target);
        e.preventDefault();
    },{once:true});
    parent.addEventListener("probe-ready",e=>{
        calls.push(e.currentTarget===parent && e.defaultPrevented && e.eventPhase===3);
    },{once:true});
    check(!target.dispatchEvent(event) && calls.join()==="true,true","detail, bubbling and cancellation");
    event.stopImmediatePropagation();
    event.initCustomEvent("probe-again");
    check(event.currentTarget===null && event.detail===null && !event.bubbles &&
        !event.cancelable && !event.defaultPrevented,"reinitialization");
    target.addEventListener("probe-again",()=>calls.push(true),{once:true});
    check(target.dispatchEvent(event) && calls.length===3,"redispatch");
    event.initCustomEvent("",false,false,0);
    check(event.detail===0 && target.dispatchEvent(event),"initialized empty type");
    check(new CustomEvent("modern",{detail:payload}).detail===payload &&
        new CustomEvent("modern").detail===null,"constructor");
    const original=window.CustomEvent;
    try {
        window.CustomEvent=function(){throw Error("replaced global");};
        check(document.createEvent("cUsToMeVeNt") instanceof original,"realm constructor");
    } finally { window.CustomEvent=original; }

    for(const [Ctor,...names] of [
        [Event,"event","Events","HTMLEvents"], [UIEvent,"UIEvent","UIEvents"],
        [MouseEvent,"MouseEvent","MouseEvents"], [KeyboardEvent,"KeyboardEvent","KeyboardEvents"],
        [FocusEvent,"FocusEvent"], [MessageEvent,"MessageEvent"],
        [StorageEvent,"StorageEvent"], [HashChangeEvent,"HashChangeEvent"]
    ]) for(const name of names) {
        const e=document.createEvent(name);
        check(Object.getPrototypeOf(e)===Ctor.prototype && e.type==="",name);
        rejects(()=>target.dispatchEvent(e),"InvalidStateError");
        e.initEvent("probe-idle");
        check(target.dispatchEvent(e) && e.target===target,name+" dispatch");
    }
    for(const name of ["CustomEvents","constructor","__proto__"," Event ","unknown"])
        rejects(()=>document.createEvent(name),"NotSupportedError");
    rejects(()=>document.createEvent(),"TypeError");
    rejects(()=>document.createEvent(Symbol()),"TypeError");
    const ui=document.createEvent("UIEvents");
    rejects(()=>ui.initUIEvent(),"TypeError");
    rejects(()=>ui.initUIEvent("bad",false,false,{}),"TypeError");
    rejects(()=>target.dispatchEvent(ui),"InvalidStateError");
    ui.initUIEvent("probe-ui",true,false,window,4);
    check(ui.detail===4 && ui.view===window && ui.bubbles && target.dispatchEvent(ui),"ui");
    const mouse=document.createEvent("MouseEvents");
    rejects(()=>mouse.initMouseEvent("bad",false,false,window,0,Symbol()),"TypeError");
    rejects(()=>target.dispatchEvent(mouse),"InvalidStateError");
    mouse.initMouseEvent("probe-press",true,true,window,2,70,80,40,50,true,false,true,false,1,parent);
    check(mouse instanceof UIEvent && mouse.view===window && mouse.detail===2 &&
        mouse.x===40 && mouse.clientY===50 && mouse.screenX===70 && mouse.screenY===80 &&
        mouse.pageX===40+window.scrollX && mouse.pageY===50+window.scrollY &&
        mouse.button===1 && mouse.which===2 && mouse.relatedTarget===parent &&
        mouse.getModifierState("Control") && mouse.shiftKey && !mouse.metaKey &&
        target.dispatchEvent(mouse),"mouse");
    const key=document.createEvent("KeyboardEvent");
    key.initKeyboardEvent("probe-key",false,true,window,"K",2,false,true,false,true);
    check(key instanceof UIEvent && key.location===2 && key.view===window && !key.ctrlKey &&
        key.getModifierState("Alt") && key.metaKey && target.dispatchEvent(key),"keyboard");
    const storage=document.createEvent("StorageEvent");
    storage.initStorageEvent("probe-storage",false,false,"item",null,42,"urn:probe");
    check(storage.key==="item" && storage.oldValue===null && storage.newValue==="42" &&
        storage.url==="urn:probe" && storage.storageArea===null && target.dispatchEvent(storage),"storage");
    return "ok";
})()
