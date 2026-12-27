#![cfg(feature = "reactor")]
//! Optional offline check with public unmodified UMD builds. See
//! docs/browser-startup.md for pinned versions and the required file names.
use orbita_js::{Mode, Realm, SEED_BYTES};
use std::{env, fs, path::PathBuf, task::Poll};

const TIME: u64 = 1_700_000_000_000;

fn expect(ctx: &mut Realm, command: &str, mode: Mode, value: &str) {
    let mut poll = ctx.start(command, mode, TIME);
    while poll.is_pending() {
        poll = ctx.resume(TIME);
    }
    assert!(matches!(poll, Poll::Ready(Ok(s)) if s == value));
}

fn run(files: &[(&str, usize)], query: &str, expected: &str) {
    let root =
        PathBuf::from(env::var_os("ORBITA_JS_LIBRARIES").expect("missing fixture directory"));
    let mut ctx = Realm::new([3; SEED_BYTES]).unwrap();
    expect(&mut ctx, "", Mode::Browser, "");
    expect(
        &mut ctx,
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"https://example.test/",[480,920,true,true,false,"ru"],[],100]"#,
        Mode::Message,
        "",
    );
    for &(file, bytes) in files {
        let path = root.join(file);
        let meta = fs::symlink_metadata(&path).expect("missing library");
        assert!(meta.is_file() && meta.len() == bytes as u64, "{file}");
        let code = fs::read_to_string(path).expect("expected a UTF-8 library");
        let mut result = ctx.start_bundle(code, TIME, 0);
        let (mut parse, mut total) = (0, 1);
        while result.is_pending() {
            parse += u32::from(ctx.compiling_bundle());
            total += 1;
            result = ctx.resume(TIME);
        }
        println!("{file} bytes={bytes} compile_calls={parse} calls={total}");
        assert!(matches!(result, Poll::Ready(Ok(_))), "script failed");
    }
    expect(&mut ctx, query, Mode::Value, expected);
}

#[test]
#[ignore = "requires local copies of the public libraries"]
fn classic_umd_scripts() {
    run(
        &[("lodash.js", 544_098)],
        "_.VERSION+':'+_.sum(_.map([1,2,3],n=>n*2))",
        "4.17.21:12",
    );
    run(
        &[("vue.global.js", 562_700)],
        "Vue.version+':'+Vue.ref('Орбита').value",
        "3.5.13:Орбита",
    );
    run(
        &[
            ("react.development.js", 109_931),
            ("react-dom.development.js", 1_080_227),
        ],
        "ReactDOM.version+':'+React.createElement('b').type",
        "18.3.1:b",
    );
}

#[test]
#[ignore = "requires a local copy of Apache ECharts"]
fn dense_classic_source() {
    run(&[("echarts.min.js", 1_034_102)], "echarts.version", "5.6.0");
}
