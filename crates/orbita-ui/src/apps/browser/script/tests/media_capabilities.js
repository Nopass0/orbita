// The same selector runs offline for both JS engines. Return the first
// supported rendition, leaving the actual SourceBuffer work to the caller.
async function chooseVideo() {
    "use strict";
    const check=(ok,why)=>{if(!ok) throw Error(why);};
    function fails(fn) {
        try {fn();} catch(e) {return e instanceof TypeError;}
        return false;
    }
    async function rejects(p,name="TypeError") {
        check(p instanceof Promise,"not a promise");
        try {await p;} catch(e) {check(e.name===name,"wrong rejection");return;}
        throw Error("missing rejection");
    }
    const api=navigator.mediaCapabilities;
    const attr=Object.getOwnPropertyDescriptor(Navigator.prototype,"mediaCapabilities");
    check(api instanceof MediaCapabilities && attr.get.call(navigator)===api &&
          !Reflect.set(navigator,"mediaCapabilities",null) && fails(()=>attr.get.call({})) &&
          fails(()=>new MediaCapabilities()) && String(api)==="[object MediaCapabilities]","interface");
    const mse="media-source", vp9='video/webm; codecs="vp9"';
    const sample={contentType:vp9,width:96,height:64,bitrate:40000,framerate:6};
    const opus={contentType:'audio/webm; codecs="opus"',channels:"2",samplerate:48000};
    const mp4Opus={...opus,contentType:'audio/mp4; codecs="opus"'};
    const avc={...sample,contentType:'video/mp4; codecs="avc1.42E01E"'};
    const aac={contentType:"audio/mp4; codecs=mp4a.40.2",samplerate:44100};
    const read=(video,audio,type=mse)=>api.decodingInfo({type,video,audio});
    const extra=MediaSource.isTypeSupported(avc.contentType);
    const element=document.createElement("video");
    const accepts=hint=>!!element.canPlayType(hint);
    check(accepts('video/webm; CoDeCs \t= "vp9"') &&
        accepts("video/mp4; width=96; codecs = av01.0.04M.08") &&
        accepts("video/webm; codecs = 'vp8'") &&
        accepts("audio/wav; codecs = 1") &&
        accepts("audio/mp4; codecs = mp4a.40.2")===extra,"file codec parameters");
    for(const hint of [
        'video/mp4; CoDeCs = "av01.0.04M.10"', "video/webm; codecs = vp09.02.10.10",
        'video/webm; codecs = "vp9', 'video/webm; codecs=vp"9', "video/webm; codecs='vp9\"",
        "video/webm; codecs", "video/webm; codecs=", "video/webm; codecs=vp9; codecs = vp8",
        'audio/wav; codecs=""', "audio/wav; codecs=pcm.bad", "audio/mp4; codecs = mp4a.40.5",
        "video/mp4; codecs=avc1.nothex", 'application/dash+xml; codecs = "avc1.640020,mp4a.40.5"'
    ]) check(!accepts(hint),"unsupported file profile");
    let converted=0;
    check(accepts({toString(){converted++;return vp9;}}) && converted===1, "single MIME conversion");
    const config={...sample,ignored:true};
    const promise=read(config);
    config.width=4000;
    const result=await promise;
    check(result.supported && !result.smooth && !result.powerEfficient &&
        result.keySystemAccess===null && result.configuration.type===mse &&
        result.configuration.video.width===96 && !("ignored" in result.configuration.video),"snapshot");
    const hd={...sample,width:1920,height:1080,framerate:30,bitrate:4000000};
    const portrait={...hd,width:1080,height:1920};
    const valid=await Promise.all([
        read(hd), read(portrait),
        read({...portrait,contentType:"video/webm; codecs=vp8"},undefined,"file"),
        read({...hd,contentType:"video/webm; codecs=vp09.00.40.08"}),
        read({...sample,width:720,height:1280,framerate:60}),
        read({...sample,contentType:"video/webm; codecs=av01.0.00M.08"},undefined,"file"),
        read(undefined,{contentType:"audio/wav",channels:1}, "file")
    ]);
    check(valid.every(x=>x.supported && !x.smooth && !x.powerEfficient),"valid file or stream");
    check((await read({...hd,contentType:"video/mp4; codecs=avc1.640028"})).supported===extra &&
        (await read({...hd,contentType:"video/mp4; codecs=vp09.00.40.08"})).supported===extra,"HD fMP4");
    check((await read(avc,aac)).supported===extra && (await read(sample,opus)).supported===extra &&
        (await read(undefined,opus)).supported===extra,"feature flag");
    check((await read(avc,mp4Opus)).supported===extra &&
        (await read(undefined,mp4Opus)).supported===extra,"fMP4 with Opus");
    const getter={...sample,get width(){reads++;return 96;},bitrate:2**32+100};
    let reads=0;
    const copied=(await read(getter)).configuration.video;
    check(reads===1 && copied.width===96 && copied.bitrate===2**32+100,"conversion");
    const negative=await Promise.all([
        read({...hd,width:1921}), read({...hd,height:1081}), read({...portrait,height:1921}),
        read({...portrait,contentType:"video/mp4; codecs=vp09.00.40.08"}),
        read({...hd,contentType:"video/webm; codecs=av01.0.08M.08"}),
        read({...sample,framerate:120}),
        read({...sample,contentType:"video/webm; codecs=vp09.02.10.10"}),
        read({...sample,hdrMetadataType:"smpteSt2086"}), read({...sample,transferFunction:"hlg"}),
        read({...sample,hasAlphaChannel:true}), read({...sample,spatialScalability:true}),
        read({...avc,width:97}), read({...avc,height:1082}),
        read({...avc,contentType:"video/mp4; codecs=avc1.6e001f"}),
        read({...avc,contentType:"video/mp4; codecs=avc1.6400ff"}),
        read(sample,aac), read(avc,opus), read(sample,aac,"file"),
        read(sample,mp4Opus), read(avc,mp4Opus,"file"),
        read(avc,{...mp4Opus,channels:"6"}), read(avc,{...mp4Opus,samplerate:44100}),
        read(sample,{...opus,channels:"6"}), read(sample,{...opus,samplerate:44100}),
        read(undefined,{...aac,samplerate:96001}), read(undefined,{...aac,samplerate:44444}),
        read(sample,{...opus,spatialRendering:true}), read(avc,{...aac,contentType:"audio/mp4; codecs=mp4a.40.5"}),
        read({...sample,contentType:"video/VP8"},undefined,"webrtc"),
        api.encodingInfo({type:"record",video:sample})
    ]);
    check(negative.every(x=>!x.supported && !x.smooth && !x.powerEfficient),"unsupported track");
    await Promise.all([
        rejects(read()), rejects(read({})), rejects(read(sample,undefined,"any")),
        rejects(read({...sample,framerate:0})), rejects(read({...sample,framerate:Infinity})),
        rejects(read({...sample,contentType:"video/webm"})),
        rejects(read({...sample,contentType:opus.contentType})),
        rejects(read({...sample,contentType:'video/webm; codecs="vp9,opus"'})),
        rejects(api.decodingInfo.call({}, {type:mse,video:sample})),
        rejects(api.decodingInfo({type:mse,video:sample,keySystemConfiguration:{keySystem:"example",audio:{}}}))
    ]);
    const encrypted=api.decodingInfo({type:mse,video:sample,keySystemConfiguration:{keySystem:"example"}});
    if(isSecureContext) {
        const info=await encrypted;
        check(info.keySystemAccess===null && !info.supported,"encrypted media");
    } else await rejects(encrypted,"SecurityError");
    const choices=await Promise.all([read({...hd,width:3840,height:2160}),read(sample)]);
    const choice=choices.find(x=>x.supported);
    check(choice?.configuration.video.width===96,"fallback");
    return choice.configuration.video.contentType;
}
