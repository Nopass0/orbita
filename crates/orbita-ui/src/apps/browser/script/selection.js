// Document-local script selections. Boundary offsets in text are UTF-16
// indices; element offsets are positions between children. No platform
// clipboard or selection outside this document is exposed.
function rangeLength(n) {
    if(!(n instanceof Node)) throw TypeError("Expected Node");
    return n.nodeType===3 || n.nodeType===8 ? n._raw.length : n.childNodes.length;
}
function rangePoint(n,offset) {
    const i=Number(offset)>>>0;
    if(i>rangeLength(n)) throw new DOMException("Offset outside node","IndexSizeError");
    return [n,i];
}
function rangeNeighbor(n,after) {
    if(!(n instanceof Node)) throw TypeError("Expected Node");
    const parent=parentOf(n);
    if(!parent) throw new DOMException("Node has no parent","InvalidNodeTypeError");
    return [parent,parent.childNodes.indexOf(n)+Number(after)];
}
function rangeOrder([a,i],[b,j]) {
    if(a===b) return i-j;
    const left=[],right=[];
    for(let n=a;n;n=parentOf(n)) left.push(n);
    for(let n=b;n;n=parentOf(n)) right.push(n);
    if(left.at(-1)!==right.at(-1)) return null;
    let common;
    while(left.length && right.length && left.at(-1)===right.at(-1)) {
        common=left.pop();right.pop();
    }
    const l=left.length?common.childNodes.indexOf(left.at(-1)):i;
    const r=right.length?common.childNodes.indexOf(right.at(-1)):j;
    return l-r || (left.length?1:-1);
}
class Range {
    constructor() { this._start=this._end=[doc,0]; }
    get startContainer() { return this._start[0]; }
    get endContainer() { return this._end[0]; }
    get startOffset() { return this._start[1]; }
    get endOffset() { return this._end[1]; }
    get collapsed() { return rangeOrder(this._start,this._end)===0; }
    get commonAncestorContainer() {
        for(let n=this.startContainer;n;n=parentOf(n)) if(n.contains(this.endContainer)) return n;
        return null;
    }
    setStart(n,i) {
        const start=rangePoint(n,i), cmp=rangeOrder(start,this._end);
        if(cmp===null || cmp>0) this._end=start;
        this._start=start;
    }
    setEnd(n,i) {
        const end=rangePoint(n,i),cmp=rangeOrder(this._start,end);
        if(cmp===null || cmp>0) this._start=end;
        this._end=end;
    }
    setStartBefore(n) { this.setStart(...rangeNeighbor(n,false)); }
    setStartAfter(n) { this.setStart(...rangeNeighbor(n,true)); }
    setEndBefore(n) { this.setEnd(...rangeNeighbor(n,false)); }
    setEndAfter(n) { this.setEnd(...rangeNeighbor(n,true)); }
    selectNodeContents(n) { const length=rangeLength(n); this._start=[n,0]; this._end=[n,length]; }
    selectNode(n) { this._start=rangeNeighbor(n,false); this._end=rangeNeighbor(n,true); }
    collapse(start=false) { if(start) this._end=this._start; else this._start=this._end; }
    cloneRange() {
        const copy=new Range();
        copy._start=this._start.slice();copy._end=this._end.slice();
        return copy;
    }
    isPointInRange(n,i) {
        const p=rangePoint(n,i),cmp=rangeOrder(this._start,p);
        return cmp!==null && cmp<=0 && rangeOrder(p,this._end)<=0;
    }
    intersectsNode(n) {
        if(!(n instanceof Node)) throw TypeError("Expected Node");
        if(this.startContainer.getRootNode()!==n.getRootNode()) return false;
        return !parentOf(n) || (rangeOrder(rangeNeighbor(n,false),this._end)<0 &&
            rangeOrder(rangeNeighbor(n,true),this._start)>0);
    }
    createContextualFragment(markup) {
        const owner=nodeDocument(this.startContainer);
        return owned(parseFragment(string(markup),owner!==doc),owner);
    }
    toString() {
        const root=this.commonAncestorContainer;
        if(!root || this.collapsed) return "";
        // Iterative traversal avoids recursively concatenating large subtrees.
        const todo=[[root,0]],parts=[];
        let inside=false;
        while(todo.length) {
            const item=todo.at(-1),n=item[0],index=item[1];
            if(n.nodeType===3 || n.nodeType===8) {
                if(n===this.startContainer) inside=true;
                if(inside && n.nodeType===3) parts.push(n._raw.slice(
                    n===this.startContainer?this.startOffset:0,
                    n===this.endContainer?this.endOffset:undefined));
                if(n===this.endContainer) break;
                todo.pop();
                continue;
            }
            if(n===this.startContainer && index===this.startOffset) inside=true;
            if(n===this.endContainer && index===this.endOffset) break;
            if(index>=n.childNodes.length) todo.pop();
            else { item[1]++; todo.push([n.childNodes[index],0]); }
        }
        return parts.join("");
    }
}
const selectionToken={};
class Selection {
    constructor(token) {
        if(token!==selectionToken) throw TypeError("Illegal constructor");
        this._range=null;
        this._backward=false;
    }
    get type() { return !this._range?"None":this.isCollapsed?"Caret":"Range"; }
    get rangeCount() { return this._range?1:0; }
    get isCollapsed() { return !this._range || this._range.collapsed; }
    get anchorNode() { return (this._backward?this._range?.endContainer:this._range?.startContainer)??null; }
    get focusNode() { return (this._backward?this._range?.startContainer:this._range?.endContainer)??null; }
    get anchorOffset() { return (this._backward?this._range?.endOffset:this._range?.startOffset)??0; }
    get focusOffset() { return (this._backward?this._range?.startOffset:this._range?.endOffset)??0; }
    getRangeAt(index) {
        if(!this._range || (Number(index)>>>0)) throw new DOMException("No such range","IndexSizeError");
        return this._range;
    }
    _set(range,backward=false) {
        if(range && range.startContainer.getRootNode()!==doc) return;
        if(this._range===range && this._backward===backward) return;
        this._range=range;
        this._backward=backward;
        if(this._scheduled) return;
        this._scheduled=true;
        enqueueMicrotask(()=>{
            this._scheduled=false;
            doc.dispatchEvent(new Event("selectionchange"));
        });
    }
    addRange(range) {
        if(!(range instanceof Range)) throw TypeError("Expected Range");
        if(!this._range) this._set(range);
    }
    removeAllRanges() { this._set(null); }
    empty() { this.removeAllRanges(); }
    removeRange(range) {
        if(range!==this._range) throw new DOMException("Unknown range","NotFoundError");
        this.removeAllRanges();
    }
    collapse(node,offset=0) {
        if(node===null) return this.removeAllRanges();
        this.setBaseAndExtent(node,offset,node,offset);
    }
    setPosition(node,offset=0) { this.collapse(node,offset); }
    selectAllChildren(n) { const range=new Range();range.selectNodeContents(n);this._set(range); }
    setBaseAndExtent(a,i,b,j) {
        const from=rangePoint(a,i),to=rangePoint(b,j),cmp=rangeOrder(from,to);
        if(cmp===null) return;
        const range=new Range();
        [range._start,range._end]=cmp<=0?[from,to]:[to,from];
        this._set(range,cmp>0);
    }
    extend(n,i=0) {
        if(!this._range) throw new DOMException("No selection","InvalidStateError");
        this.setBaseAndExtent(this.anchorNode,this.anchorOffset,n,i);
    }
    containsNode(n,partial=false) {
        const range=this._range;
        if(!range || !parentOf(n)) return false;
        return partial?range.intersectsNode(n):range.isPointInRange(...rangeNeighbor(n,false)) &&
            range.isPointInRange(...rangeNeighbor(n,true));
    }
    toString() { return this._range?.toString()??""; }
}
let documentSelection;
function getSelection() { return documentSelection??=new Selection(selectionToken); }
Document.prototype.getSelection=function(){return this===doc?getSelection():null;};
Document.prototype.createRange=function(){
    const range=new Range();
    if(this!==doc) range.setStart(this,0);
    return range;
};
Object.assign(win,{Range,Selection,getSelection});
