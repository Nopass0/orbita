//! A diagnostic guest can report why delivery stopped after a successful GET.
//! Values are fixed counters. Never retain URLs, snippets, headers or exception text.
#[cfg(test)]
use super::SCRIPT_BYTES;
use super::{Request, Resources, Role, STYLES};
use alloc::collections::BTreeMap;

// Order on the js-missing trace. One reason per missing initial script,
// regardless of how many unrelated resources failed on the same page.
#[derive(Clone, Copy)]
pub(super) enum Missing {
    RequestLimit,
    Policy,
    Integrity,
    Transport,
    Http,
    Body,
    Other,
}

#[derive(Default)]
pub(in crate::apps::browser) struct MissingScripts(BTreeMap<u32, Missing>);

impl MissingScripts {
    pub(in crate::apps::browser) fn count(&self, key: u32, counts: &mut [u32; 7]) {
        let reason = self.0.get(&key).copied().unwrap_or(Missing::Other);
        counts[reason as usize] += 1;
    }
}

#[derive(Default)]
pub(super) struct Assets {
    pub(super) loaded: u32,
    large: u32,
    scripts: u32,
    styles: u32,
    mime: u32,
    pub(super) encoding: u32,
    pub(super) integrity: u32,
    pub(super) policy: u32,
    pub(super) transport: u32,
    pub(super) http: u32,
    pub(super) total: u32,
    pub(super) pictures: u32,
    pub(super) missing: Option<MissingScripts>,
}

impl Assets {
    pub(super) fn reject(&mut self, role: Role, key: u32, reason: Missing) {
        if role == Role::Script
            && let Some(scripts) = &mut self.missing
        {
            scripts.0.insert(key, reason);
        }
    }

    pub(super) fn rejected_request(&mut self, request: &Request, reason: Missing) {
        self.reject(request.role, request.key, reason);
    }
}

impl Resources {
    // Drop the keys after planning the batch. Later scripts cannot allocate
    // entries or change the causes reported for the original document.
    pub(in crate::apps::browser) fn take_missing_scripts(&mut self) -> MissingScripts {
        self.diagnostics.missing.take().unwrap_or_default()
    }

    /// Called only after a size check or a type guard has rejected an asset.
    pub(super) fn rejected_type_or_size(&mut self, role: Role, bytes: usize, classic: bool) {
        let limit = if classic {
            orbita_js::BUNDLE_BYTES
        } else {
            orbita_js::MESSAGE_BYTES
        };
        let room = self.script_room(classic);
        let a = &mut self.diagnostics;
        match role {
            Role::Script | Role::Import if bytes > limit => a.large += 1,
            Role::Script | Role::Import if bytes > room => a.scripts += 1,
            Role::Sheet | Role::StyleImport if bytes + self.css_bytes > STYLES => a.styles += 1,
            Role::Script | Role::Import | Role::Sheet | Role::StyleImport => a.mime += 1,
            Role::Image | Role::Poster | Role::Background => a.pictures += 1,
            _ => {}
        }
    }

    pub(in crate::apps::browser) fn asset_counts(&self) -> [u32; 16] {
        let a = &self.diagnostics;
        let counted = a.large
            + a.scripts
            + a.styles
            + a.mime
            + a.encoding
            + a.integrity
            + a.policy
            + a.transport
            + a.http
            + a.total
            + a.pictures;
        [
            a.loaded,
            a.large,
            a.scripts,
            a.styles,
            a.mime,
            a.encoding,
            a.integrity,
            a.policy,
            a.transport,
            a.http,
            a.total,
            a.pictures,
            (self.failures as u32).saturating_sub(counted),
            self.script_bytes as u32,
            self.css_bytes as u32,
            self.used as u32,
        ]
    }
}

#[test]
fn polling_failure_stays_with_its_script_until_initial_admission() {
    use super::{Document, Loading, Preferences};
    use crate::system::NullSystem;
    let page = "https://example.test/";
    let mut doc = Document::html("<script src=part.js></script>", true).unwrap();
    let mut r = Resources::default();
    r.scan(&mut doc, page, Preferences::default());
    let request = r.next_dispatch().unwrap();
    let key = request.key;
    r.loading.push(Loading {
        method: "GET",
        started: 0,
        request,
        ticket: 1,
    });
    r.poll(&mut NullSystem, &mut doc, page);
    assert!(!r.busy());
    r.diagnostics.reject(Role::Import, key, Missing::Body);
    let mut counts = [0; 7];
    r.take_missing_scripts().count(key, &mut counts);
    assert_eq!(counts, [0, 0, 0, 1, 0, 0, 0]);
    r.scan(&mut doc, page, Preferences::default());
    r.diagnostics.reject(Role::Script, key, Missing::Http);
    assert!(r.diagnostics.missing.is_none());
}

#[test]
fn individual_and_document_budgets_are_distinct_from_type() {
    let mut r = Resources::default();
    r.rejected_type_or_size(Role::Script, 23, false);
    r.rejected_type_or_size(Role::Import, orbita_js::MESSAGE_BYTES + 1, false);
    r.script_bytes = SCRIPT_BYTES - 1;
    r.rejected_type_or_size(Role::Script, 1, false);
    r.rejected_type_or_size(Role::Script, 2, false);
    r.css_bytes = STYLES;
    r.rejected_type_or_size(Role::Sheet, 7, false);
    r.failures = 6;
    let report = r.asset_counts();
    assert_eq!(&report[..5], &[0, 1, 1, 1, 2]);
    assert_eq!(report[12], 1);
    assert_eq!(report[13], (SCRIPT_BYTES - 1) as u32);
    assert_eq!(report[14], STYLES as u32);
}
