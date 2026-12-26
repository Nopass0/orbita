//! Module imports are resolved by the browser. The worker can ask for the
//! last normalized destination once. It never supplies a network request,
//! credentials, an origin grant, or an arbitrary response to the browser.
use super::{ANSWER, Fault, LOAD, header, word};
use alloc::{collections::BTreeSet, string::String, vec::Vec};
use core::str;
use orbita_js::{ImportMap, MESSAGE_BYTES};
use orbita_web::{Address, URL_LIMIT};

#[derive(Default)]
pub(super) struct Modules {
    pub(super) imports: ImportMap,
    bases: BTreeSet<String>,
    resolved: Option<Address>,
    requested: Option<Address>,
    response: Option<(String, String)>,
}

impl Modules {
    /// Only document sources already authorized by the page and final
    /// locations of actual module responses may become referrers.
    pub(super) fn base(&mut self, value: &str) {
        if let Some(base) = Address::parse(value) {
            self.bases.insert(base.into_string());
        }
    }

    pub(super) fn normalize(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        self.resolved = None;
        let size = word(bytes, 0)? as usize;
        let (name, base) = bytes.get(4..)?.split_at_checked(size)?;
        if name.len() > URL_LIMIT || base.len() > URL_LIMIT || self.requested.is_some() {
            return None;
        }
        let base = Address::parse(str::from_utf8(base).ok()?)?;
        if !self.bases.contains(base.as_str()) {
            return None;
        }
        let url = self
            .imports
            .resolve_web(&base, str::from_utf8(name).ok()?)?;
        let body = url.as_str().as_bytes().to_vec();
        self.resolved = Some(url);
        Some(body)
    }

    pub(super) fn request(&mut self, data: &[u8]) -> Result<String, Fault> {
        if !data.is_empty() || self.requested.is_some() {
            return Err(Fault::Message);
        }
        let url = self.resolved.take().ok_or(Fault::Message)?;
        let name = String::from(url.as_str());
        self.requested = Some(url);
        Ok(name)
    }

    pub(super) fn deliver(&mut self, url: String, text: String) -> Result<(), Fault> {
        let start = self.requested.as_ref().ok_or(Fault::Message)?;
        let end = Address::parse(&url).ok_or(Fault::Message)?;
        if self.response.is_some() || !start.same_origin(&end) || text.len() > MESSAGE_BYTES {
            return Err(Fault::Message);
        }
        self.bases.insert(end.as_str().into());
        self.response = Some((end.into_string(), text));
        Ok(())
    }

    /// Resume the outstanding V8 call at the original sequence number,
    /// including when policy, cancellation or quota refused this resource.
    pub(super) fn reply(&mut self, sequence: u32) -> Option<Vec<u8>> {
        self.requested.take()?;
        let mut data = Vec::new();
        header(&mut data, sequence, LOAD | ANSWER);
        data.push(u8::from(self.response.is_some()));
        if let Some((url, text)) = self.response.take() {
            data.extend_from_slice(&(url.len() as u32).to_le_bytes());
            data.extend_from_slice(url.as_bytes());
            data.extend_from_slice(text.as_bytes());
        }
        Some(data)
    }

    pub(super) fn finish_batch(&mut self) {
        self.resolved = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const BASE: &str = "https://example.test/script/app.mjs";
    fn spec(name: &str, base: &str) -> Vec<u8> {
        let mut data = (name.len() as u32).to_le_bytes().to_vec();
        data.extend_from_slice(name.as_bytes());
        data.extend_from_slice(base.as_bytes());
        data
    }

    #[test]
    fn imports_require_a_registered_base_and_single_use_resolution() {
        let mut modules = Modules::default();
        let data = spec("./lib.mjs", BASE);
        assert!(modules.normalize(&data).is_none());
        modules.base(BASE);
        assert!(modules.normalize(&spec("file:///private", BASE)).is_none());
        assert!(modules.normalize(&spec("unknown", BASE)).is_none());
        let target = b"https://example.test/script/lib.mjs";
        assert_eq!(modules.normalize(&data).unwrap(), target);
        assert!(modules.normalize(&[255; 4]).is_none());
        assert!(modules.request(&[]).is_err());
        assert_eq!(modules.normalize(&data).unwrap(), target);
        assert!(modules.request(b"https://example.test/other").is_err());
        assert_eq!(modules.request(&[]).unwrap().as_bytes(), target);
        assert!(modules.request(&[]).is_err());
        assert!(modules.normalize(&data).is_none());
        assert!(
            modules
                .deliver("https://elsewhere.test/".into(), "x".into())
                .is_err()
        );
        assert!(
            modules
                .deliver(BASE.into(), "x".repeat(MESSAGE_BYTES + 1))
                .is_err()
        );
        let denied = modules.reply(52).unwrap();
        assert_eq!(&denied[4..], &[52, 0, 0, 0, LOAD | ANSWER, 0]);
        assert!(modules.reply(52).is_none());
        assert!(modules.request(&[]).is_err());
        assert!(modules.deliver(BASE.into(), String::new()).is_err());
        modules.normalize(&data).unwrap();
        modules.finish_batch();
        assert!(modules.request(&[]).is_err());
    }

    #[test]
    fn map_redirect_and_nested_import_keep_the_original_request_sequence() {
        let mut modules = Modules::default();
        modules.base(BASE);
        let doc = Address::parse(BASE).unwrap();
        assert!(modules.imports.insert(&doc, None, "lib", Some("../lib.js")));
        let url = "https://example.test/lib.js";
        assert_eq!(
            modules.normalize(&spec("lib", BASE)).unwrap(),
            url.as_bytes()
        );
        assert_eq!(modules.request(&[]).unwrap(), url);
        let redirected = "https://example.test/src/loaded.mjs";
        modules
            .deliver(redirected.into(), "export default 7".into())
            .unwrap();
        assert!(modules.deliver(redirected.into(), String::new()).is_err());
        let answer = modules.reply(263).unwrap();
        assert_eq!(&answer[4..10], &vec![7, 1, 0, 0, LOAD | ANSWER, 1]);
        assert_eq!(word(&answer, 10), Some(redirected.len() as u32));
        assert_eq!(&answer[14..14 + redirected.len()], redirected.as_bytes());
        assert_eq!(&answer[14 + redirected.len()..], b"export default 7");
        assert_eq!(
            modules
                .normalize(&spec("./second.mjs", redirected))
                .unwrap(),
            b"https://example.test/src/second.mjs"
        );
    }
}
