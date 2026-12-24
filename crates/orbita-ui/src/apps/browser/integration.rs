//! Run the real browser and QuickJS against an in-memory HTTP(S) transport.
//! Network policy and UI tests use the production broker and AP queue paths.
extern crate std;
use super::*;

// Keep these JS-heavy scenarios serial so concurrent workspace tests
// cannot consume the tab budget in the middle of an integration scenario.
static JS_SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());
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
const SECURE: &str = "https://read.example.org/article";
const LEGACY_SCRIPT: &[u8] = b"document.title=document.characterSet+' '+document.querySelector('h1').textContent+' \xf3\xf2\xf0\xee\xec'";
const LEGACY_STYLE: &[u8] = b"@import '/district.css';h1{font-family:\xf7\xcf\xcc\xc7\xc1}";
const EXTERNAL_STYLE: &[u8] = b"h1{color:#ff00aa}";
const EXTERNAL_SCRIPT: &[u8] = br#"
    import {source} from "./palette.mjs";
    import("https://icons.example.net/weather.mjs").then(m=>{
        document.title=source+" "+m.default;
    });
"#;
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
    assets: Vec<(u64, String)>,
    released: Vec<u64>,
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
        assert!(
            page == BASE
                || (page == "https://example.test/studio/3"
                    && url == "https://example.test/studio-ended")
                || (page == "https://example.test/routes/cedar"
                    && url == "https://example.test/show/cedar")
                || (page == "https://example.test/trail" && url == "https://example.test/saved")
                || (page == "https://example.test/later" && url == "https://example.test/chosen")
                || (page == "https://example.test/pier"
                    && url == "https://example.test/harbor-arrived")
        );
        assert!(url.starts_with("https://example.test/"));
        self.queue(url)
    }
    fn http_asset(&mut self, url: &str, page: &str, group: u64) -> Result<u64, String> {
        assert_ne!(group, 0);
        self.assets.push((group, url.into()));
        self.http_resource(url, page)
    }
    fn http_close_assets(&mut self, group: u64) {
        assert_ne!(group, 0);
        assert!(!self.released.contains(&group));
        self.released.push(group);
    }
    fn http_anonymous(&mut self, url: &str, page: &str) -> Result<u64, String> {
        assert_eq!(page, SECURE);
        assert!(
            url.starts_with("https://static.example.net/")
                || url.starts_with("https://icons.example.net/")
        );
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
        if !url.starts_with("https://example.test/") {
            let (mime, body) = match url.as_str() {
                "https://static.example.net/theme.css" => ("text/css", EXTERNAL_STYLE),
                "https://static.example.net/bad.css" => ("", EXTERNAL_STYLE),
                "https://static.example.net/app.mjs" => ("text/javascript", EXTERNAL_SCRIPT),
                "https://static.example.net/palette.mjs" => {
                    ("text/javascript", b"export const source='Coast';" as &[u8])
                }
                "https://icons.example.net/weather.mjs" => (
                    "application/javascript",
                    b"export default 'sunny';" as &[u8],
                ),
                "https://icons.example.net/icon.png" => ("image/png", PNG),
                "https://icons.example.net/redirect.png" => {
                    return Ok(HttpProgress::Complete {
                        url: "https://static.example.net/icon.png".into(),
                        status: 200,
                        content_type: "image/png".into(),
                        body: PNG.to_vec(),
                    });
                }
                _ => panic!("unexpected external resource {url}"),
            };
            return Ok(HttpProgress::Complete {
                url,
                status: 200,
                content_type: mime.into(),
                body: body.to_vec(),
            });
        }
        let (mime,body)=match url.strip_prefix("https://example.test").unwrap(){
            "/regional.css"=>("text/css; charset=koi8-r",LEGACY_STYLE),
            "/district.css"=>("text/css",b"p{font-family:\xe4\xcf\xce}" as &[u8]),
            "/morning.js"=>("text/javascript",LEGACY_SCRIPT),
            "/morning.mjs"=>("text/javascript; charset=windows-1251",LEGACY_SCRIPT),
            "/boarding.css"=>return Ok(HttpProgress::Complete {
                url:"https://example.test/styles/boarding.css".into(),status:200,content_type:"text/css".into(),
                body:include_bytes!("../../../../../scripts/fixtures/web/boarding.css").to_vec(),
            }),
            "/vendor/bootstrap.min.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/vendor/bootstrap-5.3.9/bootstrap.min.css") as &[u8]),
            "/styles/ports.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/ports.css") as &[u8]),
            "/layout/narrow"|"/layout/wide"|"/show/cedar"|"/show/south"=>("text/plain",b"ok" as &[u8]),
            "/storage-away"=>return Ok(HttpProgress::Complete {
                url:"https://away.test/final".into(),status:200,content_type:"text/html".into(),
                body:b"<script>document.title=[localStorage.length,sessionStorage.length].join('/')</script>".to_vec(),
            }),
            "/storage-home"=>("text/html",b"<script>document.title=[localStorage.mode,sessionStorage.draft].join('/')</script>" as &[u8]),
            "/sound.wav"=>("audio/wav",include_bytes!("../video/fixtures/spiral.wav") as &[u8]),
            "/chart.mp4"=>("video/mp4",include_bytes!("../video/fixtures/chart.mp4") as &[u8]),
            "/player.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/player.css") as &[u8]),
            "/player.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/player.js") as &[u8]),
            "/plyr.min.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/plyr-3.8.3/plyr.min.js") as &[u8]),
            "/studio-ready"|"/studio-sound"|"/studio-seek"|"/studio-playing"|"/studio-ended"=>("text/plain",b"ok" as &[u8]),
            "/motion.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/motion.css") as &[u8]),
            "/motion.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/motion.js") as &[u8]),
            "/harbor-ready"|"/harbor-changed"|"/harbor-arrived"|"/scrolled"|"/chosen"|"/forecast-view/1"=>("text/plain",b"ack" as &[u8]),
            "/pictures.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/pictures.css") as &[u8]),
            "/pictures.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/pictures.js") as &[u8]),
            "/cove.svg"=>("image/svg+xml",include_bytes!("../../../../../scripts/fixtures/web/cove.svg") as &[u8]),
            "/ridge.svg"=>("image/svg+xml",include_bytes!("../../../../../scripts/fixtures/web/ridge.svg") as &[u8]),
            "/ready/cove.svg"|"/ready/ridge.svg"|"/saved"=>("text/plain",b"ack" as &[u8]),
            "/post?target=here"=>("text/html",b"<title>Submitted</title>" as &[u8]),
            "/pier.mjs"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/pier.mjs") as &[u8]),
            "/lit-html.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/lit-html-3.3.3/lit-html.js") as &[u8]),
            "/tides.bin"=>("application/octet-stream",include_bytes!("../../../../../scripts/fixtures/web/tides.bin") as &[u8]),
            "/tide/96"|"/tide/501"=>("text/plain",b"ok" as &[u8]),
            "/binary.dat"|"/xhr.dat"=>("application/octet-stream",b"\x00\xff\x01\x80A" as &[u8]),
            "/zeros.dat"=>("application/octet-stream",b"\x00\x00\x00" as &[u8]),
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
            "/mark.png"|"/phone.png"|"/wide.png"|"/retina.png"=>("image/png",PNG),
            "/hls/live.m3u8" if self.requests.iter().filter(|s|s.ends_with("/live.m3u8")).count()>1=>
                ("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/live-final.m3u8") as &[u8]),
            "/hls/live.m3u8"=>("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/live-first.m3u8") as &[u8]),
            "/hls/adaptive.m3u8"=>("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/adaptive.m3u8") as &[u8]),
            "/hls/compact.m3u8"=>("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/compact.m3u8") as &[u8]),
            "/hls/compact-init.mp4"=>("video/mp4",include_bytes!("../video/fixtures/hls/compact-init.mp4") as &[u8]),
            "/hls/compact0.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/hls/compact0.m4s") as &[u8]),
            "/hls/compact1.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/hls/compact1.m4s") as &[u8]),
            "/hls/master.m3u8"=>("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/master.m3u8") as &[u8]),
            "/hls/large.m3u8"=>("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/large.m3u8") as &[u8]),
            "/dash/playlist.mpd"=>("application/dash+xml",include_bytes!("../video/fixtures/dash/playlist.mpd") as &[u8]),
            "/dash/init-0.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/dash/init-0.m4s") as &[u8]),
            "/dash/init-1.m4s"=>("audio/iso.segment",include_bytes!("../video/fixtures/dash/init-1.m4s") as &[u8]),
            "/dash/part-0-1.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/dash/part-0-1.m4s") as &[u8]),
            "/dash/part-0-2.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/dash/part-0-2.m4s") as &[u8]),
            "/dash/part-1-1.m4s"=>("audio/iso.segment",include_bytes!("../video/fixtures/dash/part-1-1.m4s") as &[u8]),
            "/dash/part-1-2.m4s"=>("audio/iso.segment",include_bytes!("../video/fixtures/dash/part-1-2.m4s") as &[u8]),
            "/dash/part-1-3.m4s"=>("audio/iso.segment",include_bytes!("../video/fixtures/dash/part-1-3.m4s") as &[u8]),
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
            // A visible document can request a fresh presentation between
            // a blocking response and script startup. Mirror the desktop.
            if tab.session.starting()
                && !tab.session.hidden
                && tab.document.needs_layout()
                && !tab.layout.boxes.is_empty()
            {
                let view = tab.document.view;
                let width = (view.width * f32::from(tab.prefs.zoom) / 100.) as u32;
                let mut ui = Ui::new();
                ui.touch = view.coarse;
                frame(tab, sys, &mut ui, width, None, false);
                continue;
            }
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
    t.layout
        .project(&t.motion, index, t.scroll)
        .apply(t.layout.boxes[index].bounds)
        .translate(Vec2::new(pane.x, pane.y - t.scroll))
}
fn click(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, width: u32, point: Vec2) {
    frame(t, sys, ui, width, Some(point), true);
    frame(t, sys, ui, width, Some(point), false);
}

#[test]
fn real_script_css_media_frame_click_fetch_and_cancelable_form() {
    let _slot = JS_SLOT.lock().unwrap();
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
    // The CSS, script, image and movie share a group. Script Fetch,
    // form submission and navigation are independent operations.
    assert_eq!(sys.assets.len(), 4);
    let group = sys.assets[0].0;
    assert!(sys.assets.iter().all(|(id, _)| *id == group));
    assert_eq!(sys.released, [group]);
    assert!(tab.resources.surfaces.is_empty());
}

#[test]
fn no_entropy_does_not_execute_and_navigation_revokes_subrequests() {
    let _slot = JS_SLOT.lock().unwrap();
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
    let group = sys.assets[0].0;
    assert_eq!(sys.released, [group]);
    let mut next = start(HTML);
    assert!(next.poll(&mut sys));
    let next_group = sys.assets.last().unwrap().0;
    assert_ne!(group, next_group);
    next.cancel(&mut sys);
    next.cancel(&mut sys);
    assert_eq!(sys.released, [group, next_group]);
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
fn svg_in_page_and_percent_escaped_sources_are_passive() {
    let mut tab = start(
        r##"
        <svg viewBox="0 0 32 24"><path fill="#ff0000" d="M0 0h32v24H0Z"/>
            <image href="https://other.test/never.png"/></svg>
        <img src="data:image/svg+xml,%3Csvg%20viewBox='0%200%2040%2024'%3E%3Ccircle%20cx='20'%20cy='12'%20r='6'/%3E%3C/svg%3E">
    "##,
    );
    let mut sys = Broker::default();
    tab.resources.viewport(
        &mut sys,
        &mut tab.document,
        BASE,
        tab.prefs,
        css::Viewport::default(),
    );
    drain(&mut tab, &mut sys);
    assert!(sys.requests.is_empty());
    assert_eq!(tab.resources.failures, 0);
    let dimensions = tab
        .resources
        .surfaces
        .values()
        .map(|s| match s {
            resources::Surface::Picture(p) => p.dimensions(),
            resources::Surface::Movie(_) => panic!("unexpected video"),
        })
        .collect::<Vec<_>>();
    assert_eq!(dimensions, [(32, 24), (40, 24)]);
}

#[test]
fn svg_response_uses_preview_without_executing_active_content() {
    let mut sys = Broker::default();
    let mut tab = Tab::blank(9);
    tab.history[0] = "https://example.test/icon.svg".into();
    tab.accept(
        br##"<svg viewBox="0 0 96 72">
        <script>fetch("/never.js")</script><rect width="96" height="72" fill="#567ace"/>
        </svg>"##
            .to_vec(),
        "image/svg+xml",
    )
    .unwrap();
    drain(&mut tab, &mut sys);
    assert!(sys.requests.is_empty());
    assert!(!tab.session.enabled);
    assert!(matches!(
        tab.source.as_ref().unwrap().kind,
        Media::Preview(_)
    ));
    assert!(matches!(tab.resources.surfaces.first_key_value(),
        Some((_,resources::Surface::Picture(p))) if p.dimensions()==(96,72)));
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
    assert!(movie.resources.busy());
    drain(&mut movie, &mut sys);
    assert!(sys.requests.is_empty());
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
fn actual_viewport_selects_one_svg_and_resolves_dom_decode_on_both_profiles() {
    let _slot = JS_SLOT.lock().unwrap();
    for (width, variant) in [(390, "cove"), (910, "ridge")] {
        let mut tab = start(include_str!(
            "../../../../../scripts/fixtures/web/pictures.html"
        ));
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width < 500;
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.resources.failures, 0);
        assert_eq!(tab.resources.surfaces.len(), 2);
        assert_eq!(sys.requests.len(), 4, "{:?}", sys.requests);
        assert_eq!(
            sys.requests[3],
            alloc::format!("https://example.test/ready/{variant}.svg")
        );
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        let b = button(&tab, &ui, "plan");
        assert!(b.w > 100. && b.h >= 40., "{b:?}");
        click(&mut tab, &mut sys, &mut ui, width, b.center());
        drain(&mut tab, &mut sys);
        assert_eq!(tab.url(), "https://example.test/trail");
        assert_eq!(sys.requests.len(), 5);
        assert_eq!(sys.requests[4], "https://example.test/saved");
    }
}

#[test]
fn evening_ferry_click_resumes_css_keyframes_and_observers_follow_native_scroll() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(include_str!(
        "../../../../../scripts/fixtures/web/motion.html"
    ));
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.look.animations = true;
    ui.touch = true;
    let width = 390;
    let step = |tab: &mut Tab, sys: &mut Broker, ui: &mut Ui, count: usize| {
        for _ in 0..count {
            frame(tab, sys, ui, width, None, false);
            drain(tab, sys);
            assert_eq!(tab.session.fault, None);
            assert_eq!(tab.session.errors, 0);
            assert_eq!(tab.resources.failures, 0);
        }
    };
    step(&mut tab, &mut sys, &mut ui, 4);
    assert_eq!(
        sys.requests.last().unwrap(),
        "https://example.test/harbor-ready"
    );
    let first = button(&tab, &ui, "ferry");
    let depart = button(&tab, &ui, "depart");
    click(&mut tab, &mut sys, &mut ui, width, depart.center());
    step(&mut tab, &mut sys, &mut ui, 5);
    let middle = button(&tab, &ui, "ferry");
    step(&mut tab, &mut sys, &mut ui, 8);
    let last = button(&tab, &ui, "ferry");
    assert!(
        first.x < middle.x && middle.x < last.x,
        "{first:?}, {middle:?}, {last:?}"
    );
    assert!((last.x - first.x - 118.).abs() < 1.);
    assert_eq!(
        sys.requests.last().unwrap(),
        "https://example.test/harbor-changed"
    );
    let pier = button(&tab, &ui, "depart");
    click(&mut tab, &mut sys, &mut ui, width, pier.center());
    step(&mut tab, &mut sys, &mut ui, 10);
    assert_eq!(sys.requests.len(), 5, "{:?}", sys.requests);
    assert!(tab.visible_scroll > 100.);
    assert_eq!(
        sys.requests.last().unwrap(),
        "https://example.test/harbor-arrived"
    );
    assert_eq!(tab.url(), "https://example.test/pier");
    assert_eq!(tab.document.title, "North Pier");
}

fn secure_page(html: &str, external: bool) -> Tab {
    let mut tab = Tab::blank(47);
    tab.history[0] = SECURE.into();
    tab.prefs.record = false;
    tab.prefs.external = external;
    tab.accept(html.as_bytes().to_vec(), "text/html").unwrap();
    tab
}

fn integrity(bytes: &[u8]) -> String {
    use base64ct::{Base64, Encoding};
    use sha2::{Digest, Sha384};
    alloc::format!("sha384-{}", Base64::encode_string(&Sha384::digest(bytes)))
}

#[test]
fn legacy_page_decodes_meta_sri_and_inherited_imports_without_changing_download() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = alloc::format!(
        r#"<meta charset="windows-1251"><link rel=stylesheet href=/regional.css integrity="{}">
        <h1>Порт</h1><iframe src=/forbidden><script src=/forbidden></script></iframe>
        <script defer src=/morning.js integrity="{}"></script>"#,
        integrity(LEGACY_STYLE),
        integrity(LEGACY_SCRIPT)
    );
    let original = encoding_rs::WINDOWS_1251.encode(&html).0.into_owned();
    let mut tab = Tab::blank(44);
    tab.history[0] = BASE.into();
    tab.prefs.record = false;
    tab.accept(original.clone(), "text/html").unwrap();
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "windows-1251 Порт утром");
    assert_eq!(tab.resources.failures, 0);
    assert_eq!(sys.requests.len(), 3);
    assert!(
        tab.document
            .styles
            .values()
            .next()
            .unwrap()
            .contains("Волга")
    );
    assert_eq!(
        tab.document.imports.values().next().unwrap().rules[0]
            .source
            .as_deref(),
        Some("p{font-family:Дон}")
    );
    assert_eq!(tab.source.as_ref().unwrap().bytes, original);
}

#[test]
fn legacy_module_still_requires_utf8_and_invalid_binary_is_savable() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(
        "<meta charset=windows-1251><title>Static</title><script type=module src=/morning.mjs></script>",
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "Static");
    assert_eq!(tab.resources.failures, 1);
    assert_eq!(sys.requests.len(), 1);
    let mut tab = Tab::blank(45);
    let data = vec![b'<', b'P', 0, 0xff];
    assert_eq!(
        tab.accept(data.clone(), "text/html; charset=latin1"),
        Err(Problem::Binary)
    );
    let source = tab.source.unwrap();
    assert_eq!(source.bytes, data);
    assert_eq!(source.kind, Media::Binary);
    let mut tab = Tab::blank(46);
    assert_eq!(
        tab.accept(
            vec![0xff; MAX_DOCUMENT / 2 + 1],
            "text/plain; charset=cp1251"
        ),
        Err(Problem::Limit)
    );
    assert!(tab.document.spans.is_empty());
}

#[test]
fn cors_modules_styles_and_images_share_policy_and_verify_decoded_content() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = alloc::format!(
        r#"
        <link rel=stylesheet href="//static.example.net/theme.css" integrity="{}">
        <script type=module src="https://static.example.net/app.mjs" integrity="{}"></script>
        <img src="https://icons.example.net/icon.png"><h1>Trail forecast</h1>
    "#,
        integrity(EXTERNAL_STYLE),
        integrity(EXTERNAL_SCRIPT)
    );
    let mut sys = Broker {
        busy: 2,
        ..Default::default()
    };
    let mut tab = secure_page(&html, true);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "Coast sunny");
    assert_eq!(tab.resources.failures, 0);
    assert_eq!(tab.resources.surfaces.len(), 1);
    assert_eq!(tab.document.styles.len(), 1);
    assert_eq!(sys.requests.len(), 5);
    assert!(sys.posts.is_empty() && sys.routes.is_empty());
    tab.apply_preferences(profile::Preferences {
        external: false,
        ..tab.prefs
    });
    drain(&mut tab, &mut sys);
    assert_eq!(sys.requests.len(), 5);
    assert!(tab.document.styles.is_empty() && tab.resources.surfaces.is_empty());
    assert!(!tab.session.enabled);
    let mut off = secure_page(&html, false);
    drain(&mut off, &mut sys);
    assert_eq!(sys.requests.len(), 5);
    assert_ne!(off.document.title, "Coast sunny");
}

#[test]
fn cors_never_covers_credential_modes_video_fetch_forms_or_an_unchecked_redirect() {
    let html = r#"
        <video src="https://static.example.net/forbidden.mov"></video>
        <img crossorigin="use-credentials" src="https://icons.example.net/never.png">
        <img src="http://icons.example.net/never.png">
        <img src="https://icons.example.net/redirect.png">
        <link rel=stylesheet href="https://static.example.net/bad.css">
    "#;
    let mut tab = secure_page(html, true);
    let mut sys = Broker::default();
    tab.resources.fetch(
        &mut sys,
        SECURE,
        script::Fetch::Request {
            id: 1,
            path: "https://icons.example.net/data".into(),
            body: None,
        },
    );
    drain(&mut tab, &mut sys);
    assert_eq!(sys.requests.len(), 2);
    assert!(tab.document.styles.is_empty() && tab.resources.surfaces.is_empty());
    assert_eq!(tab.resources.failures, 5);
    assert_eq!(tab.resources.replies.pop_front().unwrap().status, 0);
}

#[test]
fn cors_deny_on_integrity_mismatch_or_during_pending_requests() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = alloc::format!(
        r#"
        <link rel=stylesheet href="//static.example.net/theme.css" integrity="{}">
        <script type=module src="https://static.example.net/app.mjs" integrity="{}"></script>
    "#,
        integrity(EXTERNAL_SCRIPT),
        integrity(EXTERNAL_STYLE)
    );
    let mut sys = Broker::default();
    let mut mismatch = secure_page(&html, true);
    drain(&mut mismatch, &mut sys);
    assert_eq!(mismatch.resources.failures, 2);
    assert!(mismatch.document.styles.is_empty());
    assert_eq!(sys.requests.len(), 2);
    assert_eq!(mismatch.document.title, "");
    mismatch.cancel(&mut sys);
    let mut pending = secure_page(&html, true);
    assert!(pending.poll(&mut sys));
    assert_eq!(sys.routes.len(), 2);
    pending.apply_preferences(profile::Preferences {
        external: false,
        ..pending.prefs
    });
    drain(&mut pending, &mut sys);
    assert_eq!(sys.cancelled.len(), 2);
    assert!(sys.routes.is_empty() && pending.document.styles.is_empty());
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

#[test]
fn picture_uses_actual_viewport_and_revokes_only_obsolete_image_tickets() {
    let mut tab = start(
        r#"
        <picture>
          <source media="(max-width:480px)" srcset="/phone.png">
          <img src="/fallback.jpg" srcset="/wide.png 1x, /retina.png 2x">
        </picture>"#,
    );
    let mut sys = Broker::default();
    // Parsing alone must not begin a speculative desktop fetch.
    assert!(!tab.resources.busy());
    let phone = css::Viewport {
        width: 390.,
        ..Default::default()
    };
    tab.resources
        .viewport(&mut sys, &mut tab.document, BASE, tab.prefs, phone);
    assert!(tab.resources.poll(&mut sys, &mut tab.document, BASE));
    assert_eq!(sys.requests, ["https://example.test/phone.png"]);
    let desktop = css::Viewport {
        width: 900.,
        ..Default::default()
    };
    tab.resources
        .viewport(&mut sys, &mut tab.document, BASE, tab.prefs, desktop);
    assert_eq!(sys.cancelled, ["https://example.test/phone.png"]);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.resources.surfaces.len(), 1);
    let wide = css::Viewport {
        width: 1100.,
        ..desktop
    };
    tab.resources
        .viewport(&mut sys, &mut tab.document, BASE, tab.prefs, wide);
    assert!(!tab.resources.busy());
    assert_eq!(sys.requests.len(), 2);
    assert_eq!(sys.requests[1], "https://example.test/wide.png");
    let retina = css::Viewport { ratio: 2., ..wide };
    tab.resources
        .viewport(&mut sys, &mut tab.document, BASE, tab.prefs, retina);
    drain(&mut tab, &mut sys);
    assert_eq!(sys.requests.len(), 3);
    assert_eq!(sys.requests[2], "https://example.test/retina.png");
    assert_eq!(tab.resources.surfaces.len(), 1);
    assert_eq!(tab.resources.failures, 0);
}

#[test]
fn picture_source_cannot_bypass_origin_checks_by_media_query() {
    let mut tab = start(
        r#"<picture><source media="(min-resolution:2dppx)" srcset="//other.test/f.png">
        <img src="/mark.png"></picture>"#,
    );
    let mut sys = Broker::default();
    let view = css::Viewport {
        ratio: 2.,
        ..Default::default()
    };
    tab.resources
        .viewport(&mut sys, &mut tab.document, BASE, tab.prefs, view);
    drain(&mut tab, &mut sys);
    assert!(sys.requests.is_empty());
    assert_eq!(tab.resources.failures, 1);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_first_group_can_play_before_the_next_body_and_cancel_closes_it() {
    for cancel in [false, true] {
        let mut sys = Broker::default();
        let mut tab = start("<video controls src=/hls/chart.m3u8></video>");
        for _ in 0..64 {
            if sys.requests.len() == 4 {
                break;
            }
            tab.session.now += 20;
            assert!(tab.poll(&mut sys));
        }
        assert_eq!(sys.requests.len(), 4);
        assert!(tab.resources.busy());
        assert_eq!(sys.routes.len(), 1);
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values_mut().next()
        else {
            panic!("first segment was not playable while the second request was outstanding");
        };
        assert!(clip.loading() && clip.muted());
        assert_eq!(clip.buffered(), 1.);
        assert_eq!(clip.duration(), 2.);
        clip.play();
        clip.seek(1.5);
        assert!(clip.buffering() && clip.playing());
        if cancel {
            tab.cancel(&mut sys);
            assert!(tab.resources.surfaces.is_empty());
            assert!(!tab.resources.busy());
            assert_eq!(sys.cancelled, ["https://example.test/hls/part1.m4s"]);
            continue;
        }
        drain(&mut tab, &mut sys);
        assert_eq!(tab.resources.failures, 0);
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values().next() else {
            panic!("second segment was not attached");
        };
        assert!(!clip.loading() && !clip.buffering());
        assert_eq!(clip.buffered(), 2.);
        assert_eq!(clip.position(), 1.5);
        assert!(clip.playing() && clip.muted());
    }
}

#[test]
fn direct_webm_preserves_the_body_without_granting_a_second_request() {
    for (source, mime) in [
        (
            include_bytes!("../video/fixtures/chart-vp8.webm") as &[u8],
            "",
        ),
        (
            include_bytes!("../video/fixtures/chart-vp9.webm") as &[u8],
            "video/webm",
        ),
    ] {
        let mut sys = Broker::default();
        let mut tab = Tab::blank(9);
        tab.history[0] = "https://example.test/movie.webm".into();
        tab.accept(source.to_vec(), mime).unwrap();
        drain(&mut tab, &mut sys);
        assert!(sys.requests.is_empty());
        let Some((_, resources::Surface::Movie(movie))) = tab.resources.surfaces.first_key_value()
        else {
            panic!("missing WebM preview");
        };
        assert_eq!(movie.size(), (96, 64));
        assert!(movie.muted() && !movie.playing());
    }
    assert!(resources::Preview::detect("video/webm", "/x.webm", b"MZ\0").is_none());
}

#[test]
fn direct_video_index_waits_for_a_worker_and_is_revoked_on_cancel() {
    for cancel in [true, false] {
        let mut sys = Broker {
            busy: 2,
            ..Broker::default()
        };
        let mut tab = Tab::blank(11);
        tab.history[0] = "https://example.test/movie.webm".into();
        let body = include_bytes!("../video/fixtures/chart-vp9.webm");
        tab.accept(body.to_vec(), "video/webm").unwrap();
        for _ in 0..2 {
            assert!(tab.poll(&mut sys));
            assert!(tab.resources.busy());
            assert!(tab.resources.surfaces.is_empty());
            assert_eq!(sys.workers, 0);
        }
        if cancel {
            tab.cancel(&mut sys);
            assert!(!tab.resources.busy());
            assert!(!tab.resources.poll(&mut sys, &mut tab.document, BASE));
            assert!(tab.resources.surfaces.is_empty());
            assert_eq!(sys.workers, 0);
        } else {
            drain(&mut tab, &mut sys);
            assert_eq!(sys.workers, 1);
            assert_eq!(tab.resources.surfaces.len(), 1);
        }
        assert!(sys.requests.is_empty());
    }
    let mut sys = Broker::default();
    let mut tab = Tab::blank(12);
    tab.history[0] = "https://example.test/corrupt.webm".into();
    tab.accept(vec![0x1a, 0x45, 0xdf, 0xa3, 0x80], "video/webm")
        .unwrap();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.problem, Some(Problem::Binary));
    assert!(!tab.resources.busy());
    assert_eq!(tab.resources.failures, 1);
    assert!(sys.requests.is_empty());
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_master_avoids_unsupported_and_oversized_variants_before_media_requests() {
    let mut tab = start("<video controls src=/hls/master.m3u8></video>");
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.resources.failures, 0);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/hls/master.m3u8",
            "https://example.test/hls/large.m3u8",
            "https://example.test/hls/chart.m3u8",
            "https://example.test/hls/init.mp4",
            "https://example.test/hls/part0.m4s",
            "https://example.test/hls/part1.m4s",
        ]
    );
    let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values().next() else {
        panic!("missing chosen rendition")
    };
    assert_eq!(clip.duration(), 2.);
    assert_eq!(clip.size(), (96, 64));
    assert!(!clip.loading() && !clip.playing() && clip.muted());

    let mut tab = Tab::blank(55);
    tab.history[0] = BASE.into();
    let body = include_str!("../video/fixtures/hls/master.m3u8")
        .replace("ultra.m3u8", "https://unrelated.test/unused.m3u8");
    assert_eq!(
        tab.accept(body.into_bytes(), "application/vnd.apple.mpegurl"),
        Err(Problem::Binary)
    );
    assert!(!tab.resources.busy());
}

#[test]
fn media_and_images_surface_policy_errors_and_reject_synthetic_playback() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut t = start(
        r#"<video src="/test.mov" id="film" muted></video>
        <audio id="hiddenTrack" src="https://invalid.test/track.mp3"></audio>
        <img id="outside" src="http://invalid.test/blocked.png">
        <button id="run">Play</button>
        <script>
        const log=[];
        function push(v){ log.push(v);document.title=log.slice().sort().join(","); }
        const movie=document.getElementById("film");
        const audio=document.getElementById("hiddenTrack");
        const image=document.getElementById("outside");
        audio.onerror=()=>push("audio"+audio.error.code);
        image.decode().catch(e=>push(e.name));
        document.getElementById("run").onclick=()=>{
            movie.muted=false;
            movie.play().then(()=>push("started"),e=>push(e.name));
        };
        movie.onloadedmetadata=()=>{
            if(movie instanceof HTMLVideoElement && audio instanceof HTMLAudioElement &&
                movie.duration>0 && movie instanceof HTMLMediaElement &&
                movie.buffered.end(0)===movie.duration) push("metadata");
            document.getElementById("run").click();
        };
        </script>"#,
    );
    drain(&mut t, &mut sys);
    assert_eq!(t.session.fault, None);
    assert_eq!(t.session.errors, 0);
    assert_eq!(sys.requests, ["https://example.test/test.mov"]);
    let (_, _, movie) = t.resources.loaded_movie().unwrap();
    assert!(movie.muted() && !movie.playing());
    assert_eq!(
        t.document.title,
        "EncodingError,NotAllowedError,audio4,metadata"
    );
    assert_eq!(t.resources.failures, 2);
    let mut ui = Ui::new();
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    let point = button(&t, &ui, "run").center();
    click(&mut t, &mut sys, &mut ui, 390, point);
    drain(&mut t, &mut sys);
    assert_eq!(
        t.document.title,
        "EncodingError,NotAllowedError,audio4,metadata,started"
    );
    assert_eq!(t.resources.failures, 2);
    let (_, _, movie) = t.resources.loaded_movie().unwrap();
    assert!(!movie.muted() && movie.playing());
}

#[test]
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
fn plyr_controls_drive_native_video_in_both_viewports() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut t = start(include_str!(
        "../../../../../scripts/fixtures/web/player.html"
    ));
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    drain(&mut t, &mut sys);
    assert_eq!(t.session.fault, None);
    assert_eq!(t.session.errors, 0, "{:?}", sys.requests);
    assert!(
        sys.requests.last().unwrap().ends_with("/studio-ready"),
        "{:?}",
        sys.requests
    );
    let (_, _, movie) = t.resources.loaded_movie().unwrap();
    assert!(movie.muted() && !movie.playing());
    assert_eq!(movie.volume(), 75);
    for (id, width, signal) in [
        ("sound", 390, "/studio-sound"),
        ("mid", 800, "/studio-seek"),
        ("toggle", 390, "/studio-playing"),
    ] {
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        drain(&mut t, &mut sys);
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let control = button(&t, &ui, id);
        assert!(
            control.w > 60.
                && control.h > 24.
                && control.bottom() < 750.
                && control.right() <= width as f32,
            "{id} {control:?}"
        );
        click(&mut t, &mut sys, &mut ui, width, control.center());
        drain(&mut t, &mut sys);
        assert_eq!(t.session.fault, None, "{id}");
        assert_eq!(t.session.errors, 0, "{id}");
        assert!(
            sys.requests.last().unwrap().ends_with(signal),
            "{id} {:?}",
            sys.requests
        );
    }
    let (_, _, movie) = t.resources.loaded_movie().unwrap();
    assert!(!movie.muted() && movie.playing());
    assert_eq!(movie.position(), 1.);
    for _ in 0..24 {
        frame(&mut t, &mut sys, &mut ui, 390, None, false);
        drain(&mut t, &mut sys);
        if t.document.title == "Film complete" {
            break;
        }
    }
    let (_, _, movie) = t.resources.loaded_movie().unwrap();
    assert!(!movie.playing() && !movie.muted());
    assert_eq!(t.document.title, "Film complete");
    assert_eq!(t.session.errors, 0);
    assert_eq!(t.url(), "https://example.test/studio/3");
    assert_eq!(sys.requests.len(), 9, "{:?}", sys.requests);
    assert!(sys.requests.last().unwrap().ends_with("/studio-ended"));
}

#[test]
fn audio_element_selects_pcm_and_tracks_seek_buffer_and_playback_speed() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(
        r#"
    <audio id="take" controls loop>
      <source src="/wrong.flac" type="audio/flac; codecs=opus">
      <source src="/sound.wav" type='audio/wav; codecs="1"'>
    </audio>
    <script>
      const sound=document.getElementById("take");
      const track=sound.addTextTrack("captions","Timing","en");
      track.mode="hidden";
      track.addCue(new VTTCue(.025,.125,"First line"));
      sound.onloadedmetadata=()=>{
          if(!sound.canPlayType("audio/wav") || sound.canPlayType("audio/flac; codecs=opus")) throw Error("WAV");
          if(sound.buffered.start(0)!==0 || !sound.currentSrc.endsWith("/sound.wav")) throw Error("metadata");
          sound.playbackRate=1.5;
          sound.currentTime=.05;
      };
      track.oncuechange=()=>{
          document.title=track.activeCues[0].text+" "+sound.playbackRate+" "+sound.currentTime;
      };
    </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(sys.requests, ["https://example.test/sound.wav"]);
    let (_, _, clip) = tab.resources.loaded_movie().unwrap();
    assert!(clip.audio_only() && clip.muted() && !clip.playing());
    assert_eq!(clip.rate(), 1.5);
    assert_eq!(tab.document.title, "First line 1.5 0.05");
    let workers = sys.workers;
    for n in 1..=120 {
        tab.session.now += n;
        assert!(!tab.poll(&mut sys));
    }
    assert_eq!(sys.workers, workers);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn direct_audio_previews_are_muted_native_recordings_with_one_worker_and_no_refetch() {
    for (ext, mime, data) in [
        (
            "wav",
            "audio/wav",
            include_bytes!("../video/fixtures/spiral.wav") as &[u8],
        ),
        (
            "flac",
            "audio/flac",
            include_bytes!("../video/fixtures/chart.flac"),
        ),
        (
            "mp3",
            "audio/mpeg",
            include_bytes!("../video/fixtures/chart.mp3"),
        ),
        (
            "m4a",
            "audio/mp4",
            include_bytes!("../video/fixtures/chart.m4a"),
        ),
        (
            "opus",
            "audio/ogg",
            include_bytes!("../video/fixtures/chart.opus"),
        ),
        (
            "weba",
            "audio/webm",
            include_bytes!("../video/fixtures/chart.weba"),
        ),
        (
            "aac",
            "audio/aac",
            include_bytes!("../video/fixtures/chart.aac"),
        ),
    ] {
        let mut sys = Broker::default();
        let mut tab = Tab::blank(15);
        tab.history[0] = alloc::format!("https://example.test/article.{ext}");
        tab.accept(data.to_vec(), mime).unwrap();
        drain(&mut tab, &mut sys);
        assert!(sys.requests.is_empty());
        assert_eq!(sys.workers, 1);
        let Some((_, resources::Surface::Movie(clip))) = tab.resources.surfaces.first_key_value()
        else {
            panic!("missing {mime} preview");
        };
        assert!(clip.audio_only() && clip.has_audio());
        assert!(clip.muted() && !clip.playing());
        assert_eq!(clip.size(), (336, 76));
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_switches_on_a_slow_segment_and_keeps_the_seekable_previous_size() {
    for ms in [0, 24, 950] {
        let mut tab = start("<video controls src=/hls/adaptive.m3u8></video>");
        let mut sys = Broker::default();
        for _ in 0..80 {
            tab.session.now += ms;
            if !tab.poll(&mut sys) {
                break;
            }
        }
        let slow = ms > 900;
        let mut expected = vec!["adaptive.m3u8", "chart.m3u8", "init.mp4", "part0.m4s"];
        if slow {
            expected.extend(["compact.m3u8", "compact-init.mp4", "compact1.m4s"]);
        } else {
            expected.push("part1.m4s");
        }
        let observed: Vec<_> = sys
            .requests
            .iter()
            .map(|s| s.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(observed, expected);
        assert_eq!(tab.resources.failures, 0);
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values_mut().next()
        else {
            panic!("missing adaptive clip");
        };
        assert!(!clip.loading() && clip.muted() && clip.has_audio());
        assert_eq!(clip.size(), (96, 64));
        assert_eq!(clip.duration(), 2.);
        clip.play();
        clip.seek(1.75);
        assert_eq!(clip.size(), if slow { (72, 48) } else { (96, 64) });
        assert_eq!(clip.position(), 1.75);
        clip.seek(0.25);
        assert_eq!(clip.size(), (96, 64));
        assert!(clip.playing() && !clip.buffering());
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_failed_trial_recovers_the_original_variant_without_playing_a_bad_prefix() {
    for (leaf, replacement) in [
        ("compact.m3u8", "/other"),
        ("compact.m3u8", "/hls/master.m3u8"),
        ("compact-init.mp4", "/other"),
        ("compact1.m4s", "/hls/init.mp4"),
    ] {
        let mut tab = start("<video controls src=/hls/adaptive.m3u8></video>");
        let mut sys = Broker::default();
        let mut intercepted = false;
        for _ in 0..80 {
            tab.session.now += 950;
            if let Some(route) = sys.routes.values_mut().find(|s| s.ends_with(leaf)) {
                assert!(!intercepted);
                intercepted = true;
                *route = alloc::format!("https://example.test{replacement}");
                let Some(resources::Surface::Movie(clip)) =
                    tab.resources.surfaces.values_mut().next()
                else {
                    panic!("first rendition was lost");
                };
                assert_eq!(clip.size(), (96, 64));
                assert_eq!(clip.buffered(), 1.);
                clip.play();
                clip.seek(1.5);
                assert!(clip.buffering());
            }
            if !tab.poll(&mut sys) {
                break;
            }
        }
        assert!(intercepted);
        assert_eq!(tab.resources.failures, 0);
        assert!(!tab.resources.busy());
        assert!(sys.requests.last().unwrap().ends_with("/part1.m4s"));
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values().next() else {
            panic!("fallback did not arrive");
        };
        assert!(!clip.loading() && !clip.buffering() && clip.playing());
        assert_eq!(clip.size(), (96, 64));
        assert_eq!(clip.position(), 1.5);
        assert_eq!(clip.duration(), 2.);
    }
}

#[test]
fn pinned_layers_share_script_geometry_and_capture_overlapping_fields_after_scroll() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(
        r#"
        <style>
        body{margin:0} *{box-sizing:border-box}
        section{height:1600px} aside{height:114px}
        header{position:sticky;inset-block-start:8px;z-index:1;height:58px}
        input,#jump,#wash{position:fixed;top:12px;left:20px;width:172px;height:44px}
        input{z-index:2} #jump{z-index:3} #wash{z-index:8;pointer-events:none}
        </style>
        <section><aside></aside><header id=bar></header></section>
        <button id=jump>Jump</button><input id=edit><div id=wash></div>
        <script>
        const action=document.getElementById("jump"), bar=document.getElementById("bar");
        let passed=false;
        window.addEventListener("scroll",()=>{
            if (scrollY>300 && bar.getBoundingClientRect().top===8 &&
                action.getBoundingClientRect().top===12) passed=true;
        });
        action.onclick=()=>{
            const cs=getComputedStyle(action);
            const rect=action.getBoundingClientRect(), x=rect.x+36, y=rect.y+24;
            const ids=document.elementsFromPoint(x,y).map(e=>e.id).filter(Boolean);
            if (document.elementFromPoint(x,y)!==action || ids[1]!=="edit" ||
                action.offsetParent!==null || cs.position!=="fixed" || cs.zIndex!=="3")
                document.title="Wrong layer "+ids.join("/")+" "+cs.position+" "+cs.zIndex;
            else if (!passed) scrollTo({top:420});
            else document.title="Pinned";
        };
        </script>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = true;
    for step in 0..18 {
        let w = if step >= 10 { 780 } else { 390 };
        frame(&mut tab, &mut sys, &mut ui, w, None, false);
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        if step == 2 || step == 14 {
            let point = button(&tab, &ui, "jump").center();
            click(&mut tab, &mut sys, &mut ui, w, point);
            drain(&mut tab, &mut sys);
            assert_eq!(tab.forms.focus, None);
        }
    }
    assert_eq!(tab.document.title, "Pinned");
    assert_eq!(tab.scroll, 420.);
}

#[test]
fn pinned_forecast_reopens_layered_route_and_checks_computed_styles_on_desktop_and_phone() {
    let _slot = JS_SLOT.lock().unwrap();
    for w in [390, 920] {
        let mut tab = start(include_str!(
            "../../../../../scripts/fixtures/web/layers.html"
        ));
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = w == 390;
        ui.look.animations = true;
        let mut before = None;
        for step in 0..18 {
            frame(&mut tab, &mut sys, &mut ui, w, None, false);
            drain(&mut tab, &mut sys);
            assert_eq!(tab.session.fault, None);
            assert_eq!(tab.session.errors, 0);
            if step == 2 || step == 14 {
                let target = button(&tab, &ui, "jump");
                assert_eq!(target.w, 192.);
                assert_eq!(target.h, 48.);
                assert_eq!(Some(target), before.or(Some(target)));
                before = Some(target);
                click(&mut tab, &mut sys, &mut ui, w, target.center());
                drain(&mut tab, &mut sys);
                assert_eq!(tab.forms.focus, None);
            }
        }
        assert_eq!(tab.scroll, 500.);
        assert_eq!(tab.url(), "https://example.test/later");
        assert_eq!(tab.document.title, "Island Gardens");
        assert_eq!(
            sys.requests,
            [
                "https://example.test/forecast-view/1",
                "https://example.test/scrolled",
                "https://example.test/chosen"
            ]
        );
    }
}

#[test]
fn four_pages_receive_visibility_transitions_and_do_no_timer_work_in_background() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut app = BrowserApp::new(None, &mut sys);
    let mut ui = Ui::new();
    let switch = |app: &mut BrowserApp, ui: &mut Ui, sys: &mut Broker, action: TabAction| {
        app.action(
            &mut AppCx {
                ui,
                sys,
                settings: &mut Settings::default(),
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 1,
            },
            action,
        );
    };
    let settle = |app: &mut BrowserApp, sys: &mut Broker| {
        for _ in 0..128 {
            if !app.poll(sys) {
                return;
            }
        }
        panic!("background page did not suspend");
    };
    for i in 0..4 {
        if i > 0 {
            switch(&mut app, &mut ui, &mut sys, TabAction::New);
        }
        let mut tab = start(&alloc::format!(
            r#"<title>Open</title><script>
            let changes=0;
            document.addEventListener("visibilitychange",()=>{{
                document.title='tab {i} '+(++changes)+' '+document.visibilityState;
                if(document.hidden) setTimeout(()=>{{ document.title+='/awake'; }},100);
            }});
        </script>"#
        ));
        tab.slot = i as u64;
        app.tabs[i] = tab;
        settle(&mut app, &mut sys);
        for tab in &app.tabs {
            assert_eq!(tab.session.errors, 0);
            assert_eq!(tab.session.fault, None);
        }
    }
    let workers = sys.workers;
    for (i, tab) in app.tabs.iter_mut().take(3).enumerate() {
        assert_eq!(tab.document.title, alloc::format!("tab {i} 1 hidden"));
        tab.session.now += 150;
        assert!(!tab.session.timed());
    }
    assert!(!app.poll(&mut sys));
    assert_eq!(sys.workers, workers);
    switch(&mut app, &mut ui, &mut sys, TabAction::Show(0));
    settle(&mut app, &mut sys);
    assert_eq!(app.tabs[0].document.title, "tab 0 2 visible/awake");
    assert_eq!(app.tabs[3].document.title, "tab 3 1 hidden");
    switch(&mut app, &mut ui, &mut sys, TabAction::Overview);
    settle(&mut app, &mut sys);
    assert_eq!(app.tabs[0].document.title, "tab 0 3 hidden");
    switch(&mut app, &mut ui, &mut sys, TabAction::Close(2));
    settle(&mut app, &mut sys);
    assert_eq!(app.tabs.len(), 3);
    assert!(sys.requests.is_empty());
}

#[test]
fn posters_are_scoped_to_video_and_never_replace_the_movie_or_launch_audio() {
    let mut sys = Broker::default();
    let mut tab = start("<video controls src=/test.mov poster=/mark.png></video>");
    drain(&mut tab, &mut sys);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/mark.png",
            "https://example.test/test.mov"
        ]
    );
    assert_eq!(tab.resources.failures, 0);
    assert_eq!(tab.resources.posters.len(), 1);
    let Some((&key, resources::Surface::Movie(clip))) = tab.resources.surfaces.iter_mut().next()
    else {
        panic!("poster replaced the movie index");
    };
    assert!(tab.resources.posters.contains_key(&key));
    assert!(clip.shows_poster() && clip.muted() && !clip.playing());
    clip.play();
    clip.pause();
    assert!(!clip.shows_poster());
    tab.cancel(&mut sys);
    assert!(tab.resources.posters.is_empty());

    for markup in [
        "<video controls src=/test.mov poster=https://foreign.invalid/image.png></video>",
        "<audio controls src=/test.mov poster=/mark.png></audio>",
        "<video controls src=/test.mov poster=' '></video>",
    ] {
        let mut sys = Broker::default();
        let mut tab = start(markup);
        drain(&mut tab, &mut sys);
        assert_eq!(sys.requests, ["https://example.test/test.mov"]);
        assert!(tab.resources.posters.is_empty());
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values_mut().next()
        else {
            panic!()
        };
        clip.seek(0.1);
        assert!(!clip.shows_poster());
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_manual_quality_reloads_keep_the_active_audio_and_position_until_commit() {
    for delayed in [false, true] {
        let mut sys = Broker::default();
        let mut tab = start("<video controls src=/hls/adaptive.m3u8></video>");
        for _ in 0..80 {
            tab.session.now += 20;
            if !tab.poll(&mut sys) || delayed && sys.requests.len() == 5 {
                break;
            }
        }
        let (&key, resources::Surface::Movie(clip)) =
            tab.resources.surfaces.iter_mut().next().unwrap()
        else {
            panic!()
        };
        clip.play();
        clip.set_muted(false);
        clip.set_volume(68);
        assert!(clip.set_rate(1.5));
        clip.seek(0.25);
        let auto = tab.resources.quality(key, 99).unwrap();
        assert!(auto.automatic && !auto.busy && !auto.failed);
        tab.resources.select_quality(key, 2);
        assert!(tab.resources.quality(key, 99).unwrap().busy);
        assert!(tab.resources.busy());
        let mut last = false;
        for _ in 0..80 {
            if sys.requests.last().unwrap().ends_with("compact1.m4s") {
                last = true;
                break;
            }
            tab.session.now += 20;
            assert!(tab.poll(&mut sys));
        }
        assert!(last);
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.get_mut(&key) else {
            panic!()
        };
        assert_eq!(clip.size(), (96, 64));
        assert!(clip.playing() && !clip.muted());
        clip.seek(1.5);
        drain(&mut tab, &mut sys);
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.get(&key) else {
            panic!()
        };
        assert_eq!(clip.size(), (72, 48));
        assert_eq!(clip.position(), 1.5);
        assert_eq!(clip.rate(), 1.5);
        assert!(clip.playing() && !clip.muted() && clip.volume() == 68);
        let low = tab.resources.quality(key, 99).unwrap();
        assert!(!low.automatic && !low.busy && !low.failed);
        assert_eq!(low.height, Some(48));

        // An invalid redirect is never a player replacement.
        tab.resources.select_quality(key, 1);
        tab.session.now += 20;
        assert!(tab.poll(&mut sys));
        *sys.routes.values_mut().next().unwrap() = "https://example.test/other".into();
        drain(&mut tab, &mut sys);
        let old = tab.resources.quality(key, 99).unwrap();
        assert!(old.failed && !old.automatic && !old.busy);
        assert_eq!(old.height, Some(48));
        assert_eq!(tab.resources.failures, 0);

        tab.resources.select_quality(key, 0);
        drain(&mut tab, &mut sys);
        let restored = tab.resources.quality(key, 99).unwrap();
        assert!(restored.automatic && !restored.busy && !restored.failed);
        assert_eq!(restored.height, Some(64));
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.get(&key) else {
            panic!()
        };
        assert_eq!(clip.position(), 1.5);
        assert_eq!(clip.size(), (96, 64));
        assert!(clip.playing() && !clip.muted());
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_native_quality_menu_handles_pointer_and_keyboard_on_both_layouts() {
    use crate::input::{Key, KeyEvent, Modifiers};
    for width in [390, 960] {
        let mut sys = Broker::default();
        let mut tab = start(
            "<video controls id=screen src=/hls/adaptive.m3u8 style='width:336px;height:224px;display:block'></video>",
        );
        let mut ui = Ui::new();
        ui.look.animations = false;
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        let area = button(&tab, &ui, "screen");
        let point = Vec2::new(area.center().x, area.bottom() - 25.);
        click(&mut tab, &mut sys, &mut ui, width, point);
        let options = &ui.popup.as_ref().expect("quality button").items;
        assert_eq!(options.len(), 3);
        assert!(options[0].checked);
        assert!(options[2].label.contains("72 × 48"));
        for key in [Key::Down, Key::Down, Key::Enter] {
            let input = FrameInput {
                time: ui.now + 0.1,
                width,
                height: 750,
                scale: 1.,
                keys: vec![KeyEvent {
                    key,
                    down: true,
                    mods: Modifiers::default(),
                }],
                ..Default::default()
            };
            ui.begin(&input);
            ui.route_popup_keyboard();
            ui.end();
        }
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        let Some((_, _, clip)) = tab.resources.loaded_movie() else {
            panic!()
        };
        assert_eq!(clip.size(), (72, 48));
        assert!(!clip.playing() && clip.muted());
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_live_explicit_play_rolling_refresh_and_pause_preserve_the_original_group() {
    for width in [390, 920] {
        let mut sys = Broker::default();
        let mut tab = start(
            "<video controls id=stream src=/hls/live.m3u8 style='width:336px;height:224px;display:block'></video>",
        );
        let mut ui = Ui::new();
        ui.look.animations = false;
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        assert_eq!(sys.requests, ["https://example.test/hls/live.m3u8"]);
        assert!(tab.resources.surfaces.is_empty());
        let key = tab.resources.live_key().unwrap();
        assert_eq!(tab.resources.live_poster(key), Some(false));
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        let at = button(&tab, &ui, "stream").center();
        click(&mut tab, &mut sys, &mut ui, width, at);
        assert_eq!(tab.resources.live_poster(key), Some(true));
        let step = |tab: &mut Tab, sys: &mut Broker| {
            tab.session.now += 130;
            tab.poll(sys);
        };
        for _ in 0..20 {
            step(&mut tab, &mut sys);
            if tab.resources.loaded_movie().is_some() {
                break;
            }
        }
        let (_, _, clip) = tab
            .resources
            .loaded_movie()
            .expect("first independent live group");
        assert!(clip.live() && clip.playing() && clip.muted());
        assert_eq!(clip.duration(), 1.);
        assert_eq!(sys.requests.len(), 3);
        for _ in 0..20 {
            step(&mut tab, &mut sys);
            if sys.requests.len() == 4 {
                break;
            }
        }
        assert!(sys.requests[3].ends_with("live.m3u8"));
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.get_mut(&key) else {
            panic!()
        };
        clip.pause();
        for _ in 0..10 {
            step(&mut tab, &mut sys);
        }
        assert_eq!(sys.requests.len(), 4);
        assert_eq!(sys.cancelled, ["https://example.test/hls/live.m3u8"]);
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.get_mut(&key) else {
            panic!()
        };
        clip.play();
        for _ in 0..25 {
            step(&mut tab, &mut sys);
            if tab.resources.live_key().is_none() {
                break;
            }
        }
        assert!(tab.resources.live_key().is_none());
        assert_eq!(tab.resources.failures, 0);
        assert_eq!(sys.requests.len(), 6);
        assert!(sys.requests.last().unwrap().ends_with("part1.m4s"));
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.get_mut(&key) else {
            panic!()
        };
        assert_eq!(clip.duration(), 2.);
        assert!(!clip.live() && clip.playing() && !clip.loading());
        clip.seek(1.5);
        assert_eq!(clip.position(), 1.5);
        clip.seek(0.25);
        assert_eq!(clip.position(), 0.25);
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn hls_live_script_gesture_controls_initial_get_and_audio_permission() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<video id="clip" src="/hls/live.m3u8"></video>
        <button id="start">Play</button><script>
        const v = document.querySelector("video");
        const b = document.querySelector("button");
        b.onclick=()=>{
            v.muted=false;
            v.play().then(()=>document.title="started",e=>document.title=e.name);
        };
        v.onloadstart=()=>b.click();
        </script>"#,
    );
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "NotAllowedError");
    assert_eq!(sys.requests, ["https://example.test/hls/live.m3u8"]);
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    let at = button(&tab, &ui, "start").center();
    click(&mut tab, &mut sys, &mut ui, 390, at);
    for _ in 0..40 {
        tab.session.now += 130;
        tab.poll(&mut sys);
        if tab.document.title == "started" {
            break;
        }
    }
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "started");
    let (_, _, clip) = tab.resources.loaded_movie().expect("real JS activation");
    assert!(clip.playing() && !clip.muted());
    tab.cancel(&mut sys);
    assert!(tab.resources.loaded_movie().is_none());
    assert!(sys.routes.is_empty());
}

#[test]
fn hls_live_hidden_cancel_and_source_policy_do_not_leave_an_unowned_transfer() {
    for close in [true, false] {
        let mut sys = Broker::default();
        let mut tab = start("<video controls src=/hls/live.m3u8></video>");
        drain(&mut tab, &mut sys);
        let key = tab.resources.live_key().unwrap();
        tab.resources.start_live(key, true);
        tab.resources.show_live(key, true);
        tab.session.now += 100;
        assert!(tab.poll(&mut sys));
        assert_eq!(sys.requests.len(), 2);
        assert!(sys.requests.last().unwrap().ends_with("init.mp4"));
        if close {
            tab.cancel(&mut sys);
        } else {
            tab.session.hidden = true;
        }
        for _ in 0..30 {
            tab.session.now += 500;
            tab.poll(&mut sys);
        }
        assert_eq!(sys.requests.len(), 2);
        assert_eq!(sys.cancelled, ["https://example.test/hls/init.mp4"]);
        assert!(sys.routes.is_empty());
    }
    let mut direct = Tab::blank(101);
    direct.history[0] = BASE.into();
    assert!(
        direct
            .accept(
                include_bytes!("../video/fixtures/hls/live-first.m3u8").to_vec(),
                "application/vnd.apple.mpegurl"
            )
            .is_ok()
    );
    let key = direct.resources.live_key().unwrap();
    assert_eq!(direct.resources.live_poster(key), Some(false));
    let mut sys = Broker::default();
    direct.resources.show_live(key, true);
    for _ in 0..20 {
        direct.session.now += 500;
        direct.poll(&mut sys);
    }
    assert!(sys.requests.is_empty());
    for invalid in [
        include_str!("../video/fixtures/hls/live-first.m3u8")
            .replace("part0.m4s", "https://evil.invalid/chunk.m4s"),
        include_str!("../video/fixtures/hls/live-first.m3u8")
            .replace("#EXT-X-MEDIA-SEQUENCE:7\n", ""),
        include_str!("../video/fixtures/hls/live-first.m3u8")
            .replace("#EXT-X-INDEPENDENT-SEGMENTS\n", ""),
    ] {
        let mut tab = Tab::blank(101);
        tab.history[0] = BASE.into();
        assert_eq!(
            tab.accept(invalid.into_bytes(), "application/vnd.apple.mpegurl"),
            Err(Problem::Binary)
        );
        assert!(tab.resources.live_key().is_none());
    }
}

#[test]
fn web_storage_reloads_without_file_access_and_sends_origin_scoped_events() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut a = start(
        r#"<script>
        localStorage.setItem("mode","light");
        sessionStorage.draft="solo";
        localStorage.city="Тула";
        delete localStorage.city;
        localStorage.setItem("__proto__","data");
        let quota="";
        try {localStorage.setItem("huge","🌒".repeat(3000));} catch(e){quota=e.name;}
        document.title=[localStorage.length,localStorage.key(0),localStorage.getItem("__proto__"),quota].join("/");
        addEventListener("storage",e=>{
            if(e.storageArea===localStorage && e.key==="mode")
                document.title=[e.oldValue,e.newValue,sessionStorage.draft,e.url].join("/");
        });
    </script>"#,
    );
    drain(&mut a, &mut sys);
    assert_eq!(a.session.fault, None);
    assert_eq!(a.session.errors, 0);
    assert_eq!(a.document.title, "2/mode/data/QuotaExceededError");
    let mut b = start(
        r#"<script>
        document.title=[localStorage.mode,sessionStorage.length,Object.keys(localStorage).length].join("/");
        localStorage.mode="dark";
    </script>"#,
    );
    b.stores.share_window(&a.stores);
    drain(&mut b, &mut sys);
    assert_eq!(b.document.title, "light/0/2");
    drain(&mut a, &mut sys);
    assert_eq!(a.document.title, "light/dark/solo/https://example.test/");
    a.navigate("https://example.test/storage-away", &mut sys);
    drain(&mut a, &mut sys);
    assert_eq!(a.url(), "https://away.test/final");
    assert_eq!(a.document.title, "0/0");
    a.navigate("https://example.test/storage-home", &mut sys);
    drain(&mut a, &mut sys);
    assert_eq!(a.document.title, "dark/solo");
    assert_eq!(sys.requests.len(), 2);
}

#[test]
fn opaque_documents_cannot_read_web_storage() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<script>
        let denied=[];
        for(const name of ["localStorage","sessionStorage"]) {
            try {window[name].setItem("k","v");}
            catch(e) {denied.push(e.name);}
        }
        document.title=denied.join("/");
    </script>"#,
    );
    tab.history[0] = "/home/user/notes.html".into();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "SecurityError/SecurityError");
    assert!(sys.requests.is_empty());
}

#[test]
fn bootstrap_imports_reflow_and_real_script_geometry_select_a_route() {
    let _slot = JS_SLOT.lock().unwrap();
    for width in [390, 920] {
        let mut tab = start(include_str!(
            "../../../../../scripts/fixtures/web/boarding.html"
        ));
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width == 390;
        for _ in 0..10 {
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
            drain(&mut tab, &mut sys);
            assert_eq!(tab.session.fault, None);
            assert_eq!(tab.session.errors, 0);
        }
        let a = button(&tab, &ui, "first");
        let b = button(&tab, &ui, "second");
        let choose = button(&tab, &ui, "choose");
        std::println!(
            "Bootstrap {width} {a:?} {b:?} {choose:?} {:?}",
            sys.requests
        );
        assert!(a.w > 230. && a.h > 104. && choose.h >= 42.);
        let ensure_fill = |tab: &Tab, key: &str, expected: u32| {
            let element = tab
                .document
                .boxes
                .iter()
                .find(|e| tab.document.tree.nodes[e.node].get("id") == key)
                .unwrap();
            let Some(crate::gfx::Paint::Solid(color)) = element.decor.fill else {
                panic!("missing solid fill {key}")
            };
            assert_eq!(
                color,
                crate::Color::rgb_hex(expected),
                "unexpected fill on {key}"
            );
        };
        ensure_fill(&tab, "choose", 0x0d6efd);
        let expected = if width < 768 {
            assert!(b.y >= a.bottom() - 1. && (a.x - b.x).abs() < 1.);
            "narrow"
        } else {
            assert!(a.right() <= b.x + 1. && (a.y - b.y).abs() < 1.);
            "wide"
        };
        assert_eq!(sys.requests.len(), 4);
        assert!(
            sys.requests
                .iter()
                .any(|u| u.ends_with(&format!("/layout/{expected}")))
        );
        assert_eq!(tab.resources.failures, 0);
        click(&mut tab, &mut sys, &mut ui, width, choose.center());
        for _ in 0..4 {
            drain(&mut tab, &mut sys);
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
        }
        assert_eq!(tab.url(), "https://example.test/routes/cedar");
        assert_eq!(tab.document.title, "Cedar Island");
        ensure_fill(&tab, "detail", 0x146857);
        assert_eq!(
            sys.requests.last().unwrap(),
            "https://example.test/show/cedar"
        );
    }
}

#[test]
fn dash_checks_the_last_audio_url_before_fetching_the_first_picture() {
    let mut sys = Broker::default();
    for injected in [
        "https://elsewhere.test/x",
        "//elsewhere.test/x",
        "file:///a",
    ] {
        let mut tab = Tab::blank(8);
        tab.history[0] = BASE.into();
        let data = include_str!("../video/fixtures/dash/playlist.mpd")
            .replacen("part-$RepresentationID$", "untouched", 1)
            .replace("part-$RepresentationID$", injected);
        assert_eq!(
            tab.accept(data.into_bytes(), "application/dash+xml"),
            Err(Problem::Binary)
        );
        assert!(!tab.resources.busy());
        assert!(!tab.resources.poll(&mut sys, &mut tab.document, BASE));
        assert!(sys.requests.is_empty());
    }
}

#[test]
fn dash_pairs_separate_clocks_and_cancels_an_outstanding_audio_get() {
    for cancel in [false, true] {
        let mut sys = Broker::default();
        let mut tab = start("<video controls src=/dash/playlist.mpd></video>");
        for _ in 0..128 {
            if sys.requests.len() == 8 {
                break;
            }
            tab.session.now += 20;
            assert!(tab.poll(&mut sys));
        }
        assert_eq!(
            sys.requests,
            [
                "https://example.test/dash/playlist.mpd",
                "https://example.test/dash/init-0.m4s",
                "https://example.test/dash/init-1.m4s",
                "https://example.test/dash/part-0-1.m4s",
                "https://example.test/dash/part-1-1.m4s",
                "https://example.test/dash/part-1-2.m4s",
                "https://example.test/dash/part-0-2.m4s",
                "https://example.test/dash/part-1-3.m4s",
            ]
        );
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values_mut().next()
        else {
            panic!("first synchronized pair must be available");
        };
        assert!(clip.has_audio() && clip.loading() && clip.muted() && !clip.playing());
        assert_eq!((clip.buffered(), clip.duration()), (1., 2.));
        clip.play();
        clip.seek(1.6);
        assert!(clip.playing() && clip.buffering());
        if cancel {
            tab.cancel(&mut sys);
            assert!(tab.resources.surfaces.is_empty());
            assert_eq!(sys.cancelled, ["https://example.test/dash/part-1-3.m4s"]);
            continue;
        }
        drain(&mut tab, &mut sys);
        assert_eq!(tab.resources.failures, 0);
        let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values().next() else {
            panic!("second synchronized pair must be available");
        };
        assert!(clip.has_audio() && clip.playing() && !clip.loading());
        assert_eq!((clip.buffered(), clip.duration()), (2., 2.));
    }
}

#[test]
fn binary_fetch_blob_and_xhr_preserve_bytes_and_obey_body_use() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(
        r#"<title>Waiting</title><script>
        document.addEventListener("DOMContentLoaded",async()=>{
          try {
            const check=(test,msg)=>{if(!test) throw new Error(msg)};
            const response=await fetch("/binary.dat");
            const clone=response.clone(), copy=clone.clone();
            const raw=await response.bytes();
            check(raw instanceof Uint8Array && raw.join()==="0,255,1,128,65","bytes");
            raw.fill(9);
            check(response.bodyUsed && !clone.bodyUsed,"consumed");
            let failures=0;
            try{await response.text()}catch(e){if(e instanceof TypeError) failures++}
            try{response.clone()}catch(e){if(e instanceof TypeError) failures++}
            check(failures===2,"body reuse");
            check(await copy.text()==="\x00\uFFFD\x01\uFFFDA","malformed UTF-8");
            const blob=await clone.blob();
            check(blob.size===5 && blob.type==="application/octet-stream","blob");
            const bytes=await blob.slice(-4,-1).arrayBuffer();
            check(new Uint8Array(bytes).join()==="255,1,128","blob slice");
            const part=await blob.bytes();
            const file=new File([part.subarray(3),"ı"],"memo.bin",{type:"Text/Plain",lastModified:5});
            part.fill(9);
            check(file.name==="memo.bin" && file.lastModified===5 && file.type==="text/plain","file");
            check((await file.bytes()).join()==="128,65,196,177","view");
            check(await file.slice(1).text()==="Aı","text");
            const json=Response.json({station:25});
            check(json.headers.get("content-type")==="application/json" && (await json.json()).station===25,"json");
            const zeros=await (await fetch("/zeros.dat")).arrayBuffer();
            check(new Uint8Array(zeros).join()==="0,0,0","zero bytes");
            await new Promise((resolve,reject)=>{
                const xhr=new XMLHttpRequest();
                xhr.open("GET","/xhr.dat");
                xhr.responseType="arraybuffer";
                xhr.onload=()=>xhr.status===200 && xhr.response instanceof ArrayBuffer &&
                    new Uint8Array(xhr.response).join()==="0,255,1,128,65" ? resolve() : reject(Error("xhr"));
                xhr.onerror=()=>reject(Error("network"));
                xhr.send();
            });
            document.title="Bytes received";
          } catch(e) {document.title=e.name+" "+e.message}
        });
    </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.document.title, "Bytes received");
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.resources.failures, 0);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/binary.dat",
            "https://example.test/zeros.dat",
            "https://example.test/xhr.dat"
        ]
    );
}

#[test]
fn lit_html_upgrades_template_and_commits_binding_updates_after_native_click() {
    let _slot = JS_SLOT.lock().unwrap();
    for width in [390, 920] {
        let mut tab = start(include_str!(
            "../../../../../scripts/fixtures/web/pier.html"
        ));
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width == 390;
        for _ in 0..4 {
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
            drain(&mut tab, &mut sys);
        }
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.resources.failures, 0);
        assert_eq!(tab.document.title, "Low tide · 96 cm");
        assert_eq!(
            sys.requests,
            [
                "https://example.test/pier.mjs",
                "https://example.test/lit-html.js",
                "https://example.test/tides.bin",
                "https://example.test/tide/96"
            ]
        );
        let text = tab.document.tree.contents(tab.document.tree.body);
        assert_eq!(text.matches("South Pier").count(), 1);
        assert!(text.contains("0.96 m") && text.contains("See high tide"));
        let target = button(&tab, &ui, "water");
        assert!(target.w > 192. && target.h >= 46.);
        let control = |t: &Tab| {
            t.document
                .tree
                .nodes
                .iter()
                .find(|n| n.get("id") == "water")
                .map(|n| (n.key, String::from(n.get("aria-pressed"))))
                .unwrap()
        };
        let (key, pressed) = control(&tab);
        assert_eq!(pressed, "false");
        click(&mut tab, &mut sys, &mut ui, width, target.center());
        for _ in 0..4 {
            drain(&mut tab, &mut sys);
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
        }
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, "High tide · 501 cm");
        assert_eq!(control(&tab), (key, String::from("true")));
        let text = tab.document.tree.contents(tab.document.tree.body);
        assert!(
            !text.contains("0.96 m") && text.contains("5.01 m") && text.contains("See low tide")
        );
        assert_eq!(sys.requests.len(), 5);
        assert_eq!(
            sys.requests.last().unwrap(),
            "https://example.test/tide/501"
        );
    }
}
