// MediaSource lives entirely in one document. Object URLs select a
// document-local buffer, never a network request or a filesystem path.
// The panel still grants audio and play solely through native gestures.
const objectURLs=new Map(), sourceKey=Symbol(), sourceRandom=Math.random;
const sourceBlock=256*1024, sourceCapacity=4*1024*1024;
let activeSource=null, sourceGeneration=0;
const sourceInvalid=()=>new DOMException("Media source is not ready","InvalidStateError");
const sourceType=()=>new DOMException("Unsupported stream or operation","NotSupportedError");
const sourceQuota=()=>new DOMException("Media buffer is full","QuotaExceededError");

function liveSource(element) {
    const s=activeSource;
    return s && s._element===element && s._duration===Infinity &&
        element.getAttribute("src")===s._url && nodeDocument(element)===doc?s:null;
}

function streamFormat(type) {
    const s=string(type).trim().toLowerCase();
    if(s.length>256) return null;
    if(env[10] && /^audio\/webm(?:\s*;\s*codecs\s*=\s*(?:"opus"|opus))?$/.test(s))
        return {id:1,webm:true};
    const w=/^video\/webm(?:\s*;\s*codecs\s*=\s*(?:"([^"]+)"|([a-z0-9.]+)))?$/.exec(s);
    if(w) {
        const labels=w[1] || w[2];
        // A video buffer may carry its own Opus track. An explicit
        // audio buffer instead requires a video-only WebM stream.
        if(labels?.trim()==="opus" || !directVideoType("video/webm",labels)) return null;
        return {id:0,muxed:!!labels?.split(",").some(c=>c.trim()==="opus"),webm:true};
    }
    if(!env[10]) return null;
    const m=/^(audio|video)\/mp4(?:\s*;\s*codecs\s*=\s*(?:"([^"]+)"|([a-z0-9.]+)))?$/.exec(s);
    if(!m) return null;
    const codecs=m[2] || m[3], audio=m[1]==="audio";
    let video=false,aac=false;
    for(const c of codecs?codecs.split(",").map(x=>x.trim()):[]) {
        if(!video && (/^avc[13](?:\.[0-9a-f]{6})?$/.test(c) || packetVideoType(c))) video=true;
        else if(!aac && /^mp4a(?:\.40\.2)?$/.test(c)) aac=true;
        else return null;
    }
    if(audio?video:codecs && !video) return null;
    return {id:audio?1:0,muxed:!audio && aac};
}
URL.createObjectURL=value=>{
    if(!(value instanceof MediaSource)) throw sourceType();
    if(objectURLs.size>=8) throw sourceQuota();
    // Identifiers have no authority outside this realm. Keep revocation
    // independent even if the same source has several object URLs.
    let id="";
    for(let i=0;i<4;++i) id+=(sourceRandom()*4294967296>>>0).toString(16).padStart(8,"0");
    const url="blob:"+win.location.origin+"/"+id;
    if(objectURLs.has(url)) throw sourceQuota();
    objectURLs.set(url,value);
    return url;
};
URL.revokeObjectURL=url=>{objectURLs.delete(string(url));};

class SourceBufferList extends EventTarget {
    constructor(key) {
        super(); if(key!==sourceKey) throw TypeError("Illegal constructor");
        this._members=[];
    }
    get length(){return this._members.length;}
    [Symbol.iterator](){return this._members[Symbol.iterator]();}
    _set(members,type) {
        delete this[0];delete this[1];
        this._members=members;
        members.forEach((b,i)=>{this[i]=b;});
        enqueueMicrotask(()=>this.dispatchEvent(new Event(type)));
    }
}

class SourceBuffer extends EventTarget {
    constructor(key,source,format) {
        super();if(key!==sourceKey) throw TypeError("Illegal constructor");
        this._source=source;
        this._format=format;
        this._pending=null;
    }
    get updating(){return this._pending!==null;}
    get mode(){return "segments";}
    set mode(v){if(v!=="segments") throw sourceType();}
    get appendWindowStart(){return 0;}
    set appendWindowStart(v){if(Number(v)!==0) throw sourceType();}
    get appendWindowEnd(){return Infinity;}
    set appendWindowEnd(v){if(Number(v)!==Infinity) throw sourceType();}
    get timestampOffset(){return 0;}
    set timestampOffset(v){if(Number(v)!==0) throw sourceType();}
    get buffered(){
        if(!this._source) throw sourceInvalid();
        return new TimeRanges(this._source._end,this._source._base);
    }
    _check() {
        if(this.updating || this._source?.readyState!=="open") throw sourceInvalid();
        return this._source;
    }
    _queue(op) {
        this._pending=op;
        op.buffer=this;
        this._source._queue.push(op);
        enqueueMicrotask(()=>{
            if(this._pending===op) this.dispatchEvent(new Event("updatestart"));
        });
    }
    changeType(type) {
        type=arguments.length?`${type}`:"";
        if(!type) throw TypeError("A media type is required");
        const source=this._check();
        source._idle();
        // Binding::run can replace an empty native parser on the first
        // append. Once bytes are accepted a real parser reset is required.
        const format=streamFormat(type);
        if(!format || format.id!==this._format.id || source._started || source._held)
            throw sourceType();
        const peer=(format.id?source._video:source._audio)?._format;
        if(peer && (!!peer.webm!==!!format.webm || peer.muxed || format.muxed)) throw sourceType();
        this._format=format;
    }
    appendBuffer(input) {
        const source=this._check(), bytes=webView(input);
        const n=bytes.byteLength;
        if(!source._video) throw sourceType();
        if(source._held+source._reserved+n>sourceCapacity) throw sourceQuota();
        // Snapshot the supplied view synchronously. A multi-packet append
        // retains raw bytes and base64-encodes just the next native block.
        const data=n>sourceBlock?bytes.slice():n?codec(6,bytes):"";
        source._reserved+=n;
        this._queue({kind:1,data,n});
    }
    remove(start,end) {
        const s=this._check();
        start=Number(start);end=Number(end);
        if(!Number.isFinite(start) || start<0 || !(end>start) || !Number.isFinite(end))
            throw TypeError("Invalid time interval");
        if(start>s._base || end>s._element.currentTime) throw sourceType();
        this._queue({kind:3,data:Math.floor(end*1000),n:0});
    }
    abort() {
        const source=this._source;
        if(source?.readyState!=="open" || this._pending?.kind===3) throw sourceInvalid();
        if(!this.updating) return;
        const op=this._pending;
        const i=source._queue.indexOf(op);
        if(i>=0) {
            source._queue.splice(i,1);
            source._reserved-=op.n;
        } else if(source._inflight===op && op.n>sourceBlock) {
            // Only the already submitted block can still be acknowledged.
            source._reserved-=op.n-sourceBlock;
            op.n=sourceBlock;
            op.data=null;
        }
        this._finish(op,"abort");
    }
    _finish(op,event) {
        if(this._pending!==op) return;
        this._pending=null;
        this.dispatchEvent(new Event(event));
        this.dispatchEvent(new Event("updateend"));
    }
}

class MediaSource extends EventTarget {
    constructor() {
        super();
        this._buffers=new SourceBufferList(sourceKey);
        this._reset();
    }
    static isTypeSupported(type){return !!streamFormat(type);}
    get readyState(){return this._state;}
    get sourceBuffers(){return this._buffers;}
    get activeSourceBuffers(){return this._buffers;}
    get duration(){return this._duration ?? (this._end || NaN);}
    set duration(v) {
        v=+v;
        if(v!==Infinity && (!Number.isFinite(v) || v<0 || v>4294967))
            throw TypeError("Invalid duration");
        this._idle();
        if(v<this._end) throw sourceType();
        const changed=(v===Infinity)!==(this._duration===Infinity);
        this._duration=v;
        if(changed) this._element._event("durationchange");
    }
    setLiveSeekableRange(start,end) {
        start=+start;end=+end;
        if(!Number.isFinite(start) || !Number.isFinite(end)) throw TypeError("Invalid time");
        if(this._state!=="open") throw sourceInvalid();
        if(start<0 || end<start || end>4294967) throw TypeError("Invalid time interval");
        this._liveRange=[start,end];
    }
    clearLiveSeekableRange() {
        if(this._state!=="open") throw sourceInvalid();
        this._liveRange=null;
    }
    _idle() {
        if(this._state!=="open" || this._inflight || this._queue.length) throw sourceInvalid();
    }
    addSourceBuffer(type) {
        if(this._state!=="open") throw sourceInvalid();
        const f=streamFormat(type);
        const other=(f?.id?this._video:this._audio)?._format;
        if(!f || other && !!other.webm!==!!f.webm) throw sourceType();
        if(this._held || this._inflight || f.id && (this._audio || this._video?._format.muxed)
                         || !f.id && (this._video || f.muxed && this._audio)) throw sourceQuota();
        const b=new SourceBuffer(sourceKey,this,f);
        if(f.id) this._audio=b;else this._video=b;
        this._buffers._set([...this._buffers,b],"addsourcebuffer");
        return b;
    }
    removeSourceBuffer(b) {
        if(!b || b._source!==this) throw new DOMException("Unknown buffer","NotFoundError");
        this._idle();
        if(this._held) throw sourceType();
        if(b===this._audio) this._audio=null;else this._video=null;
        b._source=null;
        this._buffers._set([...this._buffers].filter(m=>m!==b),"removesourcebuffer");
    }
    endOfStream(error) {
        this._idle();
        if(error!==undefined && error!=="network" && error!=="decode") throw TypeError("Invalid error");
        this._state="ended";
        this._queue.push({kind:error?4:2,n:0,data:null});
    }
    _reset() {
        this._state="closed";
        this._element=this._audio=this._video=this._duration=this._inflight=null;
        this._reserved=this._held=this._base=this._end=this._sequence=0;
        this._started=false;
        this._liveRange=null;
        this._queue=[];
    }
    _close() {
        const old=[...this._buffers];
        for(const b of old) b._source=null;
        this._reset();
        if(old.length) this._buffers._set([],"removesourcebuffer");
        // Event handlers may edit the document. Run them during the next
        // host cycle, never while the current DOM is being serialized.
        schedule(()=>{
            for(const b of old) if(b._pending) b._finish(b._pending,"abort");
            this.dispatchEvent(new Event("sourceclose"));
        },0,false,false,[]);
    }
}
Object.assign(win,{MediaSource,SourceBuffer,SourceBufferList});

// Publish one job at a time. Even when video and audio arrive together,
// the native indexer observes their original order. The generation and
// sequence discard stale completions after a DOM replacement or abort.
function sourcePacket(packet,media) {
    let s=activeSource;
    if(s && (nodeDocument(s._element)!==doc || handles.get(s._key)!==s._element ||
        s._element.getAttribute("src")!==s._url)) {
        activeSource=null;
        s._close();
        s=null;
        packet[3]=0;
    }
    if(!s && objectURLs.size) {
        for(const [key,el] of handles) {
            if(!(el instanceof HTMLVideoElement) || nodeDocument(el)!==doc || handles.get(key)!==el) continue;
            const url=el.getAttribute("src"), match=objectURLs.get(url);
            if(!match) continue;
            s=activeSource=match;
            s._key=key;s._url=url;s._element=el;
            s._generation=++sourceGeneration;
            s._queue.push({kind:0,n:0,data:null});
            break;
        }
    }
    if(!s || s._inflight || !s._queue.length) return null;
    const op=s._queue[0];
    // Keep the 512 KiB bridge envelope intact when a form/DOM diff and a
    // large binary append would occupy the same message.
    if(op.kind===1 && op.n && (packet[0] || packet[1].length || packet[2].length || storeChanges.length)) {
        const other=stringify([packet,media,storeChanges]);
        const encoded=4*Math.ceil(Math.min(op.n,sourceBlock)/3);
        if(other.length*3+encoded>520000) {
            packet[3]=0;
            return null;
        }
    }
    s._inflight=s._queue.shift();
    // Infinity describes the JS timeline. Never send it as a duration
    // or grow the decoder's buffer according to a document-supplied range.
    const duration=s._duration && Number.isFinite(s._duration)?Math.max(1,Math.round(s._duration*1000)):null;
    let data=op.data;
    if(op.kind===1 && typeof data!=="string") {
        data=codec(6,op.data.subarray(0,sourceBlock));
        op.data=op.n>sourceBlock?op.data.subarray(sourceBlock):null;
    } else op.data=null;
    const tracks=s._video?._format.webm?(s._audio?"webm-paired":"webm"):!!s._audio;
    return [s._generation,s._key,++s._sequence,op.kind,op.buffer?._format.id??0,tracks,duration,data];
}
function sourceReply([generation,sequence,status,held,base,end]) {
    const s=activeSource;
    if(!s || generation!==s._generation || sequence!==s._sequence) return;
    if(status===3) {
        // Closing an image/video permission discards already-indexed
        // media as well as outstanding appends and future object links.
        activeSource=null;
        objectURLs.delete(s._url);
        s._element._resetMedia();
        s._close();
        return;
    }
    if(!s._inflight) return;
    const op=s._inflight;
    s._inflight=null;
    s._held=held;
    if(held || (!status && op.kind===1 && op.n)) s._started=true;
    s._base=s._element._base=base/1000;
    s._end=end/1000;
    if(!status && op.kind===1 && op.n>sourceBlock && op.buffer._pending===op) {
        // Keep both tracks in call order. The public operation stays
        // updating until the final acknowledgement, with one event pair.
        s._reserved-=sourceBlock;
        op.n-=sourceBlock;
        s._queue.unshift(op);
        return;
    }
    s._reserved-=op.n;
    op.data=null;
    if(status) {
        if(status===1 && op.buffer) {
            op.buffer._finish(op,"error");
            return;
        }
        s._state="ended";
        s._liveRange=null;
        if(s._duration===Infinity) s._duration=null;
        if(op.buffer) op.buffer._finish(op,"error");
        const rest=s._queue.splice(0);
        s._reserved=0;
        for(const pending of rest) pending.buffer?._finish(pending,"abort");
        receiveMedia([s._key,s._url,0,0,0,0,0,32,0]);
        s.dispatchEvent(new Event("sourceended"));
        return;
    }
    if(op.kind===0) {
        s._state="open";
        s._element._event("loadstart");
        s.dispatchEvent(new Event("sourceopen"));
    } else if(op.kind===2) {
        const live=s._duration===Infinity;
        s._duration=s._end || (live?null:s._duration);
        s._liveRange=null;
        if(live) s._element._event("durationchange");
        s.dispatchEvent(new Event("sourceended"));
    } else if(op.buffer) op.buffer._finish(op,"update");
}
