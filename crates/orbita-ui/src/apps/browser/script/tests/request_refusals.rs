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
    let reads=0,denials=0;
    const test=headers=>{
        try { new Request("/private-path",{headers}); }
        catch(e) { if(!(e instanceof TypeError))throw 1;denials++; }
    };
    test({Accept:"application/json"});
    test({Range:"bytes=2-1"});
    test({"Content-Type":"application/json"});
    test({"Accept-Language":"en"});
    test({get "X-Private"(){reads++;return "private-value";}});
    test({Accept:"*/*",Range:"bytes=0-"});
    if(reads!==1 || denials!==5 || "headerRefusals" in globalThis || "rejectedHeader" in globalThis)throw 2;
"#;

#[test]
fn header_reasons_require_explicit_agreement_and_do_not_reinspect_values() {
    for (options, len) in [
        ("true", 12),
        ("true,true", 32),
        ("true,true,true", 32),
        ("true,true,false,true", 32),
        ("true,true,true,true", 34),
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
        let data = frame[11].as_array().unwrap();
        assert_eq!(data.len(), len);
        if len >= 32 {
            assert_eq!(data[14], 6);
            assert_eq!(data[17], 5);
            assert_eq!(data[23], 0);
        }
        if len == 34 {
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
fn optional_header_bits_never_displace_older_counters() {
    let (encoder, _) = include_str!("../media.js")
        .split_once("const mediaWrites=")
        .unwrap();
    let mut source = String::from("\"use strict\";let errorSources;\n");
    source.push_str(encoder);
    source.push_str(r#"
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
    "#);
    // Exercise the final large reply and its follow-up in a second turn
    // of the same realm. A single QuickJS turn need not parse three
    // maximum-size synthetic replies. Keep all per-turn budgets unchanged.
    let mut ctx = Realm::new([0x46; 64]).unwrap();
    run(&mut ctx, &source, Mode::Script);
    run(&mut ctx, r#"
        const deferred=JSON.parse(sample(limit-full.length+7));
        if(deferred[11].length!==12 || deferred[12][1]!==1)throw 6;
        const later=JSON.parse(playbackPacket(message(0),8,sites));
        if(later[11].length!==34 || later[11][32]!==0 || later[11][33]!==16 || later[11][17]!==1)throw 7;
    "#, Mode::Script);
}
