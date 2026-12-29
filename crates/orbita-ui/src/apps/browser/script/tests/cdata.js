// Shared offline probe. Nothing in the detached documents may start I/O.
const cdataNonMarkup=(()=>{
    function check(condition,where) { if(!condition) throw Error(where); }
    function rejects(fn,name,code) {
        try { fn(); } catch(e) {
            if(name==="TypeError"?e instanceof TypeError:
                e instanceof DOMException && e.name===name && e.code===code) return;
            throw e;
        }
        throw Error("missing "+name);
    }
    const api=document.implementation;
    const bad="]]>";
    check(Object.getPrototypeOf(CDATASection.prototype)===Text.prototype &&
          Node.CDATA_SECTION_NODE===4 && Node.prototype.CDATA_SECTION_NODE===4 &&
          NodeFilter.SHOW_CDATA_SECTION===8,"prototype");
    rejects(()=>new CDATASection(),"TypeError");
    rejects(()=>new XMLDocument(),"TypeError");
    rejects(()=>document.createCDATASection(),"TypeError");
    rejects(()=>Document.prototype.createCDATASection.call({},"x"),"TypeError");
    rejects(()=>document.createCDATASection("x"),"NotSupportedError",DOMException.NOT_SUPPORTED_ERR);
    const detached=api.createHTMLDocument();
    Object.defineProperty(detached,"contentType",{value:"application/xml"});
    rejects(()=>detached.createCDATASection(bad),"NotSupportedError",9);
    const type=api.createDocumentType("p:Root","","");
    rejects(()=>api.createDocument(null,"p:Root",type),"NamespaceError",14);
    rejects(()=>api.createDocument("urn:test","p:a:b",type),"InvalidCharacterError",5);
    rejects(()=>api.createDocument(null,"Root",document.body),"TypeError");
    check(type.ownerDocument===document && !type.parentNode,"doctype rollback");
    const xml=api.createDocument("urn:test","p:Root",type), root=xml.documentElement;
    check(xml instanceof Document && xml instanceof XMLDocument && !(xml instanceof HTMLDocument) &&
          xml.contentType==="application/xml" && xml.defaultView===null && !xml.body &&
          xml.doctype===type && type.ownerDocument===xml &&
          root.namespaceURI==="urn:test" && root.localName==="Root" &&
          root.nodeName==="p:Root" && root.tagName==="p:Root" && root.prefix==="p","document");
    const child=xml.createElement("CamelCase");
    check(!child.namespaceURI && child.nodeName==="CamelCase" && child.ownerDocument===xml,"case");
    const blank=new Document();
    check(blank.contentType==="application/xml" && !blank.documentElement &&
          blank.createCDATASection(null).data==="null","new Document");
    check(!api.createDocument(null,null).documentElement,"empty root");
    check(api.createDocument("http://www.w3.org/2000/svg","svg").contentType==="image/svg+xml","svg");
    const xhtml=api.createDocument("http://www.w3.org/1999/xhtml","html");
    check(xhtml.contentType==="application/xhtml+xml" && xhtml.createCDATASection("ok").length===2,"xhtml");
    rejects(()=>xml.createCDATASection("x"+bad+"tail"),"InvalidCharacterError",5);
    rejects(()=>xml.createCDATASection(Symbol()),"TypeError");
    const data=xml.createCDATASection("A🌎B");
    check(data instanceof CDATASection && data instanceof Text && data instanceof CharacterData &&
          data instanceof Node && data.nodeType===4 && data.nodeName==="#cdata-section" &&
          data.ownerDocument===xml && data.length===4 && data.substringData(1,2)==="🌎" &&
          data.nodeValue===data.data && data.data===data.textContent &&
          Object.prototype.toString.call(data)==="[object CDATASection]","node");
    rejects(()=>xml.appendChild(data),"HierarchyRequestError",3);
    rejects(()=>data.append("child"),"HierarchyRequestError",3);
    rejects(()=>data.splitText(5),"IndexSizeError",1);
    root.append("left","+",data,"+","right",xml.createComment("stop"),"tail");
    root.normalize();
    check(root.childNodes.length===5 && data.wholeText==="left+A🌎B+right" &&
          root.firstChild.wholeText===data.wholeText && root.textContent==="left+A🌎B+righttail" &&
          root.innerHTML==="left+<![CDATA[A🌎B]]>+right<!--stop-->tail","adjacency");
    const walker=xml.createTreeWalker(root,NodeFilter.SHOW_CDATA_SECTION);
    check(walker.nextNode()===data && walker.nextNode()===null,"walker");
    const range=xml.createRange();
    range.setStart(data,1);
    range.setEnd(data,3);
    check(range.toString()==="🌎","range");
    const observer=new MutationObserver(()=>{});
    observer.observe(root,{subtree:true,characterData:true,characterDataOldValue:true});
    data.nodeValue="abc"; data.textContent="def";
    data.replaceData(1,1,"G"); data.appendData("!");
    const records=observer.takeRecords();
    observer.disconnect();
    check(records.length===4 && records.every(r=>r.target===data && r.type==="characterData") &&
          records.map(r=>r.oldValue).join("|")==="A🌎B|abc|def|dGf" && data.data==="dGf!","observer");
    const suffix=data.splitText(2);
    check(suffix.nodeType===3 && suffix.ownerDocument===xml && suffix.previousSibling===data &&
          data.data==="dG" && suffix.data==="f!" && data.wholeText==="left+dGf!+right","split");
    const copy=root.cloneNode(true), imported=document.importNode(data);
    check(copy.prefix==="p" && copy.nodeName==="p:Root" && copy.ownerDocument===xml &&
          copy.childNodes[1] instanceof CDATASection && copy.childNodes[1]!==data &&
          copy.childNodes[1].ownerDocument===xml && imported instanceof CDATASection &&
          imported.ownerDocument===document && data.ownerDocument===xml,"clone");
    const literal=xml.createCDATASection("<script>bad()</script>&");
    child.append(literal);
    const div=detached.createElement("div");
    div.append(detached.adoptNode(literal));
    check(!child.firstChild && literal.ownerDocument===detached &&
          div.innerHTML==="&lt;script&gt;bad()&lt;/script&gt;&amp;" && !div.children.length,
          "adoption");
    return literal;
})();
