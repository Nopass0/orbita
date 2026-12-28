(() => {
    const check=(ok,label)=>{if(!ok) throw Error(label);};
    function rejects(name,fn) {
        try { fn(); } catch(e) { if(e.name===name) return; throw e; }
        throw Error("Missing "+name);
    }
    const el=document.createElementNS("http://www.w3.org/2000/svg","a");
    const map=el.attributes, x="http://www.w3.org/1999/xlink";
    const link=document.createAttributeNS(x,"xlink:href");
    link.value="local";
    check(link.prefix==="xlink" && link.localName==="href" && link.namespaceURI===x &&
        link.name==="xlink:href" && map.setNamedItemNS(link)===null,"namespace");
    el.setAttribute("href","plain");
    el.setAttribute("viewBox","0 0 1 1");
    check(el.hasAttributeNS(x,"href") && el.getAttributeNS(x,"href")==="local" &&
        el.getAttribute("xlink:href")==="local" && el.getAttributeNS(null,"href")==="plain" &&
        map.getNamedItemNS(x,"href")===link && el.getAttributeNodeNS(x,"href")===link &&
        !el.hasAttribute("viewbox") && el.getAttribute("viewBox")==="0 0 1 1","lookup");
    const all=new MutationObserver(()=>{}), filtered=new MutationObserver(()=>{});
    all.observe(el,{attributeOldValue:true});
    filtered.observe(el,{attributeFilter:["href"]});
    el.setAttributeNS(x,"xlink:href","changed");
    const clone=el.cloneNode(true);
    check(clone.getAttributeNS(x,"href")==="changed" && clone.getAttributeNodeNS(x,"href")!==link &&
        link.value==="changed" && map.removeNamedItemNS(x,"href")===link && !link.ownerElement &&
        el.getAttributeNS(x,"href")===null && el.getAttribute("href")==="plain","remove");
    el.removeAttributeNS("","href");
    const records=all.takeRecords();
    check(records.length===3 && records[0].attributeName==="href" && records[0].attributeNamespace===x &&
        records[0].oldValue==="local" && records[1].oldValue==="changed" &&
        records[2].attributeNamespace===null && filtered.takeRecords().length===1,"observer");
    all.disconnect();
    filtered.disconnect();
    rejects("NamespaceError",()=>document.createAttributeNS(null,"x:name"));
    rejects("NamespaceError",()=>document.createAttributeNS("urn:other","xml:id"));
    rejects("InvalidCharacterError",()=>el.setAttributeNS(x,"x:y:z","v"));
    rejects("NotFoundError",()=>map.removeNamedItemNS(x,"href"));
    const events=[];
    class TestAttr extends HTMLElement {
        static get observedAttributes(){return ["role"];}
        attributeChangedCallback(...args){events.push(args.join("|"));}
    }
    customElements.define("x-attr-test",TestAttr);
    const node=document.createElement("x-attr-test");
    node.setAttributeNS("urn:example","p:role","first");
    node.setAttributeNS("urn:second","p:role","other");
    node.getAttributeNodeNS("urn:example","role").value="last";
    node.removeAttributeNS("urn:example","role");
    check(events.join()==="role||first|urn:example,role||other|urn:second,role|first|last|urn:example,role|last||urn:example" &&
        node.getAttribute("p:role")==="other" && node.getAttributeNames().join()==="p:role","reactions");
    return "ok";
})()
