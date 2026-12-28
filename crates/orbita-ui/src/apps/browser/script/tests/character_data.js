(()=>{
    const check=(ok,name)=>{if(!ok) throw Error(name)};
    function throws(name,fn) {
        try { fn(); } catch(e) { if(e.name===name) return; throw e; }
        throw Error("Missing "+name);
    }
    const p=document.createElement("p"), t=document.createTextNode("A🌐B"), c=document.createComment("x");
    p.append(t,c,"C","");
    check(t instanceof Text && t instanceof CharacterData && c instanceof CharacterData &&
        c instanceof Comment && !(c instanceof Text) && c.cloneNode() instanceof Comment,"prototypes");
    throws("TypeError",()=>new CharacterData());
    check(t.length===4 && t.substringData(1,2)==="🌐" && t.substringData(4,8)==="","UTF-16");
    const observer=new MutationObserver(()=>{});
    observer.observe(p,{subtree:true,characterDataOldValue:true,childList:true});
    throws("IndexSizeError",()=>t.deleteData(-1,1));
    throws("IndexSizeError",()=>t.splitText(5));
    throws("HierarchyRequestError",()=>c.appendChild(t));
    t.insertData(4,"!");
    t.replaceData(3,99,"Z");
    t.deleteData(1,2);
    t.appendData(0);
    c.data=null;
    const records=observer.takeRecords();
    check(records.length===5 && records.every(r=>r.type==="characterData") && records[4].target===c &&
        records.map(r=>r.oldValue).join("|")==="A🌐B|A🌐B!|A🌐Z|AZ|x","mutations");
    check(t.nodeValue==="AZ0" && p.textContent==="AZ0C" && c.data==="","aliases");
    const tail=t.splitText(1), [add,edit]=observer.takeRecords();
    observer.disconnect();
    check(add.addedNodes[0]===tail && add.nextSibling===c && edit.target===t && edit.oldValue==="AZ0" &&
        tail.parentNode===p && tail.data==="Z0" && tail.wholeText==="AZ0","split");
    p.normalize();
    check(t.nextSibling===c && !tail.parentNode && p.childNodes.length===3 && t.data==="AZ0","normalize");
    return "ok";
})()
