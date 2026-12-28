(() => {
    const rejects=fn=>{try{fn()}catch(e){return e instanceof TypeError}return false;};
    const referrer=Object.getOwnPropertyDescriptor(Document.prototype,"referrer");
    if(document.referrer!=="" || document.referrer.length!==0 || !referrer.enumerable ||
        !rejects(()=>referrer.get.call(Object.create(Document.prototype))) ||
        Reflect.set(document,"referrer","other")) return "referrer";
    if(window.name!=="" || window.name.length!==0 || frames!==window || frames.length!==0 ||
        self!==top || parent!==top || top!==window || opener!==null || frameElement!==null)
        return "top level";
    const child=document.createElement("iframe");
    child.name="child";
    document.body.appendChild(child);
    if(child.contentWindow!==null || child.contentDocument!==null || window.frames!==window ||
        window.length!==0 || window[0]!==undefined || window.name!=="") return "unexpected child";
    let hint;
    window.name={[Symbol.toPrimitive](type){hint=type;return 42;}};
    if(hint!=="string" || window.name!=="42" || !rejects(()=>{window.name=Symbol();}) ||
        window.name!=="42") return "window name";
    const ancestors=location.ancestorOrigins;
    history.pushState(null,"","/next");
    if(location.pathname!=="/next" || history.length!==2 || window.length!==0 ||
        window.name!=="42" || document.referrer!=="" || location.ancestorOrigins!==ancestors)
        return "same document";
    // [Replaceable] properties may be shadowed without creating a context.
    window.frames=17;
    window.length=23;
    return frames===17 && length===23 && parent===window && frameElement===null &&
        ancestors.length===0 && child.contentWindow===null ? "ok" : "replacement";
})()
