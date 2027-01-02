// The same page runs in the native V8 worker and in the mobile fallback.
globalThis.fileCheck="pending";
(async()=>{
    const check=(ok,label)=>{if(!ok) throw Error(label);};
    const refused=async (job,label,reason=TypeError)=>{
        try{await job;}catch(e) {
            check(reason===TypeError?e instanceof TypeError:e===reason,label+" reason");
            return;
        }
        throw Error(label+" accepted");
    };
    const data=new Uint8Array([0,65,66,67,255]);
    const file=new File([data],"some-name.dat",{type:"Application/Octet-Stream"});
    data.fill(99);
    Object.defineProperty(file,"type",{get(){throw Error("visible MIME getter");}});
    const a=URL.createObjectURL(file),b=URL.createObjectURL(file);
    check(a!==b && new URL(a).origin===location.origin && !a.includes(file.name),"identity");
    const r=new Request(a+"#tag",{credentials:"include"});
    const sent=fetch(a+"#tag");
    URL.revokeObjectURL(a+"#any");
    await refused(fetch(a),"new request after revoke");
    const response=await sent;
    check(response.ok && response.status===200 && response.type==="basic" &&
        response.url===a && response.headers.get("content-length")==="5" &&
        response.headers.get("content-type")==="application/octet-stream","metadata");
    const copy=response.clone();
    const bytes=await response.bytes();
    check(bytes.join()==="0,65,66,67,255" && response.bodyUsed,"contents");
    bytes.fill(0);
    check((await copy.bytes())[4]===255,"independent clone");
    check((await (await fetch(r.clone())).bytes())[1]===65,"retained Request");
    await refused(fetch(b+"?not-this-url"),"query");
    URL.revokeObjectURL(b+"?other");
    await refused(fetch(b.replace(location.origin,"https://foreign.invalid")),"origin");
    await refused(fetch("blob:unbound"),"unbound");
    await refused(fetch(b,{method:"POST",body:"data"}),"post");
    const stream=URL.createObjectURL(new MediaSource());
    await refused(fetch(stream),"MediaSource");
    URL.revokeObjectURL(stream);
    for(const [value,span,part] of [
        ["1-3","1-3","65,66,67"],["0-99","0-4","0,65,66,67,255"],
        ["3-","3-4","67,255"],["-2","3-4","67,255"],["-90","0-4","0,65,66,67,255"]
    ]) {
        const reply=await fetch(b.replace("blob:","BLOB:"),{headers:{Range:"bytes="+value}});
        check(reply.status===206 && reply.statusText==="Partial Content" &&
            reply.headers.get("content-range")==="bytes "+span+"/5" &&
            +reply.headers.get("content-length")===part.split(",").length &&
            (await reply.bytes()).join()===part,"range "+value);
    }
    for(const value of ["bytes=-0","bytes=5-","bytes=2-1","bytes=-","items=0-2","bytes=0-1,3-4"])
        await refused(fetch(b,{headers:{Range:value}}),"bad "+value);

    const xhr=new XMLHttpRequest();
    const loaded=new Promise((resolve,reject)=>{
        xhr.onload=resolve;
        xhr.onerror=()=>reject(Error("XHR delivery"));
    });
    xhr.open("GET",b);
    xhr.withCredentials=true;
    xhr.responseType="arraybuffer";
    xhr.setRequestHeader("Range","bytes=1-3");
    xhr.send();
    await loaded;
    check(xhr.status===206 && xhr.responseURL===b &&
        new Uint8Array(xhr.response).join()==="65,66,67","XHR bytes");
    const controller=new AbortController();
    const pending=fetch(b,{signal:controller.signal});
    controller.abort("stopped");
    await refused(pending,"abort on dispatch","stopped");
    await refused(fetch(b,{signal:controller.signal}),"already aborted","stopped");
    const late=new AbortController();
    const body=await fetch(b,{signal:late.signal});
    late.abort(false);
    await refused(body.bytes(),"abort before first pull",false);
    URL.revokeObjectURL(b);

    const empty=URL.createObjectURL(new Blob());
    check((await (await fetch(empty)).text())==="","empty");
    await refused(fetch(empty,{headers:{Range:"bytes=0-"}}),"empty range");
    URL.revokeObjectURL(empty);
    const text=new Blob(["prefix ","Привет"],{type:"TEXT/PLAIN"});
    const c=URL.createObjectURL(text.slice(7,undefined,text.type));
    const again=await (await fetch(c)).blob();
    check(again.type==="text/plain" && (await again.text())==="Привет","typed slice");
    URL.revokeObjectURL(c);
    globalThis.fileCheck="ok";
})().catch(error=>{globalThis.fileCheck=String(error);});
