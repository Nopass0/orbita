//! The browser reports only a set of fixed categories. No page values,
//! exception text, arguments, URLs or implicit opportunities to run script.
use super::super::Change;
use alloc::{format, string::String};
use core::task::Poll;
use orbita_js::{Mode, Realm};
use serde_json::Value;

#[test]
fn codec_profile_requires_matching_denials_and_a_known_bitset() {
    let sample = |mse: usize, decoding: usize, bits: &str| {
        Change::decode(&format!(
            "[null,[],[],null,false,null,null,0,null,[],[],[0,0,0,{mse},0,{decoding},{}{bits}]]",
            "0,".repeat(26)
        ))
    };
    let all = sample(5, 10, "32767");
    assert_eq!(all.is_ok(), cfg!(feature = "web-request-profile"));
    #[cfg(feature = "web-request-profile")]
    {
        let frame = all.unwrap();
        assert_eq!(frame.codec_refusals, 0x7fff);
        assert_eq!(frame.playback.unwrap()[3], 5);
        assert_eq!(frame.request_profile, Some([0; 20]));
        assert_eq!(sample(2, 0, "1").unwrap().codec_refusals, 1);
        assert_eq!(sample(0, 1, "32").unwrap().codec_refusals, 32);
    }
    for value in [
        "0", "32768", "65536", "null", "-1", "1.5", "[]", "true", "1,0",
    ] {
        assert!(sample(1, 0, value).is_err());
    }
    for (mse, decoding, bits) in [
        (1, 0, "3"),
        (1, 0, "32"),
        (0, 1, "1"),
        (1, 1, "1"),
        (0, 1, "96"),
        (0, 0, "1"),
    ] {
        assert!(sample(mse, decoding, bits).is_err());
    }
}

fn run(realm: &mut Realm, source: &str, mode: Mode) -> String {
    let mut result = realm.start(source, mode, 0);
    for _ in 0..4096 {
        if let Poll::Ready(reply) = result {
            return reply.expect("browser profile");
        }
        result = realm.resume(0);
    }
    panic!("browser profile did not yield a reply")
}

const PROBES: &str = r#"
    let reads=0, text=0;
    const mse=MediaSource.isTypeSupported;
    mse({toString(){if(++text>1) throw 1;return "private-codec";}});
    mse("video/webm; codecs=private");
    mse("video/mp4; codecs=private");
    mse("video/mp4; codecs=opus");
    if(!mse("audio/mp4; codecs=opus")) throw 2;
    const api=navigator.mediaCapabilities;
    const sample={width:96,height:64,framerate:6,bitrate:40000,contentType:"video/webm; codecs=vp9"};
    const sound={channels:"2",samplerate:48000,contentType:"audio/webm; codecs=opus"};
    const check=(video,audio,type="media-source")=>api.decodingInfo({type,video,audio});
    api.decodingInfo({type:"media-source",video:sample,keySystemConfiguration:{keySystem:"private-key"}});
    check({...sample,contentType:"video/VP8"},undefined,"webrtc");
    check(sample,{...sound,contentType:"audio/mp4; codecs=opus"});
    check(undefined,{...sound,contentType:"audio/mp4; codecs=mp4a.40.5"});
    check(undefined,{...sound,samplerate:44100});
    check({...sample,contentType:"video/webm; codecs=private"});
    check({...sample,framerate:90});
    check({...sample,get width(){if(++reads>1)throw 3;return 2000;}});
    check({...sample,hasAlphaChannel:true});
    check({...sample,contentType:"video/mp4; codecs=avc1.6e001f"});
    check(sample,sound);
    if(reads!==1 || text!==1 || "codecRefusals" in globalThis || "deniedTrack" in globalThis) throw 4;
"#;

#[test]
fn codec_profile_keeps_the_old_counters_and_never_reads_a_getter_twice() {
    let mut ordinary: Option<Value> = None;
    for (options, len) in [
        ("true", 12),
        ("true,false,true", 12),
        ("true,true", 32),
        ("true,true,false", 32),
        ("true,true,true", 33),
        ("false,true,true", 0),
    ] {
        let mut ctx = Realm::new([0x71; 64]).unwrap();
        run(&mut ctx, "", Mode::Browser);
        let mount = format!(
            r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[390,804,true,true,false,"en",100,0,0,0,true],[],125,false,null,"UTF-8",{options}]"#
        );
        run(&mut ctx, &mount, Mode::Message);
        run(&mut ctx, PROBES, Mode::Script);
        run(&mut ctx, "[2]", Mode::Message);
        let reply = run(&mut ctx, "__orbita.flush()", Mode::Value);
        assert!(!reply.contains("private"));
        let frame: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(frame[7], 0);
        if len == 0 {
            assert!(frame.as_array().unwrap().len() <= 11);
            continue;
        }
        let counts = frame[11].as_array().unwrap();
        assert_eq!(counts.len(), len);
        assert_eq!(counts[2], 1);
        assert_eq!(counts[3], 4);
        assert_eq!(counts[4], 1);
        assert_eq!(counts[5], 10);
        if let Some(ref earlier) = ordinary {
            assert_eq!(&counts[..12], earlier.as_array().unwrap());
        } else {
            ordinary = Some(frame[11].clone());
        }
        if len == 33 {
            assert_eq!(counts[32], 0x7ffe);
            assert_eq!(
                Change::decode(&reply).is_ok(),
                cfg!(feature = "web-request-profile")
            );
            let again = run(&mut ctx, "__orbita.flush()", Mode::Value);
            assert!(
                serde_json::from_str::<Value>(&again)
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .len()
                    <= 11
            );
        }
    }
}

#[test]
fn codec_profile_cannot_displace_counters_or_invoke_page_serializers() {
    let (encoder, _) = include_str!("../media.js")
        .split_once("const mediaWrites=")
        .unwrap();
    let mut source = String::from("\"use strict\";let errorSources;\n");
    source.push_str(encoder);
    source.push_str(
        r#"
        Object.defineProperty(globalThis,"__orbitaCodec",{get(){throw 1}});
        Array.prototype.toJSON=function(){throw 2};
        String.prototype.slice=function(){throw 3};
        const message=n=>'["'+"x".repeat(n)+'",[],[],null,false,null,null,1]';
        const sites=[0,1,0,0,0,0,0];
        function sample(n,profile) {
            enablePlaybackCounters(true,profile,true);
            countPlayback(3);
            if(profile) deniedTrack(4);
            return playbackPacket(message(n),8,sites);
        }
        const limit=Math.floor(domReplyBytes/3);
        const full=sample(0,true),normal=sample(0,false);
        const fullReply=JSON.parse(full);
        if(fullReply[11].length!==33 || fullReply[11][32]!==16)throw 4;
        const prior=JSON.parse(sample(limit-full.length+1,true));
        if(prior[11].length!==32 || prior[11][3]!==1 || prior[12][1]!==1) throw 5;
        const small=JSON.parse(sample(limit-normal.length,true));
        if(small[11].length!==12 || small[11][3]!==1 || small[12][1]!==1) throw 6;
        const later=JSON.parse(playbackPacket(message(0),8,sites));
        if(later[11].length!==32 || later[11][3]!==0)throw 7;
    "#,
    );
    run(&mut Realm::new([0x62; 64]).unwrap(), &source, Mode::Script);
}
