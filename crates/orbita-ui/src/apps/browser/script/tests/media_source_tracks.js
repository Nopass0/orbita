// Local video and audio bytes are supplied by the native integration test.
(() => {
    "use strict";
    const video=document.getElementById("clip"),source=new MediaSource();
    const url=URL.createObjectURL(source);
    const image=webm?'video/webm; codecs="vp9"':
        mp4Opus?'video/mp4; codecs="vp09.00.10.08"':'video/mp4; codecs="avc1.42E01E"';
    const audio=webm?'audio/webm; codecs="opus"':
        mp4Opus?'audio/mp4; codecs="opus"':'audio/mp4; codecs="mp4a.40.2"';
    const other=audioFirst?(webm?'video/mp4; codecs="avc1.42E01E"':'video/webm; codecs="vp9"'):
        (webm?'audio/mp4; codecs="mp4a.40.2"':'audio/webm; codecs="opus"');
    function check(ok,stage) { if(!ok) throw Error(stage); }
    function fails(name,fn) { try{fn();}catch(e){return e.name===name;}return false; }
    function append(track,bytes) {
        return new Promise((resolve,reject)=>{
            let updated=false;
            track.onupdate=()=>{updated=true;};
            track.onerror=track.onabort=()=>reject(Error("append"));
            track.onupdateend=()=>updated?resolve():reject(Error("event order"));
            track.appendBuffer(bytes);
        });
    }
    async function fill() {
        URL.revokeObjectURL(url);
        const first=source.addSourceBuffer(audioFirst?audio:image);
        await append(first,audioFirst?sound:picture.subarray(0,header));
        check(!video.readyState && !first.buffered.length && video.paused,"early media");
        check(fails("NotSupportedError",()=>source.addSourceBuffer(other)),"mixed container");
        const second=source.addSourceBuffer(audioFirst?image:audio);
        check(fails("QuotaExceededError",()=>source.addSourceBuffer(audio)),"duplicate");
        check(fails("NotSupportedError",()=>first.changeType(audioFirst?audio:image)),"retype");
        if(audioFirst) await append(second,picture);
        else {
            await append(second,sound);
            check(!video.readyState && !video.buffered.length,"audio alone");
            await append(first,picture.subarray(header));
        }
        check(source.sourceBuffers.length===2 && first.buffered.length && second.buffered.length &&
            first.buffered.end(0)===second.buffered.end(0),"paired");
        source.endOfStream();
    }
    source.onsourceopen=()=>fill().catch(e=>document.title=e.name+" "+e.message);
    source.onsourceended=()=>document.title=video.error?"decode":"sealed";
    video.src=url;
})();
