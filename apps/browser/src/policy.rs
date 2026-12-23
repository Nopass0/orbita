//! HTTP document policy. Restrict the enabled subset to capabilities that
//! Orbita actually implements. Unknown directives and meta policies retain
//! the static reader fallback. Never include per-response nonces in logs.
use content_security_policy::{
    CheckResult, CspList, Destination, Element, Initiator, InlineCheckType, ParserMetadata,
    PolicyDisposition, PolicySource, Request,
};
use std::{borrow::Cow, fmt, sync::Arc};
use url::Url;

#[derive(Clone)]
pub(crate) struct Policy {
    rules: Arc<CspList>,
    supported: bool,
    names: Vec<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            rules: Arc::new(CspList(Vec::new())),
            supported: true,
            names: Vec::new(),
        }
    }
}

impl fmt::Debug for Policy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Policy")
            .field("directives", &self.names)
            .field("supported", &self.supported)
            .finish()
    }
}

impl Policy {
    /// Parse enforced headers separately. An additional policy can only
    /// restrict requests, never replace a previous policy on the same response.
    pub(crate) fn header(&mut self, value: &str) {
        if !self.supported {
            return;
        }
        let mut present = false;
        for directive in value.split([';', ',']) {
            let mut fields = directive.split_ascii_whitespace();
            let Some(name) = fields.next() else { continue };
            present = true;
            if name.len() > 40
                || !name.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-')
                || self.names.len() >= 24
            {
                self.supported = false;
                return;
            }
            let key = name.to_ascii_lowercase();
            let recognized = match key.as_str() {
                // Reports are not sent. Object elements do not instantiate
                // plug-ins. Protected pages never change the document base.
                "base-uri" | "object-src" | "report-uri" | "report-to" | "script-src"
                | "script-src-elem" | "script-src-attr" => true,
                "require-trusted-types-for" => {
                    fields.next() == Some("'script'") && fields.next().is_none()
                }
                _ => false,
            };
            self.names.push(key);
            self.supported &= recognized;
        }
        self.supported &= present;
        if !self.supported {
            return;
        }
        let rules = CspList::parse(value, PolicySource::Header, PolicyDisposition::Enforce);
        if rules.0.is_empty() || !rules.is_valid() {
            self.supported = false;
            return;
        }
        Arc::make_mut(&mut self.rules).append(rules);
    }

    pub(crate) fn enabled(&self) -> bool {
        self.supported
    }
    pub(crate) fn constrained(&self) -> bool {
        !self.names.is_empty() || !self.supported
    }
    pub(crate) fn names(&self) -> String {
        self.names.join(", ")
    }

    pub(crate) fn flags(&self) -> String {
        let trusted = self
            .names
            .iter()
            .any(|name| name == "require-trusted-types-for");
        let compile = !self.constrained()
            || self.rules.is_js_evaluation_allowed("").0 == CheckResult::Allowed;
        // Event attributes are kept inert for every protected document.
        format!("[{trusted},{compile},{}]", !self.constrained())
    }

    pub(crate) fn inline(&self, nonce: Option<&str>, source: &str) -> bool {
        self.enabled()
            && (!self.constrained()
                || self
                    .rules
                    .should_elements_inline_type_behavior_be_blocked(
                        &Element {
                            nonce: nonce.map(Cow::Borrowed),
                        },
                        InlineCheckType::Script,
                        source,
                    )
                    .0
                    == CheckResult::Allowed)
    }

    pub(crate) fn external(
        &self,
        page: &Url,
        url: &Url,
        nonce: Option<&str>,
        integrity: Option<&str>,
        from_parser: bool,
    ) -> bool {
        if !self.enabled() {
            return false;
        }
        if !self.constrained() {
            return true;
        }
        // Outer fetch still verifies TLS, origins, response type and SRI.
        // CSP can decline a resource but cannot grant network capabilities.
        let request = Request {
            url: url.clone(),
            current_url: url.clone(),
            origin: page.origin(),
            redirect_count: 0,
            destination: Destination::Script,
            initiator: Initiator::None,
            nonce: nonce.unwrap_or_default().into(),
            integrity_metadata: integrity.unwrap_or_default().into(),
            parser_metadata: if from_parser {
                ParserMetadata::ParserInserted
            } else {
                ParserMetadata::NotParserInserted
            },
        };
        self.rules.should_request_be_blocked(&request).0 == CheckResult::Allowed
    }
}

/// Match parsed meta elements, not strings in scripts or examples. A meta
/// policy currently selects static rendering, including entity-encoded text.
pub(crate) fn has_meta_policy(input: &str) -> bool {
    use html5gum::{
        Span, Tokenizer,
        emitters::callback::{CallbackEmitter, CallbackEvent},
    };
    if !input
        .as_bytes()
        .windows(10)
        .any(|v| v.eq_ignore_ascii_case(b"http-equiv"))
    {
        return false;
    }
    let mut meta = false;
    let mut field = false;
    let mut emitter = CallbackEmitter::new(|event: CallbackEvent<'_>, _: Span<()>| -> Option<()> {
        match event {
            CallbackEvent::OpenStartTag { name } => {
                meta = name.eq_ignore_ascii_case(b"meta");
                field = false;
            }
            CallbackEvent::AttributeName { name } => {
                field = meta && name.eq_ignore_ascii_case(b"http-equiv")
            }
            CallbackEvent::AttributeValue { value }
                if field
                    && value
                        .trim_ascii()
                        .eq_ignore_ascii_case(b"content-security-policy") =>
            {
                return Some(());
            }
            _ => {}
        }
        None
    });
    emitter.naively_switch_states(true);
    Tokenizer::new_with_emitter(input, emitter).next().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_approved_scripts_enter_the_parser_and_second_headers_restrict_further() {
        let page = Url::parse("https://example.org/").unwrap();
        let src = page.join("bundle.js").unwrap();
        let mut p = Policy::default();
        p.header("base-uri 'self'; object-src 'none'; script-src 'nonce-Ym91bmRlZA==' 'strict-dynamic' 'unsafe-inline' https:; report-uri /reports");
        assert!(p.enabled());
        assert!(p.inline(Some("Ym91bmRlZA=="), "run()"));
        assert!(!p.inline(None, "run()"));
        assert!(!p.external(&page, &src, None, None, true));
        assert!(p.external(&page, &src, Some("Ym91bmRlZA=="), None, true));
        assert!(!format!("{p:?}").contains("Ym91bmRlZA"));
        p.header("script-src 'none'");
        assert!(!p.inline(Some("Ym91bmRlZA=="), "run()"));
        assert!(!p.external(&page, &src, Some("Ym91bmRlZA=="), None, true));
    }
    #[test]
    fn unimplemented_or_malformed_capabilities_keep_reader_mode() {
        for value in [
            "",
            "sandbox",
            "default-src 'none'",
            "require-trusted-types-for other",
            "unknown-option",
        ] {
            let mut p = Policy::default();
            p.header(value);
            assert!(!p.enabled(), "{value}");
            assert!(!p.inline(None, "alert(1)"));
        }
    }
}
