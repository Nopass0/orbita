//! An exact direct launcher callback. Ambiguity or unsupported matching
//! rules disable this path without breaking normal launcher discovery.
use super::*;

#[derive(Default)]
pub(super) struct Receiver {
    data: Option<String>,
    members: u8,
    candidate: Option<(String, String)>,
    ambiguous: bool,
}

impl Receiver {
    pub(super) fn observe(&mut self, tag: &str, depth: usize, attrs: &Attrs<'_>, package: &str) {
        if depth == 3 {
            self.members = if tag == "intent-filter" { 0 } else { 16 };
            self.data = None;
            return;
        }
        if depth < 4 || self.members >= 16 {
            return;
        }
        let name = (attrs.0.len() == 1).then(|| attrs.text("name")).flatten();
        let bit = match (depth, tag, name) {
            (4, "action", Some("android.intent.action.VIEW")) => 1,
            (4, "category", Some("android.intent.category.DEFAULT")) => 2,
            (4, "category", Some("android.intent.category.BROWSABLE")) => 4,
            (4, "data", _) if attrs.0.len() == 3 => {
                self.data = exact(attrs, package);
                8
            }
            _ => 16,
        };
        self.members |= if self.members & bit != 0 { 16 } else { bit };
    }

    pub(super) fn finish(&mut self, class: &str) {
        if self.members == 15
            && let Some(endpoint) = self.data.take()
        {
            let next = (String::from(class), endpoint);
            if self.candidate.as_ref().is_some_and(|old| old != &next) {
                self.ambiguous = true;
            }
            self.candidate = Some(next);
        }
    }

    pub(super) fn endpoint(self, info: &Info) -> Option<String> {
        let (class, endpoint) = self.candidate?;
        (!self.ambiguous && info.launcher_alias.is_none() && info.launcher.as_ref() == Some(&class))
            .then_some(endpoint)
    }
}

fn exact(attrs: &Attrs<'_>, package: &str) -> Option<String> {
    let host = attrs.text("host")?;
    let path = attrs.text("path")?;
    // Scheme belongs only to this installed package. No wildcard hosts,
    // prefixes, ports, escapes, userinfo, root path or path traversal.
    if attrs.text("scheme")? != package
        || !package
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
        || host.len() > 96
        || !host.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        || path.len() > 128
        || !path.strip_prefix('/')?.split('/').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
    {
        return None;
    }
    Some(format!("{package}://{host}{path}"))
}
