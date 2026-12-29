((group)=>{
    "use strict";
    const doc=document.implementation.createHTMLDocument();
    const make=tag=>doc.createElement(tag);
    const fails=(fn,name="TypeError")=>{try{fn();}catch(e){return e.name===name;}return false;};
    const types=[
        ["table","Table","rows"],["caption","TableCaption","align"],
        ["colgroup","TableCol","span"],["col","TableCol","span"],
        ["thead","TableSection","rows"],["tbody","TableSection","rows"],["tfoot","TableSection","rows"],
        ["tr","TableRow","cells"],["td","TableCell","cellIndex"],["th","TableCell","scope"]
    ];
    for(let i=0;i<types.length;i++) {
        if(group && (group==="first"?i>=4:group==="second"?i<4 || i>=7:group==="third"?i<7:true)) continue;
        const [tag,key,member]=types[i], C=window["HTML"+key+"Element"];
        const proto=Object.create(C.prototype), original=document.querySelector(tag);
        if(!fails(()=>new C()) || Object.getPrototypeOf(C.prototype)!==HTMLElement.prototype ||
            Object.prototype.toString.call(make(tag))!=="[object "+C.name+"]") return "constructor";
        const get=Object.getOwnPropertyDescriptor(C.prototype,member).get;
        if(!fails(()=>get.call(proto)) || !fails(()=>get.call(make("div"))) ||
            doc.createElementNS("urn:other",tag) instanceof C) return "brand";
        for(const node of [original,original.cloneNode(false),make(tag),doc.importNode(original,false)])
            if(Object.getPrototypeOf(node)!==C.prototype) return "prototype";
    }
    if(!group || group==="structure") {
        const t=make("table"), bodies=t.tBodies;
        if(t.caption || t.tHead || t.tFoot || bodies.length || bodies!==t.tBodies) return "empty";
        const body=t.createTBody(), foot=t.createTFoot(), group=make("colgroup");
        t.prepend(group);
        const cap=t.createCaption(), head=t.createTHead(), extra=t.createTBody();
        if(t.firstChild!==cap || cap!==t.createCaption() || t.createTFoot()!==foot ||
            group.nextSibling!==head || head!==t.createTHead() || head.nextSibling!==body ||
            body.nextSibling!==extra || extra.nextSibling!==foot || bodies[1]!==extra) return "order";
        if(!fails(()=>{t.tHead=body;},"HierarchyRequestError") || !fails(()=>{t.caption=body;}) ||
            t.tHead!==head || t.caption!==cap) return "wrong-type";
        const next=make("thead"); t.tHead=next;
        if(head.parentNode || t.tHead!==next || group.nextSibling!==next) return "replace";
        t.tHead=null; t.deleteCaption(); t.deleteTFoot(); t.deleteTHead();
        if(t.caption || t.tHead || t.tFoot || t.firstChild!==group || bodies.length!==2) return "delete";
    }
    if(!group || group==="rows") {
        const t=make("table"), rows=t.rows, foot=t.createTFoot(), last=foot.insertRow();
        const body=t.createTBody(), middle=body.insertRow(), head=t.createTHead(), first=head.insertRow();
        if(rows!==t.rows || rows.length!==3 || rows[0]!==first || rows[1]!==middle || rows[2]!==last ||
            last.rowIndex!==2 || last.sectionRowIndex!==0 || middle.rowIndex!==1) return "row-order";
        const before=t.insertRow(1), bare=t.insertRow();
        if(bare.parentNode!==foot || before.parentNode!==body || middle.sectionRowIndex!==1) return "parent";
        t.append(bare);
        if(bare.sectionRowIndex!==3 || bare.rowIndex!==3 || last.rowIndex!==4) return "bare";
        const inner=middle.insertCell().appendChild(make("table")), nested=inner.insertRow();
        if(nested.parentNode!==inner.tBodies[0] || rows.length!==5 || nested.rowIndex!==0) return "nested";
        if(!fails(()=>body.insertRow(-2),"IndexSizeError") || !fails(()=>t.deleteRow(5),"IndexSizeError") ||
            !fails(()=>t.deleteRow()) || !fails(()=>t.insertRow.call(body))) return "invalid";
        body.deleteRow(0); t.deleteRow(-1); t.deleteRow(0);
        if(before.rowIndex!==-1 || before.sectionRowIndex!==-1 || rows.length!==2 ||
            rows[0]!==middle || rows[1]!==bare || head.rows.length || foot.rows.length) return "removed";
        t.deleteRow(0); t.deleteRow(0); t.deleteRow(-1);
        if(t.insertRow().parentNode!==body) return "body";
    }
    if(!group || group==="cells") {
        const row=make("tr"), cells=row.cells, text=doc.createTextNode("x");
        row.append(text,doc.createElementNS("urn:foreign","td"));
        const end=row.insertCell(), start=row.insertCell(0), heading=make("th");
        row.prepend(heading);
        if(cells!==row.cells || cells.length!==3 || cells[1]!==start || cells[2]!==end ||
            heading.cellIndex!==0 || end.cellIndex!==2 || end.ownerDocument!==doc) return "cell-order";
        if(!fails(()=>row.deleteCell(3),"IndexSizeError") ||
            !fails(()=>row.insertCell(-2),"IndexSizeError") || !fails(()=>row.deleteCell())) return "index";
        start.colSpan=0; start.rowSpan=0;
        if(start.colSpan!==1 || start.rowSpan!==0) return "zero";
        start.colSpan=2000; start.rowSpan=80000;
        if(start.colSpan!==1000 || start.rowSpan!==65534) return "limit";
        heading.scope="RowGroup";
        if(heading.scope!=="rowgroup" || heading.getAttribute("scope")!=="RowGroup") return "scope";
        const col=make("col"); col.setAttribute("span","  +4x");
        if(col.span!==4) return "span";
        row.deleteCell(-1); row.deleteCell(0);
        if(start.cellIndex!==0 || heading.cellIndex!==-1 || cells.length!==1) return "cell-delete";
    }
    return "ok";
})
