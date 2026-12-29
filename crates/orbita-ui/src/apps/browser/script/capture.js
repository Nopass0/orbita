// Page-facing camera objects. The transport carries only bounded commands,
// never an origin, a device path or a claim that permission has been granted.
// Live frames stay on the native compositor. Only takePhoto copies JPEG bytes.
let captureId=0,captureState=null,captureWrite=null;
const captureToken=()=>captureId=(captureId%2147483647)+1;
const captureError=(name,reason)=>new DOMException(reason,name);
const captureKey={};
const cameraDevices=new EventTarget();

function captureUpdate() {
    const c=captureState;
    if(!c?.stream) return;
    const target=c.video && c.video._playing && nodeDocument(c.video)===doc && c.video.isConnected ? c.video._key : 0;
    const state=c.track.enabled?2:3;
    if(c.target!==target || c.state!==state || c.photo?.id!==c.sent) {
        c.target=target;
        c.state=state;
        c.sent=c.photo?.id;
        captureWrite=[c.id,state,target,c.sent||0];
    }
}
function detachCamera(c) {
    const video=c.video;
    if(!video) return;
    c.video=null;
    video._duration=video._height=video._width=0;
    video._playing=false;
    video._event("emptied");
}
function endCapture(c,error,stopped) {
    if(!c || captureState!==c) return;
    captureState=null;
    if(!c.stream) {
        c.reject(error);
        return;
    }
    c.photo?.reject(error);
    c.photo=null;
    detachCamera(c);
    if(!stopped) c.track.dispatchEvent(new Event("ended"));
    c.stream.dispatchEvent(new Event("inactive"));
    cameraDevices.dispatchEvent(new Event("devicechange"));
}
function cameraPlay(video,value) {
    if(captureState?.video!==video) return false;
    if(video._playing!==value) {
        video._playing=value;
        if(value) video._event("play");
        video._event(value?"playing":"pause");
    }
    return true;
}
Object.defineProperty(HTMLVideoElement.prototype,"srcObject",{
    get() {
        if(!(this instanceof HTMLVideoElement)) throw TypeError("Illegal invocation");
        if(captureState?.video===this) return captureState.stream;
        return sourceProviders.get(this)?.source??null;
    },
    set(stream) {
        if(!(this instanceof HTMLVideoElement)) throw TypeError("Illegal invocation");
        const c=captureState;
        if(stream==null || mediaSourceInstances.has(stream)) {
            if(c?.video===this) detachCamera(c);
            setProvider(this,stream);
            return;
        }
        if(!c || c.stream!==stream || !stream.active) throw TypeError("Expected a media source or live camera stream");
        if(c.video===this) return;
        setProvider(this,null);
        detachCamera(c);
        c.video=this;
        this._source="";
        this._error=null;
        this._width=c.width;
        this._height=c.height;
        this._duration=Infinity;
        this._playing=this._waiting=this._loading=false;
        this._event("loadedmetadata");
        this._event("loadeddata");
        this._event("canplay");
        if(this.autoplay || this.hasAttribute("autoplay")) cameraPlay(this,true);
    },enumerable:true,configurable:true
});

class MediaStreamTrack extends EventTarget {
    constructor(key,id,width,height) {
        super();
        if(key!==captureKey) throw TypeError("Illegal constructor");
        this._enabled=true;
        Object.defineProperties(this,{
            id:{value:"camera-"+id,enumerable:true},kind:{value:"video",enumerable:true},
            label:{value:"Camera",enumerable:true},
            _settings:{value:Object.freeze({width,height,aspectRatio:width/height,deviceId:"default"})}
        });
    }
    get readyState(){return captureState?.track===this?"live":"ended";}
    get enabled(){return this._enabled;}
    set enabled(value){this._enabled=!!value;}
    get muted(){return false;}
    stop() {
        if(this.readyState!=="live") return;
        captureWrite=[captureState.id,4,0,0];
        endCapture(captureState,captureError("AbortError","Track stopped"),true);
    }
    getSettings(){return {...this._settings};}
    get [Symbol.toStringTag](){return "MediaStreamTrack";}
}
class MediaStream extends EventTarget {
    constructor(key,id,track) {
        super();
        if(key!==captureKey) throw TypeError("Illegal constructor");
        Object.defineProperties(this,{id:{value:"stream-"+id,enumerable:true},_track:{value:track}});
    }
    get active(){return this._track.readyState==="live";}
    getTracks(){return [this._track];}
    getVideoTracks(){return [this._track];}
    getAudioTracks(){return [];}
    getTrackById(id){return this._track.id===String(id)?this._track:null;}
    get [Symbol.toStringTag](){return "MediaStream";}
}
class ImageCapture {
    constructor(track) {
        if(!(track instanceof MediaStreamTrack)) throw TypeError("Expected video track");
        Object.defineProperty(this,"track",{value:track,enumerable:true});
    }
    async takePhoto() {
        const c=captureState;
        if(c?.track!==this.track || !this.track.enabled)
            throw captureError("InvalidStateError","Camera unavailable");
        if(c.photo) throw captureError("OperationError","Photo pending");
        return new Promise((resolve,reject)=>{
            c.photo={id:captureToken(),resolve,reject,parts:[]};
        });
    }
}
function checkCaptureSize(options,width,height) {
    for(const [name,size] of [["width",width],["height",height],["aspectRatio",width/height]]) {
        const choice=options?.[name];
        if(!choice || typeof choice!=="object") continue;
        if(choice.exact!=null && Number(choice.exact)!==size || choice.min>size || choice.max<size) {
            const err=captureError("OverconstrainedError","Unsupported camera dimensions");
            err.constraint=name;
            throw err;
        }
    }
}
Object.assign(cameraDevices,{
    async enumerateDevices() {
        if(!captureState?.stream || doc.hidden) return [];
        return [{kind:"videoinput",label:"Camera",deviceId:"default",groupId:""}];
    },
    getSupportedConstraints(){return {width:true,height:true,aspectRatio:true,deviceId:true};},
    async getUserMedia(options={}) {
        if(!options.video && !options.audio) throw TypeError("Expected media constraints");
        if(doc.hidden) throw captureError("InvalidStateError","Document hidden");
        if(options.audio) throw captureError("NotFoundError","No microphone input");
        if(captureState || captureWrite) throw captureError("InvalidStateError","Camera busy");
        const constraints=options.video;
        const exact=constraints?.deviceId?.exact;
        if(exact!=null && !(Array.isArray(exact)?exact:[exact]).includes("default")) {
            const err=captureError("OverconstrainedError","Camera unavailable");
            err.constraint="deviceId";
            throw err;
        }
        return new Promise((resolve,reject)=>{
            const id=captureToken();
            captureState={id,constraints,resolve,reject};
            captureWrite=[id,1,0,0];
        });
    }
});
function receiveCapture(id,action,a,b) {
    const c=captureState;
    if(!c || c.id!==id) return;
    if(action===0 && !c.stream) {
        try { checkCaptureSize(c.constraints,a,b); }
        catch(err) {
            captureWrite=[id,4,0,0];
            endCapture(c,err,false);
            return;
        }
        c.width=a;c.height=b;
        c.track=new MediaStreamTrack(captureKey,id,a,b);
        c.stream=new MediaStream(captureKey,id,c.track);
        c.resolve(c.stream);
        cameraDevices.dispatchEvent(new Event("devicechange"));
    } else if(action===1 || action===2) {
        const p=c.photo;
        if(!p || p.id!==a) return;
        try {
            if(p.parts.length>=4) throw RangeError("Capture too large");
            p.parts.push(base64(b,5));
            if(action===1) return;
            p.resolve(new Blob(p.parts,{type:"image/jpeg"}));
        } catch(err) {p.reject(err);}
        c.photo=null;
    } else if(typeof action==="string") {
        endCapture(c,captureError(action,"Camera unavailable"),false);
    }
}
Object.assign(win,{MediaStream,MediaStreamTrack,ImageCapture});
