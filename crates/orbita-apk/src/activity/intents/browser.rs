//! Data-only VIEW returns. No global scheme registry, implicit activity
//! resolution, content URI grant or callback that can execute a URL.
use super::*;

/// One pending browser visit. UI must also bind it to the calling window,
/// installed file identity and the original HTTPS origin. Never log it.
pub struct BrowserRoute {
    endpoint: String,
    state: String,
}

/// One validated reply. The data is deliberately opaque to the shell.
/// Dropping the prompt drops the reply; it cannot be replayed or cloned.
pub struct BrowserReply {
    target: String,
    uri: Arc<str>,
}

fn atom(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
}

impl BrowserRoute {
    fn new(endpoint: &str, visit: &str) -> Option<Self> {
        if visit.len() > 2048 || !visit.starts_with("https://") || visit.contains(['#', ';']) {
            return None;
        }
        let (_, query) = visit.split_once('?')?;
        let mut state = None;
        let mut redirect = None;
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=')?;
            if !atom(name) {
                return None;
            }
            match name {
                "state" if state.is_none() && (16..=128).contains(&value.len()) && atom(value) => {
                    state = Some(String::from(value));
                }
                "redirect_uri" if redirect.is_none() => {
                    redirect = Some(uri::decode(value, true).ok()?);
                }
                "response_type" if value == "code" => {}
                "state" | "redirect_uri" | "response_type" | "access_token" | "id_token" => {
                    return None;
                }
                _ => {}
            }
        }
        (redirect? == endpoint).then_some(Self {
            endpoint: String::from(endpoint),
            state: state?,
        })
    }

    /// Check the exact manifest path and original state. Only a single
    /// bounded scalar result is accepted. No fragments, extraneous fields,
    /// duplicated keys, encoded delimiters, streams or path-like data.
    pub fn accepts(&self, raw: &str) -> bool {
        if raw.len() > 1024 {
            return false;
        }
        let Some((endpoint, query)) = raw.split_once('?') else {
            return false;
        };
        if endpoint != self.endpoint {
            return false;
        }
        let (mut matched, mut result) = (false, false);
        for pair in query.split('&') {
            let Some((key, value)) = pair.split_once('=') else {
                return false;
            };
            match key {
                "state" if !matched && value == self.state => matched = true,
                "result" | "code" | "error" if !result && value.len() <= 512 && atom(value) => {
                    result = true
                }
                _ => return false,
            }
        }
        matched && result
    }

    /// Consume the bound request exactly once, after a real browser click.
    pub fn receive(self, raw: &str) -> Option<BrowserReply> {
        self.accepts(raw).then(|| BrowserReply {
            target: self.endpoint,
            uri: Arc::from(raw),
        })
    }
}

impl BrowserReply {
    /// Receiver endpoint without the private query.
    pub fn endpoint(&self) -> &str {
        &self.target
    }
}

impl Activity {
    fn browser_endpoint(&self) -> Option<&str> {
        (self.depth() == 1
            && self.state.intent.main
            && self.state.pending.is_none()
            && self.state.camera.pending.is_none()
            && self.state.media.is_none())
        .then_some(self.program.browser_callback.as_deref())?
    }

    /// Try to bind one app-initiated browser navigation to this launcher.
    /// The UI checks transport policy and asks before visiting the page.
    pub fn browser_route(&self, visit: &str) -> Option<BrowserRoute> {
        BrowserRoute::new(self.browser_endpoint()?, visit)
    }

    /// Start a new VIEW instance of this same launcher. The caller must
    /// obtain a second explicit confirmation before invoking this method.
    pub fn browser_reply(&mut self, reply: BrowserReply) -> Result<()> {
        if self.browser_endpoint() != Some(reply.endpoint()) {
            return Err(Bad);
        }
        let mut next = Intent::new(self.program.entry);
        next.link = Some(reply.uri);
        let mut state = self.state.clone();
        state.pending = Some(Action::Start(next));
        self.publish(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    use alloc::format;

    const APK: &[u8] = include_bytes!("../../../tests/returning/Returning.apk");
    const TARGET: &str = "dev.orbita.returning://callback/finish";
    const DEMO: &str = "https://10.0.2.101/complete?redirect_uri=dev.orbita.returning%3A%2F%2Fcallback%2Ffinish&state=DemoRequest123456";
    const REPLY: &str =
        "dev.orbita.returning://callback/finish?state=DemoRequest123456&result=Ready";

    #[test]
    fn returning_activity_receives_one_answer_and_finishes_back_to_its_origin() {
        let package = Package::inspect(APK.to_vec()).unwrap();
        assert_eq!(package.info().browser_callback.as_deref(), Some(TARGET));
        let mut app = package.launch().unwrap();
        assert_eq!(app.views()[0].text, "Browser round trip");
        let Some(ExternalIntent::Browser(raw)) = app.click_for_handoff(1).unwrap() else {
            panic!("expected browser action")
        };
        assert_eq!(&*raw, DEMO);
        let reply = app.browser_route(&raw).unwrap().receive(REPLY).unwrap();
        assert_eq!(reply.endpoint(), TARGET);
        app.browser_reply(reply).unwrap();
        assert_eq!(app.depth(), 2);
        assert_eq!(app.views()[0].text, "Ready");
        assert_eq!(app.views()[1].text, "Back");
        assert!(app.browser_route(DEMO).is_none());
        app.click(1).unwrap();
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[0].text, "Browser round trip");
        let mut other =
            Package::inspect(include_bytes!("../../../tests/pocket/Pocket.apk").to_vec())
                .unwrap()
                .launch()
                .unwrap();
        let reply = app.browser_route(DEMO).unwrap().receive(REPLY).unwrap();
        assert!(other.browser_reply(reply).is_err());
        assert_eq!(other.depth(), 1);
    }

    #[test]
    fn reject_confused_destinations_state_changes_and_additional_payloads() {
        for source in [
            DEMO.replace("https:", "http:"),
            DEMO.replace("state=", "state=ab&state="),
            DEMO.replace("state=", "s%74ate="),
            DEMO.replace("DemoRequest123456", "short"),
            DEMO.replace("finish", "finish%2F"),
            DEMO.replace("returning", "another"),
            format!("{DEMO}&redirect_uri={TARGET}"),
            format!("{DEMO}&response_type=token"),
            format!("{DEMO}#part"),
        ] {
            assert!(BrowserRoute::new(TARGET, &source).is_none());
        }
        let route = BrowserRoute::new(TARGET, DEMO).unwrap();
        for raw in [
            REPLY.replace("Ready", "file:///home/user/test"),
            REPLY.replace("Ready", "content%3A%2F%2Fguest"),
            REPLY.replace("result", "access_token"),
            REPLY.replace("callback", "callback.test"),
            REPLY.replace("callback", "user@callback"),
            REPLY.replace("finish", "finish/next"),
            REPLY.replace("DemoRequest123456", "DemoRequest654321"),
            REPLY.replace("state=DemoRequest123456&", ""),
            format!("{REPLY}&state=DemoRequest123456"),
            format!("{REPLY}&error=bad"),
            format!("{REPLY}&extra=extra"),
            format!("{REPLY}#frag"),
            format!("{REPLY}{}", "a".repeat(512)),
        ] {
            assert!(!route.accepts(&raw));
        }
        assert!(route.accepts(&REPLY.replace("result", "error")));
        assert!(route.accepts(&REPLY.replace("result", "code")));
    }
}
