// MediaSource lives entirely in one document. Object URLs select a
// document-local buffer, never a network request or a filesystem path.
// The panel still grants audio and play solely through native gestures.
const objectURLs=new Map(), sourceKey=Symbol(), sourceRandom=Math.random;
const sourceBlock=256*1024, sourceCapacity=4*1024*1024;
// srcObject uses a private native binding. Its URL is never registered
// with URL.createObjectURL or exposed as an HTML attribute to the page.
const sourceProviders=new WeakMap(), mediaSourceInstances=new WeakSet();
let activeSource=null, sourceGeneration=0, hasProviders=false;
const sourceInvalid=()=>new DOMException("Media source is not ready","InvalidStateError");
const sourceType=()=>new DOMException("Unsupported stream or operation","NotSupportedError");
const sourceQuota=()=>new DOMException("Media buffer is full","QuotaExceededError");

function liveSource(element) {
    const s=activeSource;
    return s && s._element===element && s._duration===Infinity &&
        selectedSource(element)===s._url && nodeDocument(element)===doc?s:null;
}

// Slots 0..4 are exclusively MediaSource.isTypeSupported refusals.
// SourceBuffer admission and MediaCapabilities also call streamFormat,
// but do not count as a second public type probe.
function deniedFormat(probe,index) {
    if(probe) deniedTrack(index);
    return null;
}
function streamFormat(type,probe=false) {
    const s=string(type).trim().toLowerCase();
    if(s.length>256) return deniedFormat(probe,1);
    if(env[10] && /^audio\/webm(?:\s*;\s*codecs\s*=\s*(?:"opus"|opus))?$/.test(s))
        return {id:1,webm:true};
    const w=/^video\/webm(?:\s*;\s*codecs\s*=\s*(?:"([^"]+)"|([a-z0-9.]+)))?$/.exec(s);
    if(w) {
        const labels=w[1] || w[2];
        // A video buffer may carry its own Opus track. An explicit
        // audio buffer instead requires a video-only WebM stream.
        if(labels?.trim()==="opus" || !directVideoType("video/webm",labels)) return deniedFormat(probe,2);
        return {id:0,muxed:!!labels?.split(",").some(c=>c.trim()==="opus"),webm:true};
    }
    if(!env[10]) return deniedFormat(probe,0);
    const m=/^(audio|video)\/mp4(?:\s*;\s*codecs\s*=\s*(?:"([^"]+)"|([a-z0-9.]+)))?$/.exec(s);
    if(!m) return deniedFormat(probe,1);
    const codecs=m[2] || m[3], audio=m[1]==="audio";
    let video=false,sound=false;
    for(const c of codecs?codecs.split(",").map(x=>x.trim()):[]) {
        if(!video && (/^avc[13](?:\.[0-9a-f]{6})?$/.test(c) || packetVideoType(c))) video=true;
        else if(!sound && (c==="opus" || /^mp4a(?:\.40\.2)?$/.test(c))) sound=true;
        else return deniedFormat(probe,3);
    }
    if(audio?video:codecs && !video) return deniedFormat(probe,4);
    return {id:audio?1:0,muxed:!audio && sound};
}

// Capability queries never create elements, open a stream, or attempt playback.
// Read the page's dictionaries once. Only converted Web IDL fields are returned.
function capabilityTrack(input,kind,type,encode) {
    if(input===undefined) return;
    const invalid=()=>{throw TypeError("Invalid "+kind+" configuration");};
    const video=kind==="video", rtc=type==="webrtc";
    const {contentType,bitrate}=input;
    if(contentType===undefined) invalid();
    const track={contentType:`${contentType}`};
    if(bitrate!==undefined) {
        const n=Math.trunc(+bitrate);
        track.bitrate=!Number.isFinite(n)?0:n>=0 && n<2**64?n:Number(BigInt.asUintN(64,BigInt(n)));
    }
    if(video) {
        const {width,height,framerate,hasAlphaChannel,hdrMetadataType,colorGamut,
            transferFunction,scalabilityMode,spatialScalability}=input;
        if(width===undefined || height===undefined || bitrate===undefined) invalid();
        track.width=width>>>0;
        track.height=height>>>0;
        track.framerate=+framerate;
        if(!Number.isFinite(track.framerate) || track.framerate<=0) invalid();
        if(hasAlphaChannel!==undefined) track.hasAlphaChannel=!!hasAlphaChannel;
        if(scalabilityMode!==undefined) {
            if(!rtc || !encode) invalid();
            track.scalabilityMode=`${scalabilityMode}`;
        }
        if(spatialScalability!==undefined) {
            if(encode) invalid();
            track.spatialScalability=!!spatialScalability;
        }
        function option(key,value,values) {
            if(value===undefined) return;
            const name=`${value}`;
            if(encode || rtc || !values.includes(name)) invalid();
            track[key]=name;
        }
        option("hdrMetadataType",hdrMetadataType,["smpteSt2086","smpteSt2094-10","smpteSt2094-40"]);
        option("colorGamut",colorGamut,["srgb","p3","rec2020"]);
        option("transferFunction",transferFunction,["srgb","pq","hlg"]);
    } else {
        const {channels,samplerate,spatialRendering}=input;
        if(type==="record" && (channels!==undefined || samplerate!==undefined)) invalid();
        if(channels!==undefined) track.channels=`${channels}`;
        if(samplerate!==undefined) track.samplerate=samplerate>>>0;
        if(spatialRendering!==undefined) {
            if(encode || rtc) invalid();
            track.spatialRendering=!!spatialRendering;
        }
    }
    // Each dictionary describes one elementary track, even in a muxed file.
    if(track.contentType.length>256) invalid();
    const m=/^(audio|video|application)\/([\w!#$%&'*+.^`|~-]+)(?:[ \t]*;[ \t]*codecs[ \t]*=[ \t]*(?:"([\w.-]+)"|([\w.-]+)))?$/.exec(track.contentType.trim().toLowerCase());
    if(!m || m[1]!==kind && m[1]!=="application") invalid();
    const codec=m[3] || m[4], mime=m[1]+"/"+m[2];
    if(!rtc && !codec && /^(webm|mp4|x-m4a|quicktime|ogg|avi|x-msvideo)$/.test(m[2])) invalid();
    if(codec && /^(mp3|flac|x-flac|aac|aacp|opus)$/.test(m[2])) invalid();
    return {track,mime,codec,container:m[2],format:codec?mime+'; codecs="'+codec+'"':mime};
}

function decodableAudio({channels,samplerate:rate,spatialRendering},mime,codec) {
    if(spatialRendering || channels!==undefined && !["1","2"].includes(channels)) return false;
    // A file type hint may identify a codec family. A capabilities query
    // for AAC must specifically describe LC, the object type in video/aac.rs.
    if(codec && !["1","pcm","mp3","opus","mp4a.40.2"].includes(codec)) return false;
    if(rate===undefined) return true;
    if(codec==="opus" || mime==="audio/opus") return rate===48000;
    if(codec==="mp4a.40.2" || mime==="audio/aac" || mime==="audio/aacp")
        return [8000,11025,12000,16000,22050,24000,32000,44100,48000,64000,88200,96000].includes(rate);
    if(mime==="audio/mp3" || mime==="audio/mpeg")
        return [8000,11025,12000,16000,22050,24000,32000,44100,48000].includes(rate);
    return rate>=8000 && rate<=96000;
}

// Slots 5..14 classify a normal unsupported decodingInfo answer only.
// Use converted fields at their original branch, never read a dictionary again.
function decodableTrack({track,mime,codec,format},source,audio) {
    const accepted=source?streamFormat(format):filePlayType(format);
    if(!accepted) return deniedTrack(audio?8:10);
    if(mime.startsWith("audio/")) return decodableAudio(track,mime,codec) || deniedTrack(9);
    const {width:w,height:h,framerate:fps,colorGamut,transferFunction}=track;
    if(!w || !h) return deniedTrack(12);
    if(fps<1 || fps>60) return deniedTrack(11);
    if(track.hasAlphaChannel || track.spatialScalability || track.hdrMetadataType ||
        colorGamut && colorGamut!=="srgb" || transferFunction && transferFunction!=="srgb") return deniedTrack(13);
    // Match video/avc.rs and video/webm/{tracks,vpx}.rs. The actual bitstream
    // still has to pass the native decoder's setup and reference-frame checks.
    if(/^avc[13]\.(42|4d|64)[0-9a-f][048c][0-9a-f]{2}$/.test(codec)) {
        const level=parseInt(codec.slice(-2),16);
        if(![10,11,12,13,20,21,22,30,31,32,40,41,42,50,51,52,60,61,62].includes(level))
            return deniedTrack(14);
        return w<=1920 && h<=1080 && !(w%2 || h%2) || deniedTrack(12);
    }
    if(codec==="vp8" || codec==="vp9" || packetVideoType(codec)) {
        if(codec.startsWith("av01."))
            return w<=1280 && h<=1280 && w*h<=1280*720 && (mime==="video/webm" || h<=1080) || deniedTrack(12);
        return w<=1920 && h<=1080 || mime==="video/webm" && w<=1080 && h<=1920 || deniedTrack(12);
    }
    if(!["jpeg","mjpg","mjpeg"].includes(codec)) return deniedTrack(14);
    return w<=1920 && h<=1080 || deniedTrack(12);
}

function installMediaCapabilities(navigator,secure) {
    class MediaCapabilities { constructor(){throw TypeError("Illegal constructor");} }
    const capabilities=Object.create(MediaCapabilities.prototype);
    function query(input,encode) {
        const type=`${input.type}`;
        if(!(encode?["record","webrtc"]:["file","media-source","webrtc"]).includes(type))
            throw TypeError("Invalid media type");
        const audio=capabilityTrack(input.audio,"audio",type,encode);
        const video=capabilityTrack(input.video,"video",type,encode);
        if(!audio && !video) throw TypeError("Missing media tracks");
        const config={type};
        if(audio) config.audio=audio.track;
        if(video) config.video=video.track;
        // No WebRTC, recording encoder, EME, hardware decoder or reliable
        // real-time prediction. Never infer smoothness from codec support.
        const info={supported:false,smooth:false,powerEfficient:false,configuration:config};
        if(encode) return info;
        info.keySystemAccess=null;
        const keys=input.keySystemConfiguration;
        if(keys!==undefined) {
            const {keySystem,audio:a,video:v}=keys;
            if(type==="webrtc" || keySystem===undefined || a!==undefined && !audio || v!==undefined && !video)
                throw TypeError("Invalid key system configuration");
            config.keySystemConfiguration={keySystem:`${keySystem}`};
            if(!secure) throw new DOMException("Insecure context","SecurityError");
            info.supported=deniedTrack(5);
            return info;
        }
        if(type==="webrtc") {info.supported=deniedTrack(6);return info;}
        const source=type==="media-source";
        // SourceBuffer pairs must share a container family, as in addSourceBuffer.
        if(video && audio && video.container!==audio.container) {
            info.supported=deniedTrack(7);
            return info;
        }
        info.supported=(!audio || decodableTrack(audio,source,true)) &&
            (!video || decodableTrack(video,source,false));
        return info;
    }
    exposeInterface(MediaCapabilities,{
        async decodingInfo(input) {
            checkReceiver(this,capabilities);
            const answer=query(input,false);
            countPlayback(answer.supported?4:5);
            return answer;
        },
        async encodingInfo(input) { checkReceiver(this,capabilities);return query(input,true); }
    });
    Object.defineProperty(Object.getPrototypeOf(navigator),"mediaCapabilities",{
        get(){checkReceiver(this,navigator);return capabilities;},enumerable:true,configurable:true
    });
}

// The native HTTP parser has no blob scheme. Parse only this document's
// canonical object-URL syntax here. Parsing cannot attach a source or
// revive a revoked entry. Both still require the private binding below.
const mediaObjectPath=/^([0-9a-f]{32})(\?[^#\x00-\x1f\x7f\\]*)?$/;
function mediaObjectAddress(target,base) {
    const origin=windowMessageOrigin;
    if(!origin || origin==="null" || target.length>2048 || base.length>2048) return null;
    const prefix="blob:"+origin+"/";
    if(base && base!==origin) {
        if(/[\x00-\x1f\x7f\\]/.test(base)) return null;
        if(base.startsWith(prefix)) {
            if(target && !mediaObjectPath.test(base.slice(prefix.length).split("#",1)[0])) return null;
        } else if(!base.startsWith(origin+"/")) return null;
    }
    const address=target || base.split("#",1)[0];
    if(!address.startsWith(prefix)) return null;
    const match=mediaObjectPath.exec(address.slice(prefix.length));
    if(!match) return null;
    const search=(match[2]||"").replace(/[ "<>]/g,c=>"%"+c.charCodeAt(0).toString(16).toUpperCase());
    return [null,"blob:","",origin+"/"+match[1],search,true,origin];
}

function sourceURL() {
    // Identifiers have no authority outside this realm. Keep revocation
    // independent even if the same source has several object URLs.
    let id="";
    for(let i=0;i<4;++i) id+=(sourceRandom()*4294967296>>>0).toString(16).padStart(8,"0");
    const url="blob:"+windowMessageOrigin+"/"+id;
    if(objectURLs.has(url) || fileURLs.has(url)) throw sourceQuota();
    return url;
}
function selectedSource(video) {
    return sourceProviders.get(video)?.url??video.getAttribute("src");
}
// A user can attach an MSE object and press Play before its first append,
// including in the same event. Revoking a URL after attachment is legal.
function playableSource(video) {
    if(!(video instanceof HTMLVideoElement) || !video.isConnected || nodeDocument(video)!==doc) return null;
    const url=selectedSource(video);
    if(activeSource?._element===video && activeSource._url===url) return url;
    const provider=sourceProviders.get(video);
    return (provider?!provider.closed:objectURLs.has(url))?url:null;
}
function setProvider(video,source) {
    const old=sourceProviders.get(video);
    if(source) {
        if(old?.source===source && !old.closed) return;
        sourceProviders.set(video,{source,url:sourceURL(),closed:false});
        hasProviders=true;
    } else {
        if(!old) return;
        sourceProviders.delete(video);
    }
    // This is a change to the rendering snapshot, not a DOM mutation.
    // An ordinary attribute delta cannot carry the binding or its removal.
    if(nodeDocument(video)===doc && video.isConnected) {
        mark(video,"src");
        dirty=true;
    }
    video._resetMedia();
}
// Only a real Blob or File carries these immutable backing bytes.
// Keep local files independent of MediaSource and its attachment scan.
const fileURLs=new Map();
let fileURLBytes=0;
function registerFileURL(value) {
    const data=blobBytes.get(value);
    if(fileURLs.size>=128 || fileURLBytes+data.length>8*1024*1024)
        throw new DOMException("Blob URL store is full","QuotaExceededError");
    if(!windowMessageOrigin || windowMessageOrigin==="null") throw sourceType();
    const url=sourceURL();
    fileURLs.set(url,{url,data,type:blobTypes.get(value)});
    fileURLBytes+=data.length;
    return url;
}
function fileURLKey(address) {
    const hash=address.indexOf("#");
    return hash<0?address:address.slice(0,hash);
}
function localFileRequest(address,original) {
    // A Request already holding a blob URL entry keeps its snapshot when
    // cloned, even after revocation. A new string lookup never does.
    const url=fileURLKey(address);
    return original?.url===url?original:fileURLs.get(url)??null;
}
function fileRange(value,size) {
    // Fetch accepts one byte range, including an open end or suffix.
    const pair=value.length<=128 && /^bytes=(\d*)-(\d*)$/i.exec(value);
    const fail=()=>{throw TypeError("Invalid local byte range");};
    if(!pair || !(pair[1] || pair[2]) || !size) fail();
    const start=pair[1]?+pair[1]:Math.max(0,size-(+pair[2]));
    const end=!pair[1] || !pair[2]?size-1:Math.min(+pair[2],size-1);
    if(start>end || start>=size) fail();
    return [start,end];
}
async function localFileResponse(req,file,signal) {
    const range=req.headers.get("range");
    await Promise.resolve();
    if(signal?.aborted) throw signal.reason;
    if(!file || req.method!=="GET") throw TypeError("Unavailable blob URL");
    const {data,type,url}=file;
    const headers={"content-type":type,"content-length":string(data.length)};
    if(range===null) return new Response(memoryStream(data,signal),
        {url,headers,statusText:"OK",type:"basic"});
    const [start,end]=fileRange(range,data.length);
    headers["content-length"]=string(end-start+1);
    headers["content-range"]="bytes "+start+"-"+end+"/"+data.length;
    return new Response(memoryStream(data.subarray(start,end+1),signal),
        {url,headers,status:206,statusText:"Partial Content",type:"basic"});
}

URL.createObjectURL=value=>{
    if(blobBytes.has(value)) return registerFileURL(value);
    if(!mediaSourceInstances.has(value)) throw sourceType();
    if(objectURLs.size>=8) throw sourceQuota();
    const url=sourceURL();
    objectURLs.set(url,value);
    return url;
};
URL.revokeObjectURL=value=>{
    // Blob URL store keys exclude the fragment but include any query.
    // Only future attachments use this map. An open stream stays open.
    const url=fileURLKey(string(value).replace(/^blob:/i,"blob:"));
    const file=fileURLs.get(url);
    if(file) {
        fileURLBytes-=file.data.length;
        fileURLs.delete(url);
    } else objectURLs.delete(url);
};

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
        // A separate audio track can arrive first. The native pair waits
        // for both tracks before publishing any buffered interval.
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
        mediaSourceInstances.add(this);
        countPlayback(6);
        this._buffers=new SourceBufferList(sourceKey);
        this._reset();
    }
    static isTypeSupported(type){
        const supported=!!streamFormat(type,codecRefusals!==null);
        countPlayback(supported?2:3);
        return supported;
    }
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
        // Audio can join a video-only initialization segment. Published
        // frames lock the track layout, as do explicit muxed formats.
        // An audio-first append already reserved a paired native parser.
        if(f.id ? this._audio || other?.muxed || this._inflight || this._end>0
                : this._video || f.muxed && this._audio) throw sourceQuota();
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
        selectedSource(s._element)!==s._url)) {
        activeSource=null;
        if(s._element._sourceWaiting || s._element._pending?.source===s._url)
            s._element._cancelPlay("Source detached");
        s._close();
        s=null;
        packet[3]=0;
    }
    if(!s && (objectURLs.size || hasProviders && packet[0])) {
        for(const [key,el] of handles) {
            if(!(el instanceof HTMLVideoElement) || nodeDocument(el)!==doc || handles.get(key)!==el) continue;
            const provider=sourceProviders.get(el),url=selectedSource(el);
            const match=provider?provider.source:objectURLs.get(url);
            if(!match || provider?.closed) continue;
            s=activeSource=match;
            s._key=key;s._url=url;s._element=el;
            s._generation=++sourceGeneration;
            s._queue.push({kind:0,n:0,data:null});
            break;
        }
    }
    // Only one video can own the document's media pipeline. Never
    // transfer a queued Play to a different attachment or leave it pending.
    for(const command of media) {
        const el=handles.get(command[0]), pending=el?._pending?.source;
        if(command[1]===1 && pending && (s?._element!==el || s._url!==pending)) {
            command[1]=0;
            el._cancelPlay("Source unavailable");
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
    const webm=(s._video||s._audio)?._format.webm;
    const tracks=webm?(s._audio?"webm-paired":"webm"):!!s._audio;
    return [s._generation,s._key,++s._sequence,op.kind,op.buffer?._format.id??0,tracks,duration,data];
}
function sourceReply([generation,sequence,status,held,base,end]) {
    const s=activeSource;
    if(!s || generation!==s._generation || sequence!==s._sequence) return;
    if(status===3) {
        // Closing an image/video permission discards already-indexed
        // media as well as outstanding appends and future object links.
        activeSource=null;
        const provider=sourceProviders.get(s._element);
        if(provider?.url===s._url) provider.closed=true;
        else objectURLs.delete(s._url);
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
