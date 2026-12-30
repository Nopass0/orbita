((group)=>{
    "use strict";
    const make=name=>document.createElement(name);
    const fails=fn=>{try{fn();return false;}catch(e){return e instanceof TypeError;}};
    if(!group || group==="types") {
        const inert=document.implementation.createHTMLDocument();
        for(const [tag,kind] of [["meter","Meter"],["progress","Progress"]]) {
            const name="HTML"+kind+"Element", C=window[name];
            const proto=Object.create(C.prototype);
            if(!(proto instanceof HTMLElement) || !fails(()=>new C()))return "constructor";
            const holder=make("div");
            holder.innerHTML="<"+tag+"></"+tag+">";
            for(const el of [make(tag),document.querySelector(tag),holder.firstChild,
                inert.createElement(tag),make(tag).cloneNode(true)]) {
                if(Object.getPrototypeOf(el)!==C.prototype || !(el instanceof C) ||
                    Object.prototype.toString.call(el)!=="[object "+name+"]")return "prototype";
            }
            const access=Object.getOwnPropertyDescriptor(C.prototype,"value");
            if(!fails(()=>access.get.call(proto)) || !fails(()=>access.set.call(holder,1)) ||
                document.createElementNS("urn:other",tag) instanceof C)return "brand";
        }
    }
    if(!group || group==="progress") {
        const el=document.querySelector("progress");
        if(el.max!==4 || el.value!==1 || el.position!==.25)return "initial";
        el.removeAttribute("value");
        if(el.value!==0 || el.position!==-1 || Reflect.set(el,"position",1))return "indeterminate";
        el.value=12;
        if(el.value!==4 || el.getAttribute("value")!=="12" || el.position!==1)return "clamp";
        el.max=0;
        if(el.max!==4 || el.getAttribute("max")!=="4")return "nonpositive";
        el.setAttribute("max","not numeric");
        el.setAttribute("value","  +.45e0 trailing");
        if(el.max!==1 || el.value!==.45 || el.position!==.45)return "parse";
        el.setAttribute("value","0x10");
        if(el.value!==0 || el.position!==0)return "hex";
        let converted=0;
        el.max={valueOf(){++converted;return 10;}};
        if(converted!==1 || el.max!==10 || !fails(()=>el.value=Infinity) ||
            !fails(()=>el.max=NaN) || !fails(()=>el.value=1n))return "numeric";
    }
    if(!group || group==="meter") {
        const el=document.querySelector("meter");
        if(el.min!==-2 || el.max!==6 || el.low!==-2 || el.high!==6 ||
            el.optimum!==2 || el.value!==0)return "range";
        el.value=-8;el.low=2;el.high=-1;el.optimum=20;
        if(el.value!==-2 || el.low!==2 || el.high!==2 || el.optimum!==6 ||
            el.getAttribute("value")!=="-8")return "bounds";
        el.max=-10;
        if(el.max!==-2 || el.low!==-2 || el.high!==-2 || el.optimum!==-2)return "empty";
        el.min=1e308;el.max=1.5e308;el.removeAttribute("optimum");
        if(!Number.isFinite(el.optimum) || el.optimum!==1.25e308)return "midpoint";
        if(!fails(()=>el.high=NaN) || !fails(()=>el.low=-Infinity))return "nonfinite";
    }
    if(!group || group==="labels") {
        const value=make("progress"), wrapper=make("label"), other=make("label");
        const form=make("form"), first=make("input");
        value.id="progress-control"; other.htmlFor=value.id;
        const labels=value.labels;
        if(labels.length || !(labels instanceof NodeList))return "empty";
        wrapper.append(first,value);
        form.append(other,wrapper);
        if(value.labels!==labels || labels.item(0)!==other || labels.length!==1 ||
            other.form!==null || Object.keys(labels).length!==1)return "external";
        first.type="hidden";
        if(labels[1]!==wrapper || !Array.from(labels).includes(wrapper))return "nested";
        wrapper.htmlFor="not-found";
        if(labels.length!==1 || wrapper.control!==null)return "changed";
        value.id="different";
        if(labels.length || labels.item(0)!==null)return "renamed";
        other.htmlFor=value.id;
        const duplicate=make("span");duplicate.id=value.id;form.prepend(duplicate);
        if(labels.length)return "duplicate";
        duplicate.remove();
        if(labels[0]!==other)return "restored";
        value.remove();
        if(labels.length)return "removed";
    }
    return "ok";
})
