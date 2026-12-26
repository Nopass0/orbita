// In-document tasks only. No worker, filesystem or cross-origin channel.
// Validate the complete graph and transfer list before detaching anything.
const viewTypes=[Int8Array,Uint8Array,Uint8ClampedArray,Int16Array,Uint16Array,
    Int32Array,Uint32Array,Float32Array,Float64Array,BigInt64Array,BigUint64Array];
function structuredClone(value,options) {
    if(!arguments.length) throw TypeError("A value is required");
    const fail=()=>{ throw new DOMException("Cannot clone this value","DataCloneError"); };
    const limit=()=>{ throw new DOMException("Clone limit","QuotaExceededError"); };
    // Scheduler notifications usually carry null, not a graph.
    if(options===undefined && (value===null || typeof value!=="object")) {
        if(typeof value==="symbol" || typeof value==="function") fail();
        return value;
    }
    const transfer=new Set();
    const usable=b=>b instanceof ArrayBuffer && !b.detached && !b.immutable;
    for(const b of options?.transfer??[]) {
        if(!usable(b) || transfer.has(b)) fail();
        if(transfer.size>=32) limit();
        transfer.add(b);
    }
    const seen=new Map();
    let visits=0,bytes=0;
    function copy(v,depth) {
        if(++visits>2048 || depth>64) limit();
        if(typeof v==="symbol" || typeof v==="function") fail();
        if(v===null || typeof v!=="object") return v;
        if(seen.has(v)) return seen.get(v);
        if(v===win || v instanceof EventTarget || v instanceof Event ||
           v instanceof Promise || v instanceof WeakMap || v instanceof WeakSet) fail();
        const child=item=>copy(item,depth+1);
        let result;
        if(v instanceof ArrayBuffer) {
            if(v.detached) fail();
            if((bytes+=v.byteLength)>binaryLimit) limit();
            result=v.slice(0);
        } else if(ArrayBuffer.isView(v)) {
            const buffer=child(v.buffer);
            if(v instanceof DataView) result=new DataView(buffer,v.byteOffset,v.byteLength);
            else {
                const View=viewTypes.find(type=>v instanceof type);
                if(!View) fail();
                result=new View(buffer,v.byteOffset,v.length);
            }
        } else if(blobBytes.has(v)) {
            result=v instanceof File ? new File([],v.name,{lastModified:v.lastModified,type:v.type}) :
                new Blob([],{type:v.type});
            // The Web Blob API never mutates this backing store.
            blobBytes.set(result,blobBytes.get(v));
        } else if(v instanceof Date) result=new Date(v.getTime());
        else if(v instanceof RegExp) result=new RegExp(v.source,v.flags);
        else if(v instanceof Error) {
            result=new Error(v.message);
            result.name=v.name;
            seen.set(v,result);
            if("cause" in v) result.cause=child(v.cause);
        } else if(v instanceof Map) {
            result=new Map();
            seen.set(v,result);
            for(const [key,item] of v) result.set(child(key),child(item));
        } else if(v instanceof Set) {
            result=new Set();
            seen.set(v,result);
            for(const item of v) result.add(child(item));
        } else {
            if(!Array.isArray(v) && Object.prototype.toString.call(v)!=="[object Object]") fail();
            result=Array.isArray(v)?new Array(v.length):{};
            seen.set(v,result);
            for(const key of Object.keys(v)) Object.defineProperty(result,key,{
                value:child(v[key]),writable:true,configurable:true,enumerable:true
            });
        }
        seen.set(v,result);
        return result;
    }
    const data=copy(value,0);
    for(const b of transfer) if(!usable(b)) fail();
    for(const b of transfer) ArrayBuffer.prototype.transfer.call(b,0);
    return data;
}

class MessageEvent extends Event {
    constructor(type,init={}) {
        super(type,init);
        this.data="data" in init?init.data:null;
        this.origin=string(init.origin??"");
        this.lastEventId=string(init.lastEventId??"");
        this.source=init.source??null;
        this.ports=Object.freeze(Array.from(init.ports??[]));
    }
}
const portToken=Symbol(),portState=new WeakMap(),readyPorts=new Set();
function checkPortCapacity(port) {
    if(readyPorts.size>=64 && !readyPorts.has(port))
        throw new DOMException("Message task limit","QuotaExceededError");
}
class MessagePort extends EventTarget {
    constructor(token) {
        if(token!==portToken) throw TypeError("Illegal constructor");
        super();
        portState.set(this,{peer:null,queue:[],enabled:false,closed:false,handler:null,pending:0});
    }
    get onmessage(){return portState.get(this).handler;}
    set onmessage(fn){
        const state=portState.get(this);
        state.handler=typeof fn==="function"?fn:null;
        if(state.handler) this.start();
    }
    postMessage(value,options) {
        if(!arguments.length) throw TypeError("A message is required");
        const port=portState.get(this).peer;
        if(!port) return;
        const state=portState.get(port);
        if(state.queue.length+state.pending>=32)
            throw new DOMException("Message queue full","QuotaExceededError");
        if(state.enabled) checkPortCapacity(port);
        // An enumerable getter may post another message or close the port.
        state.pending++;
        let data;
        try { data=structuredClone(value,Array.isArray(options)?{transfer:options}:options); }
        finally { state.pending--; }
        if(state.closed) return;
        if(state.enabled) checkPortCapacity(port);
        state.queue.push(data);
        if(state.enabled) readyPorts.add(port);
    }
    start() {
        const state=portState.get(this);
        if(state.closed || state.enabled) return;
        if(state.queue.length) {
            checkPortCapacity(this);
            readyPorts.add(this);
        }
        state.enabled=true;
    }
    close() {
        const state=portState.get(this);
        if(state.peer) portState.get(state.peer).peer=null;
        state.peer=null;
        state.closed=true;
        state.queue.length=0;
        readyPorts.delete(this);
    }
}
class MessageChannel {
    constructor() {
        const left=new MessagePort(portToken),right=new MessagePort(portToken);
        portState.get(left).peer=right;
        portState.get(right).peer=left;
        Object.defineProperties(this,{port1:{value:left},port2:{value:right}});
    }
}
// One message per host turn. Reposting from a handler cannot recursively
// consume this turn or starve the next port in the ready set.
function deliverPortMessage() {
    const port=readyPorts.values().next().value;
    readyPorts.delete(port);
    const state=portState.get(port),data=state.queue.shift();
    if(state.queue.length) readyPorts.add(port);
    port.dispatchEvent(new MessageEvent("message",{data}));
}
Object.assign(win,{MessageEvent,MessagePort,MessageChannel,structuredClone});
