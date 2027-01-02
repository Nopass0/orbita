// Compiled as a separate classic script in each dedicated context. No
// parent functions or objects are passed to a script authored by the page.
static constexpr char dedicated_scope[] = R"WorkerJS(
((send,href,name,origin,stamp)=>{
    "use strict";
    const scope=globalThis, handlers=new Map(), tasks=new Map();
    const invoke=Reflect.apply, resolved=Promise.resolve(), tick=resolved.then.bind(resolved);
    let next=1, now=stamp, closed=false;
    class Event {
        constructor(type) { this.type=String(type); }
        stopImmediatePropagation(){ this._stop=true; }
    }
    class MessageEvent extends Event {
        constructor(type,options={}) {
            super(type);
            this.data=Object.hasOwn(options,"data")?options.data:null;
            this.origin=options.origin||"";
            this.ports=[];
            this.source=null;
            this.lastEventId="";
        }
    }
    class DOMException extends Error {
        constructor(message="",name="Error") { super(message); this.name=name; }
    }
    function addEventListener(type,callback,options) {
        if(!callback || type!=="message") return;
        if(!handlers.has(callback)) {
            if(handlers.size>=64) throw new DOMException("Too many listeners","QuotaExceededError");
            handlers.set(callback,!!options?.once);
        }
    }
    function removeEventListener(type,callback) {
        if(type==="message") handlers.delete(callback);
    }
    function postMessage(value,options) {
        if(!arguments.length) throw TypeError("A message is required");
        if(closed) return;
        const list=options?.[Symbol.iterator]?options:options?.transfer;
        let transfer;
        if(list!==undefined) {
            transfer=[];
            for(const item of list) {
                if(transfer.length>=32) throw new DOMException("Too many transfers","QuotaExceededError");
                transfer.push(item);
            }
        }
        if(closed) return;
        const result=send(value,transfer);
        if(result===-2) throw new DOMException("Queue full","QuotaExceededError");
        if(result!==1) throw new DOMException("Cannot copy message","DataCloneError");
    }
    function close() {
        if(closed) return;
        closed=true;
        handlers.clear();
        tasks.clear();
        send();
    }
    function schedule(fn,delay,repeat,args) {
        if(typeof fn!=="function") throw TypeError("A callback is required");
        const ms=Math.max(1,Math.min(2147483647,Number(delay)||0));
        if(closed) return 0;
        if(tasks.size>=64) throw new DOMException("Too many timers","QuotaExceededError");
        const id=next++;
        tasks.set(id,{fn,args,at:now+ms,repeat,ms});
        return id;
    }
    function clear(id) { tasks.delete(+id); }
    function message(data) {
        const event=new MessageEvent("message",{data});
        event.target=event.currentTarget=scope;
        const snapshot=Array.from(handlers);
        if(typeof scope.onmessage==="function") invoke(scope.onmessage,scope,[event]);
        for(const [fn,once] of snapshot) {
            if(event._stop || closed) break;
            if(!handlers.has(fn)) continue;
            if(once) handlers.delete(fn);
            if(typeof fn==="function") invoke(fn,scope,[event]);
            else fn.handleEvent(event);
        }
        event.currentTarget=null;
    }
    Object.defineProperties(scope,{
        self:{value:scope,enumerable:true},
        name:{value:name,enumerable:true},
        origin:{value:origin,enumerable:true},
        location:{value:Object.freeze({href,origin,protocol:"blob:",toString:()=>href}),enumerable:true}
    });
    Object.assign(scope,{postMessage,close,addEventListener,removeEventListener,
        Event,MessageEvent,DOMException,onmessage:null,onmessageerror:null,
        queueMicrotask(fn) {
            if(typeof fn!=="function") throw TypeError("A callback is required");
            tick(fn);
        },
        setTimeout:(fn,ms,...args)=>schedule(fn,ms,false,args),
        setInterval:(fn,ms,...args)=>schedule(fn,ms,true,args),
        clearTimeout:clear,clearInterval:clear
    });
    return function turn(op,time,value) {
        now=time;
        if(op===1) message(value);
        else if(op===2) {
            for(const [id,t] of tasks) {
                if(t.at>now) continue;
                if(t.repeat) t.at=now+t.ms;
                else tasks.delete(id);
                invoke(t.fn,scope,t.args);
                break;
            }
        } else {
            let at=Infinity;
            for(const t of tasks.values()) at=Math.min(at,t.at);
            return at===Infinity?-1:Math.max(0,at-now);
        }
    };
})
)WorkerJS";
