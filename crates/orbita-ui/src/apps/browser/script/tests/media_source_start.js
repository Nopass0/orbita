// A native click precedes both the first append and, for direct assignment,
// the MSE attachment itself. An open source survives URL revocation.
(() => {
    const video=document.getElementById("clip"),run=document.getElementById("run");
    const source=new MediaSource();
    const label=value=>{document.title=value;};
    function feed(stream) {
        const buffer=stream.addSourceBuffer('video/webm; codecs="vp9"');
        buffer.onupdateend=()=>stream.endOfStream();
        buffer.appendBuffer(sample);
    }
    let stage=0;
    const byPlay=mode.endsWith("-event") || mode==="shortcut-pause",attach=mode.startsWith("attach");
    if(byPlay) {
        video.onplay=()=>{
            if(++stage!==1 || source.readyState!=="open" || video.paused ||
               video.readyState || video.buffered.length) throw Error("premature metadata");
            if(mode==="shortcut-pause") {
                video.onpause=()=>label(video.paused?"paused":"playing");
                video.pause();
            }
            if(mode==="shortcut-event") {
                video.muted=false;
                if(!video.muted) throw Error("keyboard leaked gesture");
                video.play().then(()=>label(stage===3 && video.readyState?"started":"premature"),
                    e=>label(e.name));
            }
            feed(source);
        };
        video.onwaiting=()=>{
            if(mode==="shortcut-pause" || ++stage!==2 || video.paused || video.readyState) throw Error("invalid wait");
        };
        video.onplaying=()=>{
            if(++stage!==3 || !video.readyState) throw Error("premature playing");
        };
    }
    if(attach) {
        if(!byPlay) source.onsourceopen=()=>feed(source);
        label("ready");
    } else {
        const url=URL.createObjectURL(source);
        source.onsourceopen=()=>{
            URL.revokeObjectURL(url);
            video.play().then(()=>label("autoplay"),
                e=>label(e.name==="NotAllowedError"?"ready":e.name));
        };
        video.src=url;
    }
    let second=false;
    run.onclick=()=>{
        if(second) {
            if(mode==="pause") {
                video.pause();
                feed(source);
            } else {
                const replacement=new MediaSource();
                replacement.onsourceopen=()=>feed(replacement);
                video.srcObject=replacement;
            }
            return;
        }
        second=true;
        if(attach) video.srcObject=source;
        video.volume=0.35;
        video.muted=false;
        label("pending");
        video.play().then(()=>label(video.readyState && !video.paused && (!byPlay || stage===3)?"started":"premature"),
            e=>label(e.name));
        if(mode==="open") feed(source);
    };
})();
