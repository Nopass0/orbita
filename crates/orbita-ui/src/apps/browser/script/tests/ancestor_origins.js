(() => {
    const rejects=fn=>{try{fn()}catch(e){return e instanceof TypeError}return false;};
    const list=location.ancestorOrigins;
    const attr=Object.getOwnPropertyDescriptor(location,"ancestorOrigins");
    if(list!==document.location.ancestorOrigins || !attr.enumerable || attr.configurable ||
        !rejects(()=>attr.get.call({})) || Reflect.set(location,"ancestorOrigins",{}) ||
        Reflect.deleteProperty(location,"ancestorOrigins")) return "location";
    if(!(list instanceof DOMStringList) || Object.prototype.toString.call(list)!=="[object DOMStringList]" ||
        !rejects(()=>new DOMStringList()) || list.length!==0 || [...list].length!==0 ||
        list.item(0)!==null || list[0]!==undefined || list.contains(location.origin) ||
        "namedItem" in list || "refresh" in list) return "empty list";
    const fake=Object.create(DOMStringList.prototype);
    const length=Object.getOwnPropertyDescriptor(DOMStringList.prototype,"length").get;
    if(!rejects(()=>length.call(fake)) || !rejects(()=>list.item.call(navigator.plugins,0)) ||
        !rejects(()=>list.contains.call(fake,"")) || !rejects(()=>list.item()) ||
        !rejects(()=>list.contains()) || !rejects(()=>list.item(0n)) ||
        !rejects(()=>list.contains(Symbol()))) return "IDL checks";
    const hints=[],value={[Symbol.toPrimitive](hint){hints.push(hint);return "0";}};
    if(list.item(value)!==null || list.contains(value) || hints.join()!=="number,string")
        return "conversion";
    list.note="local";
    return list.note==="local" && !Reflect.set(list,"length",1) && !Reflect.set(list,"0","child") &&
        !Reflect.defineProperty(list,"1",{value:"child"}) && list.length===0 ? "ok" : "indexed keys";
})()
