// HTML media has no I/O here. Only the native surface can publish time,
// dimensions, buffer or sound state. Controls are coalesced per element.
// The JS gesture check is for Promise semantics only. The host checks the
// actual native click before it starts playback or increases audible gain.
let mediaGesture=false;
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
        if(handles.get(el._key)===el) rows.push(command);
        else el._cancelPlay("The element was removed");
    }
    mediaWrites.clear();
    return rows;
}
class TimeRanges {
    constructor(end) { this._end=end; }
    get length() { return this._end>0?1:0; }
    start(i) {
        if(!this.length || Number(i)!==0) throw new DOMException("No such range","IndexSizeError");
        return 0;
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
class TextTrack extends EventTarget {
    constructor(kind,label="",language="") {
        super();this.kind=kind;this.label=label;this.language=language;
        this.mode="disabled";
        this.cues=list([]); this.activeCues=list([]);
    }
    addCue(cue) {
        if(!(cue instanceof VTTCue)) throw TypeError("Expected VTTCue");
        if(cue.track) cue.track.removeCue(cue);
        cue.track=this;this.cues.push(cue);
        this.cues.sort((a,b)=>a.startTime-b.startTime || b.endTime-a.endTime);
    }
    removeCue(cue) {
        const i=this.cues.indexOf(cue);
        if(i<0) throw new DOMException("Missing cue","NotFoundError");
        this.cues.splice(i,1);cue.track=null;
    }
    _tick(time) {
        const next=this.mode==="disabled"?[]:this.cues.filter(c=>time>=c.startTime && time<c.endTime);
        if(next.length===this.activeCues.length && next.every((c,i)=>c===this.activeCues[i])) return;
        for(const c of this.activeCues) if(!next.includes(c)) c.dispatchEvent(new Event("exit"));
        for(const c of next) if(!this.activeCues.includes(c)) c.dispatchEvent(new Event("enter"));
        this.activeCues=list(next);
        this.dispatchEvent(new Event("cuechange"));
    }
}
class TextTrackList extends EventTarget {
    constructor() { super();this.length=0; }
    *[Symbol.iterator]() { for(let i=0;i<this.length;i++) yield this[i]; }
    getTrackById(id) { return Array.from(this).find(t=>t.id===id)||null; }
}
Object.assign(win,{TextTrack,TextTrackList,VTTCue,TextTrackCue:VTTCue});
class HTMLMediaElement extends Element {
    get textTracks() { return this._tracks??=new TextTrackList(); }
    addTextTrack(kind,label,language) {
        const tracks=this.textTracks,track=new TextTrack(kind,label,language);
        tracks[tracks.length++]=track;
        const event=new Event("addtrack");event.track=track;tracks.dispatchEvent(event);
        return track;
    }
    get currentSrc() { return this._source || this.src || this.querySelector("source")?.src || ""; }
    get networkState() { return this.error?3:this._loading?2:this.readyState?1:this.currentSrc?2:0; }
    get readyState() { return !this._duration?0:this._waiting?1:this._loading?3:4; }
    get error() { return this._error??null; }
    get currentTime() { return this._position??0; }
    set currentTime(n) {
        n=Number(n);
        if(!Number.isFinite(n)) throw TypeError("Invalid media time");
        this._position=Math.max(0,Math.min(this.duration||4294967,n));
        if(!this.readyState) return;
        mediaWrite(this)[2]=Math.round(this._position*1000);
        if(!this._seeking) { this._seeking=true;this._event("seeking"); }
    }
    fastSeek(n) { this.currentTime=n; }
    get duration() { return this._duration || NaN; }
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
        if(this.readyState) mediaWrite(this)[3]=Math.round(v*100);
    }
    get playbackRate() { return this._rate??1; }
    set playbackRate(v) {
        const n=Number(v);
        if(![0.25,0.5,1,1.5,2].includes(n))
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
    get buffered() { return new TimeRanges(this._buffer); }
    get seekable() { return new TimeRanges(this.duration); }
    get played() { return new TimeRanges(this._played); }
    canPlayType(type) {
        const [mime,...args]=string(type).toLowerCase().split(";").map(s=>s.trim());
        const codecs=args.find(s=>s.startsWith("codecs="))?.slice(7).replace(/["']/g,"");
        let formats;
        if(/^video\/(avi|x-msvideo)$/.test(mime)) formats=["jpeg","mjpeg","mjpg","pcm"];
        if(/^video\/(quicktime|mp4)$/.test(mime)) {
            formats=["jpeg","mjpeg","mjpg","pcm"];
            if(env[10]) formats.push("avc1","mp4a");
        }
        if(/^audio\/(wav|wave|x-wav)$/.test(mime)) formats=["1","pcm"];
        if(env[10]) {
            if(/^audio\/(mp3|mpeg)$/.test(mime)) formats=["mp3"];
            if(/^audio\/(flac|x-flac)$/.test(mime)) formats=["flac"];
            if(mime==="video/webm") formats=["vp8","vp9","vp09","opus"];
            if(/^audio\/(opus|ogg|webm)$/.test(mime)) formats=["opus"];
            if(/^audio\/(mp4|x-m4a|aac|aacp)$/.test(mime)) formats=["aac","mp4a"];
            if(/^application\/(x-mpegurl|vnd\.apple\.mpegurl)$/.test(mime)) formats=["avc1","mp4a"];
            if(mime==="application/dash+xml") formats=["avc1","avc3","mp4a"];
        }
        if(!formats || codecs && !codecs.split(",").every(c=>formats.includes(c.trim().split(".")[0]))) return "";
        return "maybe";
    }
    play() {
        if(!this.paused && !this._waiting) return Promise.resolve();
        if(this._pending) return this._pending.promise;
        if(this.error || !this.currentSrc) return Promise.reject(new DOMException("Unavailable media","NotSupportedError"));
        if(!mediaGesture) return Promise.reject(new DOMException("Playback requires a tap","NotAllowedError"));
        if(!this.readyState && !this._liveReady) return Promise.reject(new DOMException("Media is still loading","InvalidStateError"));
        mediaWrite(this)[1]=1;
        let resolve,reject;
        const promise=new Promise((ok,no)=>{resolve=ok;reject=no});
        this._pending={promise,resolve,reject};
        return promise;
    }
    pause() {
        this._cancelPlay("Playback was paused");
        if(this.readyState || this._liveReady) mediaWrite(this)[1]=2;
    }
    load() {
        this.pause();
        this.currentTime=0;
        if(this.currentSrc) this._event("loadstart");
    }
    _event(type) { this.dispatchEvent(new Event(type)); }
    _cancelPlay(reason) {
        this._pending?.reject(new DOMException(reason,"AbortError"));
        this._pending=null;
    }
    _resetMedia() {
        mediaWrites.delete(this);
        this._cancelPlay("The source changed");
        const active=this.readyState;
        this._error=this._source=null;
        this._position=this._duration=this._buffer=this._played=this._width=this._height=0;
        this._playing=this._waiting=this._loading=this._seeking=this._liveReady=false;
        this._muted=true;
        if(active) this._event("emptied");
    }
    setAttribute(k,v) {
        if(string(k).toLowerCase()==="src" && this.getAttribute(k)!==string(v)) this._resetMedia();
        super.setAttribute(k,v);
    }
    removeAttribute(k) {
        if(string(k).toLowerCase()==="src" && this.hasAttribute(k)) this._resetMedia();
        super.removeAttribute(k);
    }
}
class HTMLVideoElement extends HTMLMediaElement {
    constructor() { super("video"); }
    get videoWidth() { return this._width||0; }
    get videoHeight() { return this._height||0; }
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
Object.assign(win,{TimeRanges,MediaError,HTMLMediaElement,HTMLVideoElement,HTMLAudioElement,Audio:HTMLAudioElement});
function receiveMedia([key,source,width,height,time,duration,buffered,flags,volume,rate=100]) {
    const el=handles.get(key);
    if(!(el instanceof HTMLMediaElement)) return;
    if(flags&32) {
        el._resetMedia();
        el._source=source||el.currentSrc;
        el._error=new MediaError(4,"The media could not be loaded");
        el._event("error");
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
    el._liveReady=false;
    const first=!el.readyState || el._source!==source;
    const paused=el.paused, waiting=el._waiting, ended=el.ended;
    const seek=el.seeking,previous=el.currentTime,oldVolume=el._sound;
    const oldDuration=el.duration,oldBuffer=el._buffer,wasLoading=el._loading;
    const initialGain=el.volume, initialRate=el.playbackRate, oldRate=el._reportedRate;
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
    el._sound=volume+(el._muted?128:0);
    if(first && !live) el._event("loadstart");
    if(oldDuration!==el.duration) el._event("durationchange");
    if(first) {
        if(initialGain!==el.volume) el.volume=initialGain;
        if(initialRate!==el.playbackRate) el.playbackRate=initialRate;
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
