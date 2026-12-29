// Table collections visit direct HTML children. Nested tables and foreign
// nodes with the same local names never contribute to an outer table.
const tableCollections=new WeakMap();
function tableCollection(owner,kind,read) {
    let views=tableCollections.get(owner);
    if(!views) tableCollections.set(owner,views=Object.create(null));
    if(!views[kind]) {
        const view=new HTMLCollection(owner);
        Object.defineProperty(view,"items",{value:()=>read(owner)});
        views[kind]=view;
    }
    return views[kind];
}
function tableChildren(parent,tag) {
    return parent.childNodes.filter(child=>htmlTag(child,tag));
}
function tableCells(row) {
    return row.childNodes.filter(child=>htmlTag(child,"td") || htmlTag(child,"th"));
}
function tablePart(table,tag) {
    return table.childNodes.find(child=>htmlTag(child,tag))??null;
}
function tableSection(node) {
    return htmlTag(node,"thead") || htmlTag(node,"tbody") || htmlTag(node,"tfoot");
}
function tableRows(table) {
    // Headers precede bodies and bare rows, footers follow them. Do not
    // reorder the document itself or assume a single header or footer.
    const first=[],rows=[],last=[];
    for(const child of table.childNodes) {
        if(htmlTag(child,"tr")) rows.push(child);
        else if(tableSection(child)) {
            const target=child.localName==="thead"?first:child.localName==="tfoot"?last:rows;
            for(const row of child.childNodes) if(htmlTag(row,"tr")) target.push(row);
        }
    }
    return first.concat(rows,last);
}
function sectionRows(section) {return tableChildren(section,"tr");}
function tableBodies(table) {return tableChildren(table,"tbody");}
function replaceTablePart(table,tag,node) {
    if(node!=null) {
        if(tag==="caption"?!htmlTag(node,"caption"):!tableSection(node))
            throw TypeError("Invalid table element");
        if(!htmlTag(node,tag)) throw new DOMException("Wrong table section","HierarchyRequestError");
    }
    tablePart(table,tag)?.remove();
    if(node==null) return;
    let before=null;
    if(tag==="caption") before=table.firstChild;
    if(tag==="thead") before=table.childNodes.find(child=>child.nodeType===1 &&
        !htmlTag(child,"caption") && !htmlTag(child,"colgroup"))??null;
    table.insertBefore(node,before);
}
function ensureTablePart(table,tag) {
    const present=tablePart(table,tag);
    if(present) return present;
    const node=nodeDocument(table).createElement(tag);
    replaceTablePart(table,tag,node);
    return node;
}
function addTableBody(table) {
    const body=nodeDocument(table).createElement("tbody");
    return table.insertBefore(body,tableBodies(table).at(-1)?.nextSibling??null);
}
function insertTableItem(owner,index,read,tag) {
    index>>=0;
    const items=read(owner);
    if(index < -1 || index>items.length) throw new DOMException("Invalid index","IndexSizeError");
    const before=index===-1?null:items[index]??null;
    const node=nodeDocument(owner).createElement(tag);
    let parent=owner;
    if(read===tableRows) {
        if(items.length) parent=(before||items.at(-1)).parentElement;
        else parent=tableBodies(owner).at(-1)||addTableBody(owner);
    }
    return parent.insertBefore(node,before);
}
function deleteTableItem(owner,args,read) {
    if(!args.length) throw TypeError("Expected an index");
    let index=args[0]>>0;
    const items=read(owner);
    if(index===-1) {
        if(!items.length) return;
        index=items.length-1;
    }
    if(index<0 || index>=items.length) throw new DOMException("Invalid index","IndexSizeError");
    items[index].remove();
}
function tableMethods(type) {
    const proto=type.prototype;
    for(const name of Object.getOwnPropertyNames(proto)) {
        if(name==="constructor") continue;
        const method=Object.getOwnPropertyDescriptor(proto,name).value;
        if(typeof method!=="function") continue;
        const wrapper=function(...args){
            if(htmlBrands.get(this)!==type) throw TypeError("Illegal invocation");
            return method.apply(this,args);
        };
        Object.defineProperties(wrapper,{name:{value:name},length:{value:method.length}});
        Object.defineProperty(proto,name,{enumerable:true,value:wrapper});
    }
}
class HTMLTableElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get rows(){return tableCollection(this,"rows",tableRows);}
    get tBodies(){return tableCollection(this,"bodies",tableBodies);}
    get caption(){return tablePart(this,"caption");}
    set caption(value){replaceTablePart(this,"caption",value);}
    get tHead(){return tablePart(this,"thead");}
    set tHead(value){replaceTablePart(this,"thead",value);}
    get tFoot(){return tablePart(this,"tfoot");}
    set tFoot(value){replaceTablePart(this,"tfoot",value);}
    createCaption(){return ensureTablePart(this,"caption");}
    createTHead(){return ensureTablePart(this,"thead");}
    createTFoot(){return ensureTablePart(this,"tfoot");}
    createTBody(){return addTableBody(this);}
    deleteCaption(){tablePart(this,"caption")?.remove();}
    deleteTHead(){tablePart(this,"thead")?.remove();}
    deleteTFoot(){tablePart(this,"tfoot")?.remove();}
    insertRow(index=-1){return insertTableItem(this,index,tableRows,"tr");}
    deleteRow(index){deleteTableItem(this,arguments,tableRows);}
}
class HTMLTableSectionElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get rows(){return tableCollection(this,"rows",sectionRows);}
    insertRow(index=-1){return insertTableItem(this,index,sectionRows,"tr");}
    deleteRow(index){deleteTableItem(this,arguments,sectionRows);}
}
class HTMLTableRowElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get cells(){return tableCollection(this,"cells",tableCells);}
    get rowIndex(){
        const parent=this.parentElement;
        const table=tableSection(parent)?parent.parentElement:parent;
        return htmlTag(table,"table")?tableRows(table).indexOf(this):-1;
    }
    get sectionRowIndex(){
        const parent=this.parentElement;
        if(tableSection(parent)) return sectionRows(parent).indexOf(this);
        return htmlTag(parent,"table")?tableRows(parent).indexOf(this):-1;
    }
    insertCell(index=-1){return insertTableItem(this,index,tableCells,"td");}
    deleteCell(index){deleteTableItem(this,arguments,tableCells);}
}
function tableSpan(node,key,max,zero=false) {
    const number=/^[\t\n\f\r ]*\+?(\d+)/.exec(node.getAttribute(key)??"");
    if(!number) return 1;
    const n=Number(number[1]);
    return !n && !zero?1:Math.min(n,max);
}
function setTableSpan(node,key,value,zero=false) {
    const n=value>>>0;
    node.setAttribute(key,n>2147483647 || (!zero && n===0)?1:n);
}
class HTMLTableCellElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get cellIndex(){
        const parent=this.parentElement;
        return htmlTag(parent,"tr")?tableCells(parent).indexOf(this):-1;
    }
    get colSpan(){return tableSpan(this,"colspan",1000);}
    set colSpan(value){setTableSpan(this,"colspan",value);}
    get rowSpan(){return tableSpan(this,"rowspan",65534,true);}
    set rowSpan(value){setTableSpan(this,"rowspan",value,true);}
    get scope(){
        const key=(this.getAttribute("scope")||"").toLowerCase();
        return ["row","col","rowgroup","colgroup"].includes(key)?key:"";
    }
    set scope(value){this.setAttribute("scope",`${value}`);}
}
class HTMLTableColElement extends Element {
    constructor(){throw TypeError("Illegal constructor");}
    get span(){return tableSpan(this,"span",1000);}
    set span(value){setTableSpan(this,"span",value);}
}
class HTMLTableCaptionElement extends Element { constructor(){throw TypeError("Illegal constructor");} }
for(const type of [HTMLTableElement,HTMLTableSectionElement,HTMLTableRowElement]) tableMethods(type);
htmlInterface("table",HTMLTableElement,["rows","tBodies","caption","tHead","tFoot"],
    ["align","border","frame","rules","summary","width"]);
htmlInterface("thead tbody tfoot",HTMLTableSectionElement,["rows"],["align","vAlign"]);
htmlInterface("tr",HTMLTableRowElement,["cells","rowIndex","sectionRowIndex"],["align","vAlign"]);
htmlInterface("th td",HTMLTableCellElement,["cellIndex","colSpan","rowSpan","scope"],
    ["abbr","headers","align","vAlign","height","width"]);
htmlInterface("col colgroup",HTMLTableColElement,["span"],["align","vAlign","width"]);
htmlInterface("caption",HTMLTableCaptionElement,[],["align"]);
