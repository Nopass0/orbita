//! Run the real browser and QuickJS against an in-memory HTTP(S) transport.
//! Network policy and UI tests use the production broker and AP queue paths.
use super::*;
use crate::{
    apps::AppCx,
    geom::{Rect, Vec2},
    input::{FrameInput, MouseButtons},
    shell::{Settings, Stats},
    system::{DirEntry, ExecOutput, NullSystem, SysInfo, ThumbnailRequest, WallClock},
    ui::Ui,
};
use alloc::{boxed::Box, collections::BTreeMap, vec};
const PNG: &[u8] = include_bytes!("../../../../../assets/icons/tide/ui/browser.png");
const MOV: &[u8] = include_bytes!("../video/fixtures/spiral.mov");
const BASE: &str = "https://example.test/lesson";
const JS: &str = r#"
document.addEventListener("DOMContentLoaded",async () => {
    const el = document.querySelector("form > button#run");
    const station = await (await fetch("/temperature")).json();
    const sum = station.readings.reduce((a,b)=>a+b,0);
    document.title = 'Ready '+sum;
    el.addEventListener("click",async evt => {
        evt.preventDefault();
        await Promise.resolve();
        document.querySelector("h1").innerHTML="<span>Measured</span>";
        document.querySelector("input").value="north & south";
        document.title="Updated";
        if (await fetch("/answer").then(r=>r.text()) === "ok")
           requestAnimationFrame(() => { document.title="Complete"; });
    });
});
"#;
const HTML: &str = r#"<head><link rel=stylesheet href=/style.css><script defer src=/script.js></script></head>
<body><h1>World</h1>
<form action=/submit><input name=query><button id=run>Update</button><button id=save>Save</button></form>
<video src=/test.mov controls></video><img src=/mark.png></body>"#;

#[derive(Default)]
struct Broker {
    routes: BTreeMap<u64, String>,
    requests: Vec<String>,
    cancelled: Vec<String>,
    posts: Vec<orbita_web::Post>,
    deny_random: bool,
    busy: usize,
    workers: usize,
}
impl Broker {
    fn queue(&mut self, url: &str) -> Result<u64, String> {
        self.requests.push(String::from(url));
        let ticket = self.requests.len() as u64;
        self.routes.insert(ticket, url.into());
        Ok(ticket)
    }
}
impl SystemPort for Broker {
    fn random_bytes(&self, bytes: &mut [u8]) -> bool {
        if self.deny_random {
            return false;
        }
        bytes.fill(0x95);
        true
    }
    fn web_job(&mut self, task: Box<dyn FnOnce(bool) + Send>) -> ThumbnailRequest<()> {
        if self.busy > 0 {
            self.busy -= 1;
            return ThumbnailRequest::Busy;
        }
        self.workers += 1;
        task(true);
        ThumbnailRequest::Ready(Some(()))
    }
    fn http_start(&mut self, url: &str) -> Result<u64, String> {
        self.queue(url)
    }
    fn http_resource(&mut self, url: &str, page: &str) -> Result<u64, String> {
        assert_eq!(page, BASE);
        assert!(url.starts_with("https://example.test/"));
        self.queue(url)
    }
    fn http_post(&mut self, url: &str, page: &str, body: orbita_web::Post) -> Result<u64, String> {
        assert_eq!(page, BASE);
        assert!(url.starts_with("https://example.test/"));
        self.posts.push(body);
        self.queue(url)
    }
    fn http_poll(&mut self, ticket: u64) -> Result<HttpProgress, String> {
        let url = self.routes.remove(&ticket).expect("duplicate poll");
        let (mime,body)=match url.strip_prefix("https://example.test").unwrap(){
            "/post?target=here"=>("text/html",b"<title>Submitted</title>" as &[u8]),
            "/api/json"=>("application/json",br#"{"answer":42}"# as &[u8]),
            "/api/form"=>("text/plain",b"done" as &[u8]),
            "/garden.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/garden.js") as &[u8]),
            "/preact.mjs"=>("application/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/preact-11.3.0/preact.mjs") as &[u8]),
            "/garden.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/garden.css") as &[u8]),
            "/spiral.mov"=>("video/quicktime",MOV),
            "/readings"=>("application/json",b"[20,23,24,23]" as &[u8]),
            "/measure?mean=22.5"=>("application/json",br#"{"value":64}"# as &[u8]),
            "/ready?mean=22.5"|"/ready?value=64"=>("text/plain",b"ack" as &[u8]),
            "/record?sample=64"=>("text/html","<title>Saved</title>".as_bytes()),
            "/lesson"=>("text/html",HTML.as_bytes()),
            "/style.css"=>("text/css",b"#run { width: 159px; margin: 8px 0; } h1{font-size:20px}" as &[u8]),
            "/script.js"=>("text/javascript",JS.as_bytes()),
            "/scripts/main.mjs"=>("text/javascript",b"import {stat} from './lib.mjs'; document.title=stat; import('../late.mjs').then(m=>document.title+=m.default);" as &[u8]),
            "/scripts/lib.mjs"=>("application/javascript",b"export const stat=String(7*6);" as &[u8]),
            "/late.mjs"=>("text/javascript",b"export default ':ready';" as &[u8]),
            "/test.mov"=>("video/quicktime",MOV),
            "/mark.png"=>("image/png",PNG),
            "/hls/chart.m3u8"=>("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/chart.m3u8") as &[u8]),
            "/hls/init.mp4"=>("video/mp4",include_bytes!("../video/fixtures/hls/init.mp4") as &[u8]),
            "/hls/part0.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/hls/part0.m4s") as &[u8]),
            "/hls/part1.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/hls/part1.m4s") as &[u8]),
            "/temperature"=>("application/json",br#"{"readings":[1,2,3]}"# as &[u8]),
            "/answer"=>("text/plain","ok".as_bytes()),
            "/submit?query=north+%26+south"=>("text/html","<title>Saved</title>".as_bytes()),
            "/other"=>return Ok(HttpProgress::Complete{url:"https://other.test/bad.js".into(),
                status:200,content_type:"text/javascript".into(),body:b"document.title='bad'".to_vec()}),
            v=>panic!("unexpected network route {v}"),
        };
        Ok(HttpProgress::Complete {
            url,
            status: 200,
            content_type: mime.into(),
            body: body.to_vec(),
        })
    }
    fn http_cancel(&mut self, ticket: u64) {
        self.cancelled.push(self.routes.remove(&ticket).unwrap());
    }
    fn info(&self) -> SysInfo {
        NullSystem.info()
    }
    fn exec(&mut self, _: &str) -> ExecOutput {
        panic!("page attempted shell access")
    }
    fn exec_at(&mut self, _: &mut String, _: &str) -> ExecOutput {
        panic!("page attempted shell access")
    }
    fn cwd(&self) -> String {
        NullSystem.cwd()
    }
    fn list_dir(&mut self, _: &str) -> Result<Vec<DirEntry>, String> {
        panic!("page attempted directory access")
    }
    fn read_file(&mut self, _: &str) -> Result<Vec<u8>, String> {
        Err(String::new())
    }
    fn write_file(&mut self, _: &str, _: &[u8]) -> Result<(), String> {
        panic!("page attempted to write a file")
    }
    fn remove(&mut self, _: &str) -> Result<(), String> {
        panic!("page attempted file removal")
    }
    fn mkdir(&mut self, _: &str) -> Result<(), String> {
        panic!("page attempted directory creation")
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        (0, 0)
    }
    fn clock(&self) -> Option<WallClock> {
        Some(WallClock {
            year: 2026,
            month: 1,
            day: 6,
            ..Default::default()
        })
    }
    fn network(&self) -> String {
        "loopback".into()
    }
}

fn start(html: &str) -> Tab {
    let mut tab = Tab::blank(44);
    tab.history[0] = BASE.into();
    tab.prefs.record = false;
    tab.accept(html.as_bytes().to_vec(), "text/html").unwrap();
    tab
}

fn drain(tab: &mut Tab, sys: &mut Broker) {
    for _ in 0..256 {
        tab.session.now = tab.session.now.saturating_add(20);
        if !tab.poll(sys) {
            return;
        }
    }
    panic!("did not reach idle");
}

fn frame(
    tab: &mut Tab,
    sys: &mut Broker,
    ui: &mut Ui,
    width: u32,
    mouse: Option<Vec2>,
    button: bool,
) {
    let input = FrameInput {
        time: ui.now + 0.1,
        width,
        height: 750,
        scale: 1.,
        mouse,
        buttons: MouseButtons(if button { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    };
    ui.begin(&input);
    tab.ui(
        &mut AppCx {
            ui,
            sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: true,
            wid: 12,
        },
        Rect::new(0., 0., width as f32, 750.),
    );
    ui.end();
}
fn button(t: &Tab, ui: &Ui, tag: &str) -> Rect {
    let index = t
        .document
        .boxes
        .iter()
        .position(|b| t.document.tree.nodes[b.node].get("id") == tag)
        .unwrap();
    let design = ui.views.browser;
    let screen = ui.screen();
    let phone = ui.touch || screen.w < 430.;
    let h = if phone {
        design.phone_height
    } else {
        design.height
    };
    let area = if phone && design.bottom {
        screen.split_bottom(h).0
    } else {
        screen.split_top(h).1
    };
    let pane = t.page_viewport(area, design);
    t.motion
        .project(index)
        .apply(t.layout.boxes[index].bounds)
        .translate(Vec2::new(pane.x, pane.y - t.scroll))
}
fn click(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, width: u32, point: Vec2) {
    frame(t, sys, ui, width, Some(point), true);
    frame(t, sys, ui, width, Some(point), false);
}

#[test]
fn real_script_css_media_frame_click_fetch_and_cancelable_form() {
    let mut sys = Broker {
        busy: 2,
        ..Default::default()
    };
    let mut tab = Tab::blank(44);
    tab.prefs.record = false;
    tab.navigate(BASE, &mut sys);
    assert!(tab.poll(&mut sys));
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 920, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "Ready 6");
    assert!(sys.workers > 2);
    assert!(sys.routes.is_empty());
    assert_eq!(tab.resources.surfaces.len(), 2);
    frame(&mut tab, &mut sys, &mut ui, 920, None, false);
    assert!(
        ui.p.frame()
            .previews
            .iter()
            .any(|preview| preview.stream.is_some())
    );
    let run = button(&tab, &ui, "run");
    assert_eq!(run.w, 159.);
    click(&mut tab, &mut sys, &mut ui, 920, run.center());
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "Complete");
    assert!(
        tab.document
            .tree
            .contents(tab.document.tree.body)
            .contains("Measured")
    );
    assert_eq!(tab.url(), BASE);
    tab.apply_preferences(profile::Preferences {
        images: false,
        css: false,
        ..tab.prefs
    });
    drain(&mut tab, &mut sys);
    assert!(tab.resources.surfaces.is_empty() && tab.document.styles.is_empty());
    assert_eq!(tab.document.title, "Complete");
    assert!(tab.session.enabled);
    frame(&mut tab, &mut sys, &mut ui, 920, None, false);
    let save = button(&tab, &ui, "save");
    click(&mut tab, &mut sys, &mut ui, 920, save.center());
    drain(&mut tab, &mut sys);
    assert_eq!(
        tab.url(),
        "https://example.test/submit?query=north+%26+south"
    );
    assert_eq!(tab.document.title, "Saved");
    assert_eq!(sys.requests.len(), 8);
    assert!(tab.resources.surfaces.is_empty());
}

#[test]
fn no_entropy_does_not_execute_and_navigation_revokes_subrequests() {
    let mut sys = Broker {
        deny_random: true,
        ..Default::default()
    };
    let mut tab = start(r#"<title>Static</title><script>document.title="changed"</script>"#);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "Static");
    assert_eq!(tab.session.fault, Some(script::Fault::Entropy));
    let mut t = start(HTML);
    t.poll(&mut sys);
    assert_eq!(sys.routes.len(), 2);
    t.navigate(location::HOME, &mut sys);
    assert!(sys.routes.is_empty());
    assert_eq!(sys.cancelled.len(), 2);
    assert!(!t.poll(&mut sys));
}

#[test]
fn same_origin_rechecked_before_publish_and_disabled_content_is_never_scheduled() {
    let mut sys = Broker::default();
    let mut t = start(
        "<link rel=stylesheet href=//other.test/style.css><img src=file:///tmp/x><script src=/other></script>",
    );
    assert!(t.resources.poll(&mut sys, &mut t.document, BASE));
    assert!(t.resources.poll(&mut sys, &mut t.document, BASE));
    assert_eq!(t.resources.failures, 3);
    assert!(t.resources.scripts.is_empty());
    assert_eq!(sys.requests, vec!["https://example.test/other"]);
    let mut t = Tab::blank(1);
    t.history[0] = BASE.into();
    t.prefs.scripts = false;
    t.prefs.css = false;
    t.prefs.images = false;
    t.accept(HTML.as_bytes().to_vec(), "text/html").unwrap();
    assert!(!t.poll(&mut sys));
    assert_eq!(sys.requests.len(), 1);
    assert!(!t.session.enabled);
}

#[test]
fn media_budget_charged_before_pixel_allocation() {
    let picture = crate::gfx::bitmap::photos::web_photo;
    assert!(picture(PNG, 16_383).is_none());
    assert_eq!(picture(PNG, 16_384).unwrap().1.dimensions(), (128, 128));
}

#[test]
fn direct_media_does_not_refetch_or_grant_file_access() {
    let mut sys = Broker::default();
    let mut tab = Tab::blank(8);
    tab.history[0] = "/home/user/figure.png".into();
    tab.accept(PNG.to_vec(), "").unwrap();
    drain(&mut tab, &mut sys);
    assert!(sys.requests.is_empty());
    assert!(matches!(
        tab.source.as_ref().unwrap().kind,
        Media::Preview(_)
    ));
    assert!(matches!(
        tab.resources.surfaces.first_key_value(),
        Some((_, resources::Surface::Picture(_)))
    ));
    assert!(resources::Preview::detect("image/png", "/wrong.png", b"MZ...").is_none());
    let mut movie = Tab::blank(9);
    movie.history[0] = BASE.into();
    movie.accept(MOV.to_vec(), "video/quicktime").unwrap();
    assert!(matches!(
        movie.resources.surfaces.first_key_value(),
        Some((_, resources::Surface::Movie(_)))
    ));
}

#[test]
fn hls_rejects_the_whole_list_when_any_part_leaves_the_origin() {
    let mut sys = Broker::default();
    let mut tab = Tab::blank(8);
    tab.history[0] = BASE.into();
    let source = include_str!("../video/fixtures/hls/chart.m3u8")
        .replace("part1.m4s", "https://elsewhere.test/external");
    assert_eq!(
        tab.accept(source.into_bytes(), "application/vnd.apple.mpegurl"),
        Err(Problem::Binary)
    );
    assert!(!tab.resources.busy());
    assert!(!tab.resources.poll(&mut sys, &mut tab.document, BASE));
    assert!(sys.requests.is_empty());
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn finite_fragmented_stream_is_assembled_in_order() {
    let mut sys = Broker::default();
    let mut t = start("<video controls src=/hls/chart.m3u8></video>");
    drain(&mut t, &mut sys);
    assert_eq!(
        sys.requests,
        vec![
            "https://example.test/hls/chart.m3u8",
            "https://example.test/hls/init.mp4",
            "https://example.test/hls/part0.m4s",
            "https://example.test/hls/part1.m4s",
        ]
    );
    assert_eq!(t.resources.failures, 0);
    let Some((_, resources::Surface::Movie(movie))) = t.resources.surfaces.first_key_value() else {
        panic!("no movie")
    };
    assert_eq!(movie.size(), (96, 64));
    assert!(movie.has_audio() && movie.muted());
    assert!(!movie.playing());
}

#[test]
fn module_graph_resolves_against_script_urls_and_yields_to_network() {
    let mut tab = start("<script type=module src=/scripts/main.mjs></script>");
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "42:ready");
    assert_eq!(
        sys.requests,
        [
            "https://example.test/scripts/main.mjs",
            "https://example.test/scripts/lib.mjs",
            "https://example.test/late.mjs",
        ]
    );
    tab.cancel(&mut sys);
    let mut tab = start(
        "<script type=module>import 'https://off.test/lib.js';</script><script type=module>import './other';</script><script>document.title='rest';</script>",
    );
    drain(&mut tab, &mut sys);
    assert_eq!(sys.requests.len(), 4);
    assert_eq!(sys.requests[3], "https://example.test/other");
    assert_eq!(tab.document.title, "rest");
    assert_eq!(tab.session.errors, 2);
    tab.cancel(&mut sys);
    typed_fetch_and_xhr_bodies();
}

#[test]
fn preact_component_runs_module_render_click_state_update_and_submit_on_phone() {
    let mut tab = start(include_str!(
        "../../../../../scripts/fixtures/web/index.html"
    ));
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = true;
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "Field Notes | 22.5 C");
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    let b = button(&tab, &ui, "measure");
    assert_eq!((b.w, b.h), (175., 44.));
    click(&mut tab, &mut sys, &mut ui, 390, b.center());
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert!(
        tab.document
            .tree
            .contents(tab.document.tree.body)
            .contains("Moisture 64%")
    );
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    let b = button(&tab, &ui, "save");
    click(&mut tab, &mut sys, &mut ui, 390, b.center());
    drain(&mut tab, &mut sys);
    assert_eq!(tab.url(), "https://example.test/record?sample=64");
    assert_eq!(tab.document.title, "Saved");
    assert_eq!(sys.requests.len(), 10);
}

#[test]
fn submitted_body_never_enters_addresses_or_replays_on_reload() {
    let mut tab = start(
        r#"<form action="/post?target=here" method="post">
        <input name=q value="a | b & c">
        <button id=go>Submit</button></form>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 900, None, false);
    let b = button(&tab, &ui, "go");
    click(&mut tab, &mut sys, &mut ui, 900, b.center());
    drain(&mut tab, &mut sys);
    assert_eq!(sys.posts.len(), 1);
    assert_eq!(sys.posts[0].bytes(), b"q=a+%7C+b+%26+c");
    assert_eq!(tab.url(), "https://example.test/post?target=here");
    assert_eq!(tab.document.title, "Submitted");
    assert_eq!(tab.address.text, tab.url());
    assert_eq!(tab.history.len(), 2);
    tab.load(&mut sys);
    drain(&mut tab, &mut sys);
    assert_eq!(sys.requests.len(), 2);
    assert_eq!(sys.posts.len(), 1);
}

fn typed_fetch_and_xhr_bodies() {
    let mut tab = start(
        r#"
        <script>
        (async()=>{
            let denied=0;
            const url=new URL("./data?unit=C",location.href);
            url.searchParams.set("sensor","A B");
            url.hash='#current';
            if(url.href!=="https://example.test/data?unit=C&sensor=A+B#current") throw Error(url.href);
            const controller=new AbortController();
            const ignored=fetch("/cancel",{signal:controller.signal});
            controller.abort();
            try {await ignored;}catch(error){if(error.name==="AbortError") denied++;}
            for(const args of [
                ["https://elsewhere.test/blocked",{method:"POST",body:"secret"}],
                ["/api/json",{method:"POST",headers:{"Content-Length":"3"},body:"a"}],
                ["/api/json",{method:"POST",headers:{"Content-Type":"text/html"},body:"b"}],
                ["/api/json",{method:"DELETE"}]
            ]){try{await fetch(...args);}catch(_){denied++;}}
            const req=new Request("/api/json",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({name:"orbit"})});
            const {answer}=await (await fetch(req)).json();
            const xhr=new XMLHttpRequest();
            xhr.onload=()=>{document.title=[denied,answer,xhr.status,xhr.responseText].join("/")};
            xhr.open("POST","/api/form");
            xhr.send(new URLSearchParams({q:"a b"}));
        })();
        </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/api/json",
            "https://example.test/api/form"
        ]
    );
    assert_eq!(tab.document.title, "5/42/200/done");
    assert_eq!(sys.posts.len(), 2);
    assert_eq!(sys.posts[0].bytes(), br#"{"name":"orbit"}"#);
    assert_eq!(sys.posts[0].content_type(), "application/json");
    assert_eq!(sys.posts[1].bytes(), b"q=a+b");
    tab.apply_preferences(profile::Preferences {
        css: false,
        ..tab.prefs
    });
    drain(&mut tab, &mut sys);
    tab.apply_preferences(profile::Preferences {
        images: false,
        css: true,
        ..tab.prefs
    });
    drain(&mut tab, &mut sys);
    assert_eq!(
        sys.posts.len(),
        2,
        "rendering preferences replayed an outgoing body"
    );
    assert_eq!(tab.document.title, "5/42/200/done");
    tab.apply_preferences(profile::Preferences {
        scripts: false,
        ..tab.prefs
    });
    drain(&mut tab, &mut sys);
    assert!(!tab.session.enabled);
    assert_eq!(sys.posts.len(), 2);
}

#[test]
fn turning_off_script_and_image_loads_revokes_only_their_tickets() {
    let mut sys = Broker::default();
    let mut tab = start(HTML);
    assert!(tab.poll(&mut sys));
    assert_eq!(sys.routes.len(), 2);
    tab.apply_preferences(profile::Preferences {
        scripts: false,
        images: false,
        ..tab.prefs
    });
    drain(&mut tab, &mut sys);
    assert_eq!(sys.cancelled, ["https://example.test/script.js"]);
    assert_eq!(sys.requests.len(), 2);
    assert_eq!(tab.document.styles.len(), 1);
    assert!(tab.resources.surfaces.is_empty());
    assert!(!tab.session.enabled);
}

#[test]
fn cancelling_fetch_cannot_revoke_a_stylesheet_or_another_tab() {
    let mut sys = Broker::default();
    let mut a = start("<link rel=stylesheet href=/style.css>");
    let mut b = start("<p>Second</p>");
    let id = a
        .document
        .tree
        .nodes
        .iter()
        .find(|n| n.tag == "link")
        .unwrap()
        .key;
    for t in [&mut a, &mut b] {
        t.resources.fetch(
            &mut sys,
            BASE,
            script::Fetch::Request {
                id,
                path: "/answer".into(),
                body: None,
            },
        );
        t.resources.poll(&mut sys, &mut t.document, BASE);
    }
    assert_eq!(sys.routes.len(), 3);
    a.resources.fetch(&mut sys, BASE, script::Fetch::Abort(id));
    assert_eq!(sys.cancelled, ["https://example.test/answer"]);
    assert_eq!(sys.routes.len(), 2);
    drain(&mut a, &mut sys);
    drain(&mut b, &mut sys);
    assert_eq!(a.document.styles.len(), 1);
    assert!(a.resources.replies.is_empty());
    assert_eq!(b.resources.replies.len(), 1);
}
