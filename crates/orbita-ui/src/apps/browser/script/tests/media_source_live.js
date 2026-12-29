// The caller supplies a local video-only VP9 WebM in sample. The two
// appends meet at a cluster boundary. No network or document services.
(() => {
    "use strict";
    const video=document.getElementById("clip"), play=document.getElementById("run");
    const direct=video.hasAttribute("data-provider");
    const source=new MediaSource(), url=direct?null:URL.createObjectURL(source);
    const webm='video/webm; codecs="vp9"', mp4='video/mp4; codecs="avc1.42e01e"';
    const audio='audio/mp4; codecs="mp4a.40.2"';
    function check(ok,stage) {
        if(!ok) {document.title=stage;throw Error(stage);}
    }
    function fails(name,action) {
        try {action();} catch(e) {return e.name===name;}
        return false;
    }
    check((direct || url.startsWith("blob:")) && source.readyState==="closed" &&
        fails("InvalidStateError",()=>source.setLiveSeekableRange(0,1)) &&
        fails("InvalidStateError",()=>source.clearLiveSeekableRange()),"closed");
    let count=0,started=false,track;
    source.onsourceopen=()=>{
        if(direct) {
            video.setAttribute("src","/fallback.webm");
            check(video.srcObject===source && video.currentSrc==="" &&
                video.getAttribute("src")==="/fallback.webm","precedence");
        } else URL.revokeObjectURL(url);
        check(source.readyState==="open" && MediaSource.isTypeSupported(webm),"open");
        check(fails("TypeError",()=>source.setLiveSeekableRange(-1,1)) &&
            fails("TypeError",()=>source.setLiveSeekableRange(2,1)) &&
            fails("TypeError",()=>source.setLiveSeekableRange(1,Infinity)) &&
            fails("TypeError",()=>source.setLiveSeekableRange(0,4294968)) &&
            fails("TypeError",()=>{source.duration=-Infinity;}),"bounds");
        source.duration=Infinity;
        source.setLiveSeekableRange(0.25,3);
        const first=video.seekable;
        check(video.duration===Infinity && first.start(0)===0.25 && first.end(0)===3 &&
            !video.buffered.length && !video.readyState,"declared");
        source.clearLiveSeekableRange();
        check(!video.seekable.length && first.end(0)===3,"clear");
        track=source.addSourceBuffer(mp4);
        const pair=source.addSourceBuffer(audio);
        check(fails("NotSupportedError",()=>track.changeType(webm)) &&
            fails("NotSupportedError",()=>track.changeType(audio)) &&
            fails("TypeError",()=>track.changeType("")),"types");
        source.removeSourceBuffer(pair);
        check(fails("InvalidStateError",()=>pair.changeType(audio)),"detached");
        track.changeType(webm);
        check(fails("NotSupportedError",()=>track.changeType("video/unknown")),"unsupported");
        track.onerror=()=>{document.title="append-error";};
        track.onupdateend=()=>{
            check(!track.updating && fails("NotSupportedError",()=>track.changeType(mp4)),"preserve");
            if(++count===1) {
                track.appendBuffer(sample.subarray(4915));
                return;
            }
            check(count===2 && track.buffered.length===1 && track.buffered.end(0)>1.9,"append");
            source.setLiveSeekableRange(0,3);
            check(video.seekable.end(0)===3 && video.buffered.end(0)<2.1 &&
                track.buffered.end(0)<2.1 && video.duration===Infinity,"metadata");
            source.clearLiveSeekableRange();
            check(video.seekable.end(0)===track.buffered.end(0),"buffer");
            source.endOfStream();
        };
        track.appendBuffer(sample.subarray(0,4915));
        check(fails("InvalidStateError",()=>track.changeType(mp4)),"updating");
    };
    source.onsourceended=()=>{
        check(source.readyState==="ended" && source.duration>1.9 && source.duration<2.1 &&
            video.duration===source.duration && video.buffered.end(0)===source.duration &&
            fails("InvalidStateError",()=>source.clearLiveSeekableRange()),"eos");
        check(!video.error && video.paused && video.videoWidth>0 && video.videoHeight>0,"metadata-end");
        if(direct) check(video.srcObject===source && video.currentSrc==="" &&
            video.getAttribute("src")==="/fallback.webm","metadata-provider");
        document.title="sealed";
    };
    play.onclick=()=>video.play().then(()=>{started=true;document.title="started";},
        e=>{document.title=e.name;});
    video.onended=()=>{
        check(started && video.paused && video.ended && count===2,"playback");
        document.title="complete";
    };
    if(direct) {
        const observer=new MutationObserver(()=>{document.title="unexpected mutation";});
        observer.observe(video,{attributes:true,attributeFilter:["src"]});
        video.srcObject=source;
        check(video.srcObject===source && !video.hasAttribute("src") &&
            !observer.takeRecords().length && video.currentSrc==="","provider");
        observer.disconnect();
        check(fails("TypeError",()=>video.srcObject=Object.create(MediaSource.prototype)) &&
            video.srcObject===source,"brand");
    } else video.src=url;
})();
