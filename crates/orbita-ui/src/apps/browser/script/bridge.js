function initialize(rows,url,view,rects,stamp,compact=false,storage,charset="UTF-8") {
    hydrateStorage(storage);
    incremental=false;
    staged=compact===true;
    edits.clear();
    now=stamp;
    doc=win.document=new Document();
    doc.characterSet=doc.charset=doc.inputEncoding=charset;
    handles.set(0,doc);
    // Rust already validated the preorder snapshot. Avoid replaying the
    // DOM's dynamic insertions and parent-chain checks for every text node.
    for (let i=0;i<rows.length;++i) {
        const row=rows[i], key=row[0], parent=handles.get(row[1]), tag=row[2];
        const text=tag==="#text";
        const name=text?"#text":tag.toUpperCase();
        const el={
            __proto__: text?Text.prototype:Element.prototype,
            _key:key, nodeName:name, nodeType:text?3:1,
            parentNode:parent, childNodes:list([]), _raw:row[4]
        };
        if (!text) {
            el.localName=tag;
            el.tagName=name;
            if(tag==="svg" || parent.namespaceURI===svgNS && parent.localName!=="foreignobject") {
                Object.setPrototypeOf(el,SVGElement.prototype);
                el.namespaceURI=svgNS;
            }else if(tag==="math" || parent.namespaceURI===mathNS){
                Object.setPrototypeOf(el,MathMLElement.prototype);
                el.namespaceURI=mathNS;
            }else if(tag==="video" || tag==="audio"){
                Object.setPrototypeOf(el,tag==="audio"?HTMLAudioElement.prototype:HTMLVideoElement.prototype);
                el.namespaceURI="http://www.w3.org/1999/xhtml";
            }else if(tag==="track"){
                Object.setPrototypeOf(el,HTMLTrackElement.prototype);
                el.namespaceURI="http://www.w3.org/1999/xhtml";
            }else if(tag==="img"){
                Object.setPrototypeOf(el,HTMLImageElement.prototype);
                el.namespaceURI="http://www.w3.org/1999/xhtml";
            }else if(tag==="template"){
                Object.setPrototypeOf(el,HTMLTemplateElement.prototype);
                el.namespaceURI="http://www.w3.org/1999/xhtml";
                el._source=el._raw;
                el._raw="";
            }else if(tag==="iframe"){
                Object.setPrototypeOf(el,HTMLIFrameElement.prototype);
                el.namespaceURI="http://www.w3.org/1999/xhtml";
            }else el.namespaceURI="http://www.w3.org/1999/xhtml";
            el._attrs=new Map(row[3]);
            const id=el._attrs.get("id");
            if (id && !(id in win)) Object.defineProperty(win,id,{value:el,writable:true,configurable:true});
        }
        handles.set(key,el);
        if (key>=nextKey) nextKey=key+1;
        parent.childNodes.push(el);
        if (tag==="html") doc.documentElement=el;
        else if (tag==="head") doc.head=el;
        else if (tag==="body") doc.body=el;
    }
    dirty=false;
    address(url);
    resize(view,rects);
}
function ready() {
    doc.currentScript=null;
    doc.readyState="interactive";
    doc.dispatchEvent(new Event("readystatechange"));
    doc.dispatchEvent(new Event("DOMContentLoaded",{bubbles:true}));
    doc.readyState="complete";
    doc.dispatchEvent(new Event("readystatechange"));
    win.dispatchEvent(new Event("load"));
}
function input([type,key,value,checked,x,y,submitter]) {
    if(type==="navigation") {
        receiveRoute(value);
        return;
    }
    const el=handles.get(key);
    if (!el) { prevented=true; return; }
    if (type==="mediaerror") {
        receiveMedia([key,value,0,0,0,0,0,32,0]);
        return;
    }
    if (type==="image") {
        if (el instanceof HTMLImageElement) {
            el._chosen=value;
            el._naturalWidth=x;
            el._naturalHeight=y;
            el._ready=true;
            el.dispatchEvent(new Event(x>0?"load":"error"));
        }
        return;
    }
    if (value!==null) el._value=value;
    if (checked!==null) el._checked=checked;
    if (type==="focus" || type==="blur") {
        el[type]();
        return;
    }
    const pointer=type==="click" || type==="dblclick";
    const options={bubbles:true,cancelable:pointer || type==="submit",clientX:x,clientY:y,detail:type==="dblclick"?2:1};
    const event=pointer?new MouseEvent(type,options):new Event(type,options);
    if (submitter) event.submitter=handles.get(submitter);
    event.isTrusted=true;
    mediaGesture=type==="click";
    try { prevented=!el.dispatchEvent(event); }
    finally { mediaGesture=false; }
}
function cycle(stamp,view,rects,event,reply,media,hidden,storage,source) {
    now=stamp;
    if (storage) hydrateStorage(storage,true);
    if (typeof hidden==="boolean" && hidden!==doc.hidden) {
        doc.hidden=hidden;
        doc.visibilityState=hidden?"hidden":"visible";
        doc.dispatchEvent(new Event("visibilitychange",{bubbles:true}));
    }
    if (view) resize(view,rects);
    if (media) for(const state of media) receiveMedia(state);
    if (source) sourceReply(source);
    if (event) input(event);
    if (reply) receive(reply);
    if(!hidden) runTimers();
}
function flatten() {
    const rows=[];
    const index=new Map([[0,doc]]);
    const stack=[[doc.documentElement,0]];
    while (stack.length) {
        const [n,parent]=stack.pop();
        if (!n || n.nodeType===8) continue;
        const tag=n.localName || "#text";
        const terminal=tag==="#text" || raw.has(tag);
        index.set(n._key,n);
        const data=tag==="#text"?n._raw:terminal?n.textContent:"";
        rows.push([n._key,parent,tag,n._attrs?.size?Array.from(n._attrs):[],data]);
        if (!terminal && !empty.has(tag)) for (let i=n.childNodes.length-1;i>=0;--i)
            stack.push([n.childNodes[i],n._key]);
    }
    handles=index;
    return rows;
}
function flush() {
    let rows=null;
    if (dirty) rows=flatten();
    else if(edits.size) rows={updates:Array.from(edits,([key,n])=>[
        key,n.nodeType===3?n._raw:Array.from(n._attrs)
    ])};
    edits.clear();
    incremental=staged;
    const deadlines=Array.from(timers.values(),t=>t.at);
    const delay=deadlines.length ? Math.max(0,Math.ceil(Math.min(...deadlines)-now)) : null;
    const destination=routes.length?[routes,nextLocation]:nextLocation;
    const packet=[rows,Array.from(fields.values()),requests,delay,prevented,destination,focus,errors];
    const scroll=wantsScroll(), watch=scroll || layoutJobs.size>0;
    const media=mediaPacket();
    const source=sourcePacket(packet,media);
    if (source) packet.push([watch,nextScroll,media,scroll,storeChanges,source]);
    else if (storeChanges.length) packet.push([watch,nextScroll,media,scroll,storeChanges]);
    else if (media.length || watch && !scroll) packet.push([watch,nextScroll,media,scroll]);
    else if (watch || nextScroll!==null) packet.push([watch,nextScroll]);
    const message=stringify(packet);
    storeChanges.length=storeBytes=0;
    nextScroll=null;
    routes.length=0;
    requests.length=0;
    fields.clear();
    focus=nextLocation=null;
    errors=0;
    dirty=prevented=false;
    return message;
}
function dispatch([action,...args]) {
    switch (action) {
        case 0: return initialize(...args);
        case 1: doc.currentScript=handles.get(args[0])||null; return;
        case 2: return ready();
        case 3: return cycle(...args);
        case 4: return receiveCaption(...args);
        default: throw TypeError("Unknown document message");
    }
}
Object.defineProperty(win,"__orbita",{
    value:Object.freeze({dispatch,flush})
});
})();
