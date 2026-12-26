// The same unmodified page code runs against both QuickJS ports.
(() => {
    "use strict";
    const fail=(name,run)=>{
        try { run(); }
        catch(error) {
            if(error.name===name && (name==="TypeError" || error instanceof DOMException)) return;
            throw error;
        }
        throw new Error("expected "+name);
    };
    if(!isSecureContext || !(crypto instanceof Crypto) ||
        Object.prototype.toString.call(crypto)!=="[object Crypto]" ||
        "__orbitaRandom" in globalThis || "subtle" in crypto) return "bindings";
    fail("TypeError",()=>new Crypto());
    fail("TypeError",()=>crypto.getRandomValues(new ArrayBuffer(1)));
    fail("TypeError",()=>crypto.getRandomValues({[Symbol.toStringTag]:"Uint8Array"}));
    fail("TypeError",()=>crypto.getRandomValues.call({},new Uint8Array(1)));
    fail("TypeError",()=>crypto.randomUUID.call({}));
    const float=new Float32Array(1);
    Object.defineProperty(float,Symbol.toStringTag,{value:"Uint8Array"});
    fail("TypeMismatchError",()=>crypto.getRandomValues(float));
    fail("TypeMismatchError",()=>crypto.getRandomValues(new DataView(float.buffer)));
    const oversized=new Uint16Array(32769);
    Object.defineProperty(oversized,"byteLength",{value:0});
    fail("QuotaExceededError",()=>crypto.getRandomValues(oversized));
    if(oversized[0] || oversized[32768]) return "quota scribble";

    const previous=Math.random;
    Math.random=()=>{ throw new Error("unexpected Math.random"); };
    try {
        for(const C of [Int8Array,Uint8Array,Uint8ClampedArray,Int16Array,Uint16Array,
                        Int32Array,Uint32Array,BigInt64Array,BigUint64Array]) {
            const bytes=new Uint8Array(48).fill(90);
            const view=new C(bytes.buffer,8,32/C.BYTES_PER_ELEMENT);
            Object.defineProperties(view,{byteLength:{value:1},byteOffset:{value:0},
                                          buffer:{get(){throw Error("spoofed buffer");}}});
            if(crypto.getRandomValues(view)!==view) return "identity";
            if(bytes.slice(8,40).every(x=>x===90) ||
               bytes.slice(0,8).some(x=>x!==90) || bytes.slice(40).some(x=>x!==90))
                return "bounds "+C.name;
        }
        const empty=new Uint8Array(0);
        if(crypto.getRandomValues(empty)!==empty) return "empty";
        const maximum=crypto.getRandomValues(new Uint32Array(16384));
        if(maximum.length!==16384 || !maximum.slice(-8).some(Boolean)) return "65536";
        const first=crypto.randomUUID(), second=crypto.randomUUID();
        const uuid=/^[a-f0-9]{8}-(?:[a-f0-9]{4}-)4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
        if(first===second || !uuid.test(first) || !uuid.test(second)) return "UUID";
        return "ok";
    } finally { Math.random=previous; }
})()
