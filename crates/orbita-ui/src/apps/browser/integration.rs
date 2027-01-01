//! Run the real browser against an in-memory HTTP(S) transport. A host
//! test can explicitly supply the standalone V8 worker in a V8-only build.
//! Network policy and UI tests use the production broker and AP queue paths.
extern crate std;
mod async_scripts;
mod canvas_api;
mod capture;
mod parallel;
mod children;
mod compat;
mod disclosure;
mod downloads;
mod late_scripts;
mod live_dom;
#[cfg(all(target_os = "linux", not(feature = "quickjs")))]
mod media_recording;
mod overlay;
mod pointer;
#[cfg(feature = "web-timing")]
mod script_profile;
mod single_media;
mod spare;
mod webview;
mod v8;
#[cfg(target_os = "linux")]
mod v8_worker;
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
// Lines 2 and 3 are consecutive top-level statements for step-over. The
// callback runs later, and line 5 stops before its first network request.
const JS: &str = r#"
const selector = "form > button#run";
document.addEventListener("DOMContentLoaded",async () => {
    const el = document.querySelector(selector);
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
    v8: Option<Box<dyn crate::system::V8Port>>,
    #[cfg(all(target_os = "linux", not(feature = "quickjs")))]
    no_worker: bool,
    script_origins: Vec<String>,
    socket_calls: Vec<String>,
    socket_events: alloc::collections::VecDeque<orbita_web::socket::Event>,
    socket_closed: bool,
    engine: Option<&'static str>,
    installed: bool,
    routes: BTreeMap<u64, String>,
    requests: Vec<String>,
    assets: Vec<(u64, String)>,
    clients: Vec<orbita_web::BrowserClient>,
    site: Option<compat::StaticSite>,
    #[cfg(feature = "web-timing")]
    replay: Option<script_profile::Site>,
    waiting_frame: Option<(u64, u64, u32, bool)>,
    embedded: Option<&'static str>,
    released: Vec<u64>,
    cancelled: Vec<String>,
    posts: Vec<orbita_web::Post>,
    headers: Vec<orbita_web::FetchHeaders>,
    #[cfg(feature = "web-request-profile")]
    first_headers: core::cell::RefCell<Vec<u8>>,
    #[cfg(feature = "web-request-profile")]
    post_outcomes: core::cell::RefCell<Vec<[u32; 5]>>,
    ranges: BTreeMap<u64, (orbita_web::ByteRange, bool)>,
    deny_random: bool,
    camera_jpeg: Option<Vec<u8>>,
    camera_reads: Vec<u64>,
    resource_slots: Option<usize>,
    busy: usize,
    spare: spare::Lane,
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
    #[cfg(feature = "web-request-profile")]
    fn web_first_header_refusal(&self, _document: u64, code: u8) {
        self.first_headers.borrow_mut().push(code);
    }
    #[cfg(feature = "web-request-profile")]
    fn web_post_outcomes(&self, _document: u64, counts: [u32; 5]) {
        self.post_outcomes.borrow_mut().push(counts);
    }

    fn open_v8(&mut self, epoch: u64, url: &str, _max_source: usize) -> Option<Box<dyn crate::system::V8Port>> {
        self.script_origins.push(url.into());
        if self.v8.is_some() {
            assert_ne!(epoch, 0);
            assert_eq!(url, BASE);
        }
        #[cfg(all(target_os = "linux", not(feature = "quickjs")))]
        if !self.no_worker && self.v8.is_none() {
            return v8_worker::local();
        }
        self.v8.take()
    }
    fn wss_open(&mut self, url: &str, doc: &str, client: orbita_web::BrowserClient,
                protocols: &[String]) -> Result<u64, String> {
        assert_eq!(doc, BASE);
        assert_ne!(client.document, 0);
        self.socket_calls.push(alloc::format!("{url} {:?}", protocols));
        Ok(800)
    }
    fn wss_send(&mut self, ticket: u64, message: orbita_web::socket::Send<'_>) -> Result<(), String> {
        use orbita_web::socket::{Send, Event};
        assert_eq!(ticket, 800);
        match message {
            Send::Text(value) => self.socket_calls.push(alloc::format!("text:{value}")),
            Send::Binary(bytes) => self.socket_calls.push(alloc::format!("binary:{bytes:?}")),
            Send::Close(code, reason) => {
                self.socket_calls.push(alloc::format!("close:{code:?}:{reason}"));
                self.socket_events.push_back(Event::Closed(code.unwrap_or(1005), String::from(reason)));
            }
        }
        Ok(())
    }
    fn wss_poll(&mut self, ticket: u64) -> Result<Option<orbita_web::socket::Event>, String> {
        assert_eq!(ticket, 800);
        Ok(self.socket_events.pop_front())
    }
    fn wss_cancel(&mut self, ticket: u64) {
        assert_eq!(ticket, 800);
        self.socket_closed = true;
    }

    #[cfg(feature = "web-timing")]
    fn web_script_clock(&self) -> Option<fn() -> u64> {
        self.replay
            .as_ref()
            .map(|_| script_profile::micros as fn() -> u64)
    }
    fn camera_frame(&mut self, owner: u64) -> orbita_mobile::camera::Capture {
        use orbita_mobile::camera::Capture;
        self.camera_reads.push(owner);
        self.camera_jpeg
            .clone()
            .map(Capture::Jpeg)
            .unwrap_or(Capture::Offline)
    }
    fn random_bytes(&self, bytes: &mut [u8]) -> bool {
        if self.deny_random {
            return false;
        }
        bytes.fill(0x95);
        true
    }
    fn script_worker(
        &mut self,
        task: Box<dyn FnOnce() + Send>,
    ) -> Option<Box<dyn crate::system::ThumbnailTicket<()>>> {
        self.spare.submit(task)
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
    fn http_resource_slots(&self) -> usize {
        self.resource_slots.unwrap_or(orbita_web::HTTP_SLOTS)
            .saturating_sub(self.routes.len())
    }
    fn http_browser(
        &mut self,
        url: &str,
        client: orbita_web::BrowserClient,
        request: orbita_web::BrowserRequest<'_>,
    ) -> Result<u64, String> {
        use orbita_web::BrowserRequest as Request;
        #[cfg(feature = "web-timing")]
        if let Some(site) = self.replay.as_ref() {
            if site.approve(url, request) {
                return self.queue(url);
            }
            return Err("replay miss".into());
        }
        if let Some(site) = &mut self.site {
            if site.allowed(url, request) {
                return self.queue(url);
            }
            site.denied += 1;
            return Err("outside static set".into());
        }
        self.clients.push(client);
        assert_ne!(client.document, 0);
        match request {
            Request::Navigate => self.http_start(url),
            Request::Resource(page) => self.http_resource(url, page),
            Request::Fetch { document, anonymous, headers, body, range } => {
                assert!(!headers.is_empty() && (range.is_none() || body.is_none()));
                self.headers.push(headers);
                if let Some(range) = range {
                    return self.http_range(url, document, range, anonymous);
                }
                if anonymous {
                    if let Some(body) = body {
                        self.posts.push(body);
                    }
                    self.http_anonymous(url, document)
                } else if let Some(body) = body {
                    self.http_post(url, document, body)
                } else {
                    self.http_resource(url, document)
                }
            }
            Request::AnonymousPost(page, body) => {
                // This fixture grants POST only for /summary. A range
                // resource accepts GET and declines the preflight.
                if url != "https://static.example.net/summary" {
                    return Err("CORS preflight denied".into());
                }
                self.posts.push(body);
                self.http_anonymous(url, page)
            }
            Request::Post(page, body) => self.http_post(url, page, body),
            Request::Asset(page, group) => {
                assert_eq!(group, client.document);
                self.http_asset(url, page, group)
            }
            Request::ClassicScript { document, anonymous, max_bytes }
            | Request::LargeClassicScript { document, anonymous, max_bytes } => {
                assert!(max_bytes > orbita_web::HTTP_BODY_BYTES && max_bytes <= orbita_js::BUNDLE_BYTES);
                if anonymous {
                    self.http_anonymous(url, document)
                } else {
                    self.http_asset(url, document, client.document)
                }
            }
            Request::Anonymous(page) => self.http_anonymous(url, page),
            Request::Range(page, range, cors) => self.http_range(url, page, range, cors),
        }
    }
    fn http_start(&mut self, url: &str) -> Result<u64, String> {
        self.queue(url)
    }
    fn http_resource(&mut self, url: &str, page: &str) -> Result<u64, String> {
        assert!(
            page == BASE
                || page == "https://example.test/trails"
                || page == "https://example.test/air"
                || page.starts_with("https://example.test/catalog?edition=")
                || (page == "https://example.test/studio/3"
                    && url == "https://example.test/studio-ended")
                || (page == "https://example.test/routes/ridge"
                    && matches!(
                        url,
                        "https://example.test/arrived" | "https://example.test/pinned"
                    ))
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
    fn http_range(
        &mut self,
        url: &str,
        page: &str,
        range: orbita_web::ByteRange,
        anonymous: bool,
    ) -> Result<u64, String> {
        let ticket = if anonymous {
            self.http_anonymous(url, page)?
        } else {
            self.http_resource(url, page)?
        };
        self.ranges.insert(ticket, (range, anonymous));
        Ok(ticket)
    }
    fn http_post(&mut self, url: &str, page: &str, body: orbita_web::Post) -> Result<u64, String> {
        assert_eq!(page, BASE);
        assert!(url.starts_with("https://example.test/"));
        self.posts.push(body);
        self.queue(url)
    }
    fn http_poll(&mut self, ticket: u64) -> Result<HttpProgress, String> {
        if self
            .routes
            .get(&ticket)
            .is_some_and(|u| u.ends_with("/scripts/slow.js"))
            && !self.requests.iter().any(|u| u.ends_with("/unlock"))
        {
            return Ok(HttpProgress::Receiving {
                received: 0,
                total: None,
            });
        }
        let url = self.routes.remove(&ticket).expect("duplicate poll");
        #[cfg(feature = "web-timing")]
        if let Some(site) = &self.replay {
            return Ok(site.respond(url));
        }
        if url == BASE
            && let Some(page) = self.embedded
        {
            return Ok(HttpProgress::Complete {
                url,
                status: 200,
                content_type: "text/html".into(),
                wire_length: Some(page.len()),
                content_range: None,
                body: page.as_bytes().to_vec(),
            });
        }
        if let Some(site) = &self.site {
            let body = site.styles.get(&url).expect("unvalidated request").clone();
            return Ok(HttpProgress::Complete {
                url,
                status: 200,
                content_type: "text/css".into(),
                wire_length: Some(body.len()),
                content_range: None,
                body,
            });
        }
        if url.ends_with("/batch.mp4") {
            // An ISO free box crosses two bridge packets. The actual
            // initialization record and both media fragments are unmodified.
            let (body, _) = fragmented_movie(512 * 1024);
            return Ok(HttpProgress::Complete {
                url,
                status: 200,
                content_type: "video/mp4".into(),
                wire_length: Some(body.len()),
                content_range: None,
                body,
            });
        }
        if let Some((range, anonymous)) = self.ranges.remove(&ticket) {
            if url.ends_with("/reel.mp4") {
                assert!(!anonymous);
                let (data, edge) = ranged_movie();
                let (start, end) = if range
                    == orbita_web::ByteRange::parse(&alloc::format!("bytes=0-{}", edge - 1))
                        .unwrap()
                {
                    (0, edge)
                } else {
                    assert_eq!(
                        range,
                        orbita_web::ByteRange::parse(&alloc::format!("bytes={edge}-")).unwrap()
                    );
                    (edge, data.len())
                };
                let interval = alloc::format!("bytes {start}-{}/{}", end - 1, data.len());
                return Ok(HttpProgress::Complete {
                    url,
                    status: 206,
                    content_type: "video/mp4".into(),
                    wire_length: Some(end - start),
                    content_range: range.response(206, &interval),
                    body: data[start..end].to_vec(),
                });
            }
            let (raw, body) = if url.ends_with("/large.bin") {
                (
                    "bytes 65536-262143/524288",
                    (0..196608usize).map(|n| n as u8).collect::<Vec<_>>(),
                )
            } else if url.ends_with("/foreign.bin") {
                assert!(anonymous);
                ("bytes 5-7/8", b"air".to_vec())
            } else if url.ends_with("/word.txt") {
                let mut text = vec![b'x'; 32767];
                text.extend_from_slice("море".as_bytes());
                ("bytes 0-32774/32775", text)
            } else if url.ends_with("/missing.bin") {
                return Ok(HttpProgress::Complete {
                    url,
                    status: 416,
                    content_type: "text/plain".into(),
                    wire_length: Some(4),
                    content_range: range.response(416, "bytes */63"),
                    body: b"gone".to_vec(),
                });
            } else {
                panic!("unexpected interval {url}");
            };
            let meta = range.response(206, raw).unwrap();
            return Ok(HttpProgress::Complete {
                url,
                status: 206,
                content_type: "application/octet-stream".into(),
                wire_length: Some(body.len()),
                content_range: (!anonymous).then_some(meta),
                body,
            });
        }
        if !url.starts_with("https://example.test/") {
            let (mime, body) = match url.as_str() {
                "https://static.example.net/summary" => ("application/json", br#"{"ok":1}"# as &[u8]),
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
                        wire_length: None,
                        content_range: None,
                        url: "https://static.example.net/icon.png".into(),
                        status: 200,
                        content_type: "image/png".into(),
                        body: PNG.to_vec(),
                    });
                }
                _ => panic!("unexpected external resource {url}"),
            };
            return Ok(HttpProgress::Complete {
                wire_length: None,
                content_range: None,
                url,
                status: 200,
                content_type: mime.into(),
                body: body.to_vec(),
            });
        }
        let (mime,body)=match url.strip_prefix("https://example.test").unwrap(){
            "/assets/entry.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/webpack-5.114.3/entry.js") as &[u8]),
            "/assets/ridge.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/webpack-5.114.3/ridge.js") as &[u8]),
            "/online"|"/arrived"|"/pinned"|"/failed"=>("text/plain",b"ok" as &[u8]),
            "/unlock"=>("text/plain",b"ok" as &[u8]),
            "/scripts/timeout.js"=>return Err("timeout".into()),
            "/scripts/missing.js"=>return Ok(HttpProgress::Complete {
                url, status:404, content_type:"text/javascript".into(),
                wire_length:None, content_range:None, body:b"throw Error('not executable')".to_vec(),
            }),
            "/scripts/slow.js"=>("application/javascript",br#"window.line+='1';document.title=window.line;"# as &[u8]),
            "/scripts/second.js"=>("application/javascript",br#"window.line+='2';document.title=window.line;"# as &[u8]),
            "/scripts/unlock.js"=>("application/javascript",br#"window.line+='a';fetch('/unlock');"# as &[u8]),
            "/scripts/classic.js"=>("application/javascript",br#"onClassic(document.currentScript);"# as &[u8]),
            "/scripts/late.mjs"=>("text/javascript",br#"import {value} from './value.mjs'; const q=await fetch('/answer');window.ready=value+(await q.text())+(document.currentScript===null);"# as &[u8]),
            "/scripts/failure.mjs"=>("text/javascript",br#"throw Error('rejected module');"# as &[u8]),
            path if path == "/scripts/value.mjs" || path.starts_with("/scripts/value.mjs?part=") =>("text/javascript",br#"export const value='module:';"# as &[u8]),
            "/air.mjs"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/air.mjs") as &[u8]),
            "/modules/lit-html.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/lit-html-3.3.3/lit-html.js") as &[u8]),
            "/modules/lit-element.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/lit-element-4.2.2/lit-element.js") as &[u8]),
            "/modules/reactive-element.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/reactive-element-2.1.2/reactive-element.js") as &[u8]),
            "/modules/css-tag.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/reactive-element-2.1.2/css-tag.js") as &[u8]),
            "/observed/day-c"|"/observed/click"|"/observed/dusk-c"|"/observed/dusk-f"|"/observed/sea"=>("text/plain",b"ok" as &[u8]),
            "/guides/ui.css"=>return Ok(HttpProgress::Complete {
                wire_length: None,
                content_range: None,
                url:"https://example.test/assets/styles/trails.css".into(),status:200,content_type:"text/css".into(),
                body:include_bytes!("../../../../../scripts/fixtures/web/trails.css").to_vec(),
            }),
            "/guides/trails.mjs"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/trails.mjs") as &[u8]),
            "/guides/data/walks.mjs"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/trails-data.mjs") as &[u8]),
            "/vendor/lit-html.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/lit-html-3.3.3/lit-html.js") as &[u8]),
            "/notes/ridge.svg"|"/assets/art/ridge.svg"=>("image/svg+xml",include_bytes!("../../../../../scripts/fixtures/web/ridge.svg") as &[u8]),
            "/notes/private.svg"|"/notes/expired.svg"|"/assets/art/cove.svg"=>("image/svg+xml",include_bytes!("../../../../../scripts/fixtures/web/cove.svg") as &[u8]),
            "/catalog-done?edition=1"|"/catalog-done?edition=2"|"/guides/visit/ridge"|"/guides/visit/cove"=>("text/plain",b"ack" as &[u8]),
            "/regional.css"=>("text/css; charset=koi8-r",LEGACY_STYLE),
            "/district.css"=>("text/css",b"p{font-family:\xe4\xcf\xce}" as &[u8]),
            "/morning.js"=>("text/javascript",LEGACY_SCRIPT),
            "/morning.mjs"=>("text/javascript; charset=windows-1251",LEGACY_SCRIPT),
            "/boarding.css"=>return Ok(HttpProgress::Complete {
                wire_length: None,
                content_range: None,
                url:"https://example.test/styles/boarding.css".into(),status:200,content_type:"text/css".into(),
                body:include_bytes!("../../../../../scripts/fixtures/web/boarding.css").to_vec(),
            }),
            "/vendor/bootstrap.min.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/vendor/bootstrap-5.3.9/bootstrap.min.css") as &[u8]),
            "/styles/ports.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/ports.css") as &[u8]),
            "/layout/narrow"|"/layout/wide"|"/show/cedar"|"/show/south"=>("text/plain",b"ok" as &[u8]),
            "/storage-away"=>return Ok(HttpProgress::Complete {
                wire_length: None,
                content_range: None,
                url:"https://away.test/final".into(),status:200,content_type:"text/html".into(),
                body:b"<script>document.title=[localStorage.length,sessionStorage.length].join('/')</script>".to_vec(),
            }),
            "/storage-home"=>("text/html",b"<script>document.title=[localStorage.mode,sessionStorage.draft].join('/')</script>" as &[u8]),
            "/sound.wav"=>("audio/wav",include_bytes!("../video/fixtures/spiral.wav") as &[u8]),
            "/ru.vtt"=>("text/vtt; charset=utf-8", "WEBVTT\n\n00:00.000 --> 00:01.550\nРека &amp; песок".as_bytes()),
            "/en.vtt"=>("text/vtt",b"WEBVTT\n\n00:00.100 --> 00:02.020\nRiver &amp; sand" as &[u8]),
            "/fail.vtt"=>("text/html",b"WEBVTT\n\n00:00.000 --> 00:02.020\nNot a subtitle" as &[u8]),
            "/wrong.vtt"=>("text/vtt",b"<script>fetch('/no')</script>" as &[u8]),
            "/other.vtt"=>return Ok(HttpProgress::Complete {
                wire_length: None,
                content_range: None,
                url:"https://away.test/foreign.vtt".into(), status:200, content_type:"text/vtt".into(),
                body:b"WEBVTT\n\n00:00.000 --> 00:01.000\nForeign".to_vec(),
            }),
            "/chart.mp4"=>("video/mp4",include_bytes!("../video/fixtures/chart.mp4") as &[u8]),
            "/player.css"=>("text/css",include_bytes!("../../../../../scripts/fixtures/web/player.css") as &[u8]),
            "/segments.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/segments.js") as &[u8]),
            "/studio-buffering"|"/studio-floating"|"/studio-inline"=>("text/plain",b"ok" as &[u8]),
            "/picture.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/picture.js") as &[u8]),
            "/player.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/player.js") as &[u8]),
            "/emotion.js"=>("text/javascript",include_bytes!("../../../../../scripts/fixtures/web/vendor/emotion-css-11.13.5/emotion-css.umd.min.js") as &[u8]),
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
            "/fmp4/vp9/init-0.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/fmp4/vp9/init-0.m4s") as &[u8]),
            "/fmp4/vp9/part-0-1.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/fmp4/vp9/part-0-1.m4s") as &[u8]),
            "/fmp4/vp9/part-0-2.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/fmp4/vp9/part-0-2.m4s") as &[u8]),
            "/fmp4/av1/init-0.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/fmp4/av1/init-0.m4s") as &[u8]),
            "/fmp4/av1/part-0-1.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/fmp4/av1/part-0-1.m4s") as &[u8]),
            "/fmp4/av1/part-0-2.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/fmp4/av1/part-0-2.m4s") as &[u8]),
            "/hls/chart.m3u8"=>("application/vnd.apple.mpegurl",include_bytes!("../video/fixtures/hls/chart.m3u8") as &[u8]),
            "/webm/video-1"=>("video/webm",&include_bytes!("../video/fixtures/webm/paired-vp9.webm")[..4915]),
            "/webm/video-2"=>("video/webm",&include_bytes!("../video/fixtures/webm/paired-vp9.webm")[4915..]),
            "/webm/audio-1"=>("audio/webm",&include_bytes!("../video/fixtures/webm/paired-opus.webm")[..6610]),
            "/webm/audio-2"=>("audio/webm",&include_bytes!("../video/fixtures/webm/paired-opus.webm")[6610..]),
            "/webm/init"=>("video/webm",&include_bytes!("../video/fixtures/chart-vp9.webm")[..598]),
            "/webm/cluster-1"=>("video/webm",&include_bytes!("../video/fixtures/chart-vp9.webm")[598..11138]),
            "/webm/cluster-2"=>("video/webm",&include_bytes!("../video/fixtures/chart-vp9.webm")[11138..]),
            "/hls/init.mp4"=>("video/mp4",include_bytes!("../video/fixtures/hls/init.mp4") as &[u8]),
            "/hls/part0.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/hls/part0.m4s") as &[u8]),
            "/hls/part1.m4s"=>("video/iso.segment",include_bytes!("../video/fixtures/hls/part1.m4s") as &[u8]),
            "/temperature"=>("application/json",br#"{"readings":[1,2,3]}"# as &[u8]),
            "/answer"=>("text/plain","ok".as_bytes()),
            "/search?station=SEA&mode=Marine&level=16"=>("text/html","<title>Station</title>".as_bytes()),
            "/submit?query=north+%26+south"=>("text/html","<title>Saved</title>".as_bytes()),
            "/other"=>return Ok(HttpProgress::Complete{wire_length: None, content_range: None, url:"https://other.test/bad.js".into(),
                status:200,content_type:"text/javascript".into(),body:b"document.title='bad'".to_vec()}),
            v=>panic!("unexpected network route {v}"),
        };
        Ok(HttpProgress::Complete {
            wire_length: None,
            content_range: None,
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
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        if path == "/home/user/.browser-engine"
            && let Some(engine) = self.engine
        {
            return Ok(engine.as_bytes().to_vec());
        }
        Err(String::new())
    }
    fn start_window(
        &mut self,
        name: &str,
        _arg: Option<&str>,
        _reserved: u64,
    ) -> Option<Result<u32, String>> {
        assert_eq!(name, "browser");
        self.installed.then_some(Ok(88))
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

#[test]
fn secure_socket_in_real_realm_exchanges_text_bytes_and_clean_close_without_polling_scripts() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for width in [390, 960] {
        let mut tab = start(r#"<title>wait</title><script>
            const server = new URL("wss://example.test:443/live");
            const ws = new WebSocket(server, ["orbit"]);
            let seen = "";
            if (server.origin !== "wss://example.test" || ws.url !== server.href ||
                ws.readyState !== ws.CONNECTING || ws.binaryType!=="blob") throw Error("ctor");
            ws.binaryType = "arraybuffer";
            ws.addEventListener("open", () => {
                seen += ws.protocol + ws.readyState;
                ws.send("Привет");
                ws.send(new Uint8Array([7,1,3,9]).subarray(1,3));
                seen += "/" + ws.bufferedAmount;
            });
            ws.onmessage = e => {
                if (e.origin !== "wss://example.test" || e.target !== ws) throw Error("origin");
                if (typeof e.data === "string") seen += "/" + e.data;
                else {
                    if (!(e.data instanceof ArrayBuffer)) throw Error("binary");
                    seen += "/" + [...new Uint8Array(e.data)].join(".");
                    ws.close(3001, "done");
                }
            };
            ws.onclose = e => {
                document.title = [seen,ws.readyState,ws.bufferedAmount,e.code,e.reason,e.wasClean].join("/");
            };
        </script>"#);
        let mut sys=Broker::default();
        let mut ui=Ui::new();
        ui.touch=width==390;
        frame(&mut tab,&mut sys,&mut ui,width,None,false);
        drain(&mut tab,&mut sys);
        assert_eq!(tab.session.fault,None);
        assert_eq!(tab.session.errors,0);
        assert_eq!(sys.socket_calls,[r#"wss://example.test/live ["orbit"]"#]);
        assert!(!tab.is_loading());
        assert!(!tab.poll(&mut sys));
        use orbita_web::socket::Event;
        sys.socket_events.extend([Event::Open("orbit".into()),Event::Text("hi".into()),
            Event::Binary(alloc::vec![0,255,11])]);
        drain(&mut tab,&mut sys);
        assert_eq!(tab.session.fault,None);
        assert_eq!(tab.session.errors,0);
        assert_eq!(sys.socket_calls[1..],["text:Привет","binary:[1, 3]","close:Some(3001):done"]);
        assert_eq!(tab.document.title,"orbit1/14/hi/0.255.11/3/0/3001/done/true");
        assert!(sys.requests.is_empty());
        assert!(!sys.socket_closed);
        assert!(!tab.is_loading());
    }
}

#[test]
fn secure_socket_aborts_on_navigation_and_reports_denial_without_dialing() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(r#"<title>wait</title><script>
        let rejected=0;
        for(const url of ["ws://example.test", "wss://example.test/#anchor"])
            try{ new WebSocket(url); }catch{ rejected++; }
        try{ new WebSocket("/test",["same","same"]); }catch{ rejected++; }
        let denied=new WebSocket("wss://localhost/x");
        denied.onerror=()=>rejected++;
        denied.onclose=e=>document.title=[e.code,rejected,e.wasClean].join("/");
        const quiet=new WebSocket("/listen");
    </script>"#);
    let mut sys=Broker::default();
    drain(&mut tab,&mut sys);
    assert_eq!(tab.session.fault,None);
    assert_eq!(tab.session.errors,0);
    assert_eq!(tab.document.title,"1006/4/false");
    assert_eq!(sys.socket_calls,["wss://example.test/listen []"]);
    assert!(!tab.is_loading());
    tab.navigate("https://example.test/next",&mut sys);
    assert!(sys.socket_closed);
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
        let changed = tab.poll(sys);
        // The first draw of a page with linked sheets shows loading
        // progress only. Present once on release, as the shell does, before
        // consuming more script work in this network-draining test loop.
        if let Some((slot, epoch, width, touch)) = sys.waiting_frame
            && (tab.slot, tab.epoch) == (slot, epoch)
            && !tab.session.hidden
            && !tab.awaiting_page()
        {
            sys.waiting_frame = None;
            let mut ui = Ui::new();
            ui.now = tab.session.now as f64 / 1000.;
            ui.touch = touch;
            frame(tab, sys, &mut ui, width, None, false);
            continue;
        }
        if !changed {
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
    frame_with_text(tab, sys, ui, width, mouse, button, "");
}

fn frame_with_text(
    tab: &mut Tab,
    sys: &mut Broker,
    ui: &mut Ui,
    width: u32,
    mouse: Option<Vec2>,
    button: bool,
    text: &str,
) {
    if tab.resources.waiting_for_styles() {
        sys.waiting_frame = Some((tab.slot, tab.epoch, width, ui.touch));
    } else if sys.waiting_frame.is_some_and(|f| f.0 == tab.slot) {
        sys.waiting_frame = None;
    }
    let input = FrameInput {
        text: text.into(),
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
fn clicking_a_nested_span_toggles_a_disclosure_without_fetch_or_navigation() {
    let mut tab = start(
        r#"<details><summary id="title"><span>View data</span></summary><p>Private caption</p></details>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = true;
    let visible = |tab: &Tab| tab.document.spans.iter().any(|s| s.content == "Private caption");
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    assert!(!visible(&tab));
    for open in [true, false] {
        let title = button(&tab, &ui, "title");
        click(&mut tab, &mut sys, &mut ui, 390, Vec2::new(title.x+12., title.center().y));
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        assert_eq!(visible(&tab),open);
        assert_eq!(tab.url(), BASE);
        assert!(sys.requests.is_empty());
    }
}

#[test]
fn first_visible_layout_uses_linked_styles_before_scripts_measure_it() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<link rel="stylesheet" href="/style.css"><button id="run">Test</button>
           <script>document.title=String(document.querySelector('#run').getBoundingClientRect().width)</script>"#,
    );
    let mut ui = Ui::new();
    ui.touch = true;
    for _ in 0..2 {
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        assert!(tab.awaiting_page());
        assert!(tab.layout.boxes.is_empty());
        assert!(tab.poll(&mut sys));
    }
    assert!(!tab.awaiting_page());
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    assert_eq!(button(&tab, &ui, "run").w, 159.);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.document.title, "159");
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
    assert_eq!(sys.routes.len(), 4);
    t.navigate(location::HOME, &mut sys);
    assert!(sys.routes.is_empty());
    assert_eq!(sys.cancelled.len(), 4);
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
fn play_shortcut_targets_only_the_visible_native_video() {
    use crate::input::{Key, KeyEvent, Modifiers};
    let mut sys = Broker::default();
    let mut tab = start(
        "<a href=/never><video src=/test.mov style='width:336px;height:224px;display:block'></video></a>",
    );
    let mut ui = Ui::new();
    ui.look.animations = false;
    frame(&mut tab, &mut sys, &mut ui, 960, None, false);
    drain(&mut tab, &mut sys);
    frame(&mut tab, &mut sys, &mut ui, 960, None, false);
    let key = tab.resources.loaded_movie().unwrap().0;
    assert!(matches!(tab.play_target(), Some(media::PlayTarget::Movie(id)) if id == key));
    tab.session.hidden = true;
    assert!(!tab.play_visible_video());
    tab.session.hidden = false;
    tab.resources.visible_video = Some(key.wrapping_add(1));
    assert!(!tab.play_visible_video());
    tab.resources.visible_video = Some(key);
    let mut press = |tab: &mut Tab, focused, alt| {
        ui.begin(&FrameInput {
            time: ui.now + 0.1,
            width: 960,
            height: 750,
            scale: 1.,
            keys: vec![KeyEvent {
                key: Key::Char('u'),
                down: true,
                mods: Modifiers { ctrl: true, shift: true, alt, ..Default::default() },
            }],
            ..Default::default()
        });
        tab.ui(
            &mut AppCx {
                ui: &mut ui,
                sys: &mut sys,
                settings: &mut Settings::default(),
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused,
                wid: 12,
            },
            Rect::new(0., 0., 960., 750.),
        );
        ui.end();
    };
    press(&mut tab, false, false);
    press(&mut tab, true, true);
    assert!(!tab.resources.loaded_movie().unwrap().2.playing());
    press(&mut tab, true, false);
    assert!(!tab.play_visible_video());
    let clip = tab.resources.loaded_movie().unwrap().2;
    assert!(clip.playing() && clip.muted());
    assert!(tab.pending.is_none() && tab.url() == BASE);
    assert_eq!(sys.requests, ["https://example.test/test.mov"]);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn play_shortcut_uses_the_native_live_button_once() {
    let mut tab = start("<video controls src=/hls/live.m3u8 style='width:336px;height:224px;display:block'></video>");
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.look.animations = false;
    frame(&mut tab, &mut sys, &mut ui, 960, None, false);
    drain(&mut tab, &mut sys);
    frame(&mut tab, &mut sys, &mut ui, 960, None, false);
    let key = tab.resources.live_key().unwrap();
    assert!(matches!(tab.play_target(), Some(media::PlayTarget::Live(id)) if id == key));
    assert!(tab.play_visible_video());
    assert!(!tab.play_visible_video());
    assert_eq!(tab.resources.live_poster(key), Some(true));
    for _ in 0..20 {
        tab.session.now += 130;
        tab.poll(&mut sys);
        if tab.resources.loaded_movie().is_some() {
            break;
        }
    }
    let clip = tab.resources.loaded_movie().unwrap().2;
    assert!(clip.playing() && clip.muted() && clip.live());
    assert_eq!(sys.requests.len(), 3);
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
fn fetch_binary_post_snapshots_a_view_before_mutation_and_delivers_blob_bytes() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = r#"<script>
        async function check() {
            const url="https://static.example.net/summary";
            const data=new Uint8Array([22,0,255,128,9]);
            const request=new Request(url,{method:"POST",body:new DataView(data.buffer,1,3)});
            const copy=request.clone();
            data.fill(17);
            const read=await copy.bytes();
            read[1]=5;
            const first=await fetch(request);
            const xhr=new XMLHttpRequest();
            xhr.open("POST",url);
            xhr.onload=()=>document.title=[first.type,read[2],request.bodyUsed,xhr.status].join("/");
            xhr.send(new Blob([data.subarray(1,3)],{type:"application/x-protobuf"}));
        }
        check().catch(()=>document.title="refused");
    </script>"#;
    let mut tab = secure_page(html, true);
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "cors/128/true/200");
    assert_eq!(sys.posts.len(), 2);
    assert_eq!(sys.posts[0].bytes(), &[0, 255, 128]);
    assert_eq!(sys.posts[0].declared_type(), None);
    assert_eq!(sys.posts[1].bytes(), &[17, 17]);
    assert_eq!(sys.posts[1].declared_type(), Some("application/x-protobuf"));
}

#[test]
fn only_external_anonymous_post_reaches_the_preflight_port() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = r#"<script>
        async function check() {
            const url="https://static.example.net/summary";
            const request={method:"POST",body:"{}",headers:{"Content-Type":"application/json"}};
            let denied=0;
            for (const [endpoint,options] of [
                [url,{mode:"same-origin"}],
                [url,{credentials:"include"}],
                [url,{headers:{Authorization:"private"}}],
                ["http://static.example.net/summary",{}],
                ["https://127.0.0.1/data",{}],
                ["https://files.internal/data",{}],
                ["https://static.example.net:8443/summary",{}]
            ]) {
                try {await fetch(endpoint,{...request,...options})} catch {denied++}
            }
            try {
                const reply=await fetch(url,request);
                const json=await reply.json();
                document.title=[denied,reply.type,json.ok].join("/");
            } catch {document.title=denied+"/refused"}
        }
        check();
    </script>"#;
    for (external, expected) in [(true, "7/cors/1"), (false, "7/refused")] {
        let mut tab = secure_page(html, external);
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, expected);
        assert_eq!(sys.posts.len(), usize::from(external));
        assert_eq!(sys.requests.len(), usize::from(external));
        if external {
            assert_eq!(sys.posts[0].bytes(), b"{}");
            assert_eq!(sys.posts[0].content_type(), "application/json");
        }
    }
}

#[cfg(feature = "web-request-profile")]
#[test]
fn first_header_and_post_outcomes_follow_the_real_queue() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = r#"<script>
        async function check() {
            const url="https://static.example.net/summary";
            const denied=[];
            for (const key of ["X-Session-ID","Authorization","X-Device-UUID","X-Private"]) {
                try {await fetch(url,{headers:{[key]:"private"}})} catch {denied.push(1)}
            }
            const headers=new Headers();
            headers.append("Cache-Control","no-cache");
            headers.append("cache-control","No-Store");
            headers.set("Accept-Language","de;Q=0., fr-QC;q=1.");
            let successes=0;
            for (let i=0;i<3;i++) {
                const reply=await fetch(url,{method:"POST",body:"{}",headers});
                successes+=(await reply.json()).ok;
            }
            const get=await (await fetch(url)).json();
            // This fixture declines the preflight at any other URL.
            try {await fetch("https://static.example.net/no",{method:"POST",body:"{}"})}
            catch {denied.push(1)}
            document.title=[denied.length,successes,get.ok].join("/");
        }
        check();
    </script>"#;
    let mut tab = secure_page(html, true);
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    for _ in 0..2 {
        tab.resources.trace_media(&sys, tab.epoch);
    }
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "5/3/1");
    assert_eq!(sys.posts.len(), 3);
    assert_eq!(sys.headers.len(), 3);
    for fields in &sys.headers {
        assert_eq!(fields.get("cache-control"), Some("no-cache, No-Store"));
        assert_eq!(fields.language(true), Some("fr"));
    }
    assert_eq!(*sys.first_headers.borrow(), [69]);
    assert_eq!(sys.post_outcomes.borrow().last(), Some(&[3, 0, 0, 0, 1]));
}

#[test]
fn cors_fetch_sends_only_current_page_ids_with_an_explicit_permission() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = r#"<script>
        async function check() {
            const url="https://static.example.net/summary";
            const h=new Headers({"Client-Session-ID":"visit.1", "X-Device-ID":"tab_1"});
            h.set("Device-ID","page-1");
            let denied=0;
            for (const v of ["a,b", "a b", "z".repeat(129)]) {
                try {await fetch(url,{headers:{"Device-ID":v}})} catch {denied++}
            }
            try {
                const first=fetch(url,{method:"POST",body:"{}",headers:h});
                h.set("X-Device-ID","tab_2");
                h.delete("Client-Session-ID");
                h.delete("Device-ID");
                const reply=await first;
                const last=await fetch(url,{headers:h});
                document.title=[denied,reply.type,(await last.json()).ok].join("/");
            } catch {document.title=denied+"/refused"}
        }
        check();
    </script>"#;
    for (external, expected) in [(true, "3/cors/1"), (false, "3/refused")] {
        let mut tab = secure_page(html, external);
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, expected);
        assert_eq!(sys.headers.len(), if external { 2 } else { 0 });
        if external {
            assert_eq!(sys.headers[0].get("client-session-id"), Some("visit.1"));
            assert_eq!(sys.headers[0].get("device-id"), Some("page-1"));
            assert_eq!(sys.headers[0].get("x-device-id"), Some("tab_1"));
            assert_eq!(sys.headers[1].get("x-device-id"), Some("tab_2"));
            assert_eq!(sys.headers[1].iter().count(), 1);
        }
    }
}

#[test]
fn cors_fetch_explicit_tokens_respect_permissions_and_do_not_leak_between_requests() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = r#"<script>
        async function check() {
            const url="https://static.example.net/summary";
            let denied=0;
            for(const value of ["Bearer", "Bearer a b", "Basic demo", "Bearer a=b", "Bearer "+"x".repeat(745)]) {
                const request=new Request(url,{method:"POST",body:"{}",headers:{Authorization:value}});
                try {await fetch(request)} catch {if(!request.bodyUsed)denied++}
            }
            try {
                const headers=new Headers({Authorization:"Bearer page-value"});
                const first=fetch(url,{headers});
                headers.set("Authorization","OAuth next-value");
                const reply=await first;
                const next=await fetch(url,{method:"POST",body:"{}",headers});
                headers.delete("Authorization");
                headers.set("Client-Id","plain");
                const last=await fetch(url,{headers});
                document.title=[denied,reply.type,(await next.json()).ok,(await last.json()).ok].join("/");
            } catch {document.title=denied+"/refused"}
        }
        check();
    </script>"#;
    for (external, expected) in [(true, "5/cors/1/1"), (false, "5/refused")] {
        let mut tab = secure_page(html, external);
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, expected);
        assert_eq!(sys.requests.len(), if external { 3 } else { 0 });
        assert_eq!(sys.headers.len(), sys.requests.len());
        if external {
            assert_eq!(sys.headers[0].get("authorization"), Some("Bearer page-value"));
            assert_eq!(sys.headers[1].get("authorization"), Some("OAuth next-value"));
            assert_eq!(sys.headers[2].get("authorization"), None);
            assert_eq!(sys.headers[2].get("client-id"), Some("plain"));
        }
    }
}

#[test]
fn cors_fetch_fields_follow_permissions_for_fetch_clone_and_xhr() {
    let _slot = JS_SLOT.lock().unwrap();
    let html = r#"<script>
        async function check() {
            const url="https://static.example.net/summary";
            const headers={"Accept":"application/json","Client-Id":"app.1","Accept-Language":"fr-CA"};
            let denied=0;
            for(const options of [
                {mode:"same-origin",headers}, {credentials:"include",headers},
                ...["Origin","Cookie","Authorization","Host","Sec-Fetch-Site",
                    "X-Device-UUID","X-Session-Id","X-Api-Key"].map(key=>({
                        headers:{...headers,[key]:"blocked"}
                    })),
            ]) {
                try {await fetch(url,options)} catch {denied++}
            }
            const reply=[];
            try {
                const first=await fetch(url,{headers});
                reply.push(first.type,(await first.json()).ok);
                const request=new Request(url,{method:"POST",body:"{}",
                    headers:{...headers,"Content-Type":"application/json"}});
                const copy=request.clone();
                copy.headers.set("Client-Id","app.2");
                const second=await fetch(copy);
                reply.push((await second.json()).ok,copy.bodyUsed,!request.bodyUsed);
                const xhr=new XMLHttpRequest();
                xhr.open("POST",url);
                xhr.setRequestHeader("X-Client-Version","2.0");
                xhr.responseType="json";
                await new Promise((ok,fail)=>{xhr.onload=ok;xhr.onerror=fail;xhr.send("third")});
                reply.push(xhr.response.ok);
            } catch {reply.push("refused")}
            document.title=[denied,...reply].join("/");
        }
        check();
    </script>"#;
    for (external, expected) in [(true, "10/cors/1/1/true/true/1"), (false, "10/refused")] {
        let mut tab = secure_page(html, external);
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, expected);
        assert_eq!(sys.requests.len(), if external { 3 } else { 0 });
        assert_eq!(sys.headers.len(), sys.requests.len());
        assert_eq!(sys.posts.len(), if external { 2 } else { 0 });
        if external {
            assert_eq!(sys.headers[0].get("client-id"), Some("app.1"));
            assert_eq!(sys.headers[0].get("accept"), Some("application/json"));
            assert_eq!(sys.headers[0].get("accept-language"), Some("fr-CA"));
            assert_eq!(sys.headers[1].get("client-id"), Some("app.2"));
            assert_eq!(sys.headers[2].get("x-client-version"), Some("2.0"));
            assert_eq!(sys.posts[0].bytes(), b"{}");
            assert_eq!(sys.posts[0].content_type(), "application/json");
            assert_eq!(sys.posts[1].bytes(), b"third");
        }
    }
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
            headers: None,
            range: None,
            cors: false,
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
    for slots in [2, 6] {
        let mut sys = Broker {
            resource_slots: Some(slots),
            ..Default::default()
        };
        let mut tab = start(HTML);
        assert!(tab.poll(&mut sys));
        let in_flight = slots.min(4);
        assert_eq!(sys.routes.len(), in_flight);
        tab.apply_preferences(profile::Preferences {
            scripts: false,
            images: false,
            ..tab.prefs
        });
        drain(&mut tab, &mut sys);
        sys.cancelled.sort_unstable();
        if slots == 2 {
            assert_eq!(sys.cancelled, ["https://example.test/script.js"]);
        } else {
            assert_eq!(sys.cancelled, [
                "https://example.test/mark.png",
                "https://example.test/script.js",
                "https://example.test/test.mov",
            ]);
        }
        assert_eq!(sys.requests.len(), in_flight);
        assert_eq!(tab.document.styles.len(), 1);
        assert!(tab.resources.surfaces.is_empty());
        assert!(!tab.session.enabled);
    }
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
                headers: None,
                range: None,
                cors: false,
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
        (
            include_bytes!("../video/fixtures/chart-av1.webm") as &[u8],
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
fn standalone_vp8_primes_only_foreground_views_on_workers() {
    let body = include_bytes!("../video/fixtures/chart-vp8.webm");
    for hidden in [false, true] {
        let mut sys = Broker::default();
        let mut tab = Tab::blank(9);
        tab.session.hidden = hidden;
        tab.history[0] = "https://example.test/movie.webm".into();
        tab.accept(body.to_vec(), "video/webm").unwrap();
        drain(&mut tab, &mut sys);
        let Some((_, _, clip)) = tab.resources.loaded_movie() else {
            panic!("expected a direct VP8 view");
        };
        assert_eq!(clip.has_picture(), !hidden);
        assert!(clip.presented_frame().is_none());
        assert!(clip.muted() && !clip.playing());
        assert_eq!(clip.position(), 0.);
        assert_eq!(sys.workers, 1);
        assert!(sys.requests.is_empty());
    }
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
    plyr_video(None, false);
}

#[test]
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
fn plyr_deferred_overlay_restores_the_same_inline_movie_and_controls() {
    plyr_video(None, true);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_plyr_controls_follow_separate_audio_video_appends() {
    plyr_video(Some("paired"), false);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_plyr_plays_fmp4_vp9_and_av1_with_separate_aac() {
    for mode in ["fmp4-vp9", "fmp4-av1"] {
        plyr_video(Some(mode), false);
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_plyr_controls_follow_interleaved_fragments_and_split_headers() {
    plyr_video(Some("muxed"), false);
}

fn ranged_movie() -> (Vec<u8>, usize) {
    fragmented_movie(40960)
}

fn fragmented_movie(pad: u32) -> (Vec<u8>, usize) {
    let mut data = include_bytes!("../video/fixtures/hls/init.mp4").to_vec();
    let end = data.len() + pad as usize;
    data.extend_from_slice(&pad.to_be_bytes());
    data.extend_from_slice(b"free");
    data.resize(end, 0);
    data.extend_from_slice(include_bytes!("../video/fixtures/hls/part0.m4s"));
    let edge = data.len();
    data.extend_from_slice(include_bytes!("../video/fixtures/hls/part1.m4s"));
    (data, edge)
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_plyr_controls_follow_two_ranges_from_one_movie() {
    plyr_video(Some("ranged"), false);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_plyr_controls_follow_split_webm_clusters() {
    plyr_video(Some("webm"), false);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_plyr_keeps_separate_vp9_and_opus_tracks_synchronized() {
    plyr_video(Some("webm-paired"), false);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
fn plyr_video(tracks: Option<&str>, pip: bool) {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = if let Some(mode) = tracks {
        let mut html = include_str!("../../../../../scripts/fixtures/web/segments.html")
            .replace("muxed", mode);
        if mode == "ranged" {
            let (movie, edge) = ranged_movie();
            html = html.replace(
                "data-tracks=",
                &alloc::format!(
                    "data-edge=\"{edge}\" data-total=\"{}\" data-tracks=",
                    movie.len()
                ),
            );
        }
        start(&html)
    } else {
        let html = include_str!("../../../../../scripts/fixtures/web/player.html");
        if pip {
            start(&html.replace(
                "</head>",
                r#"<script src="/picture.js" defer></script></head>"#,
            ))
        } else {
            start(html)
        }
    };
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    drain(&mut t, &mut sys);
    assert_eq!(t.session.fault, None, "{:?}", sys.requests);
    assert_eq!(t.session.errors, 0, "{:?}", sys.requests);
    assert!(
        sys.requests.last().unwrap().ends_with("/studio-ready"),
        "{} {:?} {:?}",
        t.document.title,
        t.resources.failures,
        sys.requests
    );
    if let Some(mode) = tracks {
        let first = sys
            .requests
            .iter()
            .position(|url| url.ends_with("/studio-buffering"))
            .unwrap();
        let last = sys
            .requests
            .iter()
            .rposition(|url| {
                url.ends_with(match mode {
                    "paired" | "fmp4-vp9" | "fmp4-av1" => "/dash/part-1-3.m4s",
                    "ranged" => "/reel.mp4",
                    "webm" => "/webm/cluster-2",
                    "webm-paired" => "/webm/video-2",
                    _ => "/hls/part1.m4s",
                })
            })
            .unwrap();
        assert!(first < last);
        if let Some(codec) = mode.strip_prefix("fmp4-") {
            let early = alloc::format!("/fmp4/{codec}/part-0-1.m4s");
            let late = alloc::format!("/fmp4/{codec}/part-0-2.m4s");
            assert!(sys.requests[..first].iter().any(|u| u.ends_with(&early)));
            assert!(sys.requests[first + 1..].iter().any(|u| u.ends_with(&late)));
        }
        if mode == "webm-paired" {
            for track in ["video", "audio"] {
                let early = alloc::format!("/webm/{track}-1");
                let late = alloc::format!("/webm/{track}-2");
                assert!(sys.requests[..first].iter().any(|u| u.ends_with(&early)));
                assert!(sys.requests[first + 1..].iter().any(|u| u.ends_with(&late)));
            }
        }
        if mode == "ranged" {
            assert_eq!(
                sys.requests[..first]
                    .iter()
                    .filter(|u| u.ends_with("/reel.mp4"))
                    .count(),
                1
            );
            assert_eq!(
                sys.requests
                    .iter()
                    .filter(|u| u.ends_with("/reel.mp4"))
                    .count(),
                2
            );
            assert!(sys.ranges.is_empty());
        }
        assert!(
            sys.requests
                .iter()
                .all(|url| url.starts_with("https://example.test/"))
        );
        let (_, url, clip) = t.resources.loaded_movie().unwrap();
        assert!(url.starts_with("blob:https://example.test/"));
        assert!(clip.has_audio() && !clip.loading());
        assert_eq!(clip.buffered(), 2.);
        assert_eq!(clip.duration(), 2.);
    }
    let (_, _, movie) = t.resources.loaded_movie().unwrap();
    assert!(movie.muted() && !movie.playing());
    assert_eq!(movie.volume(), 75);
    let controls = [
        ("mid", 390, "/studio-floating"),
        ("sound", 390, "/studio-sound"),
        ("mid", 800, "/studio-seek"),
        ("toggle", 390, "/studio-playing"),
    ];
    for (id, width, signal) in controls.into_iter().skip(usize::from(!pip)) {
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
        if signal == "/studio-floating" {
            assert!(t.pip_node().is_some());
            assert!(t.request_pip(None));
            frame(&mut t, &mut sys, &mut ui, width, None, false);
            drain(&mut t, &mut sys);
            assert!(t.pip_node().is_none());
            assert!(
                sys.requests.last().unwrap().ends_with("/studio-inline"),
                "{:?}",
                sys.requests
            );
        }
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
    let expected = match tracks {
        None if pip => 12,
        None => 9,
        Some("paired" | "fmp4-vp9" | "fmp4-av1") => 17,
        Some("ranged") => 12,
        Some("webm-paired") => 14,
        _ => 13,
    };
    assert_eq!(sys.requests.len(), expected, "{:?}", sys.requests);
    assert!(sys.requests.last().unwrap().ends_with("/studio-ended"));
}

#[test]
fn video_quality_reaches_a_click_without_a_callback_or_idle_wakeups() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<button id="read">Read</button><video id="v" src="/test.mov" muted></video>
        <script>
        document.querySelector("button").onclick=()=>{
            const v=document.getElementById("v");
            const q=v.getVideoPlaybackQuality();
            if(q.creationTime!==performance.now()) throw Error("stale timestamp");
            v.removeAttribute("src");
            const reset=v.getVideoPlaybackQuality();
            document.title=[q.totalVideoFrames,q.droppedVideoFrames,reset.totalVideoFrames].join("/");
        };
        </script>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    drain(&mut tab, &mut sys);
    for _ in 0..4 {
        frame(&mut tab, &mut sys, &mut ui, 800, None, false);
        drain(&mut tab, &mut sys);
    }
    assert_eq!(tab.resources.loaded_movie().unwrap().2.playback_quality(), (1, 0));
    let before = sys.workers;
    for _ in 0..120 {
        tab.session.now += 16;
        assert!(!tab.poll(&mut sys));
    }
    assert_eq!(sys.workers, before);
    let point = button(&tab, &ui, "read").center();
    click(&mut tab, &mut sys, &mut ui, 800, point);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "1/0/0");
}

#[test]
fn video_callbacks_observe_only_new_submitted_pictures_and_quarter_speeds() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<video id="preview" src="/test.mov" muted controls></video>
        <script>
        const v=document.getElementById("preview");
        const fail=()=>{throw Error("cancelled callback")};
        const initial=v.getVideoPlaybackQuality();
        if(!(initial instanceof VideoPlaybackQuality) || initial.totalVideoFrames ||
           initial.droppedVideoFrames || initial.corruptedVideoFrames ||
           initial.creationTime!==performance.now()) throw Error("initial quality");
        v.onloadedmetadata=()=>{
            for (const rate of [0.25,0.5,0.75,1,1.25,1.5,1.75,2]) {
                v.playbackRate=rate;
                if (v.playbackRate!==rate) throw Error("rate");
            }
            for (const bad of [NaN,0,-1,1.1,2.25]) {
                try {v.playbackRate=bad;throw Error("accepted bad rate")}
                catch(e) {if(e.name!=="NotSupportedError") throw e}
            }
            if(v.preservesPitch!==true) throw Error("pitch default");
            v.playbackRate=1.25;
            v.preservesPitch=false;
            v.cancelVideoFrameCallback(v.requestVideoFrameCallback(fail));
            v.requestVideoFrameCallback((now,a)=>{
                if (v.preservesPitch!==false || a.presentedFrames!==1 || a.mediaTime!==0 ||
                    a.width!==v.videoWidth || a.height!==v.videoHeight ||
                    a.presentationTime>now || a.expectedDisplayTime<a.presentationTime)
                    throw Error("first metadata");
                const q=v.getVideoPlaybackQuality();
                if(q.creationTime!==now || q.totalVideoFrames!==1 || q.droppedVideoFrames!==0 ||
                   !Object.isFrozen(q) || initial.totalVideoFrames!==0) throw Error("first quality");
                v.cancelVideoFrameCallback(later);
                document.title="first";
                v.requestVideoFrameCallback((then,b)=>{
                    if (then<now || b.presentedFrames!==2 ||
                        Math.abs(b.mediaTime-2/12)>0.000001)
                        throw Error("seek should report the frame PTS");
                    const next=v.getVideoPlaybackQuality();
                    if(next.creationTime!==then || next.totalVideoFrames!==2 ||
                       next.droppedVideoFrames!==0 || q.totalVideoFrames!==1)
                        throw Error("seeking is not a drop");
                    v.preservesPitch=true;
                    document.title="second";
                });
            });
            const later=v.requestVideoFrameCallback(fail);
        };
        </script>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.resources.loaded_movie().unwrap().2.rate(), 1.25);
    assert!(!tab.resources.loaded_movie().unwrap().2.preserves_pitch());
    for _ in 0..4 {
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        drain(&mut tab, &mut sys);
    }
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "first");
    let before = sys.workers;
    for _ in 0..120 {
        tab.session.now += 16;
        assert!(!tab.poll(&mut sys));
    }
    assert_eq!(sys.workers, before);
    let Some(resources::Surface::Movie(clip)) = tab.resources.surfaces.values_mut().next() else {
        panic!("no video");
    };
    clip.seek(0.2);
    for _ in 0..4 {
        frame(&mut tab, &mut sys, &mut ui, 800, None, false);
        drain(&mut tab, &mut sys);
    }
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "second");
    assert!(tab.resources.loaded_movie().unwrap().2.preserves_pitch());
    assert_eq!(sys.requests, ["https://example.test/test.mov"]);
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
      sound.preservesPitch=false;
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
    assert!(!clip.preserves_pitch());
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
                if ui.touch && ui.views.browser.bottom {
                    let bottom = ui.screen().bottom() - ui.views.browser.phone_height;
                    assert!((target.bottom() + 18. - bottom).abs() <= 1., "{target:?}");
                }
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
fn ten_pages_resume_the_original_closures_without_replay_or_background_timers() {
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
    for i in 0..10 {
        if i > 0 {
            switch(&mut app, &mut ui, &mut sys, TabAction::New);
        }
        let mut tab = start(&alloc::format!(
            r#"<title>Open</title><script>
            let changes=0;
            const marker=new Uint8Array(220000);
            marker[170000]={i};
            if ({i}===0) fetch('/answer');
            document.addEventListener("visibilitychange",()=>{{
                document.title='tab '+marker[170000]+' '+(++changes)+' '+document.visibilityState;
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
    assert_eq!(app.tabs.iter().filter(|t| t.session.asleep()).count(), 7);
    assert!(app.tabs[0].document.boxes.is_empty());
    let workers = sys.workers;
    for (i, tab) in app.tabs.iter_mut().take(9).enumerate() {
        assert_eq!(tab.document.title, alloc::format!("tab {i} 1 hidden"));
        tab.session.now += 150;
        assert!(!tab.session.timed());
    }
    assert!(!app.poll(&mut sys));
    assert_eq!(sys.workers, workers);
    switch(&mut app, &mut ui, &mut sys, TabAction::Show(0));
    settle(&mut app, &mut sys);
    assert_eq!(app.tabs[0].document.title, "tab 0 2 visible/awake");
    assert!(!app.tabs[0].session.asleep());
    assert_eq!(app.tabs[9].document.title, "tab 9 1 hidden");
    switch(&mut app, &mut ui, &mut sys, TabAction::Overview);
    settle(&mut app, &mut sys);
    assert_eq!(app.tabs[0].document.title, "tab 0 3 hidden");
    assert!(app.tabs[2].session.asleep());
    let sleeping = app.tabs.iter().filter(|t| t.session.asleep()).count();
    switch(&mut app, &mut ui, &mut sys, TabAction::Close(2));
    settle(&mut app, &mut sys);
    assert_eq!(app.tabs.len(), 9);
    assert_eq!(
        app.tabs.iter().filter(|t| t.session.asleep()).count(),
        sleeping - 1
    );
    switch(&mut app, &mut ui, &mut sys, TabAction::Show(2));
    settle(&mut app, &mut sys);
    assert_eq!(app.tabs[2].document.title, "tab 3 2 visible/awake");
    assert!(!app.tabs[2].session.asleep());
    assert_eq!(sys.requests, ["https://example.test/answer"]);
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
    assert_eq!(tab.session.fault, None);
    assert_eq!(sys.script_origins, [""]);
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
            const streamed=await new Response(blob.stream()).arrayBuffer();
            check(new Uint8Array(streamed).join()==="0,255,1,128,65","blob stream");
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

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_pairs_video_with_early_audio_or_audio_after_its_init() {
    use base64ct::{Base64, Encoding};

    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let test = include_str!("script/tests/media_source_tracks.js");
    for (webm, mp4_opus) in [(true, false), (false, false), (false, true)] {
        let (picture, sound, header) = if webm {
            let picture = include_bytes!("../video/fixtures/webm/paired-vp9.webm");
            let sound = include_bytes!("../video/fixtures/webm/paired-opus.webm");
            let init = picture
                .windows(4)
                .position(|s| s == [0x1f, 0x43, 0xb6, 0x75])
                .unwrap();
            (picture.to_vec(), sound.to_vec(), init)
        } else if mp4_opus {
            let init = include_bytes!("../video/fixtures/fmp4/vp9/init-0.m4s");
            let picture = [
                init.as_slice(),
                include_bytes!("../video/fixtures/fmp4/vp9/part-0-1.m4s"),
                include_bytes!("../video/fixtures/fmp4/vp9/part-0-2.m4s"),
            ]
            .concat();
            let sound = crate::apps::video::MediaSource::opus_fixture();
            (picture, sound, init.len())
        } else {
            let init = include_bytes!("../video/fixtures/dash/init-0.m4s");
            let picture = [
                init.as_slice(),
                include_bytes!("../video/fixtures/dash/part-0-1.m4s"),
                include_bytes!("../video/fixtures/dash/part-0-2.m4s"),
            ]
            .concat();
            let sound = [
                include_bytes!("../video/fixtures/dash/init-1.m4s").as_slice(),
                include_bytes!("../video/fixtures/dash/part-1-1.m4s"),
                include_bytes!("../video/fixtures/dash/part-1-2.m4s"),
                include_bytes!("../video/fixtures/dash/part-1-3.m4s"),
            ]
            .concat();
            (picture, sound, init.len())
        };
        let picture = Base64::encode_string(&picture);
        let sound = Base64::encode_string(&sound);
        for audio_first in [true, false] {
            let html = alloc::format!(
                r#"<title>Waiting</title><video id="clip" muted></video><script>
                const webm={webm},mp4Opus={mp4_opus},audioFirst={audio_first},header={header};
                const binary=s=>Uint8Array.from(atob(s),c=>c.charCodeAt(0));
                const picture=binary("{picture}"),sound=binary("{sound}");
                {test}</script>"#
            );
            let mut tab = start(&html);
            let mut sys = Broker::default();
            drain(&mut tab, &mut sys);
            assert_eq!(tab.session.fault, None);
            assert_eq!(
                tab.document.title, "sealed",
                "{webm}/{mp4_opus}/{audio_first}"
            );
            assert_eq!(tab.session.errors, 0);
            let (_, _, clip) = tab.resources.loaded_movie().unwrap();
            assert!(clip.has_audio() && clip.muted() && !clip.loading() && !clip.playing());
            assert!((1.9..2.1).contains(&clip.duration()));
            assert_eq!(clip.duration(), clip.buffered());
            assert!(sys.requests.is_empty());
        }
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_append_events_and_byte_view_are_safe_on_invalid_data() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<video id=v controls></video><script>
    const clip=document.getElementById("v");
    const source=new MediaSource();
    const events=[];
    const update=s=>{events.push(s);document.title=events.join("/")};
    if(!MediaSource.isTypeSupported('video/mp4; codecs="vp9"')) update("avc");
    source.onsourceopen=()=>{
        update("open");
        URL.revokeObjectURL(clip.src);
        let sb=source.addSourceBuffer('video/mp4;codecs="avc1.42E01E"');
        sb.onupdatestart=()=>update("start");
        sb.onerror=()=>update("error");
        sb.onupdateend=()=>update("end");
        try {sb.appendBuffer(new ArrayBuffer(4194305));} catch(e){update(e.name);}
        const bytes=new Uint8Array(262146);
        bytes.set([99,0,0,0,8,122,122,122,122,88]);
        sb.appendBuffer(bytes.subarray(1,262145));
        try {sb.appendBuffer(new Uint8Array([0]));} catch(e){update(e.name);}
    };
    source.onsourceended=()=>update("ended");
    clip.onerror=()=>update("failed");
    clip.src=URL.createObjectURL(source);
    </script>"#,
    );
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(
        tab.document.title,
        "avc/open/QuotaExceededError/InvalidStateError/start/error/end/failed/ended"
    );
    assert!(sys.requests.is_empty());
    assert!(tab.resources.loaded_movie().is_none());
    assert!(!tab.resources.busy());
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_large_http_view_is_copied_once_and_completes_as_one_update() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<video id=v></video><script>
        const video=document.getElementById("v"), source=new MediaSource(), events=[];
        video.src=URL.createObjectURL(source);
        source.onsourceopen=async()=>{
            URL.revokeObjectURL(video.src);
            const sb=source.addSourceBuffer('video/mp4; codecs="avc1.64000a, mp4a.40.2"');
            const blob=await fetch("/batch.mp4").then(r=>r.blob());
            const bytes=new Uint8Array(blob.size+2);
            bytes.set(new Uint8Array(await blob.arrayBuffer()),1);
            if(blob.size<=524288) throw Error("expected three packets");
            sb.onupdatestart=()=>events.push("start:"+sb.updating);
            sb.onupdate=()=>events.push("update:"+sb.updating);
            sb.onerror=()=>events.push("error");
            sb.onupdateend=()=>{
                events.push("end:"+sb.buffered.end(0));
                source.endOfStream();
            };
            sb.appendBuffer(new DataView(bytes.buffer,1,blob.size));
            bytes.fill(0);
            try { sb.appendBuffer(bytes); } catch(e) { events.push(e.name); }
        };
        source.onsourceended=()=>{document.title=events.join("/")};
        </script>"#,
    );
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(
        tab.document.title,
        "InvalidStateError/start:true/update:false/end:2"
    );
    assert_eq!(sys.requests, ["https://example.test/batch.mp4"]);
    let (_, _, clip) = tab.resources.loaded_movie().unwrap();
    assert!(!clip.playing() && !clip.loading() && clip.has_audio());
    assert_eq!(clip.buffered(), 2.);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_abort_drops_unsent_tail_and_preserves_a_new_append() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<video id=v></video><script>
        const video=document.getElementById("v"), source=new MediaSource(), events=[];
        video.src=URL.createObjectURL(source);
        source.onsourceopen=async()=>{
            const sb=source.addSourceBuffer('video/mp4; codecs="avc1.64000a, mp4a.40.2"');
            const read=name=>fetch("/hls/"+name).then(r=>r.arrayBuffer()).then(b=>new Uint8Array(b));
            const init=await read("init.mp4"), first=await read("part0.m4s"), last=await read("part1.m4s");
            const bytes=new Uint8Array(262144+8), end=init.length+first.length;
            bytes.set(init);bytes.set(first,init.length);
            new DataView(bytes.buffer).setUint32(end,262144-end);
            bytes.set([102,114,101,101],end+4);
            // The first native block has a complete group. The zero-sized
            // box after it would fail parsing if abort sent the tail.
            video.onloadedmetadata=()=>{
                sb.abort();
                sb.appendBuffer(last);
            };
            sb.onupdatestart=()=>events.push("start");
            sb.onabort=()=>events.push("abort");
            sb.onupdate=()=>events.push("update");
            sb.onerror=()=>events.push("error");
            sb.onupdateend=()=>{
                events.push("end");
                if(sb.buffered.length && sb.buffered.end(0)===2) source.endOfStream();
            };
            sb.appendBuffer(bytes);
        };
        source.onsourceended=()=>{document.title=events.join("/")};
        </script>"#,
    );
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "start/abort/end/start/update/end");
    let (_, _, clip) = tab.resources.loaded_movie().unwrap();
    assert!(!clip.playing() && !clip.loading() && clip.has_audio());
    assert_eq!(clip.buffered(), 2.);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_playback_finishes_a_local_vp9_after_empty_buffer_type_change() {
    play_local_webm(false);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_object_plays_a_local_vp9_without_overwriting_the_fallback_attribute() {
    play_local_webm(true);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
fn play_local_webm(direct: bool) {
    use base64ct::{Base64, Encoding};

    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let data = Base64::encode_string(include_bytes!("../video/fixtures/webm/paired-vp9.webm"));
    let program = include_str!("script/tests/media_source_live.js");
    let provider = if direct { "data-provider" } else { "" };
    let html = alloc::format!(
        r#"<button id="run">Play</button><video id="clip" muted {provider}></video>
        <script>const sample=Uint8Array.from(atob("{data}"),c=>c.charCodeAt(0));
        {program}</script>"#
    );
    let mut tab = start(&html);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.document.title, "sealed");
    assert_eq!(tab.session.errors, 0);
    let (_, _, clip) = tab.resources.loaded_movie().unwrap();
    assert!(!clip.loading() && !clip.playing() && !clip.has_audio());
    assert!((1.9..2.1).contains(&clip.duration()));
    assert_eq!(clip.buffered(), clip.duration());

    // Use a real native input event. Appending data grants no autoplay.
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    let point = button(&tab, &ui, "run").center();
    click(&mut tab, &mut sys, &mut ui, 390, point);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "started");
    assert!(tab.resources.loaded_movie().unwrap().2.playing());
    for _ in 0..60 {
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        drain(&mut tab, &mut sys);
        if tab.document.title == "complete" {
            break;
        }
    }
    let (_, _, clip) = tab.resources.loaded_movie().unwrap();
    assert!(!clip.playing() && !clip.loading());
    assert!((clip.position() - clip.duration()).abs() < 0.001);
    assert_eq!(tab.document.title, "complete");
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert!(sys.requests.is_empty());
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_waits_for_the_first_prefix_after_a_native_click() {
    use base64ct::{Base64, Encoding};

    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let data = Base64::encode_string(include_bytes!("../video/fixtures/webm/paired-vp9.webm"));
    let test = include_str!("script/tests/media_source_start.js");
    for mode in [
        "attach", "open", "pause", "replace", "attach-event", "open-event",
        "shortcut-event", "shortcut-pause",
    ] {
        let mut sys = Broker::default();
        let html = alloc::format!(
            r#"<button id="run">Play</button><video id="clip" muted
            style="display:block;width:240px;height:144px"></video>
            <script>const mode="{mode}",sample=Uint8Array.from(atob("{data}"),c=>c.charCodeAt(0));
            {test}</script>"#
        );
        let mut tab = start(&html);
        drain(&mut tab, &mut sys);
        assert_eq!(tab.document.title, "ready", "{mode}");
        assert!(tab.resources.loaded_movie().is_none());
        let mut ui = Ui::new();
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        let shortcut = mode.starts_with("shortcut-");
        if shortcut {
            assert!(matches!(tab.play_target(), Some(media::PlayTarget::MediaSource(_))));
            assert!(tab.play_visible_video());
            assert!(!tab.play_visible_video());
        } else {
            let point = button(&tab, &ui, "run").center();
            click(&mut tab, &mut sys, &mut ui, 390, point);
        }
        drain(&mut tab, &mut sys);
        let cancel = matches!(mode, "pause" | "replace");
        if cancel {
            assert_eq!(tab.document.title, "pending", "{mode}");
            assert!(tab.resources.loaded_movie().is_none());
            frame(&mut tab, &mut sys, &mut ui, 390, None, false);
            let point = button(&tab, &ui, "run").center();
            click(&mut tab, &mut sys, &mut ui, 390, point);
            drain(&mut tab, &mut sys);
        }
        assert_eq!(tab.session.fault, None, "{mode}");
        assert_eq!(tab.session.errors, 0, "{mode}");
        let expected = match mode {
            "shortcut-pause" => "paused",
            _ if cancel => "AbortError",
            _ => "started",
        };
        assert_eq!(tab.document.title, expected, "{mode}");
        let (_, _, clip) = tab.resources.loaded_movie().unwrap();
        assert!(!clip.loading() && clip.buffered() > 1.9, "{mode}");
        assert_eq!(clip.playing(), !cancel && mode != "shortcut-pause", "{mode}");
        assert_eq!(clip.muted(), cancel || shortcut, "{mode}");
        #[cfg(feature = "web-timing")]
        {
            let sample = tab.resources.playback_sample().unwrap();
            assert_eq!(sample[6], 1 + u32::from(mode == "replace"), "{mode}");
            assert_eq!(sample[9], u32::from(!mode.starts_with("attach")), "{mode}");
            if shortcut {
                assert_eq!(&sample[11..], &[0; 5]);
                assert_eq!(sample[7], u32::from(mode == "shortcut-event"));
            } else {
                assert_eq!(&sample[11..], &[1, 1, 0, 1, u32::from(!cancel)], "{mode}");
            }
        }
        if !cancel {
            assert_eq!(clip.volume(), if shortcut { 100 } else { 35 }, "{mode}");
        }
        assert!(sys.requests.is_empty());
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_eviction_seek_and_permission_revocation_follow_native_buffer() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<video id=v></video><script>
    const video=document.getElementById("v"),source=new MediaSource();
    const url=URL.createObjectURL(source);
    let edge="", loads=0;
    video.onloadstart=()=>{loads++};
    source.onsourceopen=async()=>{
      URL.revokeObjectURL(url);
      source.duration=2;
      const track=source.addSourceBuffer('video/mp4; codecs="avc1.42e01e, mp4a.40.2"');
      for(const path of ["init.mp4","part0.m4s","part1.m4s"]) {
        const bytes=await fetch("/hls/"+path).then(r=>r.arrayBuffer());
        await new Promise(resolve=>{track.onupdateend=resolve;track.appendBuffer(bytes);});
      }
      video.onseeked=()=>{
        video.onseeked=null;
        track.onupdateend=()=>{
          edge=[loads,track.buffered.start(0),video.buffered.start(0),video.seekable.start(0),video.currentTime,video.paused].join("/");
          document.title="Ready "+edge;
          source.endOfStream();
        };
        track.remove(0,1);
      };
      video.currentTime=1.25;
    };
    source.onsourceclose=()=>{document.title="Released "+source.sourceBuffers.length+" "+video.readyState;};
    video.src=url;
    </script>"#,
    );
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "Ready 1/1/1/1/1.25/true");
    let (_, _, clip) = tab.resources.loaded_movie().unwrap();
    assert_eq!(clip.position(), 1.25);
    assert!(!clip.playing() && !clip.loading());
    tab.apply_preferences(profile::Preferences {
        images: false,
        ..tab.prefs
    });
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "Released 0 0");
    assert!(tab.resources.loaded_movie().is_none());
    assert_eq!(sys.requests.len(), 3);
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
#[test]
fn media_source_cancel_discards_queued_index_work_and_detaches_blobs() {
    use super::resources::source::{Action, Command, Tracks};
    let mut sys = Broker {
        busy: 1,
        ..Default::default()
    };
    let mut tab =
        start("<video src='blob:https://example.test/1234567890abcdef1234567890abcdef'></video>");
    let key = tab
        .document
        .tree
        .nodes
        .iter()
        .find(|n| n.tag == "video")
        .unwrap()
        .key;
    let cmd = |sequence, action| Command {
        generation: 1,
        key,
        sequence,
        tracks: Tracks::Mp4,
        duration: None,
        action,
    };
    let r = &mut tab.resources;
    r.source_command(cmd(1, Action::Open), &tab.document, BASE, tab.prefs);
    assert_eq!(r.source_reply.take().unwrap()[2], 0);
    r.source_command(
        cmd(
            2,
            Action::Append(0, include_bytes!("../video/fixtures/hls/init.mp4").to_vec()),
        ),
        &tab.document,
        BASE,
        tab.prefs,
    );
    assert!(r.poll(&mut sys, &mut tab.document, BASE));
    assert!(r.busy());
    r.cancel(&mut sys);
    assert!(r.source_reply.is_none() && !r.busy());
    assert!(!r.poll(&mut sys, &mut tab.document, BASE));
    assert_eq!(sys.workers, 0);
    assert!(r.loaded_movie().is_none() && sys.requests.is_empty());
}

#[test]
fn touch_clears_css_hover_when_a_finger_lifts_but_desktop_still_tracks_the_pointer() {
    let mut sys = Broker::default();
    for (touch, width) in [(true, 480), (false, 800)] {
        let mut ui = Ui::new();
        ui.touch = touch;
        let mut t = start(
            "<style>button:hover{color:red}button:active{background:green}</style><button id=route>Cedar</button>",
        );
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let center = button(&t, &ui, "route").center();
        frame(&mut t, &mut sys, &mut ui, width, Some(center), false);
        assert_eq!(t.forms.hover.is_some(), !touch);
        frame(&mut t, &mut sys, &mut ui, width, Some(center), true);
        assert!(t.forms.hover.is_some() && t.forms.active.is_some());
        frame(&mut t, &mut sys, &mut ui, width, Some(center), false);
        assert_eq!(t.forms.hover.is_some(), !touch);
        assert_eq!(t.forms.active, None);
        // Native controls still need the button-up hit after CSS hover ends.
        assert!(t.forms.pointer_target.is_some());
    }
}

#[test]
fn webvtt_only_for_its_parent_video_under_current_origin_and_resource_permissions() {
    let mut tab = start(
        r#"<video id=v>
        <track src=/ru.vtt kind=subtitles srclang=ru default>
        <track src=/en.vtt kind=captions srclang=en>
        <track src=/fail.vtt><track src=/wrong.vtt><track src=/other.vtt>
        <track src="https://away.test/foreign.vtt">
        <track src="/never" kind=chapters></video>
        <track src="/never"><video id=b><track src=/en.vtt></video>"#,
    );
    let mut sys = Broker {
        busy: 2,
        ..Default::default()
    };
    let mut rows = Vec::new();
    for _ in 0..20 {
        tab.resources.poll(&mut sys, &mut tab.document, BASE);
        while tab.resources.has_captions() {
            rows.push(tab.resources.take_caption().unwrap());
        }
    }
    assert_eq!(sys.requests.len(), 6, "{:?}", sys.requests);
    assert!(
        sys.requests
            .iter()
            .all(|s| s.starts_with("https://example.test/"))
    );
    assert_eq!(rows.len(), 7);
    assert_eq!(rows.iter().filter(|r| r.cues.is_none()).count(), 4);
    assert_eq!(rows.iter().filter(|r| r.selected).count(), 1);
    assert!(rows.iter().all(|r| !r.selection_only));
    let ru = rows.iter().find(|r| r.selected).unwrap();
    assert_eq!(
        ru.cues.as_ref().unwrap().iter().next(),
        Some((0, 1550, "Река & песок"))
    );
    let en = rows
        .iter()
        .find(|r| !r.selected && r.cues.is_some() && r.media == ru.media)
        .unwrap();
    assert_eq!(
        en.cues.as_ref().unwrap().iter().next(),
        Some((100, 2020, "River & sand"))
    );
    let second = rows.iter().find(|r| r.media != ru.media).unwrap();
    assert!(!tab.resources.select_caption(ru.media, Some(second.track)));
    assert!(tab.resources.select_caption(ru.media, Some(en.track)));
    assert!(tab.resources.select_caption(second.media, None));
    assert_eq!(tab.resources.captions.enabled(ru.media), Some(true));
    assert_eq!(tab.resources.captions.enabled(second.media), Some(false));
    tab.resources.scan(&mut tab.document, BASE, tab.prefs);
    assert!(!tab.resources.busy() && !tab.resources.has_captions());
    tab.prefs.images = false;
    tab.resources.restrict(&mut sys, tab.prefs);
    assert!(tab.resources.captions.enabled(ru.media).is_none());
    assert!(!tab.resources.select_caption(ru.media, Some(ru.track)));
}

#[test]
fn webvtt_cancel_or_replacement_during_worker_backpressure_discards_stale_cues() {
    for cancel in [true, false] {
        let mut tab = start("<video><track src=/ru.vtt default></video>");
        let mut sys = Broker {
            busy: 10,
            ..Default::default()
        };
        for _ in 0..3 {
            tab.resources.poll(&mut sys, &mut tab.document, BASE);
        }
        assert!(tab.resources.busy());
        assert_eq!(sys.requests, ["https://example.test/ru.vtt"]);
        if cancel {
            tab.cancel(&mut sys);
        } else {
            let node = tab
                .document
                .tree
                .nodes
                .iter_mut()
                .find(|n| n.tag == "track")
                .unwrap();
            node.attrs
                .iter_mut()
                .find(|(name, _)| name == "src")
                .unwrap()
                .1 = "/en.vtt".into();
            tab.resources.scan(&mut tab.document, BASE, tab.prefs);
        }
        sys.busy = 0;
        for _ in 0..8 {
            tab.resources.poll(&mut sys, &mut tab.document, BASE);
        }
        if !cancel {
            let reply = tab.resources.take_caption().unwrap();
            assert_eq!(
                reply.cues.unwrap().iter().next(),
                Some((100, 2020, "River & sand"))
            );
        }
        assert!(!tab.resources.has_captions());
    }
}

#[test]
fn webvtt_transport_tap_and_keyboard_switch_language_without_starting_paused_movie() {
    use crate::input::{Key, KeyEvent, Modifiers};
    for width in [390, 960] {
        let mut sys = Broker::default();
        let mut tab = start(
            "<video controls id=screen src=/test.mov style='width:336px;height:224px;display:block'><track src=/ru.vtt srclang=ru default><track src=/en.vtt srclang=en></video>",
        );
        let mut ui = Ui::new();
        ui.touch = width == 390;
        ui.look.animations = false;
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        let area = button(&tab, &ui, "screen");
        let h = ui.views.browser.media_height;
        let (media, _, clip) = tab.resources.loaded_movie().unwrap();
        assert!(clip.has_audio());
        assert_eq!(tab.resources.captions.enabled(media), Some(true));
        // 336 − 18 − (3 × 38 + 84 + 65) leaves 55 px, so the
        // volume rail folds away to keep a usable 56 px seek target.
        let center = Vec2::new(
            area.right() - 9. - h.min(40.) * 1.5,
            area.bottom() - 6. - h * 0.5,
        );
        click(&mut tab, &mut sys, &mut ui, width, center);
        let options = &ui.popup.as_ref().expect("CC button").items;
        assert_eq!(options.len(), 8);
        assert_eq!(options[1].label, "Русский");
        assert!(options[1].checked);
        assert_eq!(options[2].label, "English");
        assert!(options[3].separator && options[4].checked);
        for key in [Key::Down, Key::Enter] {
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
        let Some((_, _, clip)) = tab.resources.loaded_movie() else {
            panic!()
        };
        assert!(!clip.playing() && clip.muted());
        click(&mut tab, &mut sys, &mut ui, width, center);
        let options = &ui.popup.as_ref().expect("second CC menu").items;
        assert!(!options[1].checked && options[2].checked);
    }
}

#[test]
fn caption_script_toggles_native_menu_and_receives_validated_external_cues() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<button id=toggle>CC</button><video controls id=screen src=/test.mov muted
           style='width:336px;height:224px;display:block'>
          <track id=ru src=/ru.vtt srclang=ru default>
          <track id=en src=/en.vtt srclang=en>
          <track id=bad src=/fail.vtt srclang=de>
        </video><script>
          const [r,e,b]=document.querySelectorAll("track");
          const v=document.querySelector("video");
          let loaded=0,failed=0;
          function render(){
            if(loaded!==2 || failed!==1) return;
            const current=Array.from(v.textTracks).find(t=>t.mode==="showing");
            document.title=(current?current.language+" "+current.cues[0].text:"off")+
              " "+r.track.activeCues.length+" "+b.readyState;
          }
          r.onload=e.onload=()=>{loaded++;render()};
          b.onerror=()=>{failed++;render()};
          v.textTracks.onchange=render;
          document.querySelector("button").onclick=()=>{
            e.track.mode=e.track.mode==="showing"?"disabled":"showing";
          };
        </script>"#,
    );
    let mut ui = Ui::new();
    ui.touch = true;
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "ru Река & песок 1 3");
    let video = tab
        .document
        .tree
        .nodes
        .iter()
        .find(|n| n.tag == "video")
        .unwrap()
        .key;
    for (title, enabled) in [("en River & sand 0 3", true), ("off 0 3", false)] {
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        let center = button(&tab, &ui, "toggle").center();
        click(&mut tab, &mut sys, &mut ui, 390, center);
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.document.title, title);
        assert_eq!(tab.resources.captions.enabled(video), Some(enabled));
    }
    assert_eq!(
        sys.requests
            .iter()
            .filter(|url| url.ends_with(".vtt"))
            .count(),
        3
    );
}

#[test]
fn importmap_base_static_dynamic_and_scoped_aliases_use_normal_module_transport() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"
        <base href="./scripts/"><base href="/ignored/">
        <script type=importmap>{"imports":{"lib/":"./","extra":"./bad.mjs","hidden":null}}</script>
        <script type=IMPORTMAP>{"scopes":{"./":{"extra":"../late.mjs"}}}</script>
        <script type=importmap src="/never.js">{"imports":{"side":"../side.mjs"}}</script>
        <script type=importmap>{"imports":{"blocked":"/bad.mjs"},"scopes": [1]}</script>
        <script type=module>
          import {stat} from "lib/lib.mjs";
          const bare=import.meta.resolve, url=bare("extra");
          for (const key of ["hidden","side","blocked","late","file:///etc/hello"]) {
              let denied=false;
              try { bare(key) } catch { denied=true }
              if(!denied) throw Error("unvalidated import");
          }
          if(document.baseURI!==import.meta.url || url!==location.origin+"/late.mjs") throw Error("bad URL");
          Promise.all([import("extra"),fetch("../api/json").then(r=>r.json())]).then(([m,res])=>{
            document.title=stat+m.default+" "+res.answer;
          });
        </script>
        <script type=importmap>{"imports":{"late":"/bad.mjs"}}</script>"#,
    );
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "42:ready 42");
    assert_eq!(tab.url(), BASE);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/scripts/lib.mjs",
            "https://example.test/late.mjs",
            "https://example.test/api/json",
        ]
    );
}

#[test]
fn same_origin_base_retargets_images_and_links_without_replacing_document_origin() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"
      <base href="./scripts/">
      <a id=read href="lib.mjs">Next page</a>
      <img src="../mark.png" alt="mark">
      <button id=change>Move</button>
      <script>
        const base=document.querySelector("base"), link=document.querySelector("a");
        function show(){
          document.title=link.href+" "+location.pathname+" "+(link.baseURI===base.href);
        }
        show();
        document.querySelector("button").onclick=()=>{
          base.href="/routes/";
          show();
        };
      </script>"#,
    );
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 840, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(
        tab.document.title,
        "https://example.test/scripts/lib.mjs /lesson true"
    );
    assert_eq!(sys.requests, ["https://example.test/mark.png"]);
    frame(&mut tab, &mut sys, &mut ui, 840, None, false);
    let point = button(&tab, &ui, "change").center();
    click(&mut tab, &mut sys, &mut ui, 840, point);
    drain(&mut tab, &mut sys);
    assert_eq!(
        tab.document.title,
        "https://example.test/routes/lib.mjs /lesson true"
    );
    let link = tab
        .document
        .tree
        .nodes
        .iter()
        .find(|n| n.tag == "a")
        .unwrap()
        .key;
    assert!(tab.default_action(script::DefaultAction::Click(link), &mut sys));
    assert_eq!(tab.url(), "https://example.test/routes/lib.mjs");
    tab.cancel(&mut sys);
}
#[test]
fn css_backgrounds_use_one_photo_for_visible_tiles_and_replace_it_on_resize() {
    let mut sys = Broker::default();
    let mut tab = start(
        r#"
      <style>
        body{margin:0}
        section,aside{height:90px;width:120px;background:#003344 url('/mark.png') center/contain no-repeat}
        aside{background-image:linear-gradient(black,transparent),url(mark.png);background-size:40px;background-position:0 0;background-repeat:repeat-x}
        footer{display:none;background:url(/hidden.png)}
        @media (max-width:500px){section,aside{background-image:url('/phone.png')}}
      </style>
      <section></section><aside></aside><footer></footer>"#,
    );
    let mut ui = Ui::new();
    frame(&mut tab, &mut sys, &mut ui, 880, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(sys.requests, ["https://example.test/mark.png"]);
    assert_eq!(tab.resources.failures, 0);
    assert!(tab.resources.surfaces.is_empty());
    assert!(tab.document.sizes.is_empty());
    frame(&mut tab, &mut sys, &mut ui, 880, None, false);
    let frames = &ui.p.frame().previews;
    assert_eq!(
        frames
            .iter()
            .filter(|f| f.card[2] == 90 && f.card[3] == 90)
            .count(),
        1
    );
    assert_eq!(
        frames
            .iter()
            .filter(|f| f.card[2] == 40 && f.card[3] == 40)
            .count(),
        3
    );
    assert!(frames.windows(2).all(|f| f[0].identity == f[1].identity));
    ui.touch = true;
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    drain(&mut tab, &mut sys);
    assert_eq!(
        sys.requests,
        [
            "https://example.test/mark.png",
            "https://example.test/phone.png"
        ]
    );
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    assert!(!ui.p.frame().previews.is_empty());
    tab.prefs.images = false;
    tab.resources.restrict(&mut sys, tab.prefs);
    tab.document.restyle(true);
    frame(&mut tab, &mut sys, &mut ui, 390, None, false);
    assert!(ui.p.frame().previews.is_empty());
    assert_eq!(sys.requests.len(), 2);
}

#[test]
fn css_backgrounds_limit_foreign_requests_and_cancel_on_changed_styles() {
    let html = r#"<style>body{background:url(https://icons.example.net/icon.png) top left no-repeat}</style><p>Watch</p>"#;
    for allowed in [false, true] {
        let mut sys = Broker::default();
        let mut tab = secure_page(html, allowed);
        let mut ui = Ui::new();
        frame(&mut tab, &mut sys, &mut ui, 740, None, false);
        drain(&mut tab, &mut sys);
        assert_eq!(sys.requests.len(), usize::from(allowed));
        assert!(sys.assets.is_empty());
        frame(&mut tab, &mut sys, &mut ui, 740, None, false);
        assert_eq!(!ui.p.frame().previews.is_empty(), allowed);
        tab.prefs.external = false;
        tab.resources.restrict(&mut sys, tab.prefs);
        frame(&mut tab, &mut sys, &mut ui, 740, None, false);
        assert!(ui.p.frame().previews.is_empty());
    }
    let mut tab = start(r#"<style>body{background:url('/mark.png')}</style><p>Idle</p>"#);
    let mut ui = Ui::new();
    let mut sys = Broker::default();
    frame(&mut tab, &mut sys, &mut ui, 740, None, false);
    assert!(tab.resources.poll(&mut sys, &mut tab.document, BASE));
    assert_eq!(sys.routes.len(), 1);
    tab.document
        .tree
        .nodes
        .iter_mut()
        .find(|n| n.tag == "style")
        .unwrap()
        .text = "body{background:red}".into();
    tab.document.restyle(true);
    frame(&mut tab, &mut sys, &mut ui, 740, None, false);
    assert_eq!(sys.cancelled, ["https://example.test/mark.png"]);
    assert!(!tab.resources.busy());
}

#[test]
fn northline_importmap_and_lit_switch_external_css_artwork_at_both_widths() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for width in [390, 880] {
        let mut tab = Tab::blank(49);
        tab.history[0] = "https://example.test/trails".into();
        tab.prefs.record = false;
        tab.accept(
            include_bytes!("../../../../../scripts/fixtures/web/trails.html").to_vec(),
            "text/html",
        )
        .unwrap();
        let mut ui = Ui::new();
        ui.touch = width == 390;
        let mut sys = Broker::default();
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        for (title, trigger, asset) in [
            ("Pine Ridge", "/guides/visit/ridge", "/assets/art/ridge.svg"),
            ("Shelter Cove", "/guides/visit/cove", "/assets/art/cove.svg"),
        ] {
            drain(&mut tab, &mut sys);
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
            drain(&mut tab, &mut sys);
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
            assert_eq!(tab.session.fault, None);
            assert_eq!(tab.session.errors, 0, "{title} {width} {:?}", sys.requests);
            assert_eq!(
                tab.document.title,
                alloc::format!("{title} | Northline Outdoors")
            );
            assert!(
                sys.requests.iter().any(|url| url.ends_with(trigger)),
                "{:?}",
                sys.requests
            );
            assert!(
                sys.requests.iter().any(|url| url.ends_with(asset)),
                "{:?}",
                sys.requests
            );
            assert_eq!(tab.resources.failures, 0);
            assert_eq!(ui.p.frame().previews.len(), 1);
            assert!(ui.p.frame().previews[0].card[2] >= 300);
            if title == "Pine Ridge" {
                let point = button(&tab, &ui, "switch").center();
                click(&mut tab, &mut sys, &mut ui, width, point);
            }
        }
        assert_eq!(
            sys.requests
                .iter()
                .filter(|url| url.ends_with("/vendor/lit-html.js"))
                .count(),
            1
        );
        assert_eq!(sys.requests.len(), 8);
    }
}
#[test]
fn generated_click_stays_on_host_and_never_becomes_a_dom_node() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tab = start(
        r#"
      <style>
        button {display:flex;width:210px;height:52px;padding:0;border:0}
        button::before {content:"";width:31px;height:30px;background:#336699}
        button:after {content:attr(data-number);color:#332211}
        button:hover::after {color:blue}
      </style>
      <button id=host data-number='17'>Alerts</button>
      <script>
        const host=document.querySelector("button");
        host.onclick=e=>{
            if (e.target===host && host.childElementCount===0 && host.textContent==="Alerts" &&
                host.getBoundingClientRect().width===210) {
                host.dataset.number="18";document.title="Read";
            }
        };
      </script>"#,
    );
    let mut ui = Ui::new();
    ui.touch = true;
    frame(&mut tab, &mut sys, &mut ui, 430, None, false);
    drain(&mut tab, &mut sys);
    frame(&mut tab, &mut sys, &mut ui, 430, None, false);
    let b = button(&tab, &ui, "host");
    assert!(tab.document.spans.iter().any(|s| s.content == "17"));
    click(
        &mut tab,
        &mut sys,
        &mut ui,
        430,
        Vec2::new(b.x + 14., b.y + 14.),
    );
    drain(&mut tab, &mut sys);
    frame(&mut tab, &mut sys, &mut ui, 430, None, false);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert_eq!(tab.document.title, "Read");
    assert!(tab.document.spans.iter().any(|s| s.content == "18"));
}

#[test]
fn range_reader_uses_backpressure_preserves_clone_and_reports_xhr_progress() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(
        r#"<title>Loading</title><script>
    document.addEventListener("DOMContentLoaded", async()=>{
        const check=(v,m)=>{if(!v) throw Error(m)};
        try {
            const req=new Request("/large.bin",{headers:{Range:"bytes=65536-262143"}});
            const response=await fetch(req);
            check(response.status===206 && response.ok && response.type==="basic","status");
            check(response.headers.get("Content-Range")==="bytes 65536-262143/524288","content-range");
            check(response.headers.get("content-length")==="196608","content-length");
            const copy=response.clone();
            const reader=response.body.getReader();
            check(!response.bodyUsed && response.body.locked,"locking");
            let denied=0;
            try{await response.text()}catch(e){if(e instanceof TypeError) denied++}
            try{response.clone()}catch(e){if(e instanceof TypeError) denied++}
            check(denied===2,"locked consumption");
            let chunks=0,size=0;
            for(;;) {
                const {value,done}=await reader.read();
                if(done) break;
                check(value[0]===0 && value[32767]===255,"chunk integrity");
                size+=value.length;
                chunks++;
                value[0]=15;
            }
            await reader.closed;
            reader.releaseLock();
            check(chunks===6 && size===196608 && response.bodyUsed && !response.body.locked,"finish");
            const data=new Uint8Array(await copy.arrayBuffer());
            check(data.length===196608 && data[0]===0 && data[65535]===255,"copy isolation");
            const split=await fetch("/word.txt",{headers:{Range:"bytes=0-"}});
            const phrase=await split.text();
            check(phrase.endsWith("море") && phrase.length===32771,"split UTF-8");
            const missing=await fetch("/missing.bin",{headers:{range:"bytes=64-"}});
            check(missing.status===416 && !missing.ok && missing.headers.get("Content-Range")==="bytes */63","416");
            await new Promise((resolve,reject)=>{
                const xhr=new XMLHttpRequest(), progress=[];
                xhr.open("GET","/large.bin");
                xhr.setRequestHeader("Range","bytes=65536-262143");
                xhr.responseType="arraybuffer";
                xhr.onprogress=event=>{if(event.lengthComputable && event.total===196608)progress.push(event.loaded)};
                xhr.onload=()=>xhr.status===206 && xhr.response.byteLength===196608 &&
                    xhr.getResponseHeader("Content-Range")==="bytes 65536-262143/524288" &&
                    progress.join()==="32768,65536,98304,131072,163840,196608" ? resolve():reject(Error("xhr "+progress));
                xhr.onerror=()=>reject(Error("network"));
                xhr.send();
            });
            document.title="Verified chunks";
        }catch(e){document.title=e.name+" "+e.message}
    });
    </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.document.title, "Verified chunks");
    assert_eq!(sys.requests.len(), 4);
    assert!(sys.routes.is_empty() && sys.ranges.is_empty());
    assert!(sys.posts.is_empty() && sys.assets.is_empty());
}

#[test]
fn range_cancellation_aborts_a_read_and_never_accepts_user_supplied_headers() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start(
        r#"<title>Loading</title><script>
    document.addEventListener("DOMContentLoaded", async()=>{
        try {
            let denied=0;
            for(const opts of [
                {headers:{range:"bytes=-5"}},
                {headers:{range:"bytes=1-3,5-7"}},
                {headers:[["Range","bytes=1-3"],["Range","bytes=2-4"]]},
                {headers:{range:"bytes=1-0"}},
                {headers:{range:"bytes=1-4",Authorization:"x"}},
                {headers:{range:"bytes=1-4",Cookie:"x"}},
                {headers:{range:"bytes=1-4"},credentials:"invalid"},
                {headers:{range:"bytes=1-4"},method:"POST",body:"x"},
                {headers:{range:"bytes=1-4"},mode:"no-cors"},
            ]) {
                try{await fetch("/never",opts)}catch(e){if(e instanceof TypeError)denied++;}
            }
            const controller=new AbortController();
            const response=await fetch("/large.bin",{signal:controller.signal,headers:{Range:"bytes=65536-262143"}});
            const reader=response.body.getReader(), first=await reader.read();
            if(first.value.length!==32768) throw Error("First chunk missing");
            const second=reader.read();
            controller.abort();
            try{await second}catch(e){if(e.name==="AbortError") denied++;}
            const fresh=await fetch("/large.bin",{credentials:"include",headers:{Range:"bytes=65536-262143"}});
            let chunks=0;
            for await(const v of fresh.body) {
                if(v.length===32768) chunks++;
                break;
            }
            document.title=[denied,chunks].join("/");
        }catch(e){document.title=e.name+" "+e.message}
    });
    </script>"#,
    );
    let mut sys = Broker::default();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.document.title, "10/1");
    assert_eq!(sys.requests.len(), 2);
    assert!(sys.routes.is_empty() && tab.resources.replies.is_empty());
}

#[test]
fn range_foreign_uses_only_public_https_cors_and_never_exposes_private_metadata() {
    let _slot = JS_SLOT.lock().unwrap();
    let page = r#"<title>Loading</title><script>
    document.addEventListener("DOMContentLoaded",async()=>{
        const url="https://static.example.net/foreign.bin";
        const opts={headers:{Range:"bytes=5-7"}};
        let denied=0;
        for(const [path,options] of [
            [url,{...opts,mode:"same-origin"}],
            [url,{...opts,credentials:"include"}],
            [url,{method:"POST",body:"secret"}],
            ["http://static.example.net/foreign.bin",opts],
            ["https://127.0.0.1/foreign.bin",opts],
            ["https://static.example.net:445/foreign.bin",opts],
            ["file:///home/x",opts],
            ["data:text/plain,ok",opts]
        ]) {
            try{await fetch(path,options)}catch(e){if(e instanceof TypeError) denied++;}
        }
        try{
            const r=await fetch(url,opts);
            document.title=[denied,r.type,r.status,r.headers.has("content-range"),await r.text()].join("/");
        } catch(e) { document.title=[denied,e.name].join("/"); }
    });
    </script>"#;
    for external in [false, true] {
        let mut tab = secure_page(page, external);
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(
            tab.document.title,
            if external {
                "8/cors/206/false/air"
            } else {
                "8/TypeError"
            }
        );
        assert_eq!(sys.requests.len(), usize::from(external));
        assert!(sys.posts.is_empty() && sys.assets.is_empty());
    }
}

#[test]
fn media_capabilities_selects_vp9_and_buffers_a_real_clip_without_network() {
    use base64ct::{Base64, Encoding};

    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let data = Base64::encode_string(include_bytes!("../video/fixtures/webm/paired-vp9.webm"));
    let probe = include_str!("script/tests/media_capabilities.js");
    let html = alloc::format!(
        r#"<title>waiting</title><video id="clip" muted></video><script>
        {probe}
        chooseVideo().then(mime=>{{
            const source=new MediaSource(),url=URL.createObjectURL(source);
            source.onsourceopen=()=>{{
                URL.revokeObjectURL(url);
                const buffer=source.addSourceBuffer(mime);
                buffer.onerror=()=>document.title="rejected";
                buffer.onupdateend=()=>source.endOfStream();
                buffer.appendBuffer(Uint8Array.from(atob("{data}"),c=>c.charCodeAt(0)));
            }};
            source.onsourceended=()=>document.title="buffered";
            document.getElementById("clip").src=url;
        }}).catch(e=>document.title=e.message);
        </script>"#
    );
    for origin in [BASE, "http://example.test/lesson"] {
        let mut tab = Tab::blank(44);
        tab.history[0] = origin.into();
        tab.prefs.record = false;
        tab.accept(html.as_bytes().to_vec(), "text/html").unwrap();
        let mut sys = Broker::default();
        drain(&mut tab, &mut sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.document.title, "buffered", "{origin}");
        assert_eq!(tab.session.errors, 0);
        assert!(sys.requests.is_empty());
        let (_, _, clip) = tab.resources.loaded_movie().unwrap();
        assert!(!clip.loading() && !clip.playing() && !clip.has_audio());
        assert!((1.9..2.1).contains(&clip.duration()));
        assert_eq!(clip.buffered(), clip.duration());
    }
}

#[test]
fn media_codec_hints_distinguish_direct_files_webm_source_and_dash() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut tab = start(
        r#"<title>Waiting</title><video id=clip></video>
    <script>
    document.addEventListener("DOMContentLoaded",()=>{
        const clip=document.getElementById("clip"), ok=value=>!!clip.canPlayType(value);
        const good=[
            'video/webm; codecs="av01.0.00M.08"',
            'video/webm; codecs="vp9"',
            'video/mp4; codecs="vp09.00.10.08"',
            'video/mp4; codecs="av01.0.04M.08.0.110.01.01.01.0"',
            'video/mp4; codecs="vp09.00.51.08.01.01.02.01.00"'
        ];
        const bad=[
            'video/mp4; codecs="av01.0.00M.10"',
            'video/mp4; codecs="av01.0.24M.08"',
            'video/webm; codecs="av01.1.04M.08"',
            'video/webm; codecs="av01.0.04M.08.0.110.01.16.01.0"',
            'video/mp4; codecs="vp09.02.10.08"',
            'video/mp4; codecs="vp09.00.10.10"',
            'video/mp4; codecs="vp9"',
            'video/webm; codecs="vp09.00.10.08,mp4a.40.2"',
            'application/dash+xml; codecs="av01.0.00M.08"'
        ];
        const accelerated=[
            'video/webm; codecs="av01.0.00M.08,opus"',
            'video/mp4; codecs="vp09.00.10.08,mp4a.40.2"'
        ];
        const mse=s=>MediaSource.isTypeSupported(s);
        const allowed=good.filter(mse);
        const streaming=['audio/mp4; codecs=opus','video/mp4; codecs="vp09.00.10.08,opus"',
                         'video/mp4; codecs="av01.0.00M.08,Opus"'];
        const denied=[...bad,'audio/mp4; codecs="av01.0.00M.08"','video/mp4; codecs=opus',
                     'audio/mp4; codecs="opus,mp4a.40.2"','audio/mp4; codecs="opus,opus"',
                     'audio/mp4; codecs=opus.bad','video/mp4; codecs="avc1.42E01E,opus,mp4a.40.2"',
                     'video/mp4; codecs="vp09.00.10.08,avc1.42E01E"','video/mp4; codecs="av01.0.00M.08,pcm"',
                     'video/mp4; codecs="av01.0.00M.08,vp09.00.10.08"','video/mp4; codecs="jpeg"',
                     'audio/webm; codecs=vorbis','video/webm; codecs=opus','video/webm; codecs="vp9,vp9"',
                     'video/webm; codecs="avc1.64000a"','video/webm; codecs="vp8,mp4a.40.2"'];
        document.title=[good.every(ok),!bad.some(ok),allowed.length,accelerated.every(ok),
                        allowed.every(s=>s.startsWith("video/webm") || mse("video/mp4")),!denied.some(mse),
                        !streaming.some(ok) && streaming.every(v=>mse(v)===mse("video/mp4")),
                        accelerated.every(mse),mse("video/webm") && mse("audio/webm") && mse('audio/webm; codecs="opus"')].join("/");
    });
    </script>"#,
    );
    drain(&mut tab, &mut Broker::default());
    assert_eq!(tab.session.fault, None);
    assert_eq!(
        tab.document.title,
        if cfg!(any(not(target_os = "uefi"), target_feature = "sse2")) {
            "true/true/5/true/true/true/true/true/true"
        } else {
            "true/true/2/false/true/true/true/false/false"
        }
    );
}

#[test]
fn catalog_image_decodes_preserve_each_request_and_isolate_tabs() {
    // The broker has no representation cache of its own. Observe every
    // request, including all reuses which can be satisfied by orbita-net.
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut sys = Broker::default();
    let mut tabs = Vec::new();
    for (edition, width) in [(1, 390), (2, 880)] {
        let mut tab = Tab::blank(edition + 50);
        tab.history[0] = alloc::format!("https://example.test/catalog?edition={edition}");
        tab.prefs.record = false;
        tab.accept(
            include_bytes!("../../../../../scripts/fixtures/web/catalog.html").to_vec(),
            "text/html",
        )
        .unwrap();
        let mut ui = Ui::new();
        ui.touch = width == 390;
        let from = sys.assets.len();
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        for _ in 0..12 {
            drain(&mut tab, &mut sys);
            frame(&mut tab, &mut sys, &mut ui, width, None, false);
            if tab.document.title == "Field notes · Complete" {
                drain(&mut tab, &mut sys);
                break;
            }
        }
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0, "{:?}", sys.requests);
        assert_eq!(
            tab.document.title, "Field notes · Complete",
            "{:?}",
            sys.requests
        );
        assert_eq!(tab.resources.failures, 0);
        assert_eq!(ui.p.frame().previews.len(), 1);
        let page = &sys.assets[from..];
        assert_eq!(page.len(), 9, "{page:?}");
        let group = page[0].0;
        assert_ne!(group, 0);
        assert!(page.iter().all(|(id, _)| *id == group));
        assert_eq!(
            page.iter()
                .filter(|(_, u)| u.ends_with("/ridge.svg"))
                .count(),
            5
        );
        assert_eq!(
            sys.requests.last().unwrap(),
            &alloc::format!("https://example.test/catalog-done?edition={edition}")
        );
        tabs.push((tab, group));
    }
    assert_ne!(tabs[0].1, tabs[1].1);
    for (mut tab, id) in tabs {
        tab.cancel(&mut sys);
        assert_eq!(sys.released.last(), Some(&id));
    }
}

mod cssom;
mod inspector;
mod keyboard;
mod launch;
mod palette;
mod shadow;

#[test]
fn shell_launch_uses_mobile_locale_for_first_request_and_does_not_retain_cross_document_hints() {
    let mut sys = Broker::default();
    let mut settings = Settings::default();
    settings.language = Language::English;
    settings.region = crate::shell::timezone::Region::find("Australia/Sydney");
    let mut app = BrowserApp::launch(Some(BASE), &mut sys, &settings, true);
    let first = sys.clients[0];
    assert!(first.mobile && first.english && first.allow_hints);
    assert_eq!(first.region(), "");
    let t = &mut app.tabs[0];
    t.prefs.regional = true;
    t.prefs.hints = false;
    let later = t.identity();
    assert_eq!(later.region(), "AU");
    assert!(!later.allow_hints);
    assert_eq!(later.document, first.document);
    t.navigate("https://different.example/", &mut sys);
    assert_ne!(sys.clients[1].document, first.document);
    assert_eq!(sys.released, [first.document]);
    app.cancel(&mut sys);
}

#[test]
fn private_local_storage_isolated_until_last_close_and_window_sibling_is_preserved() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut app = BrowserApp::new(None, &mut sys);
    let mut ui = Ui::new();
    let mut act = |app: &mut BrowserApp, sys: &mut Broker, action| {
        app.action(
            &mut AppCx {
                ui: &mut ui,
                sys,
                settings: &mut Settings::default(),
                stats: &Stats::default(),
                requests: &mut Vec::new(),
                focused: true,
                wid: 5,
            },
            action,
        );
    };
    let set = |app: &mut BrowserApp, sys: &mut Broker, marker: &str, expected: &str| {
        let tab = &mut app.tabs[app.active];
        tab.target(BASE.into());
        let script = format!(
            r#"<script>
            document.title=localStorage.mode||'fresh';
            localStorage.mode='{marker}';
        </script>"#
        );
        tab.accept(script.into_bytes(), "text/html").unwrap();
        for _ in 0..128 {
            if !app.poll(sys) {
                break;
            }
        }
        let active = &app.tabs[app.active];
        assert_eq!(active.session.fault, None);
        assert_eq!(active.document.title, expected);
    };
    set(&mut app, &mut sys, "ordinary", "fresh");
    act(&mut app, &mut sys, TabAction::Mode(true));
    set(&mut app, &mut sys, "secret", "fresh");
    act(&mut app, &mut sys, TabAction::New);
    set(&mut app, &mut sys, "private-again", "secret");
    act(&mut app, &mut sys, TabAction::Close(2));
    act(&mut app, &mut sys, TabAction::Close(1));
    assert!(app.closed.is_empty());
    act(&mut app, &mut sys, TabAction::Mode(true));
    set(&mut app, &mut sys, "different", "fresh");
    act(&mut app, &mut sys, TabAction::Mode(false));
    set(&mut app, &mut sys, "still-ordinary", "ordinary");
    assert!(sys.requests.is_empty());
}

#[test]
fn abandoning_a_partial_page_snapshot_keeps_the_exact_document_and_wakes_once() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut tab = start(
        r#"<p id=label>View</p><script>
        let count=0;
        document.addEventListener('visibilitychange',()=>document.title=document.visibilityState+(++count));
    </script>"#,
    );
    drain(&mut tab, &mut sys);
    tab.session.hidden = true;
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "hidden1");
    tab.session.cold = true;
    assert!(tab.poll(&mut sys));
    // Wasmi compression can be cancelled in progress. V8 already owns
    // the heap in its process and parks in one turn without a snapshot.
    if tab.session.inspector_engine() == "V8" {
        assert!(tab.session.asleep());
        let workers = sys.workers;
        assert!(!tab.poll(&mut sys));
        assert_eq!(sys.workers, workers);
    } else {
        assert!(!tab.session.asleep());
    }
    tab.session.cold = false;
    tab.session.hidden = false;
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "visible2");
    assert_eq!(tab.session.fault, None);
    assert!(!tab.session.asleep());
    assert!(sys.requests.is_empty());
}

#[test]
fn sleeping_v8_retries_a_full_slot_pool_and_closes_its_original_port() {
    use alloc::sync::Arc;
    use core::{
        sync::atomic::{AtomicU32, Ordering},
        task::Poll,
    };

    // Exercise native ownership in both builds, even without a host worker.
    // A reply acknowledges one complete batch and leaves the DOM untouched.
    struct Port {
        sent: Arc<AtomicU32>,
        reply: Option<Vec<u8>>,
    }
    impl crate::system::V8Port for Port {
        fn inspector(&self) -> bool {
            true
        }
        fn send(&mut self, frame: Vec<u8>) -> bool {
            assert!(self.reply.is_none());
            let sequence = self.sent.fetch_add(1, Ordering::Relaxed) + 1;
            assert_eq!(frame[4..8], sequence.to_le_bytes());
            assert_eq!(frame[8], 1);
            // Hiding detaches the debugger. Its transport stays enabled,
            // but neither waking nor parking may reattach it.
            assert_eq!(frame[9], 0x81);
            assert_eq!(frame[12], u8::from(sequence == 1));
            let mut reply = frame[..8].to_vec();
            reply.extend_from_slice(b"\0\0\0\0\0[null,[],[],null,false,null,null,0]");
            self.reply = Some(reply);
            true
        }
        fn receive(&mut self) -> Poll<Result<Vec<u8>, ()>> {
            Poll::Ready(self.reply.take().ok_or(()))
        }
    }

    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let open = |sys: &mut Broker| {
        let sent = Arc::new(AtomicU32::new(0));
        sys.v8 = Some(Box::new(Port {
            sent: sent.clone(),
            reply: None,
        }));
        let mut tab = start("<script>1</script>");
        tab.session.recording = Some(script::Recording::reload(BASE, None, false));
        drain(&mut tab, sys);
        assert_eq!(tab.session.fault, None);
        assert_eq!(sent.load(Ordering::Relaxed), 1);
        (tab, sent)
    };
    let (mut tab, sent) = open(&mut sys);
    tab.session.cold = true;
    tab.session.hidden = true;
    drain(&mut tab, &mut sys);
    assert!(tab.session.asleep() && tab.session.recording.is_none());
    assert_eq!(sent.load(Ordering::Relaxed), 2);

    // All eight active slots are available while the original port sleeps.
    let mut active: Vec<_> = (0..8).map(|_| open(&mut sys).0).collect();
    tab.session.cold = false;
    tab.session.hidden = false;
    assert!(tab.poll(&mut sys));
    assert!(tab.session.asleep() && tab.session.waiting_for_memory());
    assert!(tab.session.timed());
    drop(active.pop());
    tab.session.now += 699;
    assert!(!tab.poll(&mut sys));
    assert_eq!(sent.load(Ordering::Relaxed), 2);
    tab.session.now += 1;
    drain(&mut tab, &mut sys);
    assert!(!tab.session.asleep() && !tab.session.waiting_for_memory());
    assert_eq!(tab.session.fault, None);
    assert_eq!(sent.load(Ordering::Relaxed), 3);

    tab.session.cold = true;
    tab.session.hidden = true;
    drain(&mut tab, &mut sys);
    assert!(tab.session.asleep());
    active.push(open(&mut sys).0);
    assert_eq!(Arc::strong_count(&sent), 2);
    tab.cancel(&mut sys);
    assert_eq!(Arc::strong_count(&sent), 1);
    assert_eq!(sent.load(Ordering::Relaxed), 4);
    // Closing a sleeper cannot free an active slot a second time.
    let mut ninth = start("<script>1</script>");
    drain(&mut ninth, &mut sys);
    assert_eq!(ninth.session.fault, Some(script::Fault::Capacity));
    assert!(sys.requests.is_empty());
}
