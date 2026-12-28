(() => {
    "use strict";
    const picture=document.querySelector("picture"), image=picture.firstChild;
    const video=document.querySelector("video"), clip=video.firstChild;
    const inert=document.implementation.createHTMLDocument();
    const fails=fn=>{try{fn();}catch(e){return e instanceof TypeError;}return false;};
    const holder=document.createElement("div");
    holder.innerHTML="<picture><source></picture>";
    for(const [tag,name,initial] of [["source","HTMLSourceElement",image],["picture","HTMLPictureElement",picture]]) {
        const C=window[name], proto=C.prototype;
        const descriptor=Object.getOwnPropertyDescriptor(window,name);
        if(C.name!==name || !fails(()=>new C()) || !fails(()=>C()) ||
            descriptor.enumerable || !descriptor.configurable || !descriptor.writable ||
            Object.getPrototypeOf(proto)!==HTMLElement.prototype) return "constructor";
        for(const n of [initial,initial.cloneNode(true),holder.querySelector(tag),
            document.createElement(tag),inert.createElement(tag),inert.importNode(initial,true)]) {
            if(!(n instanceof C) || Object.getPrototypeOf(n)!==proto) return "prototype";
        }
        if(document.createElementNS("http://www.w3.org/2000/svg",tag) instanceof C ||
            document.createElementNS("urn:test",tag) instanceof C) return "namespace";
        window[name]=undefined;
        try { if(!(document.createElement(tag) instanceof C)) return "shadowed"; }
        finally { window[name]=C; }
    }
    if(!(clip instanceof HTMLSourceElement) || image.type!=="image/webp" || image.sizes!=="50vw" ||
        clip.src!=="" || image.media!=="" || image.srcset!=="" || image.width!==0 || image.height!==0)
        return "markup";
    for(const key of ["src","srcset","sizes","type","media","width","height"]) {
        const d=Object.getOwnPropertyDescriptor(HTMLSourceElement.prototype,key);
        let converted=false;
        if(!d.enumerable || !d.configurable || !fails(()=>d.get.call(picture)) ||
            !fails(()=>d.set.call({}, {toString(){converted=true;}})) || converted) return "brand";
    }
    const detached=clip.cloneNode(false);
    detached.src="sample.webm";
    if(detached.getAttribute("src")!=="sample.webm" ||
        detached.src!==new URL("sample.webm",document.URL).href) return "url";
    const base=document.createElement("base");
    base.href="/sub/";
    document.head.append(base);
    if(detached.src!==new URL("/sub/sample.webm",document.URL).href) return "base";
    base.remove();
    detached.srcset="wide.webp 2x, small.webp 1x";
    detached.sizes="100vw";
    detached.media="(min-width: 48em)";
    detached.type="image/webp";
    for(const key of ["srcset","sizes","media","type"]) {
        if(!detached[key] || detached.getAttribute(key)!==detached[key]) return "reflect";
        detached.removeAttribute(key);
        if(detached[key]!=="") return "remove";
    }
    detached.srcset="\ud83d\uddbc\ud800";
    if(detached.getAttribute("srcset")!=="\ud83d\uddbc\ufffd" || !fails(()=>{detached.src=Symbol();}))
        return "string";
    for(const key of ["width","height"]) {
        for(const [raw,expected] of [["\t+123px",123],["-1",0],["1e3",1],["2147483648",0],["",0]]) {
            detached.setAttribute(key,raw);
            if(detached[key]!==expected) return "dimension";
        }
        for(const [number,expected] of [[-1,0],[9.9,9],[Infinity,0],[4294967303,7]]) {
            detached[key]=number;
            if(detached.getAttribute(key)!==String(expected)) return "number";
        }
        if(!fails(()=>{detached[key]=1n;})) return "bigint";
    }
    image.media="(min-width: 50em)";
    clip.type="video/webm";
    return clip.getAttribute("type")==="video/webm" && image.getAttribute("media")==="(min-width: 50em)"?"ok":"edit";
})()
