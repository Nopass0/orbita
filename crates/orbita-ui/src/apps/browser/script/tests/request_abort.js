// Exercise both a pending request and an already delivered range body.
let completed="",pendingReason,readReason,rejectedSignal=false;
const endpoint="https://example.test/",events=[];
const finished=new AbortController(), main=new AbortController(), spare=new AbortController();
const together=AbortSignal.any([main.signal,spare.signal,main.signal]);
const nested=AbortSignal.any([together,main.signal]);
const reason={text:"privateReason"};
main.signal.addEventListener("abort",event=>{
    events.push(together.reason===reason && nested.aborted?"source":"wrong order");
    event.stopImmediatePropagation();
});
together.addEventListener("abort",()=>events.push("together"));
nested.addEventListener("abort",()=>events.push("nested"));
function forbidden(){throw Error("page method called");}
for(const signal of [finished.signal,together,nested]) {
    signal.addEventListener=signal.removeEventListener=signal.dispatchEvent=forbidden;
    signal.throwIfAborted=forbidden;
}
fetch(endpoint,{signal:finished.signal}).then(r=>r.text()).then(value=>completed=value);
fetch(endpoint,{signal:together}).catch(error=>pendingReason=error);
fetch(endpoint,{signal:nested,headers:{Range:"bytes=0-3"}})
    .then(response=>response.body.getReader().read()).catch(error=>readReason=error);
fetch(endpoint,{signal:{aborted:false}}).catch(error=>rejectedSignal=error instanceof TypeError);
function abortBoth(){
    main.abort(reason);
    spare.abort("late");
    finished.abort("done");
}
function verifyAbort(){
    let caught;
    try { AbortSignal.prototype.throwIfAborted.call(nested); } catch(error) { caught=error; }
    if(completed!=="OK" || pendingReason!==reason || readReason!==reason || !rejectedSignal ||
       caught!==reason || events.join()!=="source,together,nested" ||
       AbortSignal.any([spare.signal,together]).reason!=="late") throw Error("bad cancellation");
}
