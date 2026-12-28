//! No IO occurs here. loadUrl creates a bounded, immutable request. An
//! embedder must show the exact origin and obtain consent before navigation.
use super::*;
use crate::dex::WebCall;

/// One foreground WebView, independent from the user's browser session.
#[derive(Clone, Default, Debug, Eq, PartialEq)]
pub struct WebRequest {
    /// Initial HTTP(S) URL. The embedder validates it with its own URL parser.
    pub url: String,
    /// Whether the application requested JavaScript. Off by default.
    pub javascript: bool,
    /// Request for ephemeral, per-surface DOM storage.
    pub dom_storage: bool,
    /// The app requested file access. Never a grant.
    pub file_access_requested: bool,
}

#[derive(Default, Clone)]
pub(super) struct WebState {
    pub(super) node: Option<usize>,
    allocated: bool,
    initialized: bool,
    attached: bool,
    pub(super) confirming: Option<bool>,
    pub(super) request: WebRequest,
}

// Only a printable, unambiguous ASCII URL may reach the consent prompt.
// Address::parse enforces the browser's stricter origin / port rules.
pub(super) fn valid_url(url: &str) -> bool {
    http_address(url, 512)
}

// The WebView and browser have different URL budgets. Both reject
// credentials and ambiguous authorities before a system prompt is built.
pub(super) fn http_address(url: &str, limit: usize) -> bool {
    let Some(path) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let host = path.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
        && host.len() <= 96
        && !host.contains(['@', '%'])
        && url.len() <= limit
        && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}

impl Activity {
    /// Current requested document. Merely inspecting this does not send data.
    pub fn web_request(&self) -> Option<&WebRequest> {
        if self.closed || self.state.web.request.url.is_empty() {
            return None;
        }
        Some(&self.state.web.request)
    }

    /// Dispatch a script alert to the registered WebChromeClient. Only a
    /// Toast can leave this callback. No navigation, writes or new grants.
    /// A false return leaves displaying the message to the embedder.
    pub fn web_alert(&mut self, message: &str) -> Result<bool> {
        let request = self.web_request().ok_or(Bad)?;
        if !request.javascript || !crate::xml::visible(message, 1024) {
            return Err(Bad);
        }
        let Some(id) = self.program.web_alert.filter(|_| self.state.web.attached) else {
            return Ok(false);
        };
        let mut trial = self.state.clone();
        trial.toast = None;
        trial.web.confirming = Some(false);
        let mut budget = Budget::new(&trial)?;
        let url = trial.keep_text(&request.url, &mut budget.live)?;
        let text = trial.keep_text(message, &mut budget.live)?;
        let args = [
            Value::WebClient,
            Value::Object(trial.web.node.ok_or(Bad)?),
            url,
            text,
            Value::JsResult,
        ];
        let frame = Frame::new(&self.program, id, &args)?;
        let result = trial.run(&self.program, frame, &mut budget)?;
        match (result, trial.web.confirming) {
            (Some(Value::Int(1)), Some(true)) if trial.pending.is_none() => {
                self.state.toast = trial.toast;
                Ok(true)
            }
            (Some(Value::Int(0)), Some(false)) => Ok(false),
            _ => Err(Bad),
        }
    }
}

impl State {
    pub(super) fn web_client(&mut self) -> Result<Value> {
        if core::mem::replace(&mut self.web.allocated, true) {
            return Err(Error::Limit);
        }
        Ok(Value::WebClient)
    }

    pub(super) fn web_call(
        &mut self,
        p: &Program,
        op: WebCall,
        args: &[Value],
        budget: &mut Budget,
    ) -> Result<Option<Value>> {
        use Value::{Int, Object, WebClient, WebSettings};
        use WebCall::*;
        if op == Confirm {
            if args != [Value::JsResult] || self.web.confirming != Some(false) {
                return Err(Bad);
            }
            self.web.confirming = Some(true);
            return Ok(None);
        }
        if !self.web.request.url.is_empty() || self.intent.incoming_text {
            return Err(Error::Framework);
        }
        if let Some(Object(i) | WebSettings(i)) = args.first() {
            if self.object(*i)?.kind != Node::Web || self.web.node.is_some_and(|n| n != *i) {
                return Err(Bad);
            }
            self.web.node = Some(*i);
        }
        match (op, args) {
            (ClientInit, [WebClient]) if self.web.allocated && !self.web.initialized => {
                self.web.initialized = true;
            }
            (SetClient, [Object(_), WebClient]) if self.web.initialized => self.web.attached = true,
            (GetSettings, [Object(i)]) => return Ok(Some(WebSettings(*i))),
            (JavaScript, [WebSettings(_), Int(v @ (0 | 1))]) => {
                self.web.request.javascript = *v != 0
            }
            (DomStorage, [WebSettings(_), Int(v @ (0 | 1))]) => {
                self.web.request.dom_storage = *v != 0
            }
            (FileAccess, [WebSettings(_), Int(v @ (0 | 1))]) => {
                self.web.request.file_access_requested = *v != 0
            }
            // Recognized hints only. Native surfaces have no persistent cache
            // and follow system scrolling settings.
            (CacheMode, [WebSettings(_), Int(-1..=3)])
            | (AppCache, [WebSettings(_), Int(0 | 1)])
            | (OverScroll, [Object(_), Int(0..=2)]) => {}
            (Load, [Object(_), url]) => {
                let url = url.string_ref(p, self)?;
                budget.charge(url.len())?;
                if !valid_url(&url) {
                    return Err(Error::Framework);
                }
                self.web.request.url = url.to_string();
            }
            _ => return Err(Error::Framework),
        }
        Ok(None)
    }
}
