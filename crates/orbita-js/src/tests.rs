use crate::{Debugger, Point};
use super::*;

const TIME: u64 = 1_776_888_222_456;

fn eval(ctx: &mut Realm, code: &str, mode: Mode) -> Result<String, Error> {
    let mut step = ctx.start(code, mode, TIME);
    loop {
        match step {
            Poll::Ready(result) => return result,
            Poll::Pending => step = ctx.resume(TIME),
        }
    }
}

#[test]
fn closures_async_unicode_modules_and_resumption() {
    fn send<T: Send>() {}
    send::<Realm>();
    let mut ctx = Realm::new([4; SEED_BYTES]).unwrap();
    let started = ctx.start(
        r#"const result = []; async function step() {
            const a = await Promise.resolve([2, 3]);
            result.push("Салют 🌒 " + a.map(x => x ** 3).join(" / "));
        }
        step();"#,
        Mode::Script,
        TIME,
    );
    assert!(matches!(started, Poll::Pending));
    assert_eq!(
        ctx.start("1", Mode::Value, TIME),
        Poll::Ready(Err(Error::Busy))
    );
    loop {
        if let Poll::Ready(v) = ctx.resume(TIME) {
            v.unwrap();
            break;
        }
    }
    assert_eq!(
        eval(&mut ctx, "result[0]", Mode::Value).unwrap(),
        "Салют 🌒 8 / 27"
    );
    let module = "export const doubled = (n) => 2 * n; globalThis.answer = doubled(21);";
    eval(&mut ctx, module, Mode::Module).unwrap();
    assert_eq!(eval(&mut ctx, "answer", Mode::Value).unwrap(), "42");
    assert_eq!(ctx.resume(TIME), Poll::Ready(Err(Error::Idle)));
}

#[test]
fn private_globals_clock_fresh_entropy_and_no_host_apis() {
    let mut a = Realm::new([3; SEED_BYTES]).unwrap();
    let mut b = Realm::new([5; SEED_BYTES]).unwrap();
    let first = eval(&mut a, "globalThis.hidden=77; Math.random()", Mode::Value).unwrap();
    let second = eval(&mut b, "Math.random()", Mode::Value).unwrap();
    assert_ne!(first, second);
    assert_eq!(a.store.data().left, 0);
    assert_eq!(
        eval(&mut b, "Date.now()", Mode::Value).unwrap(),
        alloc::format!("{TIME}")
    );
    assert_eq!(
        eval(&mut b, "[typeof hidden,typeof require, typeof os,typeof std,typeof read,typeof process,typeof fetch].join()", Mode::Value).unwrap(),
        "undefined,undefined,undefined,undefined,undefined,undefined,undefined"
    );
    assert_eq!(eval(&mut a, "hidden", Mode::Value).unwrap(), "77");
}

#[test]
fn exceptions_and_size_errors_leave_the_page_usable_but_timeout_retires_it() {
    let mut ctx = Realm::new([9; SEED_BYTES]).unwrap();
    assert_eq!(
        ctx.start(&"x".repeat(MESSAGE_BYTES + 1), Mode::Script, TIME),
        Poll::Ready(Err(Error::Input))
    );
    assert!(matches!(
        eval(&mut ctx, "throw new Error('test')", Mode::Script),
        Err(Error::Exception(e)) if e.contains("test")
    ));
    assert_eq!(eval(&mut ctx, "1+2", Mode::Value).unwrap(), "3");
    assert!(ctx.start("for(;;) {}", Mode::Script, TIME).is_pending());
    ctx.remaining = STEP;
    assert!(ctx.resume(TIME).is_pending());
    assert_eq!(ctx.resume(TIME), Poll::Ready(Err(Error::Timeout)));
    assert_eq!(
        ctx.start("1", Mode::Value, TIME),
        Poll::Ready(Err(Error::Stopped))
    );
}

#[test]
fn json_index_numbers_preserve_sign_precision_exponents_and_invalid_syntax() {
    let mut ctx = Realm::new([7; SEED_BYTES]).unwrap();
    let result = eval(
        &mut ctx,
        r#"(() => {
            const a = JSON.parse('[0,23,450,999999999,1000000000,9007199254740993,-2,-0,-0.0,0.25,6e2,4E-1,1e400]');
            const expected = [0,23,450,999999999,1000000000,9007199254740992,-2,-0,-0,0.25,600,0.4,Infinity];
            if (!expected.every((n, i) => Object.is(n, a[i]))) return 'value';
            for (const bad of ['+1','00','-00','012','1.','23e','0e+','2x','5 6','0x9']) {
                try { JSON.parse('[' + bad + ']'); return bad; }
                catch (e) { if (!(e instanceof SyntaxError)) return 'type'; }
            }
            return JSON.parse('{"узлы":[1, 12345, 0]}', (k, v) => k === '1' ? v + 1 : v).узлы.join();
        })()"#,
        Mode::Value,
    ).unwrap();
    assert_eq!(result, "1,12346,0");
}

#[test]
fn arrow_lookahead_preserves_bindings_comments_and_expression_wrappers() {
    let mut ctx = Realm::new([22; SEED_BYTES]).unwrap();
    eval(
        &mut ctx,
        r#"const values = [];
        ( /* bundle */ () => {
            values.push(( function (x) { return x + 1; })(1));
            values.push(( class { static result() { return 3; } }).result());
            values.push(( /* a */ (x = ((p) => p * 2)(2)) => x)());
            values.push((({a:b = (function(){ return 5; })()},[c],...d) => b+c+d[0])({},[6],7));
            const async = x => x;
            values.push(async((3 + 4)));
        })();
        (async /* outer */ ({value}, [f = x => x], ...rest) => {
            values.push(await f(value + rest[0]));
        })({value:5},[],4);
        const list = [((a,b) => a+b)(3,4), ...[8]];
        const obj = { a: ((()=>2)()) };
        values.push(list.join(':'),obj.a);
        "#,
        Mode::Script,
    )
    .unwrap();
    assert_eq!(
        eval(&mut ctx, "values.join(',')", Mode::Value).unwrap(),
        "2,3,4,18,7,7:8,2,9"
    );
    for text in [
        "((x)) => x",
        "async ((x)) => x",
        "((x,y)) => x",
        "(function() {}) => 1",
        "(class {}) => 2",
        "(x) /*\n*/ => x",
        "async\n(x) => x",
        "(x,,y) => y",
    ] {
        assert!(
            matches!(eval(&mut ctx,text,Mode::Script),Err(Error::Exception(msg)) if msg.contains("SyntaxError")),
            "{text}"
        );
    }
    assert_eq!(
        eval(&mut ctx, "((a,b) => a + b)(2,12)", Mode::Value).unwrap(),
        "14"
    );
}

#[test]
fn branch_heavy_scripts_finish_under_the_normal_limit() {
    let mut ctx = Realm::new([18; SEED_BYTES]).unwrap();
    eval(
        &mut ctx,
        r#"let n = 0;
        for (let i = 0; i < 1200; i++) {
            switch ((i + 1) & 7) {
                case 1: n -= 3; break;
                case 2: n++; break;
                case 3: n += 5; break;
                case 4: n = 0; break;
                case 5: n -= 5; break;
                default: n += 4; break;
            }
        }"#,
        Mode::Script,
    )
    .unwrap();
    assert_eq!(eval(&mut ctx, "n", Mode::Value).unwrap(), "7");
}

#[test]
fn each_checkpoint_allows_exactly_1024_promise_jobs() {
    let mut ctx = Realm::new([33; SEED_BYTES]).unwrap();
    eval(
        &mut ctx,
        r#"let jobs = 0, limit = 1024;
        function step() {
            if (++jobs < limit) Promise.resolve().then(step);
        }
        Promise.resolve().then(step)"#,
        Mode::Script,
    )
    .unwrap();
    assert_eq!(eval(&mut ctx, "jobs", Mode::Value).unwrap(), "1024");
    assert_eq!(
        eval(
            &mut ctx,
            "jobs = 0; limit = 1025; Promise.resolve().then(step)",
            Mode::Script
        ),
        Err(Error::Timeout)
    );
    assert_eq!(eval(&mut ctx, "jobs", Mode::Value), Err(Error::Stopped));
}

#[test]
fn spinning_scripts_and_infinite_jobs_permanently_retire_their_realm() {
    for script in [
        "for(;;) {}",
        "const next=()=>Promise.resolve().then(next); next()",
        "try { while (true) {} } catch (error) { globalThis.done = true }",
    ] {
        let mut realm = Realm::new([42; SEED_BYTES]).unwrap();
        assert_eq!(eval(&mut realm, script, Mode::Script), Err(Error::Timeout));
        assert_eq!(
            realm.start("1", Mode::Value, TIME),
            Poll::Ready(Err(Error::Stopped))
        );
    }
}

#[test]
fn packed_dom_events_preserve_plain_arrays_and_json_errors() {
    use alloc::format;
    let mut ctx = Realm::new([14; SEED_BYTES]).unwrap();
    eval(
        &mut ctx,
        "globalThis.__orbita={dispatch(message){globalThis.delivered=message}}",
        Mode::Script,
    )
    .unwrap();
    let header = format!(r#"[9,1,[["раздел",[],0]],["{}"],"#, "Тема".repeat(32));
    for tail in [
        "[0,1,253,65535]".into(),
        format!("[{}1,2,3,4]", "0,1,2,3,".repeat(1023)),
        format!("[{}1,2,3,4]", "0,1,2,3,".repeat(1024)),
        "[0,1,2,65536]".into(),
        "[0,1,2]".into(),
        "[0,0.5,2,1e3]".into(),
        "[0,1,2, 3]".into(),
        "4,[0,1,2,3]".into(),
    ] {
        let input = format!("{header}{tail}]");
        eval(&mut ctx, &input, Mode::Message).unwrap();
        let check = format!(
            "Array.isArray(delivered[delivered.length-1]) && JSON.stringify(delivered)===JSON.stringify({input})"
        );
        assert_eq!(eval(&mut ctx, &check, Mode::Value).unwrap(), "true");
    }
    for invalid in ["01,1,2,3", ",1,2,3", "0,1,2,", "0,1,,3"] {
        let input = format!("{header}[{invalid}]]");
        assert!(matches!(
            eval(&mut ctx, &input, Mode::Message),
            Err(Error::Exception(_))
        ));
    }
}

#[test]
fn trusted_bootstrap_and_value_messages_handle_a_document_under_the_step_limit() {
    use alloc::format;
    let mut ctx = Realm::new([23; SEED_BYTES]).unwrap();
    assert_eq!(
        ctx.start("bytes", Mode::Browser, TIME),
        Poll::Ready(Err(Error::Input))
    );
    eval(&mut ctx, "", Mode::Browser).unwrap();
    let items = (4..=67)
        .map(|id| format!(r#",[{id},3,"p",[["id","item{id}"]],""]"#))
        .collect::<String>();
    let mount = format!(
        r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]{items}],"https://example.test/",[480,920,true,true,false,"ru"],[],100]"#
    );
    eval(&mut ctx, &mount, Mode::Message).unwrap();
    eval(
        &mut ctx,
        r#"
       const result = document.getElementById("item67");
       result.addEventListener("click", ev => {
           ev.preventDefault();
           result.textContent = "ok";
       });
    "#,
        Mode::Script,
    )
    .unwrap();
    eval(&mut ctx, "[2]", Mode::Message).unwrap();
    eval(
        &mut ctx,
        r#"[3,200,null,null,["click",67,null,null,0,0],null]"#,
        Mode::Message,
    )
    .unwrap();
    let data = eval(&mut ctx, "__orbita.flush()", Mode::Value).unwrap();
    assert!(data.contains(r##"[68,67,"#text",[],"ok"]"##));
    assert!(data.ends_with("[],[],null,true,null,null,0]"));
}

#[test]
fn static_dynamic_and_nested_web_modules_resume_with_no_filesystem() {
    let mut ctx = Realm::new([7; SEED_BYTES]).unwrap();
    assert_eq!(
        ctx.start("/local/file.js", Mode::Base, TIME),
        Poll::Ready(Err(Error::Input))
    );
    eval(&mut ctx, "https://example.test/js/app.js", Mode::Base).unwrap();
    let mut call = ctx.start(
        r#"
        import {answer, from} from './lib/main.mjs';
        globalThis.out=[answer,from,import.meta.url];
        import('./late.js').then(m=>out.push(m.default));
    "#,
        Mode::Module,
        TIME,
    );
    let mut n = 0;
    loop {
        if let Poll::Ready(result) = call {
            result.unwrap();
            break;
        }
        if let Some(url) = ctx.requested_module() {
            let (expected, body) = match n {
                0 => (
                    "https://example.test/js/lib/main.mjs",
                    "import {n} from '../shared.js'; export let answer=n+1; export let from=import.meta.url;",
                ),
                1 => ("https://example.test/js/shared.js", "export const n=41;"),
                2 => ("https://example.test/js/late.js", "export default 33;"),
                _ => panic!("extra module {url}"),
            };
            assert_eq!(url, expected);
            assert_eq!(
                ctx.supply_module("https://elsewhere.test/a.js".into(), "".into()),
                Err(Error::Input)
            );
            ctx.supply_module(expected.into(), body.into()).unwrap();
            assert_eq!(
                ctx.supply_module(expected.into(), body.into()),
                Err(Error::Idle)
            );
            n += 1;
        }
        call = ctx.resume(TIME);
    }
    assert_eq!(n, 3);
    assert_eq!(
        eval(&mut ctx, "out.join('|')", Mode::Value).unwrap(),
        "42|https://example.test/js/lib/main.mjs|https://example.test/js/app.js|33"
    );
    for url in [
        "https://off.test/x.mjs",
        "http://example.test/x",
        "std",
        "file:///a",
        "/missing.js",
    ] {
        let result = eval(&mut ctx, &alloc::format!("import '{url}'"), Mode::Module);
        assert!(
            matches!(result, Err(Error::Exception(_))),
            "{url}: {result:?}"
        );
    }
    assert_eq!(eval(&mut ctx, "2+2", Mode::Value).unwrap(), "4");
}

#[test]
fn url_parsing_has_no_network_authority_and_module_graph_has_one_compile_cap() {
    let mut ctx = Realm::new([6; SEED_BYTES]).unwrap();
    eval(&mut ctx, "", Mode::Browser).unwrap();
    let result = eval(
        &mut ctx,
        r#"
        const u=new URL("../news?sort=top","https://site.test/docs/index.html");
        u.searchParams.set("q","hello world");
        [u.href, URL.canParse("file:///private"),typeof __orbitaURL].join("|")
    "#,
        Mode::Value,
    )
    .unwrap();
    assert_eq!(
        result,
        "https://site.test/news?sort=top&q=hello+world|false|undefined"
    );
    assert!(ctx.requested_module().is_none());
    ctx.remaining = SCRIPT_FUEL;
    ctx.parse_left = COMPILED_FUEL - SCRIPT_FUEL;
    for _ in 0..32 {
        ctx.allow_source(MESSAGE_BYTES);
    }
    assert_eq!(ctx.remaining, COMPILED_FUEL);
    assert_eq!(ctx.parse_left, 0);
}

#[test]
fn library_work_is_shared_only_before_the_first_document_flush() {
    let mut realm = Realm::new([0x3d; SEED_BYTES]).unwrap();
    let library = alloc::format!("function library(){{return 17}}/*{}*/", ".".repeat(12_288));
    eval(&mut realm, &library, Mode::Script).unwrap();
    assert!(realm.startup_credit.is_none());
    eval(&mut realm, "", Mode::Browser).unwrap();
    eval(&mut realm, &library, Mode::Script).unwrap();
    let unused = realm.startup_credit.unwrap();
    assert!(unused > 0 && unused <= (library.len() - 4096) as u64 * PARSE_FUEL_PER_BYTE);
    eval(&mut realm, "https://example.test/app.js", Mode::Base).unwrap();
    assert_eq!(realm.startup_credit, Some(unused));
    eval(&mut realm, "library()", Mode::Script).unwrap();
    assert!(realm.remaining > SCRIPT_FUEL);
    assert_eq!(realm.startup_credit, Some(unused));
    eval(&mut realm, "library()", Mode::Value).unwrap();
    assert!(realm.startup_credit.is_none());
    eval(&mut realm, "library()", Mode::Script).unwrap();
    assert!(realm.remaining < SCRIPT_FUEL);
}

#[test]
fn eight_realms_keep_independent_globals_and_release_all_wasm_reservations() {
    use core::sync::atomic::{AtomicUsize, Ordering};
    static USED: AtomicUsize = AtomicUsize::new(0);
    let mut tabs = alloc::vec::Vec::new();
    for i in 0..8 {
        let mut page = Realm::with_pool([i + 1; SEED_BYTES], &USED).unwrap();
        eval(
            &mut page,
            &alloc::format!("globalThis.i={i};"),
            Mode::Script,
        )
        .unwrap();
        assert_ne!(page.store.data().limits.reserved(), 0);
        tabs.push(page);
    }
    let total = tabs
        .iter()
        .map(|page| page.store.data().limits.reserved())
        .sum::<usize>();
    assert!(total <= 48 << 20);
    assert_eq!(USED.load(Ordering::Relaxed), total);
    for (i, ctx) in tabs.iter_mut().enumerate().rev() {
        assert_eq!(eval(ctx, "i", Mode::Value).unwrap(), alloc::format!("{i}"));
    }
    drop(tabs);
    assert_eq!(USED.load(Ordering::Relaxed), 0);
}

#[test]
fn mapped_static_scoped_and_dynamic_imports_share_cache_and_fetch_authority() {
    let base = orbita_web::Address::parse("https://example.org/start").unwrap();
    let mut map = ImportMap::default();
    for (scope, name, target) in [
        (None, "ui", Some("./vendor/ui.mjs")),
        (None, "lib/", Some("./v2/")),
        (Some("/vendor/"), "lib/util", Some("/v1/util")),
        (None, "private", None),
        (None, "insecure", Some("http://example.org/file.mjs")),
        (None, "cdn", Some("https://cdn.example.net/lib.mjs")),
    ] {
        assert!(map.insert(&base, scope, name, target));
    }
    let mut ctx = Realm::new([114; SEED_BYTES]).unwrap().with_imports(map);
    eval(&mut ctx, base.as_str(), Mode::Base).unwrap();
    let mut call = ctx.start(
        r#"
      import number from "ui";
      import after from "lib/util";
      const resolve=import.meta.resolve;
      globalThis.resolved=resolve("lib/util");
      try { resolve("private"); globalThis.resolved="invalid" } catch {}
      globalThis.total=number+after;
      import("ui").then(m=>globalThis.total+=m.default);
      import("cdn").catch(()=>globalThis.total++);
    "#,
        Mode::Module,
        TIME,
    );
    let mut order = 0;
    loop {
        if let Poll::Ready(result) = call {
            result.unwrap();
            break;
        }
        if let Some(url) = ctx.requested_module() {
            let (expected, script) = match order {
                0 => (
                    "https://example.org/vendor/ui.mjs",
                    Some("export { default } from 'lib/util'"),
                ),
                1 => ("https://example.org/v1/util", Some("export default 10")),
                2 => ("https://example.org/v2/util", Some("export default 21")),
                3 => ("https://cdn.example.net/lib.mjs", None),
                _ => panic!("unexpected request {url}"),
            };
            assert_eq!(url, expected);
            if let Some(source) = script {
                ctx.supply_module(expected.into(), source.into()).unwrap();
            }
            order += 1;
        }
        call = ctx.resume(TIME);
    }
    assert_eq!(order, 4);
    assert_eq!(
        eval(&mut ctx, "resolved", Mode::Value).unwrap(),
        "https://example.org/v2/util"
    );
    assert_eq!(eval(&mut ctx, "total", Mode::Value).unwrap(), "42");
    for alias in [
        "private",
        "insecure",
        "lib/../blocked",
        "missing",
        "node:net",
    ] {
        let mut call = ctx.start(&alloc::format!("import '{alias}'"), Mode::Module, TIME);
        loop {
            if let Poll::Ready(result) = call {
                assert!(matches!(result, Err(Error::Exception(_))));
                break;
            }
            assert!(ctx.requested_module().is_none(), "{alias}");
            call = ctx.resume(TIME);
        }
    }
}

#[test]
fn component_mount_allowance_is_shared_by_the_entire_initial_graph() {
    let mut realm = Realm::new([0xA5; SEED_BYTES]).unwrap();
    realm.script = true;
    realm.remaining = SCRIPT_FUEL;
    realm.parse_left = COMPILED_FUEL - SCRIPT_FUEL;
    realm.allow_module(100);
    assert_eq!(realm.remaining, SCRIPT_FUEL);
    realm.startup_credit = Some(0);
    for _ in 0..32 {
        realm.allow_module(100);
    }
    assert_eq!(realm.remaining, DOM_FUEL);
    assert_eq!(realm.remaining + realm.parse_left, COMPILED_FUEL);
    realm.remaining = 13;
    realm.allow_module(100);
    assert_eq!(realm.remaining, 13);
}

#[test]
fn a_split_initial_graph_and_a_bundle_share_one_source_threshold_and_cap() {
    let mut realm = Realm::new([0x4c; SEED_BYTES]).unwrap();
    let mut charge = |parts: &[usize]| {
        realm.remaining = SCRIPT_FUEL;
        realm.parse_left = COMPILED_FUEL - SCRIPT_FUEL;
        realm.base_bytes = BASE_SOURCE_BYTES;
        realm.startup_credit = Some(0);
        realm.script = true;
        realm.initial_graph = false;
        for &bytes in parts {
            realm.allow_module(bytes);
        }
        assert_eq!(realm.remaining + realm.parse_left, COMPILED_FUEL);
        realm.remaining
    };
    assert_eq!(charge(&[2048; 2]), DOM_FUEL);
    assert_eq!(charge(&[2048; 8]), charge(&[16384]));
    assert_eq!(charge(&[2048; 8]), DOM_FUEL + 12288 * PARSE_FUEL_PER_BYTE);
    assert_eq!(charge(&[MESSAGE_BYTES; 32]), COMPILED_FUEL);
}

fn park_page(ctx: Realm, pages: usize) -> alloc::boxed::Box<Parked> {
    let mut state = ctx.park(pages);
    loop {
        state = match state {
            Parking::Pending(builder) => builder.advance(pages),
            Parking::Unchanged(_) => panic!("idle context unexpectedly resident"),
            Parking::Complete(image) => return image,
        };
    }
}

#[test]
fn snapshot_preserves_closures_arrays_jobs_imports_and_the_consumed_random_seed() {
    use core::sync::atomic::{AtomicUsize, Ordering};
    static USED: AtomicUsize = AtomicUsize::new(0);
    let mut ctx = Realm::with_pool([94; SEED_BYTES], &USED).unwrap();
    eval(
        &mut ctx,
        r#"
        globalThis.generation = (globalThis.generation || 0)+1;
        globalThis.counter = (() => { let i=37; return () => ++i })();
        globalThis.pixels = new Uint8Array(430087);
        pixels[420000]=121;
        (async()=>{globalThis.unit = await Promise.resolve('море')})();
    "#,
        Mode::Script,
    )
    .unwrap();
    eval(
        &mut ctx,
        "export const initial=counter(); globalThis.first=initial",
        Mode::Module,
    )
    .unwrap();
    assert_eq!(ctx.store.data().left, 0);
    let memory = ctx.memory.data(&ctx.store).to_vec();
    let full = ctx.reserved();
    let image = park_page(ctx, 1);
    assert_eq!(USED.load(Ordering::Relaxed), image.reserved());
    assert!(image.reserved() < full / 2);
    let mut live = image.restore().ok().expect("wake");
    assert_eq!(live.store.data().left, 0);
    assert_eq!(live.memory.data(&live.store), memory.as_slice());
    assert_eq!(
        eval(
            &mut live,
            "[first,counter(),unit,pixels[420000],generation].join()",
            Mode::Value
        )
        .unwrap(),
        "38,39,море,121,1"
    );
    let image = park_page(live, 16);
    let mut live = image.restore().ok().unwrap();
    assert_eq!(
        eval(&mut live, "[counter(),generation].join()", Mode::Value).unwrap(),
        "40,1"
    );
    drop(live);
    assert_eq!(USED.load(Ordering::Relaxed), 0);
}

#[test]
fn snapshot_rejection_interruption_and_failed_wake_are_lossless() {
    use core::sync::atomic::{AtomicUsize, Ordering};
    static USED: AtomicUsize = AtomicUsize::new(0);
    let mut ctx = Realm::with_pool([17; SEED_BYTES], &USED).unwrap();
    let mut status = ctx.start("globalThis.remaining=7", Mode::Script, TIME);
    assert!(status.is_pending());
    let Parking::Unchanged(mut ctx) = ctx.park(4) else {
        panic!("copied an active call")
    };
    while status.is_pending() {
        status = ctx.resume(TIME);
    }
    assert!(status.is_ready());
    let previous = ctx.reserved();
    let Parking::Pending(part) = ctx.park(1) else {
        panic!("park should have yielded")
    };
    assert!(USED.load(Ordering::Relaxed) > previous);
    let mut ctx = part.cancel();
    assert_eq!(USED.load(Ordering::Relaxed), previous);
    assert_eq!(eval(&mut ctx, "++remaining", Mode::Value).unwrap(), "8");
    let image = park_page(*ctx, 4);
    let occupied = (48 << 20) - image.reserved();
    USED.fetch_add(occupied, Ordering::Relaxed);
    let retry = image.restore().err().expect("shared limit");
    USED.fetch_sub(occupied, Ordering::Relaxed);
    let mut ctx = retry.restore().ok().unwrap();
    assert_eq!(eval(&mut ctx, "++remaining", Mode::Value).unwrap(), "9");
    drop(ctx);
    assert_eq!(USED.load(Ordering::Relaxed), 0);
}

#[test]
fn snapshot_twenty_four_documents_share_a_bounded_pool() {
    use core::sync::atomic::{AtomicUsize, Ordering};
    static USED: AtomicUsize = AtomicUsize::new(0);
    let mut pages = alloc::vec::Vec::new();
    let mut full = 0;
    for i in 0..24 {
        let mut ctx = Realm::with_pool([1 + i; SEED_BYTES], &USED).unwrap();
        eval(
            &mut ctx,
            &alloc::format!("globalThis.tag='page{}';", i),
            Mode::Script,
        )
        .unwrap();
        full += ctx.reserved();
        pages.push(park_page(ctx, 16));
    }
    let packed = USED.load(Ordering::Relaxed);
    assert!(packed < full / 3 && packed < 24 << 20, "{packed}/{full}");
    for (i, image) in pages.into_iter().enumerate().rev() {
        let mut ctx = image.restore().ok().unwrap();
        assert_eq!(
            eval(&mut ctx, "tag", Mode::Value).unwrap(),
            alloc::format!("page{i}")
        );
    }
    assert_eq!(USED.load(Ordering::Relaxed), 0);
}

#[test]
fn snapshot_reactor_has_fixed_table_no_start_and_only_stack_pointer_mutable() {
    fn leb(bytes: &mut &[u8]) -> usize {
        let mut n = 0;
        for shift in (0..35).step_by(7) {
            let b = bytes[0];
            *bytes = &bytes[1..];
            n |= usize::from(b & 127) << shift;
            if b < 128 {
                return n;
            }
        }
        panic!("expected u32")
    }
    let reactor = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
        include_bytes!("../engine/engine.wasm.zlib"),
        2 << 20,
    )
    .unwrap();
    let mut bytes = &reactor[8..];
    let mut found = 0;
    while !bytes.is_empty() {
        let id = bytes[0];
        bytes = &bytes[1..];
        let length = leb(&mut bytes);
        let (mut section, rest) = bytes.split_at(length);
        bytes = rest;
        match id {
            4 => {
                found += 1;
                assert_eq!(leb(&mut section), 1);
                assert_eq!(&section[..2], &[0x70, 1]);
                section = &section[2..];
                let min = leb(&mut section);
                let max = leb(&mut section);
                assert!(min == max && max <= 4096 && section.is_empty());
            }
            6 => {
                found += 1;
                assert_eq!(&section[..4], &[2, 0x7f, 1, 0x41]);
                section = &section[4..];
                assert_eq!(leb(&mut section), 1 << 20);
                assert_eq!(section, &[0x0b, 0x7f, 0, 0x41, 0, 0x0b]);
            }
            8 => panic!("a start section could execute during restore"),
            _ => {}
        }
    }
    assert_eq!(found, 2);
}

fn web_crypto_realm(url: &str) -> Realm {
    let mut ctx = Realm::new([0xa5; SEED_BYTES]).unwrap();
    assert_eq!(
        eval(&mut ctx, "typeof crypto", Mode::Value).unwrap(),
        "undefined"
    );
    eval(&mut ctx, "", Mode::Browser).unwrap();
    assert_eq!(
        eval(&mut ctx, "typeof __orbitaRandom", Mode::Value).unwrap(),
        "undefined"
    );
    eval(
        &mut ctx,
        &alloc::format!(
            r#"[0,[[1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""]],"{url}",[480,920,true,true,false,"ru"],[],100]"#
        ),
        Mode::Message,
    )
    .unwrap();
    ctx
}

#[test]
fn crypto_integer_arrays_and_uuids_in_a_parked_browser_realm() {
    let mut ctx = web_crypto_realm("https://example.test/");
    assert_eq!(
        eval(
            &mut ctx,
            include_str!("../../../tests/ports/web-random.js"),
            Mode::Value
        )
        .unwrap(),
        "ok"
    );
    let first = eval(&mut ctx, "crypto.randomUUID()", Mode::Value).unwrap();
    let mut restored = park_page(ctx, 16).restore().ok().unwrap();
    assert_ne!(
        eval(&mut restored, "crypto.randomUUID()", Mode::Value).unwrap(),
        first
    );
    let mut other = web_crypto_realm("https://example.test/");
    assert_ne!(
        eval(&mut other, "crypto.randomUUID()", Mode::Value).unwrap(),
        first
    );
}

#[test]
fn crypto_quota_is_shared_until_the_evaluation_completes() {
    let mut ctx = web_crypto_realm("http://example.test/");
    assert_eq!(
        eval(
            &mut ctx,
            r#"(()=>{
              if(isSecureContext || "randomUUID" in crypto) return "origin";
              const target=new Uint8Array(65536);
              for(let n=0;n<16;n++) crypto.getRandomValues(target);
              try { crypto.getRandomValues(new Uint8Array(1)); } catch (e) { return e.name; }
              return "unbounded";
            })()"#,
            Mode::Value
        )
        .unwrap(),
        "QuotaExceededError"
    );
    assert_eq!(
        eval(
            &mut ctx,
            "crypto.getRandomValues(new Int16Array(8)).length",
            Mode::Value
        )
        .unwrap(),
        "8"
    );
    let mut local = web_crypto_realm("http://localhost/");
    assert_eq!(
        eval(&mut local, "typeof crypto.randomUUID", Mode::Value).unwrap(),
        "function"
    );
}

#[test]
fn selectors_follow_element_preorder_and_return_static_results_after_edits() {
    let mut realm = Realm::new([3; SEED_BYTES]).unwrap();
    eval(&mut realm, "", Mode::Browser).unwrap();
    eval(
        &mut realm,
        r##"[0,[
          [1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],
          [4,3,"section",[["id","area"]],""],[5,4,"#text",[],"lead"],
          [6,4,"div",[],""],[7,6,"button",[["id","item"],["class","a"]],""],
          [8,4,"button",[["id","item"],["class","b"]],""],
          [9,3,"button",[["id","item"],["class","c"]],""]
        ],"https://example.test/",[480,920,true,true,false,"ru"],[],100]"##,
        Mode::Message,
    )
    .unwrap();
    let result = eval(
        &mut realm,
        r##"
        const root=document.getElementById("area");
        const before=root.querySelectorAll("button");
        const first=document.querySelector("#item")===before[0];
        root.prepend(before[1]);
        const order=Array.from(document.querySelectorAll("button"),x=>x.className).join("");
        const moved=document.getElementById("item")===before[1];
        before[1].removeAttribute("id");
        const changed=root.querySelector("[id=item]")===before[0];
        root.remove();
        [first,order,moved,changed,before.length,root.querySelector("section")===null,
         root.querySelector("button")===before[1],document.querySelector("#item").className].join("/")
        "##,
        Mode::Value,
    )
    .unwrap();
    assert_eq!(result, "true/bac/true/true/2/true/true/c");
}

#[test]
fn document_id_hits_and_misses_follow_renames_replacements_and_scope() {
    let mut realm = Realm::new([3; SEED_BYTES]).unwrap();
    eval(&mut realm, "", Mode::Browser).unwrap();
    eval(
        &mut realm,
        r##"[0,[
          [1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],
          [4,3,"div",[["id","one"]],""],[5,3,"div",[["id","two"]],""]
        ],"https://example.test/",[480,920,true,true,false,"ru"],[],100]"##,
        Mode::Message,
    )
    .unwrap();
    // The same selector on a scoped element must use a full scan. Count
    // start and resume calls to compare work independently of host load.
    // Use enough lookups to span distinct slices even after block splitting.
    let mut steps = |code: &str| {
        let mut count = 1;
        let mut step = realm.start(code, Mode::Value, TIME);
        while step.is_pending() {
            count += 1;
            step = realm.resume(TIME);
        }
        assert_eq!(step, Poll::Ready(Ok("two".into())));
        count
    };
    let indexed = steps(
        r##"for(let i=0;i<128;i++)document.querySelector("#two"); document.querySelector("#two").id"##,
    );
    let scoped = steps(
        r##"for(let i=0;i<128;i++)document.body.querySelector("#two"); document.body.querySelector("#two").id"##,
    );
    assert!(indexed < scoped, "{indexed} vs {scoped}");
    let result = eval(
        &mut realm,
        r##"
        const byId=id=>document.getElementById(id);
        const a=byId("one"), b=byId("two"), missing=byId("next")===null;
        // The namespace-aware setter preserves case even for null. An
        // uppercase attribute must not overwrite the lowercase HTML id.
        a.setAttributeNS(null,"ID","next");
        const upper=a.getAttributeNS(null,"ID")==="next" && a.getAttributeNS(null,"id")==="one"
            && a.id==="one" && byId("one")===a && byId("next")===null
            && document.querySelector("#next")===null;
        a.removeAttributeNS(null,"ID");
        a.setAttributeNS(null,"id","next");
        const renamed=byId("one")===null && document.querySelector("#next")===a;
        a.id="two";
        const duplicate=byId("two")===a && byId("next")===null;
        a.removeAttribute("id");
        const removed=byId("two")===b;
        const shadow=a.attachShadow({mode:"open"}), child=b.cloneNode();
        shadow.append(child);
        const scoped=shadow.getElementById("two")===child && byId("two")===b;
        const c=document.createElement("span");
        c.id="next";
        document.body.replaceChild(c,b);
        const replaced=byId("next")===c && byId("two")===null;
        [missing,upper,renamed,duplicate,removed,scoped,replaced].join("/")
        "##,
        Mode::Value,
    )
    .unwrap();
    assert_eq!(result, "true/true/true/true/true/true/true");
    let classes = eval(
        &mut realm,
        r##"
        const hot=()=>document.querySelector(".hot");
        const empty=hot()===null;
        a.className="hot";
        const single=hot()===a;
        a.className="hotter";
        const substring=hot()===null;
        a.className="cold\thot\nneutral";
        const combined=hot()===a;
        a.classList.remove("hot");
        [empty,single,substring,combined,hot()===null].join("/")
        "##,
        Mode::Value,
    )
    .unwrap();
    assert_eq!(classes, "true/true/true/true/true");
}

mod statements {
    use super::*;
    use alloc::sync::Arc;

    fn point(line: u32) -> Point {
        Point { source: 7, line }
    }

    fn stop(realm: &mut Realm, mut step: Poll<Result<String, Error>>) -> Option<Point> {
        loop {
            match step {
                Poll::Ready(value) => {
                    value.unwrap();
                    return None;
                }
                Poll::Pending if realm.paused_at().is_some() => return realm.paused_at(),
                Poll::Pending => step = realm.resume(TIME),
            }
        }
    }

    #[test]
    fn statement_pause_preserves_the_live_call_and_stepping_spends_only_executed_fuel() {
        let d = Arc::new(Debugger::default());
        assert!(d.set(point(4), true));
        let mut realm = Realm::new([91; SEED_BYTES])
            .unwrap()
            .with_debugger(Some(d.clone()));
        let code = "'use strict';\r\nglobalThis.n = 0;\nfunction twice() {\n  n += 1;\n  n += 2;\n}\ntwice();\nPromise.resolve().then(twice);";
        let step = realm.start_source(code, Mode::Script, TIME, 7);
        assert_eq!(stop(&mut realm, step), Some(point(4)));
        let budget = realm.remaining;
        assert_eq!(
            realm.start("n", Mode::Value, TIME),
            Poll::Ready(Err(Error::Busy))
        );
        assert_eq!(realm.paused_at(), Some(point(4)));
        d.pause_next();
        let step = realm.resume(TIME + 10_000);
        assert_eq!(stop(&mut realm, step), Some(point(5)));
        assert!(realm.remaining < budget && budget - realm.remaining < STEP);
        let step = realm.resume(TIME);
        assert_eq!(stop(&mut realm, step), Some(point(4)));
        d.detach();
        let step = realm.resume(TIME);
        assert_eq!(stop(&mut realm, step), None);
        assert_eq!(eval(&mut realm, "n", Mode::Value).unwrap(), "6");
    }

    #[test]
    fn trace_reads_primitives_without_touching_getters_or_proxies_and_drops_on_resume() {
        let d = Arc::new(Debugger::default());
        let mut realm = Realm::new([72; SEED_BYTES]).unwrap().with_debugger(Some(d));
        let code = r#"globalThis.touched = 0;
function outer() {
    return sample("Море", 2.75, new Proxy({}, { get() { touched++; throw 1; } }));
}
function sample(place, size, object) {
    const active = true;
    const station = "Норд 🌊";
    const count = -3;
    const missing = null;
    const sensor = { get label() { touched++; return "wrong"; } };
    debugger;
    return size + count;
}
globalThis.answer = outer();"#;
        let step = realm.start_source(code, Mode::Script, TIME, 7);
        assert_eq!(stop(&mut realm, step), Some(point(11)));
        let trace = realm.trace().unwrap();
        assert_eq!(trace.frames[0].function, "sample");
        assert_eq!(trace.frames[0].line, 11);
        assert_eq!(trace.frames[1].function, "outer");
        assert_eq!(trace.frames[1].line, 3);
        for (name, value, argument) in [
            ("place", "\"Море\"", true),
            ("size", "2.75", true),
            ("object", "Object", true),
            ("active", "true", false),
            ("station", "\"Норд 🌊\"", false),
            ("count", "-3", false),
            ("missing", "null", false),
            ("sensor", "Object", false),
        ] {
            let local = trace
                .locals
                .iter()
                .find(|v| v.name == name)
                .unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(
                (local.value.as_str(), local.argument),
                (value, argument),
                "{name}"
            );
        }
        let step = realm.resume(TIME);
        assert_eq!(stop(&mut realm, step), None);
        assert!(realm.trace().is_none());
        assert_eq!(
            eval(&mut realm, "answer + '/' + touched", Mode::Value).unwrap(),
            "-0.25/0"
        );
    }

    #[test]
    fn only_selected_source_buffers_stop_and_debugger_keyword_is_not_a_page_callback() {
        let d = Arc::new(Debugger::default());
        let mut realm = Realm::new([92; SEED_BYTES])
            .unwrap()
            .with_debugger(Some(d.clone()));
        assert!(d.set(point(1), true));
        // Unselected scripts, eval strings and plain values never gain instruments.
        let step = realm.start("debugger; globalThis.calls=0;", Mode::Script, TIME);
        assert_eq!(stop(&mut realm, step), None);
        let step = realm.start_source("calls++;", Mode::Script, TIME, 9);
        assert_eq!(stop(&mut realm, step), None);
        let step = realm.start_source(
            "eval('debugger; calls++');\ndebugger;\ncalls++;",
            Mode::Module,
            TIME,
            7,
        );
        assert_eq!(stop(&mut realm, step), Some(point(1)));
        assert!(d.set(point(1), false));
        let step = realm.resume(TIME);
        assert_eq!(stop(&mut realm, step), Some(point(2)));
        let step = realm.resume(TIME);
        assert_eq!(stop(&mut realm, step), None);
        assert_eq!(eval(&mut realm, "calls", Mode::Value).unwrap(), "3");
    }

    #[test]
    fn point_table_is_bounded_and_reuses_a_deleted_slot() {
        let d = Debugger::default();
        assert!(!d.set(point(0), true));
        assert!(!d.set(Point { source: 0, line: 1 }, true));
        for n in 1..=16 {
            assert!(d.set(point(n), true));
        }
        assert!(!d.set(point(17), true));
        assert!(d.set(point(8), false));
        assert!(d.set(point(17), true));
        assert!(d.set(point(17), true));
        assert_eq!(d.points().count(), 16);
        d.detach();
        assert!(!d.set(point(4), true));
    }
}

#[test]
fn mount_credit_is_bounded_per_document_not_per_script_or_event() {
    let bundle = " ".repeat(130 * 1024);
    let mut small = Mount::for_nodes(768);
    assert_eq!(small.take(Mode::Script, &bundle), 0);
    assert_eq!(small.take(Mode::Message, "[2]"), 0);
    assert_eq!(small.take(Mode::Value, "__orbita.flush()"), 0);
    let mut mount = Mount::for_nodes(usize::MAX);
    let limit = Mount::for_nodes(12_288);
    assert_eq!(mount.take(Mode::Script, "while(true){}"), 0);
    assert_eq!(mount.take(Mode::Message, "[2,1]"), 0);
    let first = mount.take(Mode::Script, &bundle[..40_000]);
    assert!(first > 0 && first < limit.script);
    assert_eq!(first + mount.take(Mode::Module, &bundle), limit.script);
    assert_eq!(mount.take(Mode::Script, &bundle), 0);
    assert_eq!(mount.take(Mode::Message, "[2]"), limit.ready);
    assert_eq!(mount.take(Mode::Message, "[2]"), 0);
    assert_eq!(mount.take(Mode::Value, "__orbita.flush()"), limit.publish);
    assert_eq!(mount.take(Mode::Value, "__orbita.flush()"), 0);
    let mut unused = Mount::for_nodes(6000);
    assert_eq!(unused.take(Mode::Value, "1"), 0);
    assert_eq!(unused.take(Mode::Message, "[2]"), 0);
    assert_eq!(unused.take(Mode::Script, &bundle), 0);
}
