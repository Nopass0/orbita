//! The optional reasons never disclose user-supplied header names or values.
use super::super::Change;
use alloc::{format, string::String};
use core::task::Poll;
use orbita_js::{Mode, Realm};
use serde_json::Value;

#[test]
fn only_matching_request_counters_authorize_header_bits() {
    let sample = |count: usize, mse: usize, bits: &str| {
        Change::decode(&format!(
            "[null,[],[],null,false,null,null,0,null,[],[],[0,0,0,{mse},{}{count},{}{bits}]]",
            "0,".repeat(13),
            "0,".repeat(14)
        ))
    };
    let all = sample(5, 0, "0,31");
    assert_eq!(all.is_ok(), cfg!(feature = "web-request-profile"));
    #[cfg(feature = "web-request-profile")]
    {
        let all = all.unwrap();
        assert_eq!(all.header_refusals, 31);
        assert_eq!(all.codec_refusals, 0);
        assert_eq!(all.request_profile.unwrap()[5], 5);
        assert_eq!(sample(1, 1, "4,16").unwrap().header_refusals, 16);
        assert_eq!(sample(0, 1, "4").unwrap().header_refusals, 0);
    }
    for wrong in [
        "0", "0,0", "0,32", "0,65535", "0,65536", "0,1.5", "0,null", "0,-1", "0,1,2", "0,true",
        "0,\"1\"", "1,1", "32768,1",
    ] {
        assert!(sample(5, 0, wrong).is_err(), "{wrong}");
    }
    assert!(sample(1, 0, "0,3").is_err());
    assert!(sample(0, 0, "0,1").is_err());
    assert!(sample(1, 1, "0,1").is_err());
    assert!(sample(1, 1, "1,0").is_err());
}

#[test]
fn first_reason_requires_a_matching_group_call_and_constructor() {
    fn valid(code: &str, bits: u8, fetch: u8, request: u8) -> bool {
        let frame = format!(
            "[null,[],[],null,false,null,null,0,null,[],[],[{}{fetch},0,{request},0,0,1,{}0,{bits},{code}]]",
            "0,".repeat(12),
            "0,".repeat(14)
        );
        Change::decode(&frame).is_ok()
    }
    for (class, allowed) in [
        (1u8, &[1u8, 2, 3][..]),
        (2, &[1, 4]),
        (3, &[4]),
        (4, &[1, 2, 3]),
        (5, &[1, 2, 3]),
        (6, &[1, 2, 3]),
        (7, &[1, 2, 3]),
        (8, &[5]),
        (9, &[5]),
        (10, &[1, 2, 3, 4, 5, 6, 7]),
        (11, &[5]),
        (12, &[5]),
        (13, &[5]),
        (14, &[5]),
        (15, &[5]),
        (16, &[5]),
        (17, &[5]),
        (18, &[5]),
        (19, &[5]),
        (20, &[5]),
        (21, &[5]),
        (22, &[5]),
        (23, &[5]),
        (24, &[5]),
        (25, &[5]),
        (26, &[5]),
        (27, &[5]),
    ] {
        let bit = 1 << (class.min(5) - 1);
        for why in 0..8 {
            let code = format!("{}", (class << 3) | why);
            let accept = cfg!(feature = "web-request-profile") && allowed.contains(&why);
            assert_eq!(valid(&code, bit, 1, 1), accept, "{class}/{why}");
            for other in [1, 2, 4, 8, 16] {
                if other != bit {
                    assert!(!valid(&code, other, 1, 1));
                }
            }
            assert!(!valid(&code, bit, 0, 1));
            assert!(!valid(&code, bit, 1, 0));
        }
    }
    for bad in [
        "0", "1", "5", "129", "229", "65535", "65536", "null", "\"69\"", "69,69", "-1",
    ] {
        assert!(!valid(bad, 16, 1, 1));
    }
}

fn run(ctx: &mut Realm, text: &str, mode: Mode) -> String {
    let mut result = ctx.start(text, mode, 0);
    for _ in 0..4096 {
        if let Poll::Ready(reply) = result {
            return reply.expect("request profile");
        }
        result = ctx.resume(0);
    }
    panic!("request profile did not yield a reply")
}

const PROBES: &str = r#"
    let reads=0;
    const test=headers=>fetch("/private-path",{headers}).catch(()=>{});
    test({Accept:"application/json;q=2"});
    test({Range:"bytes=2-1"});
    test({"Content-Type":"application/json"});
    test({"Accept-Language":"en_GB"});
    test({get "X-Private"(){reads++;return "private-value";}});
    new Request("/private-path",{headers:{Accept:"*/*",Range:"bytes=0-"}});
    if(reads!==1 || "headerRefusals" in globalThis || "rejectedHeader" in globalThis ||
        "requestPayload" in globalThis)throw 2;
"#;

#[test]
fn header_reasons_require_explicit_agreement_and_do_not_reinspect_values() {
    for (options, len) in [
        ("true", 12),
        ("true,true", 32),
        ("true,true,true", 32),
        ("true,true,false,true", 32),
        ("true,true,true,true", 34),
        ("true,true,true,true,true", 35),
        ("true,true,true,false,true", 32),
        ("true,true,true,true,1", 34),
    ] {
        let mut ctx = Realm::new([0x29; 64]).unwrap();
        run(&mut ctx, "", Mode::Browser);
        let mount = format!(
            r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,0,0,true],[],125,false,null,"UTF-8",{options}]"#
        );
        run(&mut ctx, &mount, Mode::Message);
        run(&mut ctx, PROBES, Mode::Script);
        run(&mut ctx, "[2]", Mode::Message);
        let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
        assert!(!reply.to_ascii_lowercase().contains("private"));
        let frame: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(frame[7], 0);
        assert!(frame[2].as_array().unwrap().is_empty());
        let data = frame[11].as_array().unwrap();
        assert_eq!(data.len(), len);
        if len >= 32 {
            assert_eq!(data[12], 5);
            assert_eq!(data[14], 6);
            assert_eq!(data[17], 5);
            assert_eq!(data[23], 0);
        }
        if len == 35 {
            assert_eq!(data[34], 9); // First rejected Accept value.
        }
        if len >= 34 {
            assert_eq!(data[32], 0);
            assert_eq!(data[33], 31);
            assert_eq!(
                Change::decode(&reply).is_ok(),
                cfg!(feature = "web-request-profile")
            );
        }
    }
}

#[test]
fn refused_requests_explain_the_local_failure_once_without_exposing_input() {
    let mut ctx = Realm::new([0x47; 64]).unwrap();
    run(&mut ctx, "", Mode::Browser);
    run(
        &mut ctx,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en"],[],125]"#,
        Mode::Message,
    );
    run(
        &mut ctx,
        r#"
        let reads=0;
        const probe=()=>fetch("/sensitive-path",{headers:{
            get "X-Sensitive"(){reads++;return "sensitive-value";}
        }}).catch(()=>{});
        probe();probe();
        const req=new XMLHttpRequest();
        req.open("GET","/sensitive-path");
        req.setRequestHeader("Range","bytes=9-1");
        req.send();
        if(reads!==2 || "requestNotes" in globalThis || "noteRequest" in globalThis)throw 1;
    "#,
        Mode::Script,
    );
    run(&mut ctx, "[2]", Mode::Message);
    let mut flush = || {
        let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
        assert!(!reply.to_ascii_lowercase().contains("sensitive"));
        let frame: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(frame[7], 0);
        assert_eq!(frame[2], serde_json::json!([]));
        frame
    };
    let first = flush();
    assert_eq!(
        first[9],
        serde_json::json!([
            [
                3,
                "Fetch/XHR blocked before send - unrecognized header, restricted field"
            ],
            [
                3,
                "Fetch/XHR blocked before send - Range header, unsupported value"
            ]
        ])
    );
    assert!(flush()[9].is_null());
    run(
        &mut ctx,
        r#"
        console.log("one");
        probe();
        const deny=headers=>fetch("/sensitive-path",{headers}).catch(()=>{});
        deny({Authorization:"Bearer"});
        deny({Cookie:"sensitive-value"});
        deny({Accept:"bad"});
        if(reads!==3)throw 2;
    "#,
        Mode::Script,
    );
    let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
    assert!(!reply.to_ascii_lowercase().contains("sensitive"));
    let frame: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(
        frame[9],
        serde_json::json!([
            [0, "one"],
            [
                3,
                "Fetch/XHR blocked before send - authorization header, missing credentials"
            ],
            [
                3,
                "Fetch/XHR blocked before send - cookie header, restricted field"
            ]
        ])
    );
}

#[test]
fn optional_header_bits_never_displace_older_counters() {
    let (encoder, _) = include_str!("../media.js")
        .split_once("const mediaWrites=")
        .unwrap();
    let mut source =
        String::from("\"use strict\";const stringify=JSON.stringify;let errorSources;\n");
    source.push_str(encoder);
    source.push_str(
        r#"
        Array.prototype.toJSON=function(){throw 1};
        const obj={toString(){throw 2}};
        const sites=[0,1,0,0,0,0,0];
        const message=n=>'["'+"x".repeat(n)+'",[],[],null,false,null,null,1]';
        function sample(n) {
            enablePlaybackCounters(true,true,true,true);
            countPlayback(3);
            deniedTrack(4);
            rejectedHeader(obj,null);
            return playbackPacket(message(n),8,sites);
        }
        const limit=Math.floor(domReplyBytes/3);
        const full=sample(0);
        const counts=JSON.parse(full)[11];
        if(counts.length!==34 || counts[32]!==16 || counts[33]!==16)throw 3;
        const prior=JSON.parse(sample(limit-full.length+1));
        if(prior[11].length!==33 || prior[11][32]!==16 || prior[11][17]!==1)throw 4;
        const small=JSON.parse(sample(limit-full.length+4));
        if(small[11].length!==32 || small[11][17]!==1)throw 5;
    "#,
    );
    // Exercise the final large reply and its follow-up in a second turn
    // of the same realm. A single QuickJS turn need not parse three
    // maximum-size synthetic replies. Keep all per-turn budgets unchanged.
    let mut ctx = Realm::new([0x46; 64]).unwrap();
    run(&mut ctx, &source, Mode::Script);
    run(
        &mut ctx,
        r#"
        const deferred=JSON.parse(sample(limit-full.length+7));
        if(deferred[11].length!==12 || deferred[12][1]!==1)throw 6;
        const later=JSON.parse(playbackPacket(message(0),8,sites));
        if(later[11].length!==34 || later[11][32]!==0 || later[11][33]!==16 || later[11][17]!==1)throw 7;
    "#,
        Mode::Script,
    );
}

#[test]
fn first_detail_is_single_use_and_never_displaces_a_full_mask() {
    let (encoder, _) = include_str!("../media.js")
        .split_once("const mediaWrites=")
        .unwrap();
    let mut source =
        String::from("\"use strict\";const stringify=JSON.stringify;let errorSources;\n");
    source.push_str(encoder);
    source.push_str(
        r#"
        const message=n=>'["'+"x".repeat(n)+'",[],[],null,false,null,null,0]';
        const start=()=>enablePlaybackCounters(true,true,true,true,true);
        function sample(n,name) {
            countRequest(0);countRequest(2);
            rejectedHeader(name,null);
            return playbackPacket(message(n),8,null);
        }
        start();
        const full=sample(0,"client-session-id");
        const counts=JSON.parse(full)[11];
        if(counts.length!==35 || counts[32]!==0 || counts[33]!==16 || counts[34]!==69)throw 1;
        if(JSON.parse(sample(0,"authorization"))[11].length!==34)throw 2;
        start();
        const limit=Math.floor(domReplyBytes/3);
        const near=JSON.parse(sample(limit-full.length+1,"client-session-id"))[11];
        if(near.length!==34 || near[33]!==16)throw 3;
        if(JSON.parse(sample(0,"x-device-id"))[11].length!==34)throw 4;
        start();
        if(JSON.parse(sample(0,{toString(){throw 5}}))[11][34]!==125)throw 6;
    "#,
    );
    let mut ctx = Realm::new([0x46; 64]).unwrap();
    run(&mut ctx, &source, Mode::Script);
}

#[test]
fn credential_mode_include_never_grants_transport_outside_the_document_origin() {
    let mut ctx = Realm::new([0x29; 64]).unwrap();
    run(&mut ctx, "", Mode::Browser);
    run(
        &mut ctx,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,0,0,true],[],125]"#,
        Mode::Message,
    );
    let program = r#"
        const local = {credentials:"include"};
        const post = new Request("/data",{...local,method:"POST",body:"{}"});
        const copy = post.clone();
        if(copy.credentials!=="include" || copy.mode!=="cors")throw 1;
        const denied = (...args)=>fetch(...args).catch(()=>{});
        for (const endpoint of ["https://another.test/","https://example.test:8443/",
                                "http://example.test/","//static.example.test/","blob:unbound"]) {
            denied(endpoint,local);
            denied(endpoint,{...local,method:"POST",body:"{}"});
        }
        const xhr = new XMLHttpRequest();
        xhr.open("GET","https://another.test/data");
        xhr.withCredentials=true;
        xhr.send();
        const moved=copy.clone();
        moved.url="https://another.test/";
        denied(moved);
        if(moved.bodyUsed)throw 2;
        denied(post,{headers:{Authorization:"private"}});
        denied(post,{headers:{Cookie:"private"}});
        if(post.bodyUsed)throw 3;
        fetch(post);
        if(!post.bodyUsed)throw 4;
        fetch("/data",local);
        fetch("/data",{...local,headers:{Range:"bytes=1-5",Accept:"text/plain"}});
        fetch("/data",{...local,mode:"same-origin",headers:{Range:"bytes=4-"}});
    "#;
    run(&mut ctx, program, Mode::Script);
    run(&mut ctx, "[2]", Mode::Message);
    let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
    assert!(!reply.to_ascii_lowercase().contains("private"));
    let frame: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(frame[7], 0);
    let local = "https://example.test/data";
    assert_eq!(
        frame[2],
        serde_json::json!([
            [1, local, "text/plain;charset=UTF-8", "{}"],
            [2, local],
            [
                3,
                local,
                "bytes=1-5",
                null,
                false,
                [["accept", "text/plain"]]
            ],
            [4, local, "bytes=4-", false]
        ])
    );
    Change::decode(&reply).unwrap();
}

#[test]
fn absent_javascript_credentials_stay_distinct_from_explicit_header_text() {
    let mut ctx = Realm::new([0x42; 64]).unwrap();
    run(&mut ctx, "", Mode::Browser);
    run(
        &mut ctx,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,0,0,true],[],125]"#,
        Mode::Message,
    );
    run(
        &mut ctx,
        r#"
        const deny=(...args)=>fetch(...args).catch(()=>{});
        const headers=new Headers({Authorization:undefined});
        if(headers.get("authorization")!=="undefined")throw 1;
        const request=new Request("/guest",{headers});
        const copy=request.clone();
        headers.set("authorization","undefined");
        deny("/literal",{headers});
        fetch(copy);
        request.headers.set("authorization",null);
        if(request.headers.get("AUTHORIZATION")!=="null")throw 2;
        fetch(request);
        request.headers.set("authorization","null");
        deny(request);
        request.headers.set("authorization",undefined);
        request.headers.append("authorization","private");
        deny(request);
        copy.headers.delete("authorization");
        copy.headers.set("authorization",{toString:()=>"undefined"});
        deny(copy);
        deny("/private",{headers:{Authorization:undefined,Cookie:"private"}});
        deny("http://example.test/",{headers:{Authorization:null}});
        const xhr=new XMLHttpRequest();
        xhr.open("GET","/xhr");
        xhr.setRequestHeader("Authorization",undefined);
        xhr.send();
        fetch("/post",{method:"POST",body:"{}",headers:{Authorization:null,"Client-Id":"web"}});
        "#,
        Mode::Script,
    );
    run(&mut ctx, "[2]", Mode::Message);
    let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
    let frame: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(frame[7], 0);
    assert_eq!(
        frame[2],
        serde_json::json!([
            [1, "https://example.test/guest", null, true],
            [2, "https://example.test/guest", null, true],
            [3, "https://example.test/xhr", null, true],
            [4, "https://example.test/post", "text/plain;charset=UTF-8", "{}", false,
                [["client-id", "web"]]]
        ])
    );
    Change::decode(&reply).unwrap();
}

#[test]
fn request_headers_can_be_edited_but_must_pass_again_at_dispatch() {
    let mut ctx = Realm::new([0x29; 64]).unwrap();
    run(&mut ctx, "", Mode::Browser);
    run(
        &mut ctx,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,0,0,true],[],125]"#,
        Mode::Message,
    );
    let program = r#"
        const deny=(...args)=>fetch(...args).catch(()=>{});
        const first=new Request("/item",{headers:{Accept:"application/json","X-Private":"private"}});
        const copy=first.clone();
        copy.headers.delete("X-Private");
        copy.headers.set("accept","*/*");
        copy.headers.set("range","bytes=10-31");
        if(first.headers.has("range") || !first.headers.has("x-private"))throw 1;
        deny(first);
        fetch(copy);
        copy.headers.set("range","bytes=4-2");
        deny(copy);
        deny(first,{headers:{"X-Private":"private"}});
        const text=new Request("/send",{method:"POST",headers:{"Content-Type":"text/html"},body:"test"});
        deny(text);
        text.headers.set("Content-Type","text/plain");
        fetch(text);
        let rejected=false;
        try {new Request("/item",{headers:{"bad key":"private"}});}
        catch(error) {rejected=error instanceof TypeError;}
        if(!rejected)throw 2;
    "#;
    run(&mut ctx, program, Mode::Script);
    run(&mut ctx, "[2]", Mode::Message);
    let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
    assert!(!reply.to_ascii_lowercase().contains("private"));
    let frame: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(frame[7], 0);
    assert_eq!(
        frame[2],
        serde_json::json!([
            [1, "https://example.test/item", "bytes=10-31", true],
            [2, "https://example.test/send", "text/plain", "test"]
        ])
    );
    Change::decode(&reply).unwrap();
}

#[test]
fn native_reply_cleanup_and_range_cancellation_ignore_overridden_signal_methods() {
    fn sent(ctx: &mut Realm, expected: Value) {
        let reply = run(ctx, "__orbita.flush()", Mode::Value);
        assert!(!reply.contains("privateReason"));
        let frame: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(frame[7], 0);
        assert_eq!(frame[2], expected);
        Change::decode(&reply).unwrap();
    }

    let mut ctx = Realm::new([0x2b; 64]).unwrap();
    run(&mut ctx, "", Mode::Browser);
    run(
        &mut ctx,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,0,0,true],[],125]"#,
        Mode::Message,
    );
    run(&mut ctx, include_str!("request_abort.js"), Mode::Script);
    run(&mut ctx, "[2]", Mode::Message);
    let url = "https://example.test/";
    sent(
        &mut ctx,
        serde_json::json!([
            [1, url, null, true],
            [2, url, null, true],
            [3, url, "bytes=0-3", true]
        ]),
    );
    run(
        &mut ctx,
        r#"[3,240,null,null,null,[1,200,"https://example.test/","text/plain","OK"]]"#,
        Mode::Message,
    );
    sent(&mut ctx, serde_json::json!([]));
    run(
        &mut ctx,
        r#"[3,240,null,null,null,[3,206,"https://example.test/","application/octet-stream","",true,"bytes 0-3/4",4]]"#,
        Mode::Message,
    );
    sent(&mut ctx, serde_json::json!([[3, false]]));
    run(&mut ctx, "abortBoth()", Mode::Script);
    sent(&mut ctx, serde_json::json!([[2], [3]]));
    run(
        &mut ctx,
        r#"[3,240,null,null,null,[3,206,"https://example.test/","","AAAAAA==",true]]"#,
        Mode::Message,
    );
    run(&mut ctx, "verifyAbort()", Mode::Script);
    sent(&mut ctx, serde_json::json!([]));
}

#[test]
fn request_readers_clone_transfer_and_cancel_without_sending_unchecked_bytes() {
    let script = include_str!("request_bodies.js");
    for group in ["reads", "bytes", "locks", "dispatch", "unicode", "limits"] {
        let mut ctx = Realm::new([0x29; 64]).unwrap();
        run(&mut ctx, "", Mode::Browser);
        run(
            &mut ctx,
            r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,0,0,true],[],125]"#,
            Mode::Message,
        );
        let program = format!("let requestResult=0,requestCase='{group}';\n{script}");
        run(&mut ctx, &program, Mode::Script);
        run(&mut ctx, "[2]", Mode::Message);
        assert_eq!(run(&mut ctx, "requestResult", Mode::Value), "1", "{group}");
        let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
        let frame: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(frame[7], 0, "{group}");
        if group == "dispatch" {
            assert_eq!(
                frame[2],
                serde_json::json!([[
                    1,
                    "https://example.test/item",
                    "text/plain;charset=UTF-8",
                    "wire"
                ]])
            );
        } else {
            assert!(frame[2].as_array().unwrap().is_empty(), "{group}");
        }
        Change::decode(&reply).unwrap();
    }
}
