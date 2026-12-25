// Document-local messaging. Only values in this realm are transferable.
// No file, process, socket or desktop handles are present in a web realm.
(() => {
  "use strict";
  const win=globalThis, later=win.setTimeout, origin=win.location.origin;
  const detach=win.__detachBuffer || (buffer=>buffer.transfer());
  delete win.__detachBuffer;
  const states=new WeakMap(), token=Symbol();
  const views=[Int8Array,Int16Array,Int32Array,Uint8Array,Uint8ClampedArray,
    Uint16Array,Uint32Array,Float32Array,Float64Array,BigInt64Array,BigUint64Array];
  function fail(name="DataCloneError",detail="The value cannot be cloned") {
    if (win.DOMException) throw new DOMException(detail,name);
    const error=new Error(detail);
    error.name=name;
    throw error;
  }
  const full=()=>fail("QuotaExceededError","Message queue is full");
  function copy(value,transfer=[],sender) {
    const seen=new Map(), ports=[], moves=[], buffers=[];
    let entries=0, bytes=0;
    function reserve(length) {
      bytes+=length;
      if (bytes>512*1024) fail();
    }
    function bufferClone(input) {
      reserve(input.byteLength);
      try {
        const data=new Uint8Array(input.byteLength);
        data.set(new Uint8Array(input));
        return data.buffer;
      } catch {fail();}
    }
    for (const item of transfer) {
      if (seen.size>=64 || seen.has(item) || item===sender) fail();
      if (item instanceof ArrayBuffer) {
        seen.set(item,bufferClone(item));
        buffers.push(item);
      } else {
        const state=states.get(item);
        if (!state || state.closed) fail();
        const replacement=new MessagePort(token);
        ports.push(replacement);
        moves.push({item,state,replacement});
        seen.set(item,replacement);
      }
    }
    function visit(input,depth=0) {
      if (++entries>4096 || depth>64) fail();
      if (input===null) return null;
      switch (typeof input) {
        case "symbol": case "function": fail(); break;
        case "string": reserve(input.length*2); return input;
        case "object": break;
        default: return input;
      }
      if (seen.has(input)) return seen.get(input);
      const clone=v=>visit(v,depth+1);
      let out;
      if (input instanceof ArrayBuffer) out=bufferClone(input);
      else if (ArrayBuffer.isView(input)) {
        const buffer=clone(input.buffer);
        if (input instanceof DataView) out=new DataView(buffer,input.byteOffset,input.byteLength);
        else {
          const Type=views.find(Type=>input instanceof Type);
          if (!Type) fail();
          out=new Type(buffer,input.byteOffset,input.length);
        }
      } else if (input instanceof Map) {
        seen.set(input,out=new Map());
        for (const [k,v] of input) out.set(clone(k),clone(v));
      } else if (input instanceof Set) {
        seen.set(input,out=new Set());
        for (const v of input) out.add(clone(v));
      } else if (input instanceof Date) out=new Date(input.getTime());
      else if (input instanceof RegExp) out=new RegExp(input.source,input.flags);
      else if (input instanceof Error) {
        out=new Error(input.message);
        out.name=input.name;
        seen.set(input,out);
        if (Object.hasOwn(input,"cause")) out.cause=clone(input.cause);
      } else {
        if (input===win || input instanceof EventTarget || input instanceof Event ||
            input instanceof MessageChannel || input instanceof Promise ||
            input instanceof WeakMap || input instanceof WeakSet) fail();
        out=Array.isArray(input)?new Array(input.length):{};
        seen.set(input,out);
        for (const key of Object.keys(input)) {
          reserve(key.length*2);
          Object.defineProperty(out,key,{
            value:clone(input[key]),writable:true,enumerable:true,configurable:true
          });
        }
      }
      seen.set(input,out);
      return out;
    }
    const data=visit(value);
    // Getters may have run arbitrary script. Recheck all transferables
    // before detaching any of them, so a failed clone leaves them usable.
    for (const {item,state} of moves)
      if (states.get(item)!==state || state.closed) fail();
    for (const buffer of buffers) {
      try {new Uint8Array(buffer);} catch {fail();}
    }
    for (const buffer of buffers) detach(buffer);
    for (const {item,state,replacement} of moves) {
      states.delete(item);
      state.started=false;
      state.owner=replacement;
      states.set(replacement,state);
    }
    return {data,ports,bytes:bytes+entries*16};
  }
  class MessageEvent extends Event {
    constructor(type,init={}) {
      super(type,init);
      this.data="data" in init?init.data:null;
      this.origin=String(init.origin??"");
      this.lastEventId=String(init.lastEventId??"");
      this.source=init.source??null;
      this.ports=Object.freeze(Array.from(init.ports||[]));
    }
  }
  function deliver(state) {
    if (state.pending || !state.started || state.closed || !state.queue.length) return;
    state.pending=later(()=>{
      state.pending=0;
      if (!state.started || state.closed) return;
      const message=state.queue.shift();
      state.bytes-=message.bytes;
      state.owner.dispatchEvent(new MessageEvent("message",message));
      deliver(state);
    },0);
    if (!state.pending) full();
  }
  function enqueue(state,message) {
    if (state.closed) return;
    if (state.queue.length>=64 || state.bytes+message.bytes>1024*1024) full();
    state.queue.push(message);
    state.bytes+=message.bytes;
    deliver(state);
  }
  const endpoint=owner=>({owner,queue:[],bytes:0});
  class MessagePort extends EventTarget {
    constructor(key) {
      super();
      if (key!==token) throw new TypeError("Illegal constructor");
    }
    get onmessage(){return this._listener||null;}
    set onmessage(fn){
      this._listener=typeof fn==="function"?fn:null;
      if (this._listener) this.start();
    }
    start() {
      const state=states.get(this);
      if (!state || state.closed) return;
      state.started=true;
      deliver(state);
    }
    close() {
      const state=states.get(this);
      if (!state || state.closed) return;
      state.closed=true;
      if (state.peer) state.peer.peer=null;
      state.peer=null;
      state.queue.length=state.bytes=0;
    }
    postMessage(value,options={}) {
      const target=states.get(this)?.peer;
      const transfer=options?.[Symbol.iterator]?options:options?.transfer;
      const message=copy(value,transfer,this);
      if (target && !message.ports.includes(target.owner)) enqueue(target,message);
    }
  }
  class MessageChannel {
    constructor() {
      const a=endpoint(this.port1=new MessagePort(token));
      const b=endpoint(this.port2=new MessagePort(token));
      a.peer=b;
      b.peer=a;
      states.set(a.owner,a);
      states.set(b.owner,b);
    }
  }
  const inbox=endpoint(win);
  inbox.started=true;
  function postMessage(value,target="/",transfer) {
    if (target && typeof target==="object") {
      transfer=target.transfer;
      target=target.targetOrigin??"/";
    }
    target=String(target);
    if (target!=="*" && target!=="/" && target!==origin) {
      try {target=new URL(target).origin;}
      catch {fail("SyntaxError","Invalid target origin");}
    }
    const message=copy(value,transfer);
    if (target!=="*" && target!=="/" && target!==origin) return;
    enqueue(inbox,{...message,origin,source:win});
  }
  function structuredClone(value,options={}){return copy(value,options?.transfer).data;}
  Object.assign(win,{MessageEvent,MessageChannel,MessagePort,postMessage,structuredClone});
})();
