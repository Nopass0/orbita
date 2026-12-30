// A shared offline probe. Even in the active document the instruction must
// stay in the DOM without becoming a script, stylesheet request or text row.
const inertInstruction=(()=>{
    function check(ok,label) { if(!ok) throw Error(label); }
    function rejects(fn,name) {
        try { fn(); }
        catch(e) {
            if(name==="TypeError"?e instanceof TypeError:e instanceof DOMException && e.name===name)
                return;
            throw e;
        }
        throw Error("expected "+name);
    }
    // Prototype patchers need all four interfaces in the same realm.
    const types=["Text","Comment","CDATASection","ProcessingInstruction"];
    const derived=types.map(key=>Object.create(window[key].prototype));
    check(derived.every((x,i)=>x instanceof CharacterData && x instanceof window[types[i]]) &&
          new Set(derived.map(Object.getPrototypeOf)).size===4,"character interfaces");
    const Ctor=window[types[3]];
    check(Object.getPrototypeOf(Ctor.prototype)===CharacterData.prototype &&
          Node.PROCESSING_INSTRUCTION_NODE===7 && Node.prototype.PROCESSING_INSTRUCTION_NODE===7 &&
          NodeFilter.SHOW_PROCESSING_INSTRUCTION===64,"interface");
    rejects(()=>new ProcessingInstruction(),"TypeError");
    rejects(()=>Object.create(Ctor.prototype).target,"TypeError");
    rejects(()=>document.createProcessingInstruction("name"),"TypeError");
    rejects(()=>Document.prototype.createProcessingInstruction.call({},"name",""),"TypeError");
    rejects(()=>document.createProcessingInstruction(Symbol(),""),"TypeError");
    rejects(()=>document.createProcessingInstruction("name",Symbol()),"TypeError");
    const xml=document.implementation.createDocument(null,"Doc"), root=xml.documentElement;
    for(const owner of [document,xml]) {
        for(const name of ["","2x","-x","a b","a\t","\u00b7A","\ud800","\u{F0000}"])
            rejects(()=>owner.createProcessingInstruction(name,"ok"),"InvalidCharacterError");
        for(const name of ["x:y",":","A\u00b7B","\u{10000}","\u{EFFFF}"]) {
            const item=owner.createProcessingInstruction(name,null);
            check(item.ownerDocument===owner && item.target===name && item.data==="null","name");
        }
        rejects(()=>owner.createProcessingInstruction("x","a?>b"),"InvalidCharacterError");
    }
    const order=[];
    rejects(()=>xml.createProcessingInstruction({toString(){order.push("T");return " ";}},
        {toString(){order.push("D");return "";}}),"InvalidCharacterError");
    check(order.join("")==="TD","convert before validation");
    const item=xml.createProcessingInstruction("Hint","A🌎B");
    check(item instanceof Ctor && item instanceof CharacterData && !(item instanceof Text) &&
          item.nodeName===item.target && item.target==="Hint" && item.nodeType===7 &&
          item.length===4 && item.substringData(1,2)==="🌎" && item.nodeValue===item.textContent &&
          Object.prototype.toString.call(item)==="[object ProcessingInstruction]","identity");
    check(!Reflect.set(item,"target","changed") && item.target==="Hint","readonly target");
    rejects(()=>item.append("x"),"HierarchyRequestError");
    xml.insertBefore(item,root);
    check(xml.firstChild===item && xml.documentElement===root,"document child");
    root.append("A","B",item,"C","D");
    root.normalize();
    check(root.childNodes.length===3 && root.textContent==="ABCD" &&
          root.firstChild.wholeText==="AB" && root.lastChild.wholeText==="CD" &&
          root.innerHTML==="AB<?Hint A🌎B?>CD","xml");
    const walker=xml.createTreeWalker(root,NodeFilter.SHOW_PROCESSING_INSTRUCTION);
    check(walker.nextNode()===item && !walker.nextNode(),"walker");
    const range=xml.createRange();
    range.selectNodeContents(item);
    check(range.endOffset===4 && !range.toString(),"range length");
    rejects(()=>range.setEnd(item,5),"IndexSizeError");
    range.setStart(root.firstChild,1);range.setEnd(item,3);
    check(range.toString()==="B","range ends in instruction");
    range.setStart(item,2);range.setEnd(root.lastChild,1);
    check(range.toString()==="C","range starts in instruction");
    const observer=new MutationObserver(()=>{});
    observer.observe(root,{subtree:true,characterData:true,characterDataOldValue:true});
    item.nodeValue="abc"; item.textContent="xyz"; item.replaceData(1,1,"X");
    const records=observer.takeRecords();
    observer.disconnect();
    check(records.length===3 && records.every(r=>r.type==="characterData" && r.target===item) &&
          records.map(r=>r.oldValue).join("|")==="A🌎B|abc|xyz" && item.data==="xXz","changes");
    const copy=root.cloneNode(true).childNodes[1], imported=document.importNode(item);
    check(copy!==item && copy instanceof Ctor && copy.target==="Hint" && copy.data==="xXz" &&
          copy.ownerDocument===xml && imported.ownerDocument===document && imported.target==="Hint" &&
          imported.data==="xXz" && item.parentNode===root,"copy");
    const html=document.implementation.createHTMLDocument();
    html.body.append(html.adoptNode(item));
    check(root.childNodes.length===2 && html.body.innerHTML==="<?Hint xXz>" &&
          !html.body.textContent && !html.body.children.length,"html");
    const marker=xml.createProcessingInstruction("xml-stylesheet",'href="privateExample.css"');
    root.append(marker);
    return marker;
})();
