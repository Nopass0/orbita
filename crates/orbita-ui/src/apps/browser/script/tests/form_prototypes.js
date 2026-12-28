(() => {
    const classes=[
        ["input","HTMLInputElement","value"],
        ["textarea","HTMLTextAreaElement","value"],
        ["button","HTMLButtonElement","value"],
        ["select","HTMLSelectElement","selectedIndex"],
        ["option","HTMLOptionElement","selected"],
        ["details","HTMLDetailsElement","open"]
    ];
    const inert=document.implementation.createHTMLDocument(), holder=document.createElement("div");
    function rejects(fn) {
        try {fn();} catch(e) {return e instanceof TypeError;}
        return false;
    }
    for(const [tag,name,key] of classes) {
        const type=window[name], proto=type.prototype;
        if(tag!=="option" && !rejects(()=>new type())) return "constructor "+tag;
        holder.innerHTML="<"+tag+"></"+tag+">";
        const initial=document.querySelector(tag);
        if(!initial) return "missing "+tag;
        for(const n of [initial,document.createElement(tag),inert.createElement(tag),holder.firstChild,
                        initial.cloneNode(true),inert.importNode(initial,true)]) {
            if(!(n instanceof HTMLElement) || !(n instanceof type) || n.constructor!==type ||
                Object.getPrototypeOf(n)!==proto || Object.prototype.toString.call(n)!=="[object "+name+"]")
                return "identity "+tag;
        }
        const d=Object.getOwnPropertyDescriptor(proto,key);
        if(!d?.enumerable || !d.configurable || typeof d.get!=="function" || typeof d.set!=="function" ||
           !rejects(()=>d.get.call(holder)) || !rejects(()=>d.set.call(Object.create(proto),1)))
            return "descriptor "+tag;
        for(const ns of ["http://www.w3.org/2000/svg","urn:other",null]) {
            const other=document.createElementNS(ns,tag);
            if(other instanceof type || other.cloneNode(false) instanceof type || !rejects(()=>d.get.call(other)))
                return "namespace "+tag;
        }
    }
    const input=document.querySelector("input"), area=document.querySelector("textarea");
    const value=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value");
    let calls=0;
    Object.defineProperty(input,"value",{
        get:value.get,set(v){calls++;value.set.call(this,v);},configurable:true
    });
    input.value="from app";
    value.set.call(input,"replacement");
    input.defaultValue="saved";
    if(calls!==1 || input.value!=="replacement" || input.defaultValue!=="saved" ||
       input.getAttribute("value")!=="saved" || input.type!=="text" ||
       !rejects(()=>value.set.call(area,"wrong"))) return "tracker";
    area.value="A🌙";
    if(area.textLength!==3 || area.type!=="textarea") return "textarea";
    const box=document.createElement("input"), form=document.createElement("form");
    box.name="check";
    box.type="CHECKBOX";
    box.defaultChecked=true;
    form.append(box);
    if(!box.checked || box.defaultValue!=="" || new FormData(form).get("check")!=="on")
        return "checkbox default";
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"checked").set.call(box,false);
    if(box.checked || !box.defaultChecked || new FormData(form).has("check")) return "checkbox current";
    const button=document.querySelector("button");
    button.value="submit-value";
    if(button.type!=="submit" || button.getAttribute("value")!=="submit-value") return "button";
    customElements.define("form-sample",class extends HTMLElement {});
    holder.innerHTML="<form-sample></form-sample><input>";
    const original=HTMLInputElement;
    window.HTMLInputElement=class {};
    const untouched=document.createElement("input").constructor===original &&
        holder.lastChild.cloneNode(false).constructor===original;
    window.HTMLInputElement=original;
    return untouched?"ok":"replaced global";
})()
