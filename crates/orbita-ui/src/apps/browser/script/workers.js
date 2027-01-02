// Classic dedicated workers exist only when the V8 host supplies isolated
// contexts. Capture the private entry before the first document script.
const dedicated=win.__orbitaDedicated;
delete win.__orbitaDedicated;
const workerStates=new WeakMap(), workerReady=new Map();
const workerGetFile=fileURLs.get.bind(fileURLs);
const workerDecode=TextDecoder.prototype.decode.bind(new TextDecoder());
const workerFull=()=>new DOMException("Worker capacity exceeded","QuotaExceededError");
const workerClone=()=>new DOMException("Cannot clone worker message","DataCloneError");
function workerState(worker) {
    const state=workerStates.get(worker);
    if(!state) throw TypeError("Illegal invocation");
    return state;
}
function endWorker(worker,state) {
    workerReady.delete(worker);
    state.id=0;
}
class Worker extends EventTarget {
    constructor(scriptURL,options={}) {
        super();
        if(!arguments.length) throw TypeError("A worker script is required");
        const address=string(scriptURL), type=string(options?.type??"classic");
        if(type!=="classic" && type!=="module") throw TypeError("Invalid worker type");
        const name=string(options?.name??"");
        if(type!=="classic") throw new DOMException("Module worker unavailable","NotSupportedError");
        const file=workerGetFile(fileURLKey(address));
        if(!file) throw new DOMException("Unregistered worker URL","SecurityError");
        const mime=file.type.split(";",1)[0].trim();
        if(mime && !/^(?:text|application)\/(?:x-)?(?:java|ecma)script$/i.test(mime))
            throw new DOMException("Worker script type unavailable","NotSupportedError");
        if(file.data.length>256*1024 || name.length>256 || address.length>4096) throw workerFull();
        // Snapshot before returning. Revocation affects subsequent lookups
        // without cancelling this start or retaining the public URL entry.
        const id=dedicated(0,workerDecode(file.data),address,name,windowMessageOrigin);
        if(!id) throw workerFull();
        const state={id};
        workerStates.set(this,state);
        workerReady.set(this,now);
    }
    postMessage(value,options) {
        const state=workerState(this);
        if(!arguments.length) throw TypeError("A message is required");
        if(!state.id) return;
        const list=options?.[Symbol.iterator]?options:options?.transfer;
        let transfer;
        if(list!==undefined) {
            transfer=[];
            for(const item of list) {
                if(transfer.length>=32) throw workerFull();
                transfer.push(item);
            }
        }
        if(!state.id) return;
        const result=dedicated(1,state.id,value,transfer);
        if(result===-2) throw workerFull();
        if(result!==1) throw workerClone();
        if(state.id) workerReady.set(this,now);
    }
    terminate() {
        const state=workerState(this);
        if(state.id) {
            dedicated(3,state.id);
            endWorker(this,state);
        }
    }
}
if(typeof dedicated==="function") {
    Object.assign(Worker.prototype,{onmessage:null,onmessageerror:null,onerror:null});
    win.Worker=Worker;
}
// Advance only one ready realm per visible browser cycle, in round-robin
// order. Dispatch may itself terminate the worker or queue another task.
function advanceWorker() {
    for(const [worker,at] of workerReady) {
        if(at>now) continue;
        const state=workerState(worker);
        workerReady.delete(worker);
        const result=dedicated(2,state.id,now);
        if(result[3]) endWorker(worker,state);
        else if(result[2]>=0) workerReady.set(worker,now+result[2]);
        if(result[0]===1) deliverEvent(worker,new MessageEvent("message",{data:result[1]}));
        if(result[0]===2) deliverEvent(worker,new Event("error",{cancelable:true}));
        return;
    }
}
