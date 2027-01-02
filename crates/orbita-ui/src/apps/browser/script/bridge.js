let loading,parserFinished,contentReady,loadFinished;
function initialize(rows,url,view,rects,stamp,compact=false,storage,charset="UTF-8",playback=false,profile=false,refusals=false,headers=false,first=false) {
    enablePlaybackCounters(playback===true,profile===true,refusals===true,headers===true,first===true);
    hydrateStorage(storage);
    parserFinished=contentReady=loadFinished=false;
    nativePointer=null;
    incremental=false;
    staged=compact===true;
    edits.clear();
    now=stamp;
    documentIds.clear();
    pendingUpgrades=null;
    doc=win.document=new HTMLDocument(activeDocumentToken);
    doc.characterSet=doc.charset=doc.inputEncoding=charset;
    handles.set(0,doc);
    if(rows===null) {
        // Only startup messages are queued until the final part has arrived.
        // No page script or timer can observe a partial tree.
        loading={args:[url,view,rects],parts:[]};
        return;
    }
    appendInitial(rows);
    finishInitial(url,view,rects);
}
function initialNode(key,parent,tag,attrs,value,namespace) {
    const text=tag==="#text";
    const name=text?"#text":tag.toUpperCase();
    // Fragments and compact snapshots carry an explicit namespace. Use it
    // to select the HTML prototype before allocation and create own data
    // properties without invoking a page's setters on that prototype.
    const type=namespace===0 && !text && htmlElementType(tag);
    if(type) {
        const el={
            __proto__:type.prototype, _key:key, nodeName:name, nodeType:1,
            childNodes:list([]), _raw:value, localName:tag,
            tagName:name, namespaceURI:"http://www.w3.org/1999/xhtml", _attrs:new Map(attrs)
        };
        setParent(el,parent??null);
        htmlBrands.set(el,type);
        return el;
    }
    const el={
        __proto__: text?Text.prototype:Element.prototype,
        _key:key, nodeName:name, nodeType:text?3:1,
        childNodes:list([]), _raw:value
    };
    setParent(el,parent??null);
    if (!text) {
        el.localName=tag;
        el.tagName=name;
        if(namespace===1 || namespace===undefined && (tag==="svg" || parent.namespaceURI===svgNS && parent.localName!=="foreignobject")) {
            Object.setPrototypeOf(el,tag==="a"?SVGAElement.prototype:SVGElement.prototype);
            el.namespaceURI=svgNS;
        }else if(namespace===2 || namespace===undefined && (tag==="math" || parent.namespaceURI===mathNS)){
            Object.setPrototypeOf(el,MathMLElement.prototype);
            el.namespaceURI=mathNS;
        }else if(tag==="canvas"){
            Object.setPrototypeOf(el,CanvasElement.prototype);
            el.namespaceURI="http://www.w3.org/1999/xhtml";
        }else if(tag==="form"){
            Object.setPrototypeOf(el,HTMLFormElement.prototype);
            el.namespaceURI="http://www.w3.org/1999/xhtml";
        }else if(tag==="a" || tag==="area"){
            Object.setPrototypeOf(el,tag==="a"?HTMLAnchorElement.prototype:HTMLAreaElement.prototype);
            el.namespaceURI="http://www.w3.org/1999/xhtml";
        }else if(tag==="video" || tag==="audio"){
            Object.setPrototypeOf(el,tag==="audio"?HTMLAudioElement.prototype:HTMLVideoElement.prototype);
            el.namespaceURI="http://www.w3.org/1999/xhtml";
        }else if(tag==="track"){
            Object.setPrototypeOf(el,HTMLTrackElement.prototype);
            el.namespaceURI="http://www.w3.org/1999/xhtml";
        }else if(tag==="script"){
            Object.setPrototypeOf(el,HTMLScriptElement.prototype);
            el.namespaceURI="http://www.w3.org/1999/xhtml";
        }else if(tag==="style" || tag==="link"){
            Object.setPrototypeOf(el,tag==="style"?HTMLStyleElement.prototype:HTMLLinkElement.prototype);
            el.namespaceURI="http://www.w3.org/1999/xhtml";
        }else if(tag==="slot"){
            Object.setPrototypeOf(el,HTMLSlotElement.prototype);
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
        }else {
            el.namespaceURI="http://www.w3.org/1999/xhtml";
            if(namespace===undefined) specializeElement(el,tag);
        }
        el._attrs=new Map(attrs);
    }
    return el;
}
function exposeId(id) {
    if(!id || id in win) return;
    Object.defineProperty(win,id,{
        configurable:true,
        get(){return doc.getElementById(id)??undefined;},
        set(value){Object.defineProperty(win,id,{value,writable:true,configurable:true});}
    });
}
function appendInitial(rows) {
    for(const [key,up,tag,attrs,value] of rows) {
        const parent=handles.get(up);
        const el=initialNode(key,parent,tag,attrs,value);
        if(tag!=="#text"){
            const id=el._attrs.get("id");
            // The validated snapshot is in document order, so a duplicate
            // id never replaces the first matching element in the index.
            if(id && id.length<=MAX_ID_LENGTH && documentIds.size<MAX_IDS && !documentIds.has(id))
                documentIds.set(id,el);
            exposeId(id);
        }
        handles.set(key,el);
        if (key>=nextKey) nextKey=key+1;
        parent.childNodes.push(el);
    }
}
function finishInitial(url,view,rects) {
    dirty=false;
    address(url);
    documentTimeline.begin();
    resize(view,rects);
}
function finishParsing(content=false,stamp=now) {
    now=stamp;
    activeScript=runningScript=null;
    if(!parserFinished) {
        parserFinished=true;
        documentTimeline.stamp("domInteractive");
        doc.readyState="interactive";
        doc.dispatchEvent(new Event("readystatechange"));
    }
    if(!content || contentReady) return;
    contentReady=true;
    documentTimeline.stamp("domContentLoadedEventStart");
    doc.dispatchEvent(new Event("DOMContentLoaded",{bubbles:true}));
    documentTimeline.stamp("domContentLoadedEventEnd");
}
function ready() {
    // Async parser scripts delay the window load, but not DOMContentLoaded.
    if(loadFinished) return;
    loadFinished=true;
    finishParsing(true);
    documentTimeline.stamp("domComplete");
    doc.readyState="complete";
    doc.dispatchEvent(new Event("readystatechange"));
    documentTimeline.stamp("loadEventStart");
    win.dispatchEvent(new Event("load"));
    documentTimeline.stamp("loadEventEnd");
}
// One primary contact. Hardware identifiers never cross the bridge.
// Keep only the down/up transaction, with no per-frame movement traffic.
let nativePointer=null;
function pointerInput(el,type,x,y,gesture,sample) {
    const [serial,touch,button,buttons,ctrlKey,shiftKey,altKey,metaKey,count]=sample;
    const cancel=type==="pointercancel";
    const options={view:win,bubbles:true,composed:true,cancelable:!cancel,clientX:x,clientY:y,
        button,buttons,ctrlKey,shiftKey,altKey,metaKey,pointerId:touch?2:1,
        pointerType:touch?"touch":"mouse",isPrimary:true};
    const contact=()=>deliverEvent(el,new PointerEvent(type,options),true);
    const mouse=name=>deliverEvent(el,new MouseEvent(name,{...options,detail:count}),true);
    if(type==="pointerdown") {
        const current=nativePointer={serial,button,el,phase:0,mouse:false};
        current.mouse=contact();
        if(current.mouse && el.isConnected) mouse("mousedown");
        return;
    }
    const held=nativePointer;
    if(!held || held.serial!==serial || held.button!==button) {
        prevented=true;
        return;
    }
    if(cancel) {
        nativePointer=null;
        contact();
    } else if(type==="pointerup" && held.phase===0) {
        contact();
        if(held.mouse && el.isConnected) mouse("mouseup");
        if(el!==held.el || !el.isConnected) nativePointer=null;
        else held.phase=1;
    } else if(held.el===el && held.phase===1 && type===(button?"auxclick":"click")) {
        if(count===2 && !button) held.phase=2;
        else nativePointer=null;
        // The confirmed click alone owns native activation and the default.
        options.detail=count;
        prevented=!deliverEvent(el,new PointerEvent(type,options),true,!button && !gesture);
    } else if(held.el===el && held.phase===2 && type==="dblclick") {
        nativePointer=null;
        prevented=!mouse("dblclick");
    } else {
        nativePointer=null;
        prevented=true;
    }
}
function input([type,key,value,checked,x,y,submitter,stroke,gesture=0,sample]) {
    if(type==="navigation") {
        receiveRoute(value);
        return;
    }
    const el=handles.get(key);
    if (!el || nodeDocument(el)!==doc || sample && !el.isConnected) {
        if(sample) nativePointer=null;
        prevented=true;
        return;
    }
    if(sample) return pointerInput(el,type,x,y,gesture,sample);
    if (stroke && (type==="keydown" || type==="keyup")) {
        const [keyName,code,keyCode,shiftKey,repeat,cancelable]=stroke;
        const event=new KeyboardEvent(type,{key:keyName,code,keyCode,shiftKey,repeat,cancelable,
            bubbles:true,composed:true});
        // Activation is granted on a subsequent native click only after
        // the page has accepted this physical key. Scripts cannot create it.
        prevented=!deliverEvent(el,event,true);
        return;
    }
    if (type==="mediaerror") {
        receiveMedia([key,value,0,0,0,0,0,32,0]);
        return;
    }
    if (type==="stylesheet") {
        if(el.localName==="link" && el.isConnected)
            el.dispatchEvent(new Event(checked?"load":"error"));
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
    if(type==="toggle" && el.localName==="details") {
        el.toggleAttribute("open",checked);
        el.dispatchEvent(new Event("toggle"));
        return;
    }
    if (value!==null) el._value=value;
    if (checked!==null) el._checked=checked;
    if (type==="focus" || type==="blur") {
        el[type]();
        return;
    }
    const pointer=type==="click" || type==="dblclick" || type==="auxclick";
    const options={bubbles:true,composed:pointer||type==="input",cancelable:pointer || type==="submit",clientX:x,clientY:y,detail:type==="dblclick"?2:1};
    options.ctrlKey=gesture===1 || gesture===2;
    options.shiftKey=gesture===2 || gesture===3 || gesture===5;
    options.button=gesture>=4?1:0;
    const event=pointer?new MouseEvent(type,options):new Event(type,options);
    if (submitter) event.submitter=handles.get(submitter);
    prevented=!deliverEvent(el,event,true,type==="click" && gesture===0);
}
function cycle(stamp,view,rects,event,reply,media,hidden,storage,source,videoFrame,quality) {
    // An exception escaping the private dispatcher already aborts the batch.
    // In the request profile return only the active operation to the worker.
    // Never read a property of the exception or report a request or URL.
    let phase=16;
    try {
        now=stamp;
        if (quality) {
            const video=handles.get(quality[0]);
            if (video instanceof HTMLVideoElement) video._quality=quality;
        }
        phase=17;
        if (workerReady.size && !doc.hidden && !hidden) advanceWorker();
        if (readyPorts.size && !doc.hidden && !hidden) deliverPortMessage();
        phase=18;
        if (storage) hydrateStorage(storage,true);
        phase=19;
        if (typeof hidden==="boolean" && hidden!==doc.hidden) {
            if(hidden) nativePointer=null;
            doc.hidden=hidden;
            doc.visibilityState=hidden?"hidden":"visible";
            doc.dispatchEvent(new Event("visibilitychange",{bubbles:true}));
        }
        phase=20;
        if (view) resize(view,rects);
        phase=21;
        if (videoFrame) receiveVideoFrame(videoFrame);
        phase=22;
        if (media) for(const state of media) receiveMedia(state);
        phase=23;
        if (source) sourceReply(source);
        phase=24;
        if (event) input(event);
        phase=25;
        if (reply) receive(reply);
        phase=26;
        if(!hidden) runTimers();
    } catch (error) {
        if (requestCounters===null) throw error;
        throw 0x4f520000+phase;
    }
}
function flatten() {
    renderedSheets=null;
    const rows=[];
    const compact=handles instanceof InitialTree;
    // The renderer forbids key references anywhere below a shadow host.
    // Track ordinary (1) and composed (2) rows separately from hidden (0)
    // light nodes, which remain available to page scripts.
    const visible=compact && hasPageShadow?handles.beginProjection():null;
    const index=compact?handles:new Map([[0,doc]]);
    const root=doc.documentElement, head=doc.head, body=doc.body;
    if(compact) {
        for(const el of handles.exposed) if(nodeDocument(el)===doc && el.isConnected) handles.touch(el);
        handles.touch(root);
        handles.touch(head);
        handles.touch(body);
    }
    // The renderer requires an HTML/head/body skeleton even while a page
    // has removed or adopted one of those nodes. Empty rows have no handles.
    const stack=[[htmlTag(root,"html")?root:"html",0]];
    while (stack.length) {
        const [n,parent,projected,sheetOwner,composed]=stack.pop();
        if(sheetOwner) {
            appendSheets(sheetOwner,parent,rows);
            continue;
        }
        if(typeof n==="string") {
            const key=nextKey++;
            rows.push([key,parent,n,[],""]);
            if(n==="html") stack.push(["body",key],["head",key]);
            continue;
        }
        if (compact && typeof n==="number") {
            if(visible) visible.fill(1,n,handles.end(n)+1);
            rows.push([n,parent]);
            continue;
        }
        if (!n || isNonTextData(n)) continue;
        if(compact && !composed && handles.reusable(n)) {
            if(visible) visible.fill(1,n._key,handles.end(n._key)+1);
            rows.push([n._key,parent]);
            continue;
        }
        const tag=n.localName || "#text";
        const terminal=tag==="#text" || raw.has(tag);
        index.set(n._key,n);
        if(tag==="script") prepareScript(n);
        if(tag==="canvas") queueCanvas(n);
        const data=tag==="#text"?n._raw:tag==="style"?sheetSource(n):terminal?n.textContent:"";
        const row=[n._key,parent,tag,n._attrs?.size?Array.from(n._attrs):[],data];
        const shadow=hasShadow?shadows.get(n):null;
        if(visible) {
            if(n._key>handles.count) handles.dynamic.push(n._key);
            else visible[n._key]=composed || shadow?2:1;
        }
        const provider=tag==="video"?sourceProviders.get(n):null;
        if(shadow || projected || provider) row.push((shadow?1:0)|(projected?2:0));
        if(provider) row.push(provider.url);
        rows.push(row);
        if (terminal || empty.has(tag)) continue;
        if(n===root) {
            stack.push([htmlTag(body,"body")?body:"body",n._key],[head||"head",n._key]);
            continue;
        }
        if((n===head || shadow) && adopted.has(shadow||doc))
            stack.push([null,n._key,false,shadow||doc]);
        if(compact && !shadow && !composed && handles.lazyChildren.has(n)) {
            handles.pushInitial(stack,n._key);
            continue;
        }
        const slots=hasShadow && n instanceof HTMLSlotElement?assignedList(n):null;
        const children=slots?.length?slots:shadow?.childNodes||n.childNodes;
        const assigned=!!slots?.length;
        for (let i=children.length-1;i>=0;--i)
            stack.push(visible && (shadow || composed)?
                [children[i],n._key,assigned,null,true]:[children[i],n._key,assigned]);
    }
    handles=index;
    if(compact) {
        handles.publish(visible);
        return {splice:rows};
    }
    return rows;
}
function flush() {
    let rows=null;
    if (dirty) rows=flatten();
    else if(edits.size) rows={updates:Array.from(edits,([key,n])=>[
        key,isText(n)?n._raw:Array.from(n._attrs)
    ])};
    if(!dirty && edits.size) for(const n of edits.values())
        if(n.localName==="script")prepareScript(n);
    if(canvasChanges.size) publishCanvases();
    edits.clear();
    if(handles instanceof InitialTree) handles.exposed.clear();
    incremental=staged;
    const deadlines=Array.from(timers.values(),t=>t.at);
    // Zero means a task is ready. Timers use a positive delay and keep
    // their host-side minimum even if an earlier script took too long.
    let workerTask=false;
    for(const at of workerReady.values()) {
        if(at<=now) workerTask=true;
        else deadlines.push(at);
    }
    const delay=readyPorts.size || workerTask ? 0 : deadlines.length ?
        Math.max(1,Math.ceil(Math.min(...deadlines)-now)) : null;
    const destination=fullWrite?[routes,nextLocation,null,null,fullWrite]:
        pictureWrite?[routes,nextLocation,null,pictureWrite]:
        childURL?[routes,nextLocation,childURL]:
        routes.length?[routes,nextLocation]:nextLocation;
    fullWrite=pictureWrite=childURL=null;
    const packet=[rows,Array.from(fields.values()),requests,delay,prevented,destination,focus,errors];
    const sites=errorSources && errors && errors<=65535?errorSources:null;
    if(errorSources && errors) errorSources=[0,0,0,0,0,0,0];
    const scroll=wantsScroll(), watch=scroll || layoutJobs.size>0;
    const media=mediaPacket();
    const source=sourcePacket(packet,media);
    const targets=videoTargets();
    if (captureState) captureUpdate();
    if (captureWrite) {
        packet.push([watch,nextScroll,media,scroll,storeChanges,source,targets||[],captureWrite]);
        captureWrite=null;
    } else if (targets) packet.push([watch,nextScroll,media,scroll,storeChanges,source,targets]);
    else if (source) packet.push([watch,nextScroll,media,scroll,storeChanges,source]);
    else if (storeChanges.length) packet.push([watch,nextScroll,media,scroll,storeChanges]);
    else if (media.length || watch && !scroll) packet.push([watch,nextScroll,media,scroll]);
    else if (watch || nextScroll!==null) packet.push([watch,nextScroll]);
    let message=stringify(packet),wroteLog=false;
    if(consoleLines.length || queuedNotes) {
        // Defer diagnostics behind large DOM or media replies. Never let
        // them crowd the 512 KiB transport envelope.
        if(message.length<96*1024) {
            message=message.slice(0,-1)+(packet.length===8?",null,":",")+consolePacket()+"]";
            wroteLog=true;
        }else if(packet[3]===null || packet[3]>16) {
            packet[3]=16;
            message=stringify(packet);
        }
    }
    const fieldsSent=preparedScripts.length?11:wroteLog?10:packet.length;
    if(preparedScripts.length) {
        // Leave the existing state and console fields at fixed indexes.
        const prefix=wroteLog?",":packet.length===8?",null,[],":",[],";
        message=message.slice(0,-1)+prefix+stringify(preparedScripts)+"]";
        preparedScripts.length=0;
    }
    storeChanges.length=storeBytes=0;
    nextScroll=null;
    routes.length=0;
    requests.length=0;
    socketBytes=0;
    fields.clear();
    focus=nextLocation=null;
    errors=0;
    dirty=prevented=false;
    return playbackPacket(message,fieldsSent,sites);
}
function dispatch([action,...args]) {
    switch (action) {
        case 0: return initialize(...args);
        case 1: return args[0]===0?finishParsing(args[1],args[2]):beginScript(...args);
        case 2: return ready();
        case 3: return cycle(...args);
        case 4: return receiveCaption(...args);
        case 5: return inspectExpression(...args);
        case 6: return receivePicture(...args);
        case 7: return fireScript(handles.get(args[0]),false);
        case 8: return receiveFullscreen(...args);
        case 9: loading.parts.push(args); return;
        case 10: return finishPacked(...args);
        case 11: return receiveCapture(...args);
        case 12: return receiveSocket(...args);
        default: throw TypeError("Unknown document message");
    }
}
// The worker takes its private dispatcher once, before any page code.
// The standalone counter fixture can still request the ordinary load event.
let hostDispatch=dispatch;
function pageReady([action]) {
    if(action!==2) throw TypeError("Native document input required");
    return ready();
}
Object.defineProperty(win,"__orbita",{
    value:Object.freeze({
        get dispatch() {
            const fn=hostDispatch;
            hostDispatch=pageReady;
            return fn;
        },
        flush,finishScript
    })
});
})();
