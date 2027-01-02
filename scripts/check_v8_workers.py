#!/usr/bin/env python3
"""Exercise classic Blob workers on the real offline V8 page protocol."""
from pathlib import Path
import argparse

from check_v8_inspector import require
from check_v8_timing import BOOT


SETUP = """
function assert(value) { if(!value) throw Error("dedicated worker mismatch"); }
function workerURL(code,type="text/javascript") {
    return URL.createObjectURL(new Blob([code],{type}));
}
function expect(name,fn) {
    try { fn(); } catch(e) { assert(e.name===name); return; }
    throw Error("missing refusal");
}
function record(value) { document.body.appendChild(document.createTextNode(String(value))); }
assert(typeof Worker==="function" && !("__orbitaDedicated" in globalThis));
"""


def sample(worker, source, steps):
    from check_v8_playback import replies
    commands = [BOOT + [(0, SETUP + source), (4, "[2]")]]
    for step in steps:
        commands.append([(4, f"[3,{step}]")] if isinstance(step, int) else [(0, step)])
    frames = replies(worker, commands)
    require(not any(f[7] for f in frames), "worker event handler failed")
    return frames


def records(frame):
    return [r[4] for r in frame[0] or [] if r[2] == "#text"]


def check_workers(worker):
    frames = sample(worker, """
        globalThis.privatePage=9;
        const url=workerURL(`
            if(self!==globalThis || name!=="compute" || origin!=="https://example.test" ||
                location.protocol!=="blob:" || typeof document!=="undefined" ||
                typeof privatePage!=="undefined" || typeof window!=="undefined" ||
                typeof fetch!=="undefined" || typeof __orbita!=="undefined" ||
                typeof __orbitaDedicated!=="undefined" || typeof __orbitaURL!=="undefined") throw 0;
            postMessage("ready");
            let eventCount=0;
            function unused(){throw 0;}
            addEventListener("message",unused);
            removeEventListener("message",unused);
            addEventListener("message",()=>eventCount++,{once:true});
            onmessage=e=>{
                if(!(e instanceof MessageEvent) || e.target!==self || e.source!==null ||
                    e.currentTarget!==self || e.ports.length!==0 || e.data.self!==e.data ||
                    e.data.bytes[1]!==23 || e.data.map.get(1)!==42n) throw 0;
                e.data.bytes[0]++;
                Promise.resolve().then(()=>postMessage(e.data));
                const id=setTimeout(unused,1);
                clearTimeout(id);
                setTimeout(()=>{postMessage("fired "+eventCount);close()},5);
            };
        `,"application/javascript;charset=utf-8");
        const w=new Worker(url,{name:"compute"});
        assert(w instanceof EventTarget);
        URL.revokeObjectURL(url);
        expect("SecurityError",()=>new Worker(url));
        const item={map:new Map([[1,42n]]),bytes:new Uint8Array([4,23])};
        item.self=item;
        let seen=0;
        w.addEventListener("message",event=>{
            assert(event.target===w && event.currentTarget===w && event.source===null);
            const d=event.data;
            if(typeof d==="string") record(d);
            else {
                assert(d.self===d && d.bytes instanceof Uint8Array && d.bytes[0]===5 &&
                    d.bytes[1]===23 && d.map.get(1)===42n && item.bytes[0]===4);
                record("cloned");
            }
            seen++;
        });
        w.postMessage(item);
        item.bytes[1]=255;
        assert(seen===0);
    """, [125, 126, 127, 131, 145])
    require([f[3] for f in frames] == [0, 0, 5, 4, None, None], "worker deadline changed")
    require(records(frames[1]) == ["ready"] and records(frames[2]) == ["ready", "cloned"]
            and records(frames[4]) == ["ready", "cloned", "fired 1"], "wrong worker result")

    frames = sample(worker, """
        let list=[];
        const url=workerURL('postMessage(name); onmessage=()=>postMessage("reply");');
        for(let i=0;i<4;i++) {
            const w=new Worker(url,{name:"worker"+i});
            w.onmessage=e=>{record(e.data);w.terminate();};
            list.push(w);
        }
        expect("QuotaExceededError",()=>new Worker(url));
        for(let i=0;i<16;i++) list[1].postMessage(0);
        expect("QuotaExceededError",()=>list[1].postMessage(null));
        const old=list.shift();
        old.terminate(); old.terminate();
        old.postMessage("discarded");
        const victim=new Worker(url);
        victim.postMessage({get x(){victim.terminate();return true}});
        const keep=new Worker(url,{name:"replacement"});
        const detached=new ArrayBuffer(4);
        expect("DataCloneError",()=>keep.postMessage(()=>{}));
        expect("DataCloneError",()=>keep.postMessage(detached,[detached,detached]));
        assert(detached.byteLength===4);
        expect("RangeError",()=>keep.postMessage({get x(){throw RangeError()}}));
        expect("QuotaExceededError",()=>keep.postMessage("x".repeat(300000)));
        keep.onmessage=e=>record(e.data);
        expect("SecurityError",()=>new Worker("https://example.test/a.js"));
        expect("NotSupportedError",()=>new Worker(url,{type:"module"}));
        expect("TypeError",()=>Worker.prototype.terminate.call({}));
    """, [125, 126, 127, 128, 129])
    require(records(frames[4]) == ["worker1", "worker2", "worker3", "replacement"]
            and frames[4][3] is None and frames[5][3] is None, "worker queue or disposal changed")

    frames = sample(worker, """
        for(const code of ["(", "throw Error('privateExample')",
                "onmessage=()=>{throw new Error('privateExample')}"]) {
            const w=new Worker(workerURL(code));
            w.onerror=e=>{assert(e.target===w && !e.message);record("error")};
            w.postMessage("begin");
        }
        const w=new Worker(workerURL('import("https://example.test/mod.js").catch(()=>postMessage("blocked"))'));
        w.onmessage=e=>{record(e.data);w.terminate()};
    """, [125, 126, 127, 128, 129, 130])
    require(records(frames[5]) == ["error", "error", "blocked", "error"]
            and frames[-1][3] is None, "worker exception escaped or import reached page loader")

    frames = sample(worker, """
        const w=new Worker(workerURL(`
            onmessage=e=>{
                const bytes=e.data.bytes, buffer=bytes.buffer;
                if(bytes.byteOffset!==1 || bytes[0]!==91 || e.data.extra!==buffer) throw 1;
                bytes[0]++;
                postMessage({bytes,buffer},{transfer:[buffer]});
                postMessage(buffer.byteLength);
                close();
            };
        `));
        const buf=new ArrayBuffer(16), bytes=new Uint8Array(buf,1,2);
        bytes[0]=91;
        const other=new ArrayBuffer(4);
        expect("DataCloneError",()=>w.postMessage(bytes,[buf,buf]));
        expect("DataCloneError",()=>w.postMessage(bytes,[buf,bytes]));
        expect("DataCloneError",()=>w.postMessage(()=>{},[buf]));
        expect("DataCloneError",()=>w.postMessage({get x(){other.transfer();return 2}},[buf,other]));
        assert(buf.byteLength===16);
        w.postMessage({bytes,extra:buf},[buf]);
        assert(buf.byteLength===0 && bytes.length===0);
        w.onmessage=e=>{
            if(typeof e.data==="number") record(e.data);
            else {
                assert(e.data.buffer===e.data.bytes.buffer && e.data.bytes.byteOffset===1);
                record(e.data.bytes[0]);
            }
        };
    """, [125, 126, 128, 129])
    require(records(frames[3]) == ["92", "0"] and frames[3][3] is None,
            "transfer list lost aliasing or failed to detach")

    frames = sample(worker, """
        expect("NotSupportedError",()=>new Worker(workerURL("throw 1","image/png")));
        const w=new Worker(workerURL(`
            postMessage(1);postMessage(2);
            setTimeout(()=>postMessage(3),10);
        `));
        w.onmessage=e=>record(e.data);
    """, [125, 128, 135])
    require([f[3] for f in frames] == [0, 0, 7, None] and records(frames[3]) == ["1", "2", "3"],
            "draining a second message restarted the timer")

    frames = sample(worker, """
        const w=new Worker(workerURL(`
            onmessage=e=>postMessage(e.data);
            setTimeout(()=>postMessage("timer"),1);
        `));
        w.onmessage=e=>record(e.data);
        w.postMessage("a");w.postMessage("b");w.postMessage("c");
    """, [125, 126, 127, 128, 129])
    require(records(frames[5]) == ["a", "timer", "b", "c"] and frames[5][3] is None,
            "continuous inbound messages starved an eligible timer")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check_workers(parser.parse_args().worker.resolve(strict=True))
    print("V8_WORKER_PASS  contexts, messages, cloning, timers, cancellation, errors and imports")
