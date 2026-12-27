//! The UI clock advances only on a document turn. No HTTP data is injected.
use super::super::Change;
use super::{Mode, Poll, Realm, String};

fn page(utc: u64) -> impl FnMut(Mode, &str) -> String {
    let mut realm = Realm::new([0x51; 64]).unwrap();
    let mut eval = move |mode: Mode, source: &str| {
        let mut result = realm.start(source, mode, utc);
        while result.is_pending() {
            result = realm.resume(utc);
        }
        let Poll::Ready(value) = result else {
            unreachable!()
        };
        value.unwrap()
    };
    eval(Mode::Browser, "");
    eval(
        Mode::Message,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en"],[],125]"#,
    );
    eval
}

#[test]
fn navigation_observes_ready_events_without_inventing_network_timings() {
    let mut eval = page(1_800_000_000_000);
    eval(
        Mode::Script,
        r#"
        const p=performance, n=p.getEntriesByType("navigation")[0], t=p.timing, events=[];
        if(!(p instanceof Performance) || !(n instanceof PerformanceNavigationTiming) ||
           !(n instanceof PerformanceEntry) || n.type!=="navigate" || p.now()!==125 ||
           p.timeOrigin+p.now()!==Date.now() || t.domLoading!==Date.now() ||
           t.navigationStart || n.domInteractive || t.loadEventStart || n.duration ||
           p.navigation.type!==p.navigation.TYPE_NAVIGATE) throw Error("initial navigation");
        for(const key of ["fetchStart","domainLookupEnd","connectStart","requestStart",
                          "responseStart","responseEnd","redirectEnd"])
            if(t[key]!==0 || n[key]!==0) throw Error("unmeasured network phase");
        document.addEventListener("readystatechange",()=>{
            if(document.readyState==="interactive" && n.domInteractive===125 &&
               !n.domContentLoadedEventStart) events.push("interactive");
            if(document.readyState==="complete" && n.domComplete===125 &&
               n.domContentLoadedEventEnd===125 && !t.loadEventStart) events.push("complete");
        });
        document.addEventListener("DOMContentLoaded",()=>{
            if(n.domContentLoadedEventStart===125 && !n.domContentLoadedEventEnd) events.push("dom");
        });
        addEventListener("load",()=>{
            if(n.loadEventStart===125 && !n.loadEventEnd) events.push("load");
        });
        "#,
    );
    eval(Mode::Message, "[2]");
    eval(Mode::Message, "[3,165,null,null,null,null]");
    eval(
        Mode::Script,
        r#"
        history.pushState({},"","/later");
        if(n.name!=="https://example.test/" || p.getEntries()[0]!==n ||
           n.loadEventEnd!==125 || t.loadEventEnd!==p.timeOrigin+125 || n.duration!==0 ||
           new Event("check").timeStamp!==p.now()) throw Error("stale clock or entry");
        const elapsed=p.measure("after load","loadEventEnd");
        "#,
    );
    assert_eq!(
        eval(Mode::Value, "[...events,p.now(),elapsed.duration].join()"),
        "interactive,dom,complete,load,165,40"
    );
}

#[test]
fn user_timing_clones_details_sorts_snapshots_and_clears_only_the_requested_type() {
    let mut eval = page(0);
    eval(Mode::Message, "[2]");
    eval(
        Mode::Script,
        r#"
        const p=performance, detail={value:42};
        const last=p.mark("end",{startTime:103}), first=p.mark("a",{startTime:51.5,detail});
        const span=p.measure("a","a","end");
        const back=p.measure("back",{end:"a",duration:20,detail});
        const forward=p.measure("forward",{start:70,duration:12});
        detail.value=13;
        if(!(first instanceof PerformanceMark) || !(span instanceof PerformanceMeasure) ||
           span.duration!==51.5 || forward.duration!==12 || back.startTime!==31.5 ||
           first.detail.value!==42 || back.detail.value!==42 || back.detail===first.detail ||
           p.timeOrigin!==0 || p.timing.loadEventEnd!==0) throw Error("entries");
        const snapshot=p.getEntries().slice(1).map(e=>e.name).join();
        p.getEntries().length=0;
        p.mark("a",{startTime:82});
        if(p.measure("latest","a").startTime!==82 || p.getEntriesByName("a","mark").length!==2)
            throw Error("latest mark");
        p.clearMarks("a");
        if(p.getEntriesByName("a")[0]!==span || p.getEntriesByType("mark")[0]!==last)
            throw Error("clear by type");
        p.clearMeasures();
        "#,
    );
    assert_eq!(
        eval(Mode::Value, "[snapshot,p.getEntries().length].join('|')"),
        "back,a,a,forward,end|2"
    );
}

#[test]
fn invalid_marks_and_measures_are_atomic_and_retained_entries_are_bounded() {
    let mut eval = page(0);
    eval(
        Mode::Script,
        r#"
        const p=performance;
        function failure(expected,fn) {
            try { fn(); } catch(error) { if(error.name===expected) return; throw error; }
            throw Error("accepted invalid entry");
        }
        failure("SyntaxError",()=>p.mark("domInteractive"));
        failure("SyntaxError",()=>p.measure("m","unknown"));
        failure("InvalidAccessError",()=>p.measure("m","loadEventEnd"));
        failure("InvalidAccessError",()=>p.measure("m","fetchStart"));
        failure("DataCloneError",()=>p.mark("m",{detail:()=>1}));
        for(const startTime of [-1,NaN,Infinity])
            failure("TypeError",()=>p.mark("m",{startTime}));
        for(const options of [{duration:1},{start:1,duration:1,end:3},{start:NaN}])
            failure("TypeError",()=>p.measure("m",options));
        failure("TypeError",()=>p.measure("m",{start:0},"end"));
        if(p.getEntries().length!==1) throw Error("partial entry");
        let serial = 0;
        "#,
    );
    // Retention spans event turns. Keep each script within the normal
    // execution budget, including under contention on the host.
    for _ in 0..13 {
        eval(
            Mode::Script,
            r#"for (let i=0; i<20; ++i) p.mark("m"+serial++);"#,
        );
    }
    eval(
        Mode::Script,
        r#"const labels=p.getEntriesByType("mark").map(e=>e.name);"#,
    );
    eval(Mode::Script, "p.clearMarks();");
    assert_eq!(
        eval(
            Mode::Value,
            "[labels.length,labels[0],labels.at(-1),p.getEntries()[0].entryType].join()"
        ),
        "256,m4,m259,navigation"
    );
    let change = Change::decode(&eval(Mode::Value, "__orbita.flush()")).unwrap();
    assert!(change.fetch.is_empty() && change.notes.is_empty());
    assert_eq!(change.errors, 0);
}
