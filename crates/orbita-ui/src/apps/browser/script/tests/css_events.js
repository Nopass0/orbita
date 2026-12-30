(() => {
    "use strict";
    function check(ok,label) { if (!ok) throw Error(label); }
    function rejects(fn,name="TypeError") {
        try { fn(); } catch(e) { if(e.name===name) return; throw e; }
        throw Error("Expected "+name);
    }
    const target=document.body, root=document.documentElement;
    for (const [Ctor,type,key,name,Other] of [
        [AnimationEvent,"animationend","animationName","reveal",TransitionEvent],
        [TransitionEvent,"transitioncancel","propertyName","opacity",AnimationEvent]
    ]) {
        check(Ctor===window[Ctor.name] && Object.getPrototypeOf(Ctor.prototype)===Event.prototype,"interface");
        const blank=new Ctor(type,null);
        check(blank[key]==="" && blank.elapsedTime===0 && blank.pseudoElement==="" && !blank.isTrusted,"defaults");
        let reads=0, observed=0;
        const event=new Ctor(type,{[key]:name,bubbles:true,cancelable:true,composed:true,
            get elapsedTime(){++reads;return "0.125";},pseudoElement:"::before",isTrusted:true});
        check(reads===1 && event.elapsedTime===0.125 && event.pseudoElement==="::before","dictionary");
        check(event[key]===name && event.composed && event instanceof Event && !(event instanceof UIEvent),"attributes");
        check(Object.prototype.toString.call(event)==="[object "+Ctor.name+"]","tag");
        const descriptor=Object.getOwnPropertyDescriptor(Ctor.prototype,key);
        check(descriptor.enumerable && descriptor.configurable && !descriptor.set,"readonly");
        rejects(()=>{event[key]="changed";});
        rejects(()=>descriptor.get.call(new Other(type)));
        rejects(()=>new Ctor());
        rejects(()=>new Ctor(type,123));
        rejects(()=>new Ctor(type,{[key]:Symbol()}));
        for(const t of [NaN,Infinity,-Infinity,1n]) rejects(()=>new Ctor(type,{elapsedTime:t}));
        root.addEventListener(type,e=>{
            check(e===event && e.target===target && !e.isTrusted && e[key]===name,"propagation");
            ++observed;
            e.preventDefault();
        },{once:true});
        check(!target.dispatchEvent(event) && observed===1 && event.defaultPrevented,"cancellation");
        const pending=document.createEvent(Ctor.name.toLowerCase());
        check(pending instanceof Ctor && pending.type==="" && pending[key]==="","legacy");
        rejects(()=>target.dispatchEvent(pending),"InvalidStateError");
        pending.initEvent(type,true,false);
        check(target.dispatchEvent(pending) && observed===1,"legacy dispatch");
    }
    return "ok";
})()
