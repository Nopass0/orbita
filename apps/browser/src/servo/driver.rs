//! Bounded WebDriver messages for one private, in-guest browser process.
//! The workspace can express user input only. Protocol paths, session IDs
//! and capabilities are never supplied by the page or by UI resources.
use super::{HEIGHT, MAX_PNG, WIDTH};
use crate::{html, net};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use url::Url;

const META_LIMIT: usize = 64 * 1024;
const SCREEN_LIMIT: usize = (MAX_PNG + 2) / 3 * 4 + 1024;

pub(super) trait Transport {
    fn request(&mut self, method: &str, path: &str, body: &str) -> Result<(u16, Vec<u8>), String>;
}

pub(super) struct Driver<T: Transport> {
    transport: T,
    session: String,
}

pub(super) struct Snapshot {
    pub url: Url,
    pub title: String,
    pub png: Vec<u8>,
}

pub(super) enum Input<'a> {
    Click(u32, u32),
    Scroll(u32, u32, i32, i32),
    Text(&'a str),
    Key(char),
}

impl<'a> Input<'a> {
    pub fn parse(payload: &'a str) -> Option<Self> {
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
                if x >= WIDTH || y >= HEIGHT {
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
        fn keys(chars: impl IntoIterator<Item = char>) -> Value {
            let mut actions = Vec::new();
            for key in chars {
                let value = key.to_string();
                actions.push(json!({"type":"keyDown","value":value}));
                actions.push(json!({"type":"keyUp","value":value}));
            }
            json!({"type":"key","id":"keyboard","actions":actions})
        }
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
            Self::Text(text) => keys(text.chars()),
            Self::Key(key) => keys([key]),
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

impl<T: Transport> Driver<T> {
    pub fn connect(mut transport: T) -> Result<Self, String> {
        let (status, body) = transport.request("POST", "/session", r#"{"capabilities":{}}"#)?;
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
        Ok(Self {
            transport,
            session: format!("/session/{id}"),
        })
    }
    fn command(&mut self, op: &str, data: Option<Value>) -> Result<Value, String> {
        let method = if data.is_some() { "POST" } else { "GET" };
        let payload = data.map(|v| v.to_string()).unwrap_or_default();
        if payload.len() > META_LIMIT {
            return Err("Servo command too large".into());
        }
        let path = format!("{}/{op}", self.session);
        let (status, body) = self.transport.request(method, &path, &payload)?;
        unpack(
            status,
            body,
            if op == "screenshot" {
                SCREEN_LIMIT
            } else {
                META_LIMIT
            },
        )
    }
    pub fn open(&mut self, url: &Url) -> Result<Snapshot, String> {
        if !net::valid(url) {
            return Err("Invalid Servo address".into());
        }
        self.command("url", Some(json!({"url":url.as_str()})))?;
        self.snapshot()
    }
    pub fn input(&mut self, event: Input<'_>) -> Result<Snapshot, String> {
        self.command("actions", Some(event.actions()))?;
        self.snapshot()
    }
    fn address(&mut self) -> Result<Url, String> {
        self.command("url", None)?
            .as_str()
            .and_then(|s| Url::parse(s).ok())
            .filter(net::valid)
            .ok_or_else(|| "Unsupported Servo location".into())
    }
    pub fn snapshot(&mut self) -> Result<Snapshot, String> {
        // Never show an old page under a new address if a navigation races
        // the screenshot. Try once more against the final location.
        let mut url = self.address()?;
        for _ in 0..2 {
            let title = self.command("title", None)?;
            let screenshot = self.command("screenshot", None)?;
            let current = self.address()?;
            if url != current {
                url = current;
                continue;
            }
            let png = STANDARD
                .decode(screenshot.as_str().ok_or("Missing Servo screenshot")?)
                .map_err(|_| "Invalid Servo screenshot")?;
            if png.len() > MAX_PNG || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err("Invalid Servo screenshot".into());
            }
            return Ok(Snapshot {
                url,
                title: html::short(title.as_str().unwrap_or_default(), 512),
                png,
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
    }

    impl Transport for Mock {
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
        }
    }

    #[test]
    fn webdriver_keeps_one_session_and_uses_w3c_payloads_for_input() {
        let uri = json!("https://example.org/search?q=a%26b");
        let image = json!(STANDARD.encode(b"\x89PNG\r\n\x1a\nexample"));
        let transport = mock(vec![
            json!({"sessionId":"a-b_c"}),
            Value::Null,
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
        let mut driver = Driver::connect(transport).unwrap();
        let url = Url::parse("https://example.org/search?q=a%26b").unwrap();
        let frame = driver.open(&url).unwrap();
        assert_eq!(frame.url, url);
        assert_eq!(frame.title, "Search");
        assert_eq!(frame.png, b"\x89PNG\r\n\x1a\nexample");
        let changed = driver
            .input(Input::parse("click\n754 604").unwrap())
            .unwrap();
        assert_eq!(changed.title, "Updated");
        drop(driver);
        let log = log.borrow();
        assert_eq!(log[0].0, "POST");
        assert_eq!(log[0].1, "/session");
        assert_eq!(log[1].1, "/session/a-b_c/url");
        assert_eq!(
            serde_json::from_str::<Value>(&log[1].2).unwrap()["url"],
            url.as_str()
        );
        assert_eq!(log[4].1, "/session/a-b_c/screenshot");
        assert_eq!(log[4].0, "GET");
        assert!(log[4].2.is_empty());
        assert_eq!(log[6].1, "/session/a-b_c/actions");
        let event = serde_json::from_str::<Value>(&log[6].2).unwrap();
        assert_eq!(event["actions"][0]["actions"][0]["x"], 754);
        assert_eq!(event["actions"][0]["actions"][2]["type"], "pointerUp");
        assert_eq!(log.last().unwrap().0, "DELETE");
        assert_eq!(log.last().unwrap().1, "/session/a-b_c");
    }

    #[test]
    fn redirect_during_snapshot_restarts_the_capture_with_the_final_title() {
        let next = json!("https://example.org/final");
        let image = json!(STANDARD.encode(b"\x89PNG\r\n\x1a\nnew"));
        let transport = mock(vec![
            json!({"sessionId":"test"}),
            json!("https://example.org/"),
            json!("Old"),
            json!("bad image for old address"),
            next.clone(),
            json!("Final"),
            image,
            next,
            Value::Null,
        ]);
        let mut driver = Driver::connect(transport).unwrap();
        let data = driver.snapshot().unwrap();
        assert_eq!(data.url.path(), "/final");
        assert_eq!(data.title, "Final");
        assert!(data.png.ends_with(b"new"));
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
            assert!(Input::parse(text).is_none(), "{text}");
        }
        let actions = Input::parse("text\nЯ\"").unwrap().actions();
        assert_eq!(actions["actions"][0]["actions"][0]["value"], "Я");
        assert_eq!(actions["actions"][0]["actions"][3]["value"], "\"");
        let scroll = Input::parse("scroll\n21 34 -23 45").unwrap().actions();
        assert_eq!(scroll["actions"][0]["actions"][0]["deltaX"], -23);
        let enter = Input::parse("key\nenter").unwrap().actions();
        assert_eq!(enter["actions"][0]["actions"][1]["value"], "\u{e007}");
        for id in ["", "../other", "evil?test", "evil\n"] {
            assert!(Driver::connect(mock(vec![json!({"sessionId":id})])).is_err());
        }
        assert!(unpack(500, br#"{"value":null}"#.to_vec(), META_LIMIT).is_err());
        assert!(unpack(200, br#"{"value":{"error":"bad"}}"#.to_vec(), META_LIMIT).is_err());
        assert!(unpack(200, b"{}".to_vec(), META_LIMIT).is_err());
        assert!(unpack(200, vec![b'x'; META_LIMIT + 1], META_LIMIT).is_err());
    }
}
