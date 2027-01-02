// HTML media has no I/O here. Only the native surface can publish time,
// dimensions, buffer or sound state. Controls are coalesced per element.
// The JS gesture check is for Promise semantics only. The host checks the
// actual native click before it starts playback or increases audible gain.
let mediaGesture=false;
// Optional document-local diagnostics. Only counts cross the bridge.
// Never stringify a URL, MIME type, codec, argument, error or stack here.
let playbackCounters=null,playbackDirty=false;
// A negotiated extension to the playback sample. Counters are page
// hints, never evidence of a network transfer or an authorization.
let requestCounters=null,requestDirty=false;
// A reason is observed at the same return that denied a public query.
// No MIME strings, dimensions, arguments or exception text are collected.
let codecRefusals=null,headerRefusals=null,firstHeader=null;
// The agreed extra number describes only the first header rejection of
// this document. Strict matching never reads a field value or calls user
// code. Groups 8..27 use fixed codes for matching rejected fields.
// Keep the combinations in sync with refusal_sample and web_origins.py.
function headerClass(name) {
    switch(name) {
        case "accept":return 1;
        case "range":return 2;
        case "content-type":return 3;
        case "accept-language":case "content-language":return 4;
        case "client-id":case "client-version":case "x-client-id":case "x-client-version":
        case "x-api-version":return 5;
        case "pragma":case "cache-control":return 6;
        case "x-request-id":case "x-requested-with":return 7;
        case "session-id":case "client-session-id":case "x-session-id":
        case "x-client-session-id":return 8;
        case "device-id":case "x-device-id":case "x-device-uuid":
        case "x-client-device-id":return 9;
        case "authorization":case "proxy-authorization":case "x-auth-token":
        case "x-api-key":case "x-csrf-token":case "x-xsrf-token":return 10;
        case "cookie":case "cookie2":case "set-cookie":return 11;
        case "host":case "origin":case "referer":case "user-agent":
        case "accept-encoding":case "x-forwarded-for":case "connection":return 12;
        case "content-length":case "content-encoding":case "content-range":
        case "transfer-encoding":case "content-disposition":return 13;
        case "client-integrity":case "x-client-integrity":case "x-integrity":return 14;
        case "traceparent":case "tracestate":case "baggage":case "x-trace-id":
        case "x-correlation-id":case "client-trace-id":case "x-client-trace-id":
        case "sentry-trace":case "x-amzn-trace-id":case "x-b3-traceid":return 16;
        case "client-platform":case "x-client-platform":case "client-device":
        case "client-type":case "x-client-type":case "client-platform-version":
        case "platform":case "x-platform":case "client-os":return 17;
        case "client-name":case "x-client-name":case "client-build-id":
        case "x-client-build-id":case "client-build":case "x-client-build":
        case "client-hints":case "client-features":case "x-client-data":return 18;
        case "locale":case "x-locale":case "client-locale":case "x-client-locale":
        case "client-language":case "x-language":case "language":case "timezone":
        case "time-zone":case "x-timezone":case "x-time-zone":return 19;
        case "x-apollo-operation-name":case "apollo-require-preflight":
        case "apollographql-client-name":case "apollographql-client-version":
        case "x-graphql-operation":case "x-graphql-operation-name":case "graphql-client-name":
        case "graphql-client-version":case "x-operation-name":return 20;
        case "if-match":case "if-none-match":case "if-modified-since":
        case "if-unmodified-since":case "if-range":case "etag":case "last-modified":return 21;
        case "dnt":case "sec-gpc":case "tcf-consent":case "consent":case "gpc":return 22;
        case "access-control-allow-credentials":case "access-control-allow-origin":
        case "access-control-allow-methods":case "access-control-allow-headers":
        case "access-control-request-method":case "access-control-request-headers":
        case "access-control-expose-headers":return 23;
        case "client-served-site":case "client-source":case "client-url":
        case "client-origin":case "referrer":case "referrer-policy":case "x-origin":
        case "x-referer":return 24;
        case "content-md5":case "accept-charset":case "vary":case "te":
        case "priority":case "expires":case "keep-alive":case "purpose":
        case "allow":case "link":case "upgrade-insecure-requests":case "x-http-method-override":return 25;
        case "sec-ch-ua":case "sec-ch-ua-mobile":case "sec-ch-ua-platform":
        case "sec-fetch-dest":case "sec-fetch-mode":case "sec-fetch-site":
        case "sec-fetch-user":case "save-data":case "viewport-width":
        case "dpr":return 26;
        case "playback-session-id":case "x-playback-session-id":case "client-player-id":
        case "player-id":case "player-version":case "player-type":case "x-player-type":
        case "x-player-id":case "content-client-id":case "x-player-version":return 27;
        default:return 15;
    }
}
// A refusal before dispatch has no Network row. Only fixed classifications
// reach DevTools. Keep author console slots ahead of these notices and do
// not pass the private queue to page-provided formatters or toJSON hooks.
const headerGroups=[
    "", "Accept", "Range", "Content-Type", "language", "client", "cache", "request ID",
    "session", "device", "authorization", "cookie", "browser-controlled", "body metadata",
    "integrity", "unrecognized", "trace", "platform", "client metadata", "locale",
    "GraphQL", "conditional", "privacy", "CORS", "referrer", "transport", "client hints",
    "player"
];
const headerReasons=[
    "", "unsupported value", "too many fields", "field size limit", "incompatible with request",
    "restricted field", "HTTPS required", "missing credentials"
];
const requestNotes=["","","",""];
let notedGroups=0, notedCount=0, queuedNotes=0;
function noteRequest(group,detail) {
    if(notedCount===4 || (notedGroups&(1<<group))) return;
    notedGroups|=1<<group;
    notedCount++;
    requestNotes[queuedNotes++]='[3,'+stringify("Fetch/XHR blocked before send - "+detail)+']';
}
function consolePacket() {
    const n=consoleLines.length;
    let rows=n?stringify(consoleLines):"[]";
    if(queuedNotes && n<16) {
        rows=replySlice(rows,0,-1);
        for(let i=0;i<queuedNotes && i+n<16;i++) rows+=(i+n?",":"")+requestNotes[i];
        rows+="]";
    }
    queuedNotes=0;
    consoleLines.length=0;
    return rows;
}
// Observe only a rejected header. Do not convert a header key twice,
// read its value or retain strings, methods or the request itself.
function rejectedHeader(name,error,reason=1) {
    const kind=headerClass(name);
    const denial=kind>=8 && name!=="authorization"?5:reason;
    if(notedCount<4 && !(notedGroups&(1<<kind))) {
        noteRequest(kind,headerGroups[kind]+" header, "+headerReasons[denial]);
    }
    if(headerRefusals!==null) {
        headerRefusals|=name==="accept"?1:name==="range"?2:name==="content-type"?4:
            name==="accept-language" || name==="content-language"?8:16;
        if(firstHeader===0) firstHeader=(kind<<3)|denial;
    }
    return rejectedRequest(5,error);
}
function deniedTrack(index) {
    if(codecRefusals!==null) codecRefusals|=1<<index;
    return false;
}
function countRequest(slot) {
    if(requestCounters && requestCounters[slot]<65535) {
        requestCounters[slot]++;
        requestDirty=true;
    }
}
function rejectedRequest(slot,error) {
    if(slot===6) noteRequest(28,"unsupported request media type");
    countRequest(slot);
    return error;
}
function enablePlaybackCounters(enabled,profile=false,refusals=false,headers=false,first=false) {
    playbackCounters=enabled?[0,0,0,0,0,0,0,0,0,0,0,0]:null;
    playbackDirty=enabled;
    errorSources=enabled?[0,0,0,0,0,0,0]:null;
    requestDirty=enabled && profile;
    codecRefusals=requestDirty && refusals?0:null;
    headerRefusals=requestDirty && refusals && headers?0:null;
    firstHeader=headerRefusals!==null && first?0:null;
    requestCounters=requestDirty?[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]:null;
}
function countPlayback(index) {
    if(playbackCounters && playbackCounters[index]<65535) {
        playbackCounters[index]++;
        playbackDirty=true;
    }
}
// OBV1 done header and errors, then the maximum optional trailers for
// kinds, timing, globals, clues, receiver, misses and prototype site.
const domReplyBytes=512*1024-(13+29+57+9+9+2+9+6);
const replySlice=Function.prototype.call.bind(String.prototype.slice);
function counterArray(values,more=null,mask=0,headers=0,first=0) {
    // These are private dense arrays of small integers. Do not invoke a
    // page-installed Array.prototype.toJSON on the diagnostic counters.
    let result="[";
    for(let i=0;i<values.length;i++) result+=(i?",":"")+values[i];
    if(more) for(let i=0;i<more.length;i++) result+=","+more[i];
    if(mask || headers) result+=","+(mask||0);
    if(headers) result+=","+headers;
    if(first) result+=","+first;
    return result+"]";
}
function playbackPacket(message,fields,sites) {
    // Only aggregate counters carry over. Oversized DOM diagnostics stay
    // counted by slot 7 of this reply, never attributed to a later reply.
    const ordinary=!!sites || (playbackDirty && message.length<=96*1024);
    if(!(ordinary || requestDirty) || message.length>domReplyBytes) return message;
    const prefix=fields===11?",":fields===10?",[],":fields===9?",[],[],":",null,[],[],";
    const head=replySlice(message,0,-1)+prefix,tail=(sites?","+counterArray(sites):"")+"]";
    let result;
    if(requestDirty || codecRefusals) {
        // Try the agreed extension first. Never displace the old 32 or 12
        // counts, and never move reasons to a different playback sample.
        let extended=head+counterArray(playbackCounters,requestCounters,codecRefusals,headerRefusals,firstHeader)+tail;
        if(fitsReply(extended)) result=extended;
        if(!result && firstHeader) {
            extended=head+counterArray(playbackCounters,requestCounters,codecRefusals,headerRefusals)+tail;
            if(fitsReply(extended)) result=extended;
        }
        if(!result && headerRefusals && codecRefusals) {
            extended=head+counterArray(playbackCounters,requestCounters,codecRefusals)+tail;
            if(fitsReply(extended)) result=extended;
        }
        if(!result && requestDirty && (codecRefusals || headerRefusals)) {
            extended=head+counterArray(playbackCounters,requestCounters)+tail;
            if(fitsReply(extended)) result=extended;
        }
        if(result) {
            // Reasons belong to this exact sample. A deferred request
            // sample keeps them until it is reported or discarded.
            if(headerRefusals) {
                headerRefusals=0;
                firstHeader=null;
            }
            for(let i=0;i<20;i++) requestCounters[i]=0;
            requestDirty=false;
        }
    }
    // The opt-in extension must not displace existing counts. Carry its
    // aggregate forward only to another ordinary flush in this document.
    if(!result) {
        if(!ordinary) return message;
        result=head+counterArray(playbackCounters)+tail;
        if(!fitsReply(result)) return message;
    }
    if(codecRefusals) codecRefusals=0;
    for(let i=0;i<12;++i) playbackCounters[i]=0;
    playbackDirty=false;
    return result;
}
function fitsReply(result) {
    // One UTF-16 code unit needs at most three UTF-8 bytes. For larger
    // replies measure the complete final JSON, including every separator.
    // Older workers and QuickJS do not provide a length for mode 7.
    if(result.length*3<=domReplyBytes) return true;
    if(result.length>domReplyBytes || typeof codec!=="function") return false;
    const bytes=codec(7,result);
    return typeof bytes==="number" && bytes>=result.length && bytes<=domReplyBytes;
}
const mediaWrites=new Map();
function mediaWrite(el) {
    if(!mediaWrites.has(el)) {
        if(mediaWrites.size>=8) throw new DOMException("Too many media controls","QuotaExceededError");
        mediaWrites.set(el,[el._key,0,null,null,null,null]);
    }
    return mediaWrites.get(el);
}
function mediaPacket() {
    const rows=[];
    for(const [el,command] of mediaWrites) {
        if(nodeDocument(el)===doc && handles.get(el._key)===el) rows.push(command);
        else el._cancelPlay("The element was removed");
    }
    mediaWrites.clear();
    return rows;
}
// Direct files and MSE use the same 8-bit VP9/AV1 packet decoders.
function packetVideoType(label) {
    return /^av01\.0\.(?:[01]\d|2[0-3])m\.08(?:\.0\.11[012](?:\.0[1256]){3}\.[01])?$/.test(label) ||
           /^vp09\.00\.(?:[1-4][01]|[56][012])\.08(?:\.0[01](?:\.0[1256]){3}\.0[01])?$/.test(label);
}
// The same direct-file profiles as the native <source> selector.
function fileFamily(label) {
    if(!label.includes(".")) return label;
    if(label==="mp4a.40.2") return "mp4a";
    if(/^avc[13]\.[0-9a-f]{6}$/.test(label)) return label.slice(0,4);
}
function directVideoType(mime,codecs) {
    if (codecs===undefined) return true;
    const webm=mime==="video/webm";
    let audio=false,video=false;
    for(const item of codecs.split(",")) {
        const label=item.trim();
        let sound=false;
        if(packetVideoType(label)) {
            sound=false;
        } else if(webm) {
            if(label==="opus" && env[10]) sound=true;
            else if(label!=="vp8" && label!=="vp9") return false;
        } else {
            const name=fileFamily(label);
            if(name==="pcm" || (env[10] && name==="mp4a")) sound=true;
            else if(!(env[10] && name==="avc1") && !["jpeg","mjpg","mjpeg"].includes(name)) return false;
        }
        if(sound?audio:video) return false;
        if(sound) audio=true;
        else video=true;
    }
    return true;
}
function filePlayType(type) {
    const raw=string(type);
    if(raw.length>256) return "";
    const [mime,...args]=raw.toLowerCase().split(";").map(s=>s.trim());
    let codecs;
    for(const entry of args) {
        const eq=entry.indexOf("=");
        if((eq<0?entry:entry.slice(0,eq).trim())!=="codecs") continue;
        if(eq<0 || codecs!==undefined) return "";
        codecs=entry.slice(eq+1).trim();
        if(codecs[0]==='"' || codecs[0]==="'") {
            if(codecs.length<2 || !codecs.endsWith(codecs[0])) return "";
            codecs=codecs.slice(1,-1);
        }
        if(!codecs.trim() || /["']/.test(codecs)) return "";
    }
    if(mime==="video/webm" || mime==="video/mp4") return directVideoType(mime, codecs)?"maybe":"";
    let formats;
    if(/^video\/(avi|x-msvideo)$/.test(mime)) formats=["jpeg","mjpeg","mjpg","pcm"];
    if(mime==="video/quicktime") {
        formats=["jpeg","mjpeg","mjpg","pcm"];
        if(env[10]) formats.push("avc1","mp4a");
    }
    if(/^audio\/(wav|wave|x-wav)$/.test(mime)) formats=["1","pcm"];
    if(env[10]) {
        if(/^audio\/(mp3|mpeg)$/.test(mime)) formats=["mp3"];
        if(/^audio\/(flac|x-flac)$/.test(mime)) formats=["flac"];
        if(/^audio\/(opus|ogg|webm)$/.test(mime)) formats=["opus"];
        if(/^audio\/(mp4|x-m4a|aac|aacp)$/.test(mime)) formats=["aac","mp4a"];
        if(/^application\/(x-mpegurl|vnd\.apple\.mpegurl)$/.test(mime)) formats=["avc1","mp4a"];
        if(mime==="application/dash+xml") formats=["avc1","avc3","mp4a"];
    }
    if(!formats || codecs && !codecs.split(",").every(c=>formats.includes(fileFamily(c.trim())))) return "";
    return "maybe";
}
class TimeRanges {
    constructor(end,start=0) { this._end=end;this._start=start; }
    get length() { return this._end>this._start?1:0; }
    start(i) {
        if(!this.length || Number(i)!==0) throw new DOMException("No such range","IndexSizeError");
        return this._start;
    }
    end(i) { this.start(i);return this._end; }
}
class MediaError {
    constructor(code,message) { this.code=code;this.message=message; }
}
const mediaConstants={
    NETWORK_EMPTY:0,NETWORK_IDLE:1,NETWORK_LOADING:2,NETWORK_NO_SOURCE:3,
    HAVE_NOTHING:0,HAVE_METADATA:1,HAVE_CURRENT_DATA:2,HAVE_FUTURE_DATA:3,HAVE_ENOUGH_DATA:4
};
class VTTCue extends EventTarget {
    constructor(startTime,endTime,text) {
        super(); this.startTime=Number(startTime);this.endTime=Number(endTime);
        this.text=string(text);this.track=null;this.id="";
    }
}
class HTMLMediaElement extends Element {
    get textTracks() { return this._tracks || captionChildren(this,false); }
    addTextTrack(kind,label,language) {
        const tracks=this.textTracks,track=new TextTrack(kind,label,language);
        tracks[tracks.length++]=track;track._media=this;
        const event=new Event("addtrack");event.track=track;tracks.dispatchEvent(event);
        return track;
    }
    get currentSrc() {
        if(sourceProviders.has(this) || captureState?.video===this) return "";
        return this._source || this.src || this.querySelector("source")?.src || "";
    }
    get networkState() {
        if(this.error) return 3;
        if(this._loading) return 2;
        if(this.readyState) return 1;
        return sourceProviders.has(this) || this.currentSrc?2:0;
    }
    get readyState() { return !this._duration?0:this._waiting?1:this._loading?3:4; }
    get error() { return this._error??null; }
    get currentTime() { return this._position??0; }
    set currentTime(n) {
        n=Number(n);
        if(!Number.isFinite(n)) throw TypeError("Invalid media time");
        // The native command carries milliseconds in a u32, even when
        // the document advertises an unbounded live presentation.
        this._position=Math.max(0,Math.min(this.duration||4294967,4294967,n));
        if(!this.readyState) return;
        mediaWrite(this)[2]=Math.round(this._position*1000);
        if(!this._seeking) { this._seeking=true;this._event("seeking"); }
    }
    fastSeek(n) { this.currentTime=n; }
    get duration() { return liveSource(this)?Infinity:this._duration || NaN; }
    get paused() { return !this._playing; }
    get seeking() { return !!this._seeking; }
    get ended() { return this.paused && this.currentTime>=this.duration; }
    get muted() { return this._muted??true; }
    set muted(v) {
        if(!v && !mediaGesture) return;
        if(this.muted!==!!v) mediaWrite(this)[4]=this._muted=!!v;
    }
    get volume() { return this._gain??1; }
    set volume(v) {
        v=Number(v);
        if(!(v>=0 && v<=1)) throw new DOMException("Volume must be between 0 and 1","IndexSizeError");
        if(v===this.volume || v>this.volume && !this.muted && !mediaGesture) return;
        this._gain=v;
        if(this.readyState || this._pending?.source) mediaWrite(this)[3]=Math.round(v*100);
    }
    get preservesPitch() { return this._preservePitch??true; }
    set preservesPitch(value) {
        value=!!value;
        if(value===this.preservesPitch) return;
        this._preservePitch=value;
        if(this.readyState) mediaWrite(this)[7]=value;
    }
    get playbackRate() { return this._rate??1; }
    set playbackRate(v) {
        const n=Number(v);
        if(n<0.25 || n>2 || !Number.isInteger(n*4))
            throw new DOMException("Unsupported playback rate","NotSupportedError");
        if(this.playbackRate===n) return;
        this._rate=n;
        if(this.readyState) mediaWrite(this)[5]=Math.round(n*100);
    }
    get defaultPlaybackRate() { return this._defaultRate??1; }
    set defaultPlaybackRate(v) {
        this.playbackRate=v;
        this._defaultRate=this.playbackRate;
    }
    get buffered() { return new TimeRanges(this._buffer,this._base); }
    get seekable() {
        const source=liveSource(this);
        if(!source) return new TimeRanges(this.duration,this._base);
        const range=source._liveRange;
        if(!range) return new TimeRanges(source._end,source._base);
        // The manifest's seek window can extend beyond the actual data.
        // Only native acknowledgements may advance buffered or readyState.
        if(source._end<=source._base) return new TimeRanges(range[1],range[0]);
        return new TimeRanges(Math.max(source._end,range[1]),Math.min(source._base,range[0]));
    }
    get played() { return new TimeRanges(this._played); }
    canPlayType(type) {
        const answer=filePlayType(type);
        countPlayback(answer?0:1);
        return answer;
    }
    play() {
        if(cameraPlay(this,true)) return Promise.resolve();
        if(!this.paused && !this._waiting) {
            countPlayback(7);
            return Promise.resolve();
        }
        if(this._pending) {
            countPlayback(7);
            return this._pending.promise;
        }
        if(this._sourceWaiting) {
            countPlayback(7);
            return this._waitForPlay(selectedSource(this));
        }
        if(this.error || !sourceProviders.has(this) && !this.currentSrc) {
            countPlayback(8);
            return Promise.reject(new DOMException("Unavailable media","NotSupportedError"));
        }
        if(!mediaGesture) {
            countPlayback(9);
            return Promise.reject(new DOMException("Playback requires a tap","NotAllowedError"));
        }
        let source=null;
        if(!this.readyState && !this._liveReady) {
            source=playableSource(this);
            if(!source) {
                countPlayback(10);
                return Promise.reject(new DOMException("Media is still loading","InvalidStateError"));
            }
        }
        const command=mediaWrite(this);
        countPlayback(11);
        command[1]=1;
        if(source) {
            command[3]=Math.round(this.volume*100);
            command[4]=this.muted;
        }
        return this._waitForPlay(source);
    }
    _waitForPlay(source) {
        let resolve,reject;
        const promise=new Promise((ok,no)=>{resolve=ok;reject=no});
        this._pending={promise,resolve,reject,source};
        return promise;
    }
    pause() {
        if(cameraPlay(this,false)) return;
        if(this.readyState || this._liveReady || this._sourceWaiting || this._pending?.source)
            mediaWrite(this)[1]=2;
        const waiting=this._sourceWaiting;
        this._cancelPlay("Playback was paused");
        if(waiting) enqueueMicrotask(()=>this._event("pause"));
    }
    load() {
        this.pause();
        this.currentTime=0;
        if(this.currentSrc) this._event("loadstart");
    }
    _event(type) { this.dispatchEvent(new Event(type)); }
    _cancelPlay(reason) {
        if(this._sourceWaiting) this._sourceWaiting=this._playing=this._waiting=false;
        this._pending?.reject(new DOMException(reason,"AbortError"));
        this._pending=null;
    }
    _resetMedia() {
        mediaWrites.delete(this);
        this._cancelPlay("The source changed");
        const active=this.readyState;
        this._error=this._source=this._quality=null;
        this._position=this._duration=this._base=this._buffer=this._played=this._width=this._height=0;
        this._playing=this._waiting=this._loading=this._seeking=this._liveReady=false;
        this._muted=true;
        if(active) this._event("emptied");
    }
    setAttribute(k,v) {
        if(string(k).toLowerCase()==="src" && !sourceProviders.has(this) && this.getAttribute(k)!==string(v))
            this._resetMedia();
        super.setAttribute(k,v);
    }
    removeAttribute(k) {
        if(string(k).toLowerCase()==="src" && !sourceProviders.has(this) && this.hasAttribute(k))
            this._resetMedia();
        super.removeAttribute(k);
    }
}
// Frame callbacks are one-shot subscriptions. No timer runs while paused,
// and a callback registered by another callback waits for a new picture.
const frameObservers=new Map();
let frameToken=0;
function videoTargets() {
    if(!frameObservers.size) return null;
    const ids=[];
    for(const el of frameObservers.keys()) {
        if(nodeDocument(el)===doc && handles.get(el._key)===el) ids.push(el._key);
        else frameObservers.delete(el);
    }
    return ids.length?ids:null;
}
function receiveVideoFrame([key,presentedFrames,presentationTime,pts,width,height]) {
    const el=handles.get(key), callbacks=frameObservers.get(el);
    if(!callbacks || doc.hidden) return;
    for(const id of Array.from(callbacks.keys())) {
        const fn=callbacks.get(id);
        if(!fn) continue;
        callbacks.delete(id);
        safe(()=>fn(now,{presentationTime,expectedDisplayTime:presentationTime,
            width,height,mediaTime:pts/1000000,presentedFrames}));
    }
    if(!callbacks.size && frameObservers.get(el)===callbacks) frameObservers.delete(el);
}
// Snapshots describe native submissions. Calling this API neither starts
// a frame observer nor wakes a paused player.
const qualityToken=Symbol();
class VideoPlaybackQuality {
    constructor(token,quality) {
        if(token!==qualityToken) throw TypeError("Illegal constructor");
        this.creationTime=now;
        this.droppedVideoFrames=quality?.[2]||0;
        this.totalVideoFrames=(quality?.[1]||0)+this.droppedVideoFrames;
        // The decoder rejects damaged pictures before submission.
        this.corruptedVideoFrames=0;
        Object.freeze(this);
    }
}
class HTMLVideoElement extends HTMLMediaElement {
    constructor() { super("video"); }
    get videoWidth() { return this._width||0; }
    get videoHeight() { return this._height||0; }
    getVideoPlaybackQuality() {
        return new VideoPlaybackQuality(qualityToken,this._quality);
    }
    requestVideoFrameCallback(fn) {
        if(typeof fn!=="function") throw TypeError("A callback is required");
        let callbacks=frameObservers.get(this);
        if(callbacks?callbacks.size>=32:frameObservers.size>=8)
            throw new DOMException("Too many video callbacks","QuotaExceededError");
        if(!callbacks) frameObservers.set(this,callbacks=new Map());
        do { frameToken=frameToken%4294967295+1; } while(callbacks.has(frameToken));
        callbacks.set(frameToken,fn);
        return frameToken;
    }
    cancelVideoFrameCallback(id) {
        const callbacks=frameObservers.get(this);
        if(callbacks?.delete(Number(id)>>>0) && !callbacks.size) frameObservers.delete(this);
    }
}
class HTMLAudioElement extends HTMLMediaElement {
    constructor(src) { super("audio");if(src!=null) this.src=src; }
}
for(const obj of [HTMLMediaElement,HTMLMediaElement.prototype]) Object.assign(obj,mediaConstants);
for(const obj of [MediaError,MediaError.prototype]) Object.assign(obj,{
    MEDIA_ERR_ABORTED:1,MEDIA_ERR_NETWORK:2,MEDIA_ERR_DECODE:3,MEDIA_ERR_SRC_NOT_SUPPORTED:4
});
for(const name of ["controls","autoplay","defaultMuted","playsInline","loop"]){
    const key=name==="defaultMuted"?"muted":name.toLowerCase();
    Object.defineProperty(HTMLMediaElement.prototype,name,{
        get(){return this.hasAttribute(key)},
        set(v){this.toggleAttribute(key,!!v)},configurable:true
    });
}
for(const name of ["preload","poster","crossOrigin","width","height"]){
    const numeric=name==="width"||name==="height";
    Object.defineProperty(HTMLMediaElement.prototype,name,{
        get(){const value=this.getAttribute(name);return numeric?Number(value)||0:value||""},
        set(v){this.setAttribute(name,v)},configurable:true
    });
}
Object.assign(win,{TimeRanges,MediaError,HTMLMediaElement,HTMLVideoElement,
    VideoPlaybackQuality,HTMLAudioElement,Audio:HTMLAudioElement});
function receiveMedia([key,source,width,height,time,duration,buffered,flags,volume,rate=100]) {
    const el=handles.get(key);
    if(!(el instanceof HTMLMediaElement) || captureState?.video===el) return;
    if(flags&32) {
        el._resetMedia();
        el._source=source||el.currentSrc;
        el._error=new MediaError(4,"The media could not be loaded");
        el._event("error");
        return;
    }
    // A native Play accepted on this MSE binding can precede the very
    // first append. Wait until sourceopen has been delivered in this turn.
    // The play promise and all readiness signals still require real bytes.
    if((flags&66)===66) {
        enqueueMicrotask(()=>{
            // A native keyboard command has no pending JavaScript promise.
            // A pause or source swap in sourceopen wins over this notice.
            if(activeSource?._element!==el || activeSource._url!==source ||
               selectedSource(el)!==source || (el._pending && el._pending.source!==source) ||
               mediaWrites.get(el)?.[1]===2 || el._sourceWaiting || el.readyState) return;
            el._sourceWaiting=el._playing=el._waiting=true;
            el._event("play");
            if(el._sourceWaiting) el._event("waiting");
        });
        return;
    }
    // A live manifest authorizes an explicit Play without claiming a
    // frame, duration or buffer before the first verified media group.
    if(flags&64) {
        const initial=!el._liveReady || el._source!==source;
        el._liveReady=true;
        el._source=source;
        if(initial) el._event("loadstart");
        else if(!(flags&1)) el._cancelPlay("Playback was stopped");
        return;
    }
    const live=el._liveReady && el._source===source;
    el._sourceWaiting=el._liveReady=false;
    const first=!el.readyState || el._source!==source;
    const paused=el.paused, waiting=el._waiting, ended=el.ended;
    const seek=el.seeking,previous=el.currentTime,oldVolume=el._sound;
    const oldDuration=el.duration,oldBuffer=el._buffer,wasLoading=el._loading;
    const initialGain=el.volume, initialRate=el.playbackRate, oldRate=el._reportedRate;
    const initialPitch=el.preservesPitch;
    el._error=null;
    el._source=source;
    el._width=width;
    el._height=height;
    el._position=time/1000;
    el._duration=duration/1000;
    el._buffer=buffered/1000;
    el._playing=!!(flags&1);
    el._waiting=!!(flags&2);
    el._loading=!!(flags&4);
    el._muted=!!(flags&8);
    el._gain=volume/100;
    el._reportedRate=el._rate=rate/100;
    el._preservePitch=!(flags&128);
    el._sound=volume+(el._muted?128:0);
    if(first && !live && activeSource?._element!==el) el._event("loadstart");
    if(oldDuration!==el.duration) el._event("durationchange");
    if(first) {
        if(initialGain!==el.volume) el.volume=initialGain;
        if(initialRate!==el.playbackRate) el.playbackRate=initialRate;
        if(initialPitch!==el.preservesPitch) el.preservesPitch=initialPitch;
        if(previous>0) el.currentTime=previous;
        el._event("loadedmetadata");
        el._event("loadeddata");
    }
    if(oldBuffer!==el._buffer) el._event("progress");
    if(first || waiting && !el._waiting) el._event("canplay");
    if((first || wasLoading) && !el._loading) el._event("canplaythrough");
    if(!first && oldRate!==el._reportedRate) el._event("ratechange");
    if(!first && oldVolume!==el._sound) el._event("volumechange");
    if(paused && el._playing) el._event("play");
    if(!waiting && el._waiting) el._event("waiting");
    if(el._playing && !el._waiting) {
        if(paused || waiting) el._event("playing");
        el._pending?.resolve();
        el._pending=null;
        el._played=Math.max(el._played||0,el.currentTime);
    } else if(!el._playing) el._cancelPlay("Playback was stopped");
    if(seek && !el._waiting) { el._seeking=false;el._event("seeked"); }
    for(const track of el._tracks||[]) track._tick(el.currentTime);
    if(seek || previous!==el.currentTime) el._event("timeupdate");
    if(!paused && el.paused) el._event("pause");
    if(!ended && el.ended) el._event("ended");
}

// Picture-in-picture is a native surface for one video, not another
// browsing context. A request is pending until the host acknowledges the
// real clicked element. Neither video pixels nor system handles cross JS.
let picturePending=null,pictureWrite=null,pictureOwner=null,pictureWindow=null,pictureToken=0;
class PictureInPictureWindow extends EventTarget {
    constructor(w,h) { super();this._width=w;this._height=h; }
    get width(){return this._width}
    get height(){return this._height}
}
class PictureInPictureEvent extends Event {
    constructor(type,init={}){super(type,init);this.pictureInPictureWindow=init.pictureInPictureWindow}
}
function pictureRequest(el) {
    const denied=message=>Promise.reject(new DOMException(message,"InvalidStateError"));
    if(picturePending || fullPending || fullOwner || doc.hidden) return denied("Picture-in-picture unavailable");
    if(el) {
        if(!(el instanceof HTMLVideoElement) || nodeDocument(el)!==doc || el.disablePictureInPicture ||
            !el.videoWidth || handles.get(el._key)!==el)
            return denied("No active video");
        if(el===pictureOwner) return Promise.resolve(pictureWindow);
        if(!mediaGesture || childURL)
            return Promise.reject(new DOMException("Click required","NotAllowedError"));
    } else if(!pictureOwner) return denied("No active picture-in-picture window");
    const token=pictureToken=pictureToken%2147483647+1;
    pictureWrite=[token,el?el._key:0];
    return new Promise((resolve,reject)=>{picturePending={token,el,resolve,reject}});
}
Object.defineProperties(HTMLVideoElement.prototype,{
    requestPictureInPicture:{value:function(){return pictureRequest(this)},configurable:true,writable:true},
    disablePictureInPicture:{get(){return this.hasAttribute("disablepictureinpicture")},
        set(value){this.toggleAttribute("disablepictureinpicture",!!value)},configurable:true}
});
Object.defineProperties(Document.prototype,{
    pictureInPictureEnabled:{get(){return this===doc},configurable:true},
    pictureInPictureElement:{get(){return this===doc?pictureOwner:null},configurable:true},
    exitPictureInPicture:{value:function(){
        return this===doc?pictureRequest(null):Promise.reject(new DOMException("Inactive document","InvalidStateError"));
    },configurable:true,writable:true}
});
Object.assign(win,{PictureInPictureEvent,PictureInPictureWindow});
function receivePicture(key,w,h,token,ok) {
    const video=handles.get(key);
    const next=video instanceof HTMLVideoElement ? video : null;
    const completing=picturePending && picturePending.token===token ? picturePending : null;
    if(completing) picturePending=null;
    if(pictureOwner!==next){
        if(pictureOwner){
            const old=pictureOwner,window=pictureWindow;
            pictureOwner=pictureWindow=null;
            window._width=window._height=0;
            old.dispatchEvent(new PictureInPictureEvent("leavepictureinpicture",{pictureInPictureWindow:window}));
        }
        if(next){
            pictureOwner=next;
            pictureWindow=new PictureInPictureWindow(w,h);
            next.dispatchEvent(new PictureInPictureEvent("enterpictureinpicture",{pictureInPictureWindow:pictureWindow}));
        }
    }else if(next && (pictureWindow.width!==w || pictureWindow.height!==h)){
        pictureWindow._width=w;pictureWindow._height=h;
        pictureWindow.dispatchEvent(new Event("resize"));
    }
    if(completing){
        if(ok && completing.el===pictureOwner) completing.resolve(pictureWindow||undefined);
        else completing.reject(new DOMException("Picture-in-picture request was interrupted","AbortError"));
    }
}
