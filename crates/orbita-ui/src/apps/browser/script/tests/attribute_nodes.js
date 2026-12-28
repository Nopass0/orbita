(() => {
    "use strict";
    const check=(ok,label)=>{if(!ok) throw Error(label);};
    function rejects(name,fn) {
        try { fn(); } catch(e) { if(e.name===name) return; throw e; }
        throw Error("Missing "+name);
    }
    for(const name of ["Attr","NamedNodeMap"]) {
        const C=window[name], proto=C.prototype, d=Object.getOwnPropertyDescriptor(window,name);
        check(C.name===name && proto.constructor===C && d.configurable && d.writable && !d.enumerable,"interface");
        rejects("TypeError",()=>new C());
    }
    const p=document.querySelector("p"), map=p.attributes, first=p.getAttributeNode("DATA-TEST");
    check(map instanceof NamedNodeMap && map===p.attributes && map.length===2 &&
        map.item(0)===first && map[0]===first && map["data-test"]===first &&
        map.getNamedItem("Data-Test")===first && map.class===map[1] && map.item(2)===null &&
        map[2]===undefined && ("class" in map) && Object.keys(map).join()==="0,1","snapshot");
    check(first instanceof Attr && first instanceof Node && first.name===first.localName &&
        first.nodeName==="data-test" && first.nodeType===Node.ATTRIBUTE_NODE && first.ATTRIBUTE_NODE===2 &&
        first.ownerElement===p && first.ownerDocument===document && first.parentNode===null &&
        first.specified && !first.isConnected && first.getRootNode()===first && first.value==="start" &&
        first.namespaceURI===null && first.prefix===null && first.nodeValue===first.textContent,"node");
    rejects("TypeError",()=>Object.getOwnPropertyDescriptor(Attr.prototype,"value").get.call({}));
    rejects("TypeError",()=>map.getNamedItem.call({},"class"));
    rejects("TypeError",()=>map.getNamedItem());
    rejects("TypeError",()=>p.getAttributeNodeNS(null));
    check(Object.getOwnPropertyDescriptor(Node.prototype,"nodeValue").get.call(first)==="start" &&
        !Reflect.set(map,0,null) && !Reflect.deleteProperty(map,"data-test") && map[0]===first,"descriptors");
    rejects("TypeError",()=>p.setAttributeNode({name:"id",value:"bad"}));
    rejects("HierarchyRequestError",()=>p.appendChild(first));
    rejects("HierarchyRequestError",()=>first.appendChild(document.createTextNode("x")));
    rejects("InvalidCharacterError",()=>document.createAttribute("bad name"));
    const observer=new MutationObserver(()=>{});
    observer.observe(p,{attributeOldValue:true});
    p.setAttribute("DATA-TEST","one");
    check(first.value==="one" && first===map[0],"retained identity");
    first.value="two";
    first.nodeValue="three";
    first.textContent=null;
    check(p.dataset.test==="" && p.getAttribute("data-test")==="" &&
        observer.takeRecords().map(r=>r.oldValue).join()==="start,one,two,three","changes");
    const replacement=document.createAttribute("Data-Test");
    replacement.value="new";
    check(map.setNamedItem(replacement)===first && first.ownerElement===null && first.value==="" &&
        replacement.ownerElement===p && p.setAttributeNode(replacement)===replacement &&
        map[0]===replacement && map.length===2 && observer.takeRecords().length===1,"replacement");
    first.value="detached";
    const other=document.createElement("div");
    rejects("InUseAttributeError",()=>other.setAttributeNode(replacement));
    rejects("NotFoundError",()=>other.removeAttributeNode(replacement));
    rejects("NotFoundError",()=>map.removeNamedItem("absent"));
    check(p.dataset.test==="new" && !other.hasAttributes() && !observer.takeRecords().length,"failed writes");
    check(map.removeNamedItem("DATA-TEST")===replacement && !replacement.ownerElement &&
        map.length===1 && map[0]===map.class && !("data-test" in map),"remove by name");
    p.removeAttribute("class");
    check(map.length===0 && !map.class && !p.hasAttributes(),"remove by key");
    const id=document.createAttribute("ID");
    check(p.setAttributeNode(id)===null && document.getElementById("attr-check")===null,"attach");
    id.value="attr-check";
    check(document.getElementById("attr-check")===p && p.removeAttributeNode(id)===id &&
        !document.getElementById("attr-check") && id.value==="attr-check","id invalidation");
    observer.disconnect();
    p.id="lower";
    check(document.getElementById("lower")===p && !document.getElementById("upper"),"cached ids");
    p.setAttributeNS(null,"ID","upper");
    check(p.getAttributeNS(null,"ID")==="upper" && p.getAttributeNS(null,"id")==="lower" &&
        p.id==="lower" && document.getElementById("lower")===p && !document.querySelector("#upper"),
        "preserve qualified case");
    p.removeAttributeNS(null,"ID");
    p.setAttributeNS(null,"id","upper");
    check(!document.getElementById("lower") && document.querySelector("#upper")===p,
        "lowercase namespace setter updates id");
    p.removeAttribute("id");
    other.innerHTML='<span title="kept"></span>';
    const span=other.firstChild, title=span.attributes.title, clone=span.cloneNode();
    const inert=document.implementation.createHTMLDocument(), copy=inert.importNode(title);
    check(copy!==title && !copy.ownerElement && copy.ownerDocument===inert && copy.value==="kept" &&
        clone.attributes.title!==title && clone.attributes.title.ownerElement===clone,"cloning");
    inert.adoptNode(other);
    check(title.ownerDocument===inert && title.ownerElement===span && span.attributes.title===title,"adoption");
    document.adoptNode(title);
    check(title.ownerDocument===document && !title.ownerElement && !span.attributes.length,"detachment");
    span.setAttribute("item","reserved");
    span.setAttribute("length","other");
    check(typeof span.attributes.item==="function" && span.attributes.length===2 &&
        span.attributes.getNamedItem("length").value==="other" && [...span.attributes][0].value==="reserved",
        "reserved names");
    const published=document.createAttribute("data-attr");
    p.setAttributeNode(published);
    published.value="published";
    return "ok";
})()
