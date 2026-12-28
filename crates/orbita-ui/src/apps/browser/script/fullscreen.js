// A site can ask the browser to present one decoded video. Even when
// the player asks on its wrapper, the native surface owns every pixel,
// including the origin and the escape control. The host verifies the
// activation and the visible video independently of this API.
let fullOwner=null,fullVideo=null,fullPending=null,fullWrite=null,fullToken=0;
function fullEvent(el,name) {
    (el?.isConnected ? el : doc).dispatchEvent(new Event(name,{bubbles:true}));
}
function fullRequest(el) {
    const denied=message=>{
        if(el) fullEvent(el,"fullscreenerror");
        return Promise.reject(new TypeError(message));
    };
    if(fullPending || doc.hidden || picturePending || pictureOwner)
        return denied("Fullscreen unavailable");
    let video=null;
    if(el) {
        if(!mediaGesture || childURL || nodeDocument(el)!==doc || !el.isConnected)
            return denied("Click on the active page required");
        if(el instanceof HTMLVideoElement) video=el;
        else {
            const clips=el.querySelectorAll("video");
            if(clips.length===1) video=clips[0];
        }
        if(!video?.videoWidth || handles.get(video._key)!==video)
            return denied("One loaded video required");
    } else if(!fullOwner) return denied("No fullscreen video");
    const token=fullToken=fullToken%2147483647+1;
    fullWrite=[token,video?video._key:0];
    return new Promise((resolve,reject)=>{fullPending={token,el,video,resolve,reject}});
}
Object.defineProperty(Element.prototype,"requestFullscreen",{
    value:function(){return fullRequest(this)},configurable:true,writable:true
});
Object.defineProperties(Document.prototype,{
    fullscreenEnabled:{get(){return this===doc},configurable:true},
    fullscreenElement:{get(){return this===doc?fullOwner:null},configurable:true},
    exitFullscreen:{value:function(){
        return this===doc?fullRequest(null):Promise.reject(TypeError("Inactive document"));
    },configurable:true,writable:true}
});
function receiveFullscreen(key,token,ok) {
    const completing=fullPending && fullPending.token===token ? fullPending : null;
    if(completing) fullPending=null;
    const clip=handles.get(key);
    const next=clip instanceof HTMLVideoElement ? clip : null;
    const success=completing && ok && completing.video===next;
    if(next!==fullVideo) {
        const old=fullOwner;
        fullVideo=next;
        fullOwner=success ? completing.el : next;
        fullEvent(fullOwner||old,"fullscreenchange");
    }
    if(completing) {
        if(success) completing.resolve();
        else {
            if(completing.el) fullEvent(completing.el,"fullscreenerror");
            completing.reject(new TypeError("Fullscreen interrupted"));
        }
    }
}
