use super::super::{Change, Session};
use super::{Mode, Poll, Realm, String};

fn document() -> impl FnMut(Mode, &str) -> String {
    document_at("https://example.test/")
}

fn document_at(url: &'static str) -> impl FnMut(Mode, &str) -> String {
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
        &alloc::format!(
            r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"{url}",[390,804,true,true,false,"en"],[],0]"#
        ),
    );
    eval(Mode::Message, "[2]");
    eval
}

fn state(packet: String) -> Option<u32> {
    let change = Change::decode(&packet).unwrap();
    assert_eq!(change.errors, 0, "{packet}");
    change.delay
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
fn window_posts_yield_to_microtasks_and_ports_and_only_run_in_the_sending_realm() {
    let mut eval = document();
    let mut other = document();
    other(Mode::Script, "let count=0; onmessage=()=>count++");
    eval(
        Mode::Script,
        r#"
        if(window!==globalThis || self!==window || top!==window || parent!==window ||
           onmessage!==null) throw Error("window aliases");
        const trace=[], channel=new MessageChannel(), payload={name:"first"};
        payload.self=payload;
        window.onmessage=e=>{
            if(!(e instanceof MessageEvent) || e.target!==window || e.currentTarget!==window ||
               e.source!==window || e.origin!=="https://example.test" || e.lastEventId ||
               e.ports.length || !Object.isFrozen(e.ports) || e.bubbles || e.cancelable)
                throw Error("window event");
            trace.push(e.data.name);
            if(e.data.name==="first"){
                if(e.data===payload || e.data.self!==e.data) throw Error("snapshot");
                postMessage({name:"nested"},"/");
                Promise.resolve().then(()=>trace.push("after"));
            }
        };
        addEventListener("message",()=>trace.push("listener"),{once:true});
        channel.port1.onmessage=e=>trace.push(e.data);
        self.postMessage(payload);
        payload.name="changed";
        channel.port2.postMessage("port");
        top.postMessage({name:"second"},"*",[]);
        Promise.resolve().then(()=>trace.push("start"));
    "#,
    );
    assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), Some(0));
    eval(Mode::Message, "[3,1,null,null,null,null,null,true]");
    eval(Mode::Message, "[3,2,null,null,null,null,null,false]");
    assert_eq!(eval(Mode::Value, "trace.join()"), "start");
    for (expected, delay) in [
        ("start,first,listener,after", Some(0)),
        ("start,first,listener,after,port", Some(0)),
        ("start,first,listener,after,port,second", Some(0)),
        ("start,first,listener,after,port,second,nested", None),
    ] {
        eval(Mode::Message, "[3,3,null,null,null,null]");
        assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), delay);
        assert_eq!(eval(Mode::Value, "trace.join()"), expected);
    }
    other(Mode::Message, "[3,4,null,null,null,null]");
    assert_eq!(other(Mode::Value, "String(count)"), "0");
    assert_eq!(state(other(Mode::Value, "__orbita.flush()")), None);
}

#[test]
fn event_trust_accessor_survives_page_defined_descriptor_defaults() {
    let mut eval = document();
    eval(
        Mode::Script,
        r#"
        const define=Object.defineProperty;
        const facts=[];
        try {
            Object.prototype.writable=true;
            Object.prototype.value=true;
            Object.defineProperty=()=>{throw Error("page override")};
            for(const event of [new Event("ready"),new MessageEvent("message")]) {
                const d=Object.getOwnPropertyDescriptor(event,"isTrusted");
                facts.push(event.isTrusted,Reflect.set(event,"isTrusted",true),
                           d.enumerable,d.configurable,typeof d.get,typeof d.set);
            }
        } finally {
            Object.defineProperty=define;
            delete Object.prototype.writable;
            delete Object.prototype.value;
        }
        "#,
    );
    assert_eq!(
        eval(Mode::Value, "facts.join()"),
        "false,false,true,false,function,undefined,false,false,true,false,function,undefined"
    );
}

#[test]
fn window_origin_is_independent_of_location_history_and_author_prototypes() {
    let mut eval = document();
    eval(
        Mode::Script,
        r#"
        const origins=[], fake="https://other.invalid";
        history.pushState({origin:fake},"","/new");
        if(Reflect.defineProperty(location,"origin",{value:fake}) || location.origin===fake)
            throw Error("location origin changed");
        window.origin=fake;
        URL.parse=()=>({origin:fake});
        Object.defineProperty(URL.prototype,"origin",{get(){return fake}});
        window.URL=class {get origin(){return "https://example.test"}};
        Object.defineProperty(MessageEvent.prototype,"origin",{get(){return fake}});
        onmessage=e=>{
            if(e.source!==window || e.data.origin!==fake ||
               Reflect.set(e,"origin",fake) || Reflect.set(e,"source",null))
                throw Error("event metadata");
            origins.push(e.origin);
        };
        const execute=RegExp.prototype.exec;
        RegExp.prototype.exec=()=>["https://example.test","https:","example.test"];
        for(const target of [fake,"https://sub.example.test","https://example.test.invalid",
                             "http://example.test","https://example.test:444/"])
            window.postMessage("wrong",target);
        postMessage({origin:fake,source:null},{targetOrigin:"HTTPS://EXAMPLE.TEST:443/a?b#c",transfer:[]});
        postMessage({origin:fake,source:null},{});
        RegExp.prototype.exec=execute;
        Object.prototype.writable=true;
    "#,
    );
    for delay in [Some(0), None] {
        eval(Mode::Message, "[3,1,null,null,null,null]");
        assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), delay);
    }
    assert_eq!(
        eval(Mode::Value, "origins.join()"),
        "https://example.test,https://example.test"
    );
    let mut port = document_at("http://example.test:8080/path");
    port(
        Mode::Script,
        r#"
        let received;
        onmessage=e=>received=e.origin;
        postMessage(null,"http://example.test:80");
        postMessage(null,"http://example.test:8080/other");
    "#,
    );
    port(Mode::Message, "[3,1,null,null,null,null]");
    assert_eq!(state(port(Mode::Value, "__orbita.flush()")), None);
    assert_eq!(port(Mode::Value, "received"), "http://example.test:8080");
}

#[test]
fn opaque_documents_can_post_to_themselves_but_cannot_match_by_serialized_origin() {
    let mut eval = document_at("sample:reader");
    eval(
        Mode::Script,
        r#"
        const trace=[];
        onmessage=e=>trace.push(e.origin+":"+e.data);
        postMessage("wrong","sample:reader");
        postMessage("wrong","wss://example.test");
        postMessage("own","/");
        postMessage("any","*");
    "#,
    );
    for delay in [Some(0), None] {
        eval(Mode::Message, "[3,1,null,null,null,null]");
        assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), delay);
    }
    assert_eq!(eval(Mode::Value, "trace.join()"), "null:own,null:any");
}

#[test]
fn invalid_window_posts_do_not_schedule_or_detach_anything() {
    let mut eval = document();
    eval(
        Mode::Script,
        r#"
        function rejects(name,send) {
            try { send(); } catch(e) { if(e.name===name) return; throw e }
            throw Error("missing "+name);
        }
        const data=new Uint8Array([5,6]), channel=new MessageChannel();
        rejects("TypeError",()=>postMessage());
        rejects("TypeError",()=>postMessage.call(document.createElement("iframe"),"bad","*"));
        rejects("TypeError",()=>MessagePort.prototype.close.call(window));
        rejects("TypeError",()=>postMessage(null,{transfer:{}}));
        for(const bad of ["","null","/relative","not an origin","https://"])
            rejects("SyntaxError",()=>postMessage(null,bad));
        rejects("DataCloneError",()=>postMessage(()=>{},"https://other.invalid"));
        rejects("DataCloneError",()=>postMessage(data,"*",[data.buffer]));
        rejects("DataCloneError",()=>postMessage(null,{targetOrigin:"/",transfer:[channel.port1]}));
        rejects("DataCloneError",()=>postMessage(data,{transfer:[data.buffer]}));
        if(data[1]!==6) throw Error("buffer detached");
    "#,
    );
    assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), None);
}

#[test]
fn window_posts_reserve_space_during_cloning_and_share_the_ready_port_limit() {
    let mut eval = document();
    eval(
        Mode::Script,
        r#"
        function full(send) {
            try { send(); } catch(e) { if(e.name==="QuotaExceededError") return; throw e }
            throw Error("quota bypassed");
        }
        for(let i=0;i<31;i++) postMessage(i);
        full(()=>postMessage({get value(){postMessage("extra")}}));
        postMessage(31);
        full(()=>postMessage(32));
        const ports=[];
        for(let i=0;i<64;i++){
            const channel=new MessageChannel();
            channel.port1.start();
            ports.push(channel);
        }
        for(let i=0;i<63;i++) ports[i].port2.postMessage(i);
        full(()=>ports[63].port2.postMessage(63));
    "#,
    );
    assert_eq!(state(eval(Mode::Value, "__orbita.flush()")), Some(0));
    eval(Mode::Message, "[3,1,null,null,null,null]");
    eval(Mode::Script, "postMessage(32)");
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
