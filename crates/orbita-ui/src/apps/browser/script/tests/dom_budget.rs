//! QuickJS has no private UTF-8 size query. Keep the conservative bound and
//! never look up a page property to measure the final browser message.
use alloc::string::String;
use core::task::Poll;
use orbita_js::{Mode, Realm};

fn run(realm: &mut Realm, source: &str, mode: Mode) -> String {
    let mut result = realm.start(source, mode, 0);
    for _ in 0..4096 {
        if let Poll::Ready(reply) = result {
            return reply.expect("isolated DOM call");
        }
        result = realm.resume(0);
    }
    panic!("DOM did not yield a reply");
}

#[test]
fn a_missing_codec_does_not_read_page_hooks() {
    // Run the counter encoder alone in a fresh realm without a browser
    // installation, so neither the private binding nor the codec exists.
    let (encoder, _) = include_str!("../media.js")
        .split_once("const mediaWrites=")
        .unwrap();
    let mut ctx = Realm::new([0x71; 64]).unwrap();
    let mut source = String::from("\"use strict\";let errorSources;\n");
    source.push_str(encoder);
    source.push_str(
        r#"
        if(typeof codec!=="undefined")throw 1;
        enablePlaybackCounters(true);
        Object.defineProperty(globalThis,"__orbitaCodec",{get(){throw 1}});
        Array.prototype.toJSON=function(){throw 2};
        String.prototype.slice=function(){throw 3};
        const sites=[0,0,21,0,0,0,0];
        function msg(n){return '["'+"x".repeat(n)+'",[],[],null,false,null,null,21]'}
        const small=JSON.parse(playbackPacket(msg(100000),8,sites));
        if(small.length!==13 || small[12][2]!==21)throw 4;
        const large=msg(180000);
        if(playbackPacket(large,8,sites)!==large)throw 5;
    "#,
    );
    run(&mut ctx, &source, Mode::Script);
}

#[test]
fn private_counters_keep_their_reply_without_a_native_length_query() {
    let mut realm = Realm::new([0x63; 64]).unwrap();
    let mut eval = |source: &str, mode: Mode| run(&mut realm, source, mode);
    eval("", Mode::Browser);
    eval(
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en"],[],125,false,null,"UTF-8",true]"#,
        Mode::Message,
    );
    eval(
        r#"if("__orbitaCodec" in globalThis) throw 1;
           Object.defineProperty(globalThis, "__orbitaCodec", {get(){throw 1}});
           const text=document.body.appendChild(document.createTextNode("x".repeat(100000)));
           console.error(1);"#,
        Mode::Script,
    );
    eval("[2]", Mode::Message);
    let mut flush = |next: &str| {
        if !next.is_empty() {
            eval(next, Mode::Script);
        }
        let reply = eval("__orbita.flush()", Mode::Value);
        let frame: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(frame[7], 1);
        frame
    };
    let first = flush("");
    assert_eq!(first[12], serde_json::json!([1, 0, 0, 0, 0, 0, 0]));
    let big = flush(r#"text.data="x".repeat(200000);console.error(1)"#);
    assert!(big.as_array().unwrap().len() <= 11);
    let next = flush("console.assert(false)");
    assert_eq!(next[12], serde_json::json!([0, 1, 0, 0, 0, 0, 0]));
}
