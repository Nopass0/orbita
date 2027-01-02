// Conversion stays in this realm. The same byte view helper preserves
// offsets in DataView, typed arrays and files constructed by scripts.
const codec=win.__orbitaCodec, blobBytes=new WeakMap(), blobTypes=new WeakMap();
delete win.__orbitaCodec;
const binaryLimit=512*1024;
function webView(value) {
    if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer,value.byteOffset,value.byteLength);
    if (value instanceof ArrayBuffer) return new Uint8Array(value);
    throw new TypeError("Expected an ArrayBuffer or view");
}
function encodeBytes(input) {
    const text=string(input);
    if (text.length>binaryLimit) throw RangeError("Web data limit");
    return codec(0,text);
}
function base64(input,mode) {
    const text=string(input);
    if (text.length>binaryLimit) throw RangeError("Web data limit");
    const out=codec(mode,text);
    if(out===null) throw new DOMException("Invalid character","InvalidCharacterError");
    return out;
}
function atob(input){return base64(input,4);}
function btoa(input){return base64(input,3);}

class TextEncoder {
    get encoding(){return "utf-8";}
    encode(value=""){return encodeBytes(value);}
    encodeInto(value,destination) {
        if(!(destination instanceof Uint8Array)) throw TypeError("Expected Uint8Array");
        const text=string(value), bytes=encodeBytes(text);
        let written=Math.min(bytes.length,destination.length);
        if(written<bytes.length) while(written && (bytes[written]&192)===128) written--;
        const slice=bytes.subarray(0,written);
        destination.set(slice);
        const read=written===bytes.length?text.length:written?codec(2,slice).length:0;
        return {read,written};
    }
}
// Return the first byte of an incomplete but still possible UTF-8 prefix.
// Already-invalid prefixes must report errors in the current chunk.
function utf8Tail(bytes) {
    const n=bytes.length;
    let pos=n-1;
    while(pos>=0 && n-pos<=3 && (bytes[pos]&192)===128) pos--;
    const a=bytes[pos], b=bytes[pos+1];
    if(pos<0 || a<0xC2 || a>0xF4) return n;
    const length=a<0xE0?2:a<0xF0?3:4;
    if(n-pos>=length || a===0xE0&&b<0xA0 || a===0xED&&b>0x9F ||
        a===0xF0&&b<0x90 || a===0xF4&&b>0x8F) return n;
    return pos;
}
class TextDecoder {
    constructor(label="utf-8",options={}) {
        if(!/^(?:utf-?8|unicode-1-1-utf-8|unicode11utf8|unicode20utf8|x-unicode20utf8)$/i.test(string(label).trim()))
            throw RangeError("Only UTF-8 is supported");
        this._fatal=!!options.fatal;
        this._bom=!!options.ignoreBOM;
        this._tail=null;
        this._started=false;
    }
    get encoding(){return "utf-8";}
    get fatal(){return this._fatal;}
    get ignoreBOM(){return this._bom;}
    decode(input=new Uint8Array(),options={}) {
        const stream=!!options.stream;
        let data=webView(input);
        const old=this._tail;
        if(data.length+(old?.length||0)>binaryLimit) throw RangeError("Web data limit");
        if(old) {
            const joined=new Uint8Array(data.length+old.length);
            joined.set(old);
            joined.set(data,old.length);
            data=joined;
        }
        const end=stream?utf8Tail(data):data.length;
        let decoded;
        try { decoded=end?codec(this._fatal?2:1,data.subarray(0,end)):""; }
        catch (e) { this._tail=null; this._started=false; throw e; }
        this._tail=end===data.length?null:data.slice(end);
        const strip=!this._bom&&!this._started&&decoded.charCodeAt(0)===0xFEFF;
        this._started=stream&&(this._started||decoded.length>0);
        return strip?decoded.slice(1):decoded;
    }
}

function mediaType(type) {
    const name=string(type??"");
    return /[^\x20-\x7e]/.test(name)?"":name.toLowerCase();
}
function dataPart(value){
    if(blobBytes.has(value)) return blobBytes.get(value);
    if(ArrayBuffer.isView(value)||value instanceof ArrayBuffer) return webView(value);
    return encodeBytes(value);
}
class Blob {
    constructor(parts=[],options={}) {
        let total=0;
        const views=[];
        for(const part of parts) {
            const bytes=dataPart(part);
            total+=bytes.length;
            if(total>binaryLimit || views.length>=1024) throw RangeError("Web blob limit");
            views.push(bytes.slice());
        }
        const storage=new Uint8Array(total);
        let offset=0;
        for(const view of views) {storage.set(view,offset); offset+=view.length;}
        blobBytes.set(this,storage);
        blobTypes.set(this,mediaType(options.type));
    }
    get size(){return blobBytes.get(this).length;}
    get type(){return blobTypes.get(this);}
    slice(start=0,end=this.size,type=""){
        const result=new Blob([],{type});
        blobBytes.set(result,blobBytes.get(this).slice(start,end));
        return result;
    }
    stream(){return memoryStream(blobBytes.get(this));}
    async text(){
        const bytes=blobBytes.get(this);
        return bytes.length<=binaryLimit ? new TextDecoder().decode(bytes) : new Response(this.stream()).text();
    }
    async bytes(){return blobBytes.get(this).slice();}
    async arrayBuffer(){return blobBytes.get(this).slice().buffer;}
    get [Symbol.toStringTag](){return "Blob";}
}
class File extends Blob {
    constructor(parts,name,options={}) {
        super(parts,options);
        this._name=string(name);
        this._time=Number(options.lastModified??Date.now());
    }
    get name(){return this._name;}
    get lastModified(){return this._time;}
    get [Symbol.toStringTag](){return "File";}
}
Object.assign(win,{TextEncoder,TextDecoder,atob,btoa,Blob,File});
