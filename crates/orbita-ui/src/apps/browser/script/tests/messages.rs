use super::super::{Change, Session};
use super::{Mode, Poll, Realm, String};

fn document() -> impl FnMut(Mode, &str) -> String {
    let mut realm = Realm::new([42; 64]).unwrap();
    let mut eval = move |mode: Mode, input: &str| {
        let mut result = realm.start(input, mode, 1_800_000_000_000);
        while result.is_pending() {
            result = realm.resume(1_800_000_000_000);
        }
        let Poll::Ready(value) = result else {
            unreachable!()
        };
        value.unwrap()
    };
    eval(Mode::Browser, "");
    eval(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en"],[],0]"#,
    );
    eval(Mode::Message, "[2]");
    eval
}

#[test]
fn idle_port_is_immediate_but_repeated_requests_and_timers_are_throttled() {
    let mut session = Session::default();
    session.schedule_wakeup(Some(0));
    assert_eq!(session.deadline, Some(0));
    for now in [0, 4, 8, 12] {
        session.now = now;
        session.schedule_wakeup(Some(0));
        assert_eq!(session.deadline, Some(now + 4));
    }
    session.schedule_wakeup(None);
    assert!(!session.timed());
    session.now = 200;
    session.schedule_wakeup(Some(0));
    assert_eq!(session.deadline, Some(200));
    session.schedule_wakeup(Some(1));
    assert_eq!(session.deadline, Some(204));
    session.schedule_wakeup(Some(80));
    assert_eq!(session.deadline, Some(280));
    session.hidden = true;
    assert!(!session.timed());
}

#[test]
fn ports_hold_until_started_then_yield_and_close_without_leaking_tasks() {
    let mut eval = document();
    let state = |packet: String| {
        let change = Change::decode(&packet).unwrap();
        assert_eq!(change.errors, 0, "{packet}");
        change.delay
    };
    eval(
        Mode::Script,
        r#"
        const a=new MessageChannel(), b=new MessageChannel(), trace=[];
        a.port1.addEventListener("message",event=>{
            if(!(event instanceof MessageEvent) || event.target!==a.port1 || event.ports.length)
                throw Error("invalid event");
            trace.push(event.data);
            if(event.data==="one") a.port2.postMessage("three");
        });
        a.port2.postMessage("one");
        a.port2.postMessage("two");
        Promise.resolve().then(()=>trace.push("microtask"));
    "#,
    );
    assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), None);
    eval(
        Mode::Script,
        r#"
        a.port1.start();
        b.port2.onmessage=event=>trace.push(event.data);
        b.port1.postMessage("other");
    "#,
    );
    assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), Some(0));
    eval(Mode::Message, "[3,1,null,null,null,null,null,true]");
    eval(Mode::Message, "[3,2,null,null,null,null,null,false]");
    assert_eq!(eval(Mode::Value, "trace.join()"), "microtask");
    for expected in [
        "microtask,one",
        "microtask,one,other",
        "microtask,one,other,two",
    ] {
        eval(Mode::Message, "[3,3,null,null,null,null]");
        assert_eq!(eval(Mode::Value, "trace.join()"), expected);
        assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), Some(0));
    }
    eval(
        Mode::Script,
        r#"
        a.port1.close();
        a.port2.postMessage("ignored");
        b.port1.close();
    "#,
    );
    assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), None);
    eval(Mode::Message, "[3,4,null,null,null,null]");
    assert_eq!(eval(Mode::Value, "trace.join()"), "microtask,one,other,two");
}

#[test]
fn clone_keeps_cycles_and_shared_views_and_does_not_detach_on_failure() {
    let mut eval = document();
    eval(
        Mode::Script,
        r#"
        const x=new Uint8Array([5,7,9,2]);
        const obj={x,view:new DataView(x.buffer,1,2),big:42n,when:new Date(7)};
        obj.self=obj;
        obj.index=new Map([[obj,new Set([x])]]);
        const copy=structuredClone(obj);
        if(copy.self!==copy || copy.view.buffer!==copy.x.buffer || copy.x===x ||
           copy.view.getUint8(0)!==7 || copy.index.get(copy).has(copy.x)!==true ||
           copy.when.valueOf()!==7 || copy.big!==42n) throw Error("clone");
        const ch=new MessageChannel();
        for(const bad of [()=>{},document.body,ch.port1,Symbol("test")]) {
            try { ch.port1.postMessage({x,bad},[x.buffer]); throw Error("bad data accepted"); }
            catch(e) { if(e.name!=="DataCloneError" || x.byteLength!==4) throw e }
        }
        try { structuredClone(x,{transfer:[x.buffer,x.buffer]}); throw Error("duplicate"); }
        catch(e) { if(e.name!=="DataCloneError" || x.byteLength!==4) throw e }
        let delivered=0;
        ch.port2.onmessage=e=>delivered=e.data.x[1];
        ch.port1.postMessage(obj,[x.buffer]);
        if(x.byteLength!==0 || delivered) throw Error("transfer order");
    "#,
    );
    eval(Mode::Message, "[3,1,null,null,null,null]");
    assert_eq!(eval(Mode::Value, "String(delivered)"), "7");
    eval(
        Mode::Script,
        r#"
        const full=new MessageChannel();
        for(let i=0;i<32;i++) full.port1.postMessage(i);
        try { full.port1.postMessage(32); throw Error("unbounded queue") }
        catch(e) { if(e.name!=="QuotaExceededError") throw e }
        full.port2.close();
    "#,
    );
    let change = Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert_eq!(change.errors, 0);
    assert_eq!(change.delay, None);
}
