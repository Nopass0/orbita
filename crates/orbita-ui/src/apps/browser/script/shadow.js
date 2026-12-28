// The light DOM keeps its original parent links, identities and mutation
// records. Only the renderer and the event path use the composed tree.
const shadows=new WeakMap(), roots=new WeakMap(), sheets=new WeakMap(), adopted=new WeakMap();
const shadowToken=Symbol(), waitingSlots=new Set(), eventRoutes=new WeakMap();
const shadowHosts=new Set("article aside blockquote body div footer h1 h2 h3 h4 h5 h6 header main nav p section span".split(" "));
// Detached documents also have composed events and slots. Only a shadow
// tree belonging to the active document affects native serialization.
let focusedNode=null, hasPageShadow=false, renderedSheets;

function inclusiveParent(node) { return node.parentNode || roots.get(node)?.host; }
function inclusiveContains(root,n) {
    for(;n;n=inclusiveParent(n)) if(n===root) return true;
    return false;
}
function* withShadow(root) {
    const stack=[root];
    while(stack.length) {
        const node=stack.pop();
        yield node;
        for(let i=node.childNodes.length-1;i>=0;--i) stack.push(node.childNodes[i]);
        const shadow=shadows.get(node);
        if(shadow) stack.push(shadow);
    }
}
function retarget(target,observer) {
    // A light child projected through a slot retains its original target.
    while(target instanceof Node) {
        const root=target.getRootNode();
        if(!roots.has(root) || inclusiveContains(root,observer)) break;
        target=roots.get(root).host;
    }
    return target;
}
function visibleTo(node,observer) {
    while(node instanceof Node) {
        const root=node.getRootNode(), data=roots.get(root);
        if(!data) break;
        if(data.mode==="closed" && !inclusiveContains(root,observer)) return false;
        node=data.host;
    }
    return true;
}
function route(event) {
    const path=eventRoutes.get(event);
    if(!path) return [];
    if(!hasShadow) return path.slice();
    return path.filter(node=>visibleTo(node,event.currentTarget));
}
function dispatchComposed(start,event) {
    const path=[], targets=[], origin=start.getRootNode();
    for(let n=start;n;) {
        path.push(n);
        targets.push(retarget(start,n));
        if(n===win) break;
        if(n===origin && roots.has(n) && !event.composed) break;
        n=n===doc ? win : assigned(n) || inclusiveParent(n);
    }
    eventRoutes.set(event,path);
    try {
        for(let i=path.length-1;i>0&&!event.cancelBubble;--i) {
            event.target=targets[i];
            notify(path[i],event,true,path[i]===event.target?2:1);
        }
        if(!event.cancelBubble) {
            event.target=start;
            notify(start,event,true,2);
            if(!event.immediate) notify(start,event,false,2);
        }
        for(let i=1;i<path.length&&!event.cancelBubble;++i) {
            event.target=targets[i];
            if(event.bubbles || path[i]===event.target)
                notify(path[i],event,false,path[i]===event.target?2:3);
        }
        return !event.defaultPrevented;
    } finally {
        event.currentTarget=null;
        event.eventPhase=0;
        event.target=targets.at(-1);
        eventRoutes.delete(event);
        event.cancelBubble=event.immediate=false;
    }
}

function distribution(root) {
    const data=roots.get(root);
    if(data.current) return data.current;
    const first=new Map(), nodes=new Map(), slots=new Map();
    for(const slot of descendants(root)) {
        if(!(slot instanceof HTMLSlotElement)) continue;
        const name=slot.getAttribute("name") || "";
        if(!first.has(name)) first.set(name,slot);
        nodes.set(slot,[]);
    }
    if(first.size) for(const child of data.host.childNodes) {
        if(child.nodeType!==1 && child.nodeType!==3) continue;
        const slot=first.get(child.nodeType===1?child.getAttribute("slot")||"":"");
        if(slot) {
            nodes.get(slot).push(child);
            slots.set(child,slot);
        }
    }
    return data.current={nodes,slots};
}
function assigned(node) {
    const root=shadows.get(node.parentNode);
    return root && distribution(root).slots.get(node);
}
function assignedSlot() {
    const slot=assigned(this);
    return slot && roots.get(slot.getRootNode())?.mode==="open"?slot:null;
}
function assignedList(slot) {
    const root=slot.getRootNode();
    return roots.has(root)?distribution(root).nodes.get(slot):undefined;
}
function signalSlot(node) {
    if(!waitingSlots.size) enqueueMicrotask(()=>{
        const queued=Array.from(waitingSlots);
        waitingSlots.clear();
        for(const slot of queued) slot.dispatchEvent(new Event("slotchange",{bubbles:true}));
    });
    waitingSlots.add(node);
}
function invalidateRoot(root) {
    const data=roots.get(root);
    if(!data) return;
    data.current=null;
    if(nodeDocument(root)===doc && root.isConnected) dirty=true;
    if(data.pending) return;
    data.pending=true;
    enqueueMicrotask(()=>{
        data.pending=false;
        const after=distribution(root).nodes, before=data.previous;
        data.previous=after;
        for(const slot of new Set([...before.keys(),...after.keys()])) {
            const old=before.get(slot)||[], next=after.get(slot)||[];
            if(old.length!==next.length || old.some((n,i)=>n!==next[i])) signalSlot(slot);
        }
    });
}
function invalidateSlots(node,attribute) {
    if(!attribute || attribute==="slot") invalidateRoot(shadows.get(attribute?node.parentNode:node));
    if(!attribute || (attribute==="name" && node instanceof HTMLSlotElement)) {
        const root=node.getRootNode();
        if(roots.has(root)) {
            invalidateRoot(root);
            if(!attribute && node instanceof HTMLSlotElement && !assignedList(node)?.length)
                signalSlot(node);
        }
    }
}
class HTMLSlotElement extends Element {
    constructor(){super("slot");}
    assignedNodes(options) {
        const nodes=assignedList(this);
        if(!nodes) return [];
        if(!options?.flatten) return nodes.slice();
        const out=[],stack=[this];
        while(stack.length) {
            const n=stack.pop(), assigned=n instanceof HTMLSlotElement?assignedList(n):undefined;
            if(assigned) {
                const children=assigned.length?assigned:n.childNodes;
                for(let i=children.length-1;i>=0;--i) stack.push(children[i]);
            } else if(n.nodeType===1 || n.nodeType===3) out.push(n);
        }
        return out;
    }
    assignedElements(options){return this.assignedNodes(options).filter(n=>n.nodeType===1);}
}
class ShadowRoot extends DocumentFragment {
    constructor(token,host,mode,focus) {
        super();
        if(token!==shadowToken) throw TypeError("Illegal constructor");
        roots.set(this,{host,mode,focus,current:null,previous:new Map(),pending:false});
    }
    get host(){return roots.get(this).host;}
    get mode(){return roots.get(this).mode;}
    get delegatesFocus(){return roots.get(this).focus;}
    get slotAssignment(){return "named";}
    elementsFromPoint(x,y){return Document.prototype.elementsFromPoint.call(this,x,y);}
    elementFromPoint(x,y){return this.elementsFromPoint(x,y)[0] || null;}
    get activeElement(){
        if(!focusedNode || !inclusiveContains(this,focusedNode)) return null;
        return retarget(focusedNode,this);
    }
    get innerHTML(){return this.childNodes.map(html).join("");}
    set innerHTML(value){this.replaceChildren(parseFragment(value,nodeDocument(this)!==doc));}
    cloneNode(){throw new DOMException("Cannot clone a shadow root","NotSupportedError");}
}
Object.defineProperties(Element.prototype,{
    shadowRoot:{configurable:true,get(){
        const shadow=shadows.get(this);
        return shadow?.mode==="open"?shadow:null;
    }},
    attachShadow:{configurable:true,writable:true,value(options){
        const mode=options?.mode;
        if(mode!=="open" && mode!=="closed") throw TypeError("Expected a shadow mode");
        if(this.namespaceURI!=="http://www.w3.org/1999/xhtml" ||
            !(shadowHosts.has(this.localName) || validName(this.localName)) || shadows.has(this) ||
            (options.slotAssignment!==undefined && options.slotAssignment!=="named") ||
            definitionsFor.get(this)?.ctor?.disabledFeatures?.includes("shadow"))
            throw new DOMException("Cannot attach a shadow root","NotSupportedError");
        const root=owned(new ShadowRoot(shadowToken,this,mode,!!options.delegatesFocus),nodeDocument(this));
        hasShadow=true;
        shadows.set(this,root);
        if(nodeDocument(this)===doc) {
            hasPageShadow=true;
            if(handles instanceof InitialTree) handles.expand(this);
            if(this.isConnected) dirty=true;
        }
        return root;
    }}
});
for(const proto of [Element.prototype,Text.prototype])
    Object.defineProperty(proto,"assignedSlot",{configurable:true,get:assignedSlot});

function adoptedList(owner) {
    let state=adopted.get(owner);
    if(state) return state;
    const raw=[], list=new Proxy(raw,{
        set(target,key,value) {
            if(key==="length") {
                if(Number(value)>64) throw new RangeError("Sheet limit");
            } else {
                if(typeof key!=="string" || !/^(?:0|[1-9]\d?)$/.test(key) || +key>=64)
                    throw new RangeError("Sheet index");
                if(!constructed(value)) throw new TypeError("Expected a CSSStyleSheet");
            }
            target[key]=value;
            if(nodeDocument(owner)===doc) dirty=true;
            return true;
        },
        defineProperty(){return false;},
        deleteProperty(target,key) {
            delete target[key];
            if(nodeDocument(owner)===doc) dirty=true;
            return true;
        }
    });
    state={raw,list,keys:[]};
    adopted.set(owner,state);
    return state;
}
for(const proto of [Document.prototype,ShadowRoot.prototype])
    Object.defineProperty(proto,"adoptedStyleSheets",{configurable:true,
        get(){return adoptedList(this).list;},
        set(value){
            const values=[];
            for(const sheet of value) {
                if(!constructed(sheet)) throw TypeError("Expected a CSSStyleSheet");
                if(values.length>=64) throw RangeError("Sheet limit");
                values.push(sheet);
            }
            const state=adoptedList(this);
            state.raw.length=0;
            state.list.push(...values);
        }
    });
function appendSheets(container,parent,rows) {
    const state=adopted.get(container);
    if(!state) return;
    for(let i=0;i<state.raw.length;++i) {
        const sheet=sheets.get(state.raw[i]);
        if(!sheet) continue;
        (renderedSheets??=new WeakSet()).add(sheet);
        if(sheet.disabled) continue;
        const text=cssTextFor(sheet);
        if(!text) continue;
        const key=state.keys[i]??=nextKey++;
        rows.push([key,parent,"style",sheet.media?[["media",sheet.media]]:[],text]);
    }
}
Object.assign(win,{ShadowRoot,HTMLSlotElement});
