//! A diagnostic guest can report why delivery stopped after a successful GET.
//! Values are fixed counters. Never retain URLs, snippets, headers or exception text.
#[cfg(test)]
use super::SCRIPT_BYTES;
use super::{Resources, Role, STYLES};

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
}

impl Resources {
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
            Role::Script | Role::Import if bytes > room => {
                a.scripts += 1
            }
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
