//! Bounded WebDriver messages for one private, in-guest browser process.
//! The workspace can express user input only. Protocol paths, session IDs
//! and capabilities are never supplied by the page or by UI resources.
use super::{MAX_PNG, Size};
use crate::{html, net};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use url::Url;

const META_LIMIT: usize = 64 * 1024;
const SCREEN_LIMIT: usize = (MAX_PNG + 2) / 3 * 4 + 1024;
// A completed static page has no script or animation callback awaiting a
// second paint. Missing metadata always retains the conservative refresh.
const READY: &str = r#"
    const state = document.readyState;
    let inert = false;
    try {
        inert = state === 'complete' && !document.scripts.length &&
            !document.querySelector('audio,video,iframe,canvas,embed,object,svg,[onclick],[onload],[oninput],[onkeydown],[onchange]') &&
            (!document.getAnimations || !document.getAnimations().length) &&
            Array.prototype.every.call(document.images, image => image.complete);
    } catch (_) {}
    return [location.href,state,!!document.body,performance.timeOrigin,inert];
"#;

// Keep the event loop advancing only while an opted-in page has active
// media. No source URLs, user input, cookies or media data are returned.
const MEDIA: &str = r#"
    const active = Array.prototype.some.call(document.querySelectorAll('audio,video'),
        media => !media.paused && !media.ended && !media.error);
    return [String(document.title).slice(0,512),active];
"#;
const MAX_READY_CHECKS: usize = 96;
// Servo can wait for every subresource before handling any command. Bound
// each wait separately so the mailbox can process a replacement navigation.
const PAGE_WAIT_MS: u64 = 4_000;
const NAVIGATION_BUDGET: Duration = Duration::from_secs(128);
pub(super) const NAVIGATION_TIMEOUT: &str = "Servo did not commit the requested document";
const READY_PER_TURN: usize = 3;

pub(super) trait Transport {
    fn request(&mut self, method: &str, path: &str, body: &str) -> Result<(u16, Vec<u8>), String>;
    fn advance(&mut self, milliseconds: u32) -> Result<(), String>;
}

pub(super) struct Driver<T: Transport> {
    transport: T,
    session: String,
    size: Size,
    previous: Option<Url>,
    origin: Option<f64>,
    loading: Option<Navigation>,
    media: bool,
    playing: bool,
    inert: bool,
}

struct Navigation {
    requested: Url,
    previous: Option<Url>,
    since: Instant,
    checks: usize,
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub url: Url,
    pub title: String,
    pub png: Vec<u8>,
    pub size: Size,
}

pub(super) enum Input<'a> {
    Click(u32, u32),
    Scroll(u32, u32, i32, i32),
    Text(&'a str),
    Key(char),
}

impl<'a> Input<'a> {
    pub fn parse(payload: &'a str, size: Size) -> Option<Self> {
        let (kind, data) = payload.split_once('\n')?;
        match kind {
            "text"
                if !data.is_empty()
                    && data.len() <= 512
                    && data.chars().count() <= 128
                    && !data
                        .chars()
                        .any(|c| c.is_control() || ('\u{e000}'..='\u{f8ff}').contains(&c)) =>
            {
                Some(Self::Text(data))
            }
            "key" => Some(Self::Key(match data {
                "backspace" => '\u{e003}',
                "tab" => '\u{e004}',
                "enter" => '\u{e007}',
                "escape" => '\u{e00c}',
                "pageup" => '\u{e00e}',
                "pagedown" => '\u{e00f}',
                "end" => '\u{e010}',
                "home" => '\u{e011}',
                "left" => '\u{e012}',
                "up" => '\u{e013}',
                "right" => '\u{e014}',
                "down" => '\u{e015}',
                "delete" => '\u{e017}',
                _ => return None,
            })),
            "click" | "scroll" => {
                let mut fields = data.split(' ');
                let x = fields.next()?.parse().ok()?;
                let y = fields.next()?.parse().ok()?;
                if x >= size.0 || y >= size.1 {
                    return None;
                }
                let event = if kind == "click" {
                    Self::Click(x, y)
                } else {
                    let dx = fields.next()?.parse::<i32>().ok()?;
                    let dy = fields.next()?.parse::<i32>().ok()?;
                    if dx.unsigned_abs() > 4096 || dy.unsigned_abs() > 4096 || (dx == 0 && dy == 0)
                    {
                        return None;
                    }
                    Self::Scroll(x, y, dx, dy)
                };
                fields.next().is_none().then_some(event)
            }
            _ => None,
        }
    }
    fn actions(self) -> Value {
        let source = match self {
            Self::Click(x, y) => {
                json!({"type":"pointer","id":"mouse","parameters":{"pointerType":"mouse"},"actions":[
                    {"type":"pointerMove","duration":0,"origin":"viewport","x":x,"y":y},
                    {"type":"pointerDown","button":0},{"type":"pointerUp","button":0}
                ]})
            }
            Self::Scroll(x, y, dx, dy) => json!({"type":"wheel","id":"wheel","actions":[
                {"type":"scroll","origin":"viewport","x":x,"y":y,"deltaX":dx,"deltaY":dy,"duration":0}
            ]}),
            Self::Text(text) => {
                // Each string request is one already-coalesced text burst.
                // Servo transposes the sequences into ticks. Reusing the
                // keyboard ID with one item per sequence preserves ordered
                // down/up pairs (including repeated letters) and waits for
                // delivery once. Do not assign .value or synthesize DOM input.
                let mut actions = Vec::with_capacity(text.chars().count() * 2);
                for ch in text.chars() {
                    let value = ch.to_string();
                    for kind in ["keyDown", "keyUp"] {
                        actions.push(json!({"type":"key","id":"keyboard","actions":[
                            {"type":kind,"value":value}
                        ]}));
                    }
                }
                return json!({"actions":actions});
            }
            Self::Key(key) => {
                let value = key.to_string();
                json!({"type":"key","id":"keyboard","actions":[
                    {"type":"keyDown","value":value},{"type":"keyUp","value":value}
                ]})
            }
        };
        json!({"actions":[source]})
    }
}

fn unpack(status: u16, body: Vec<u8>, max: usize) -> Result<Value, String> {
    if body.len() > max {
        return Err("Servo response too large".into());
    }
    let wrapped: Value = serde_json::from_slice(&body).map_err(|_| "Invalid Servo response")?;
    let Value::Object(mut fields) = wrapped else {
        return Err("Invalid Servo response".into());
    };
    let value = fields
        .remove("value")
        .ok_or("Missing Servo response value")?;
    if status != 200 || value.get("error").is_some() {
        let reason = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("command failed");
        return Err(format!("Servo {status} · {}", html::short(reason, 128)));
    }
    Ok(value)
}

fn screenshot_png(status: u16, body: Vec<u8>) -> Result<Vec<u8>, String> {
    if body.len() > SCREEN_LIMIT {
        return Err("Servo response too large".into());
    }
    // Servo emits compact JSON. Decode directly from its borrowed Base64
    // field instead of materializing another string up to 5.3 MiB long.
    // Escaped, formatted or error responses still take the JSON path.
    let png = if status == 200
        && let Some(raw) = body
            .strip_prefix(b"{\"value\":\"")
            .and_then(|b| b.strip_suffix(b"\"}"))
            .filter(|b| !b.contains(&b'\\'))
    {
        STANDARD.decode(raw)
    } else {
        let value = unpack(status, body, SCREEN_LIMIT)?;
        STANDARD.decode(value.as_str().ok_or("Missing Servo screenshot")?)
    }
    .map_err(|_| "Invalid Servo screenshot")?;
    if png.len() > MAX_PNG || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Invalid Servo screenshot".into());
    }
    Ok(png)
}

impl<T: Transport> Driver<T> {
    pub fn connect(mut transport: T, size: Size) -> Result<Self, String> {
        // Waiting for every network resource inside POST /url can prevent a
        // usable page from ever being painted. Observe readiness separately.
        // Some Servo builds echo "none" even though they still wait for
        // document load before each command. Bound that wait independently.
        let timeouts = json!({"pageLoad":PAGE_WAIT_MS,"script":20_000,"implicit":0});
        let options = json!({"capabilities":{"alwaysMatch":{
            "pageLoadStrategy":"none","timeouts":timeouts,"acceptInsecureCerts":false
        }}});
        let (status, body) = transport.request("POST", "/session", &options.to_string())?;
        let value = unpack(status, body, META_LIMIT)?;
        let id = value
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
            .ok_or("Invalid Servo session id")?;
        let mut driver = Self {
            transport,
            session: format!("/session/{id}"),
            size,
            previous: None,
            origin: None,
            loading: None,
            media: false,
            playing: false,
            inert: false,
        };
        let capabilities = &value["capabilities"];
        if capabilities["acceptInsecureCerts"] == true {
            return Err("Servo disabled certificate checks".into());
        }
        if capabilities["pageLoadStrategy"] != "none"
            || capabilities["timeouts"]["pageLoad"].as_u64() != Some(PAGE_WAIT_MS)
        {
            driver.command("timeouts", Some(timeouts))?;
        }
        Ok(driver)
    }
    fn command(&mut self, op: &str, data: Option<Value>) -> Result<Value, String> {
        self.attempt(op, data)?
            .ok_or_else(|| "Servo command timed out".into())
    }

    fn attempt(&mut self, op: &str, data: Option<Value>) -> Result<Option<Value>, String> {
        let method = if data.is_some() { "POST" } else { "GET" };
        let payload = data.map(|v| v.to_string()).unwrap_or_default();
        if payload.len() > META_LIMIT {
            return Err("Servo command too large".into());
        }
        let path = format!("{}/{op}", self.session);
        let (status, body) = self.transport.request(method, &path, &payload)?;
        // A load timeout can arrive after the server has already sent a
        // usable document. Probe readiness without replaying the navigation.
        // Never retry clicks, typed text or submissions on a timeout.
        if status == 500
            && method == "POST"
            && matches!(op, "url" | "execute/sync")
            && body.len() <= META_LIMIT
            && serde_json::from_slice::<Value>(&body)
                .is_ok_and(|v| v["value"]["error"] == "timeout")
        {
            return Ok(None);
        }
        unpack(
            status,
            body,
            match op {
                "source" => 2 << 20,
                _ => META_LIMIT,
            },
        )
        .map(Some)
    }
    pub fn size(&self) -> Size {
        self.size
    }

    pub fn enable_media(&mut self) {
        self.media = true;
    }

    pub fn next_tick(&self, settle: bool) -> Option<u32> {
        if self.playing {
            Some(16)
        } else {
            (settle && !self.inert).then_some(super::SETTLE_MS)
        }
    }

    pub fn set_size(&mut self, size: Size) -> Result<(), String> {
        if self.size == size {
            return Ok(());
        }
        let rect = self.command(
            "window/rect",
            Some(json!({
                "width":size.0, "height":size.1, "x":0, "y":0
            })),
        )?;
        if rect["width"].as_f64() != Some(size.0 as f64)
            || rect["height"].as_f64() != Some(size.1 as f64)
        {
            return Err("Servo rejected the requested viewport".into());
        }
        self.size = size;
        Ok(())
    }

    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Begin once. A slow document continues on visible-window ticks, with
    /// no repeat POST to the URL or replay of a user action.
    pub fn begin(&mut self, url: &Url) -> Result<Option<Snapshot>, String> {
        if !net::valid(url) {
            return Err("Invalid Servo address".into());
        }
        if self.loading() {
            return Err("Servo navigation already pending".into());
        }
        self.inert = false;
        self.playing = false;
        let since = Instant::now();
        let pending = self
            .attempt("url", Some(json!({"url":url.as_str()})))?
            .is_none();
        self.loading = Some(Navigation {
            requested: url.clone(),
            previous: self.previous.clone(),
            since,
            checks: 0,
        });
        if pending {
            return Ok(None);
        }
        self.resume()
    }

    /// Check readiness in a finite slice. Taking the pending state first
    /// ensures a rejected command cannot be repeated by a later tick.
    pub fn resume(&mut self) -> Result<Option<Snapshot>, String> {
        let mut nav = self.loading.take().ok_or("No pending Servo navigation")?;
        for _ in 0..READY_PER_TURN {
            if nav.since.elapsed() >= NAVIGATION_BUDGET || nav.checks >= MAX_READY_CHECKS {
                return Err(NAVIGATION_TIMEOUT.into());
            }
            nav.checks += 1;
            // The private ELF event loop runs only inside a request or
            // advance(). Sleeping on the UI worker would freeze its timers.
            self.transport.advance(40)?;
            let Some(state) =
                self.attempt("execute/sync", Some(json!({"script":READY,"args":[]})))?
            else {
                break;
            };
            let current = state[0]
                .as_str()
                .and_then(|s| Url::parse(s).ok())
                .filter(net::valid);
            let stamp = state[3].as_f64();
            let changed = current.is_some()
                && (current != nav.previous
                    || stamp.zip(self.origin).is_some_and(|(new, old)| new != old)
                    || (current.as_ref() == Some(&nav.requested) && self.origin.is_none()));
            let ready = matches!(state[1].as_str(), Some("interactive" | "complete"))
                || (nav.checks > 8
                    && state[2] == true
                    && nav.since.elapsed() >= Duration::from_secs(2));
            if changed && ready {
                // The script is only a readiness hint. The displayed URL
                // comes from the WebDriver endpoint on both sides of capture.
                let frame = self.snapshot()?;
                if Some(&frame.url) == nav.previous.as_ref() && current != nav.previous {
                    continue;
                }
                self.origin = stamp;
                self.inert = current.as_ref() == Some(&frame.url)
                    && state[1] == "complete"
                    && state[4] == true;
                return Ok(Some(frame));
            }
        }
        self.loading = Some(nav);
        Ok(None)
    }

    #[cfg(test)]
    fn open(&mut self, url: &Url) -> Result<Snapshot, String> {
        let mut result = self.begin(url)?;
        loop {
            if let Some(frame) = result {
                return Ok(frame);
            }
            result = self.resume()?;
        }
    }
    pub fn input(&mut self, event: Input<'_>) -> Result<Snapshot, String> {
        self.command("actions", Some(event.actions()))?;
        self.transport.advance(40)?;
        self.snapshot()
    }
    pub fn refresh(&mut self) -> Result<Snapshot, String> {
        self.transport.advance(if self.playing { 16 } else { 80 })?;
        self.snapshot()
    }

    /// Read the current serialized DOM on demand. Never attribute a later
    /// navigation's DOM to the address of the frame in the inspector.
    pub fn source(&mut self, expected: &Url) -> Result<String, String> {
        let stale = "Servo document changed during inspection";
        if &self.address()? != expected {
            return Err(stale.into());
        }
        let Value::String(source) = self.command("source", None)? else {
            return Err("Invalid Servo DOM response".into());
        };
        if &self.address()? != expected {
            return Err(stale.into());
        }
        Ok(source)
    }
    fn address(&mut self) -> Result<Url, String> {
        self.command("url", None)?
            .as_str()
            .and_then(|s| Url::parse(s).ok())
            .filter(net::valid)
            .ok_or_else(|| "Unsupported Servo location".into())
    }
    fn snapshot(&mut self) -> Result<Snapshot, String> {
        // Never show an old page under a new address if a navigation races
        // the screenshot. Try once more against the final location.
        let mut url = self.address()?;
        for _ in 0..2 {
            // Replace GET /title with one metadata request for media pages.
            // As with the normal title, never use script output as the URL.
            let (title, playing) = if self.media {
                let mut value =
                    self.command("execute/sync", Some(json!({"script":MEDIA,"args":[]})))?;
                if value[0].is_string() && value[1].is_boolean() {
                    (value[0].take(), value[1] == true)
                } else {
                    (self.command("title", None)?, false)
                }
            } else {
                (self.command("title", None)?, false)
            };
            let path = format!("{}/screenshot", self.session);
            let (status, body) = self.transport.request("GET", &path, "")?;
            let current = self.address()?;
            if url != current {
                url = current;
                continue;
            }
            let png = screenshot_png(status, body)?;
            if self.previous.as_ref() != Some(&url) {
                self.origin = None;
                self.inert = false;
            }
            self.playing = playing;
            self.previous = Some(url.clone());
            return Ok(Snapshot {
                url,
                title: html::short(title.as_str().unwrap_or_default(), 512),
                png,
                size: self.size,
            });
        }
        Err("Servo location changed repeatedly".into())
    }
}

impl<T: Transport> Drop for Driver<T> {
    fn drop(&mut self) {
        let _ = self.transport.request("DELETE", &self.session, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    struct Mock {
        replies: VecDeque<(u16, Value)>,
        log: Rc<RefCell<Vec<(String, String, String)>>>,
        turns: Rc<RefCell<Vec<u32>>>,
    }

    impl Transport for Mock {
        fn advance(&mut self, milliseconds: u32) -> Result<(), String> {
            assert!((1..=100).contains(&milliseconds));
            self.turns.borrow_mut().push(milliseconds);
            Ok(())
        }

        fn request(
            &mut self,
            method: &str,
            path: &str,
            body: &str,
        ) -> Result<(u16, Vec<u8>), String> {
            self.log
                .borrow_mut()
                .push((method.into(), path.into(), body.into()));
            let (status, value) = self
                .replies
                .pop_front()
                .expect("unexpected WebDriver request");
            Ok((status, json!({"value":value}).to_string().into_bytes()))
        }
    }

    fn mock(values: Vec<Value>) -> Mock {
        Mock {
            replies: values.into_iter().map(|v| (200, v)).collect(),
            log: Default::default(),
            turns: Default::default(),
        }
    }

    fn session(id: &str) -> Value {
        json!({"sessionId":id,"capabilities":{
            "pageLoadStrategy":"none","timeouts":{"pageLoad":PAGE_WAIT_MS},"acceptInsecureCerts":false
        }})
    }

    #[test]
    fn webdriver_keeps_one_session_and_uses_w3c_payloads_for_input() {
        let uri = json!("https://example.org/search?q=a%26b");
        let image = json!(STANDARD.encode(b"\x89PNG\r\n\x1a\nexample"));
        let transport = mock(vec![
            session("a-b_c"),
            Value::Null,
            json!(["about:blank", "complete", true, 1]),
            json!([uri, "complete", true, 2]),
            uri.clone(),
            json!("Search"),
            image.clone(),
            uri.clone(),
            Value::Null,
            uri.clone(),
            json!("Updated"),
            image,
            uri,
            Value::Null,
        ]);
        let log = transport.log.clone();
        let turns = transport.turns.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        let url = Url::parse("https://example.org/search?q=a%26b").unwrap();
        let frame = driver.open(&url).unwrap();
        assert_eq!(frame.url, url);
        assert_eq!(frame.title, "Search");
        assert_eq!(frame.png, b"\x89PNG\r\n\x1a\nexample");
        let changed = driver
            .input(Input::parse("click\n754 604", driver.size()).unwrap())
            .unwrap();
        assert_eq!(changed.title, "Updated");
        drop(driver);
        let log = log.borrow();
        assert_eq!(log[0].0, "POST");
        assert_eq!(log[0].1, "/session");
        assert_eq!(
            serde_json::from_str::<Value>(&log[0].2).unwrap()["capabilities"]["alwaysMatch"]["pageLoadStrategy"],
            "none"
        );
        assert_eq!(&*turns.borrow(), &[40, 40, 40]);
        assert_eq!(log[1].1, "/session/a-b_c/url");
        assert_eq!(
            serde_json::from_str::<Value>(&log[1].2).unwrap()["url"],
            url.as_str()
        );
        assert_eq!(log[2].1, "/session/a-b_c/execute/sync");
        assert_eq!(log[3].1, "/session/a-b_c/execute/sync");
        assert_eq!(log[6].1, "/session/a-b_c/screenshot");
        assert_eq!(log[6].0, "GET");
        assert!(log[6].2.is_empty());
        assert_eq!(log[8].1, "/session/a-b_c/actions");
        let event = serde_json::from_str::<Value>(&log[8].2).unwrap();
        assert_eq!(event["actions"][0]["actions"][0]["x"], 754);
        assert_eq!(event["actions"][0]["actions"][2]["type"], "pointerUp");
        assert_eq!(log.last().unwrap().0, "DELETE");
        assert_eq!(log.last().unwrap().1, "/session/a-b_c");
    }

    #[test]
    fn static_pages_skip_the_duplicate_capture_after_a_complete_load() {
        let target = Url::parse("https://example.org/").unwrap();
        let url = target.as_str();
        let transport = mock(vec![
            session("static"),
            Value::Null,
            json!([url, "complete", true, 1, true]),
            json!(url),
            json!("Reference"),
            json!(STANDARD.encode(b"\x89PNG\r\n\x1a\nrendered")),
            json!(url),
            Value::Null,
        ]);
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        driver.open(&target).unwrap();
        assert_eq!(driver.next_tick(true), None);
        assert_eq!(driver.next_tick(false), None);
    }

    #[test]
    fn active_media_pumps_visible_ticks_until_pause_without_an_extra_title_request() {
        let target = Url::parse("https://example.org/").unwrap();
        let url = target.as_str();
        let shot = json!(STANDARD.encode(b"\x89PNG\r\n\x1a\nrendered"));
        let transport = mock(vec![
            session("movie"),
            Value::Null,
            json!([url, "complete", true, 1, false]),
            json!(url),
            json!(["Playback", true]),
            shot.clone(),
            json!(url),
            json!(url),
            json!(["Paused", false]),
            shot,
            json!(url),
            Value::Null,
        ]);
        let log = transport.log.clone();
        let turns = transport.turns.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        driver.enable_media();
        assert_eq!(driver.open(&target).unwrap().title, "Playback");
        assert_eq!(driver.next_tick(true), Some(16));
        assert_eq!(driver.next_tick(false), Some(16));
        assert_eq!(driver.refresh().unwrap().title, "Paused");
        assert_eq!(driver.next_tick(true), Some(crate::servo::SETTLE_MS));
        assert_eq!(driver.next_tick(false), None);
        assert_eq!(&*turns.borrow(), &[40, 16]);
        assert!(
            !log.borrow()
                .iter()
                .any(|(_, path, _)| path.ends_with("/title"))
        );
    }

    #[test]
    fn redirect_during_snapshot_restarts_the_capture_with_the_final_title() {
        let next = json!("https://example.org/final");
        let image = json!(STANDARD.encode(b"\x89PNG\r\n\x1a\nnew"));
        let transport = mock(vec![
            session("test"),
            json!("https://example.org/"),
            json!("Old"),
            json!("bad image for old address"),
            next.clone(),
            json!("Final"),
            image,
            next,
            Value::Null,
        ]);
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        let data = driver.snapshot().unwrap();
        assert_eq!(data.url.path(), "/final");
        assert_eq!(data.title, "Final");
        assert!(data.png.ends_with(b"new"));
    }

    #[test]
    fn dom_inspection_is_read_only_and_rejects_a_changed_url() {
        let current = json!("https://example.org/");
        let markup = "<main><input id=\"q\"></main>";
        let transport = mock(vec![
            session("sample"),
            current.clone(),
            json!(markup),
            current.clone(),
            current.clone(),
            json!(markup),
            json!("https://example.org/next"),
            Value::Null,
        ]);
        let log = transport.log.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        let url = Url::parse("https://example.org/").unwrap();
        assert_eq!(driver.source(&url).unwrap(), markup);
        assert!(driver.source(&url).is_err());
        let log = log.borrow();
        assert_eq!(log[2].1, "/session/sample/source");
        assert!(
            log[1..]
                .iter()
                .all(|(method, _, body)| method == "GET" && body.is_empty())
        );
    }

    #[test]
    fn new_navigation_does_not_publish_blank_or_previous_document_pixels() {
        let previous = "https://example.org/";
        let target = Url::parse("https://example.org/search").unwrap();
        let final_url = "https://example.org/redirect";
        let image = STANDARD.encode(b"\x89PNG\r\n\x1a\nrendered");
        let transport = mock(vec![
            session("nav"),
            Value::Null,
            json!([previous, "complete", true, 1]),
            json!(["about:blank", "complete", true, 2]),
            json!([target.as_str(), "loading", false, 2]),
            json!([final_url, "interactive", true, 2]),
            json!(final_url),
            json!("After redirect"),
            json!(image),
            json!(final_url),
            Value::Null,
        ]);
        let log = transport.log.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        driver.previous = Some(Url::parse(previous).unwrap());
        driver.origin = Some(1.);
        let doc = driver.open(&target).unwrap();
        assert_eq!(doc.url.as_str(), final_url);
        assert_eq!(doc.title, "After redirect");
        let log = log.borrow();
        assert!(
            log[2..6]
                .iter()
                .all(|(_, path, payload)| path.ends_with("/execute/sync")
                    && !payload.contains("example.org"))
        );
        assert_eq!(
            log.iter()
                .filter(|(_, path, _)| path.ends_with("/screenshot"))
                .count(),
            1
        );
    }

    #[test]
    fn repeated_blank_document_stops_at_the_readiness_budget() {
        let mut values = vec![session("blank"), Value::Null];
        values.extend((0..MAX_READY_CHECKS).map(|_| json!(["about:blank", "complete", true, 2])));
        values.push(Value::Null);
        let transport = mock(values);
        let calls = transport.log.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        assert!(
            driver
                .open(&Url::parse("https://example.org/").unwrap())
                .is_err()
        );
        let calls = calls.borrow();
        assert_eq!(calls.len(), MAX_READY_CHECKS + 2);
        assert!(
            !calls
                .iter()
                .any(|(_, path, _)| path.ends_with("/screenshot"))
        );
    }

    #[test]
    fn accepted_window_rect_changes_pointer_limits_without_reloading() {
        let transport = mock(vec![
            session("shape"),
            json!({"width":1920,"height":993}),
            json!({"width":1910,"height":993}),
            Value::Null,
        ]);
        let log = transport.log.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        let wide = Size(1920, 993);
        assert!(Input::parse("click\n1919 992", driver.size()).is_none());
        driver.set_size(wide).unwrap();
        driver.set_size(wide).unwrap();
        assert!(Input::parse("click\n1919 992", driver.size()).is_some());
        assert!(Input::parse("click\n1920 992", driver.size()).is_none());
        assert!(driver.set_size(Size(1155, 720)).is_err());
        assert_eq!(driver.size(), wide);
        let log = log.borrow();
        assert_eq!(log.len(), 3);
        assert!(
            log[1..]
                .iter()
                .all(|(m, path, _)| m == "POST" && path.ends_with("/window/rect"))
        );
    }

    #[test]
    fn screenshot_uses_identical_limits_for_compact_and_extended_json() {
        let png = b"\x89PNG\r\n\x1a\n\xff\xff";
        let compact = json!({"value":STANDARD.encode(png)}).to_string();
        let formatted = format!("  {{ \"value\": \"{}\" }}\n", STANDARD.encode(png));
        let escaped = compact.replace('/', r#"\/"#);
        for value in [compact, formatted, escaped] {
            assert_eq!(
                screenshot_png(200, value.clone().into_bytes()).unwrap(),
                png
            );
            assert!(screenshot_png(500, value.into_bytes()).is_err());
        }
        assert!(screenshot_png(200, vec![0; SCREEN_LIMIT + 1]).is_err());
        assert!(screenshot_png(200, br#"{"value":"bad"invalid"}"#.to_vec()).is_err());
        assert!(screenshot_png(200, br#"{"value":"aGVsbG8="}"#.to_vec()).is_err());
    }

    #[test]
    fn page_timeout_can_read_a_committed_document_without_repeating_navigation() {
        let mut caps = session("slow");
        caps["capabilities"]["pageLoadStrategy"] = json!("normal");
        let url = "https://example.org/";
        let mut transport = mock(vec![
            caps,
            Value::Null,
            json!({"error":"timeout"}),
            json!({"error":"timeout"}),
            json!([url, "interactive", true, 1]),
            json!(url),
            json!("Search"),
            json!(STANDARD.encode(b"\x89PNG\r\n\x1a\nrendered")),
            json!(url),
            json!({"error":"timeout"}),
            Value::Null,
        ]);
        for i in [2, 3, 9] {
            transport.replies[i].0 = 500;
        }
        let log = transport.log.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        let target = Url::parse(url).unwrap();
        assert!(driver.begin(&target).unwrap().is_none());
        assert_eq!(log.borrow().len(), 3);
        assert!(driver.loading());
        assert!(driver.begin(&target).is_err());
        assert!(driver.resume().unwrap().is_none());
        assert_eq!(log.borrow().len(), 4);
        let frame = driver.resume().unwrap().unwrap();
        assert!(!driver.loading());
        assert!(driver.resume().is_err());
        assert_eq!(frame.url.as_str(), url);
        assert!(driver.input(Input::Key('a')).is_err());
        let log = log.borrow();
        assert!(log[1].1.ends_with("/timeouts"));
        let request = serde_json::from_str::<Value>(&log[1].2).unwrap();
        assert_eq!(request["pageLoad"], PAGE_WAIT_MS);
        assert_eq!(
            log.iter()
                .filter(|(method, path, _)| method == "POST" && path.ends_with("/url"))
                .count(),
            1
        );
        assert_eq!(
            log.iter()
                .filter(|(_, path, _)| path.ends_with("/actions"))
                .count(),
            1
        );
        let mut unsafe_caps = session("wrong");
        unsafe_caps["capabilities"]["acceptInsecureCerts"] = Value::Bool(true);
        assert!(Driver::connect(mock(vec![unsafe_caps, Value::Null]), Size::default()).is_err());
    }

    #[test]
    fn a_navigation_turn_has_a_time_and_command_limit() {
        let target = Url::parse("https://example.org/").unwrap();
        let mut replies = vec![session("busy"), Value::Null];
        replies.extend((0..READY_PER_TURN).map(|_| json!(["about:blank", "loading", false, 1])));
        replies.push(Value::Null);
        let transport = mock(replies);
        let log = transport.log.clone();
        let mut driver = Driver::connect(transport, Size::default()).unwrap();
        assert!(driver.begin(&target).unwrap().is_none());
        assert_eq!(log.borrow().len(), READY_PER_TURN + 2);
        driver.loading.as_mut().unwrap().since -= NAVIGATION_BUDGET;
        assert!(matches!(driver.resume(), Err(message) if message == NAVIGATION_TIMEOUT));
        assert_eq!(log.borrow().len(), READY_PER_TURN + 2);
        assert!(!driver.loading());
    }

    #[test]
    fn malformed_webdriver_input_cannot_select_a_command_or_inject_json() {
        for text in [
            "click\n1280 0",
            "click\n0 720",
            "click\n0 -1",
            "click\n0 0 extra",
            "scroll\n1 2 -5000 0",
            "scroll\n1 2 0 0",
            "key\n/execute/sync",
            "text\n\u{e003}",
            "text\nabc\nxyz",
            "javascript\n1",
        ] {
            assert!(Input::parse(text, Size::default()).is_none(), "{text}");
        }
        let actions = Input::parse("text\nЯ\"", Size::default())
            .unwrap()
            .actions();
        assert_eq!(actions["actions"][0]["actions"][0]["value"], "Я");
        assert_eq!(actions["actions"][3]["actions"][0]["value"], "\"");
        let scroll = Input::parse("scroll\n21 34 -23 45", Size::default())
            .unwrap()
            .actions();
        assert_eq!(scroll["actions"][0]["actions"][0]["deltaX"], -23);
        let enter = Input::parse("key\nenter", Size::default())
            .unwrap()
            .actions();
        assert_eq!(enter["actions"][0]["actions"][1]["value"], "\u{e007}");
        for id in ["", "../other", "evil?test", "evil\n"] {
            assert!(Driver::connect(mock(vec![json!({"sessionId":id})]), Size::default()).is_err());
        }
        assert!(unpack(500, br#"{"value":null}"#.to_vec(), META_LIMIT).is_err());
        assert!(unpack(200, br#"{"value":{"error":"bad"}}"#.to_vec(), META_LIMIT).is_err());
        assert!(unpack(200, b"{}".to_vec(), META_LIMIT).is_err());
        assert!(unpack(200, vec![b'x'; META_LIMIT + 1], META_LIMIT).is_err());
    }

    #[test]
    fn text_tick_keeps_every_down_and_up_ordered_on_one_keyboard() {
        for text in ["oo", "её еЁ 👋", "🙂".repeat(128).as_str()] {
            let data = Input::Text(text).actions();
            assert!(data.to_string().len() <= META_LIMIT);
            let bursts = data["actions"].as_array().unwrap();
            assert_eq!(bursts.len(), text.chars().count() * 2);
            for (pair, ch) in bursts.chunks_exact(2).zip(text.chars()) {
                for (event, kind) in pair.iter().zip(["keyDown", "keyUp"]) {
                    assert_eq!(event["type"], "key");
                    assert_eq!(event["id"], "keyboard");
                    let tick = event["actions"].as_array().unwrap();
                    assert_eq!(
                        tick.as_slice(),
                        [json!({"type":kind,"value":ch.to_string()})]
                    );
                }
            }
        }
    }
}
