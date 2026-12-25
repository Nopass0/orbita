//! Report only actual changes to the native video surface. One outstanding
//! token per page is sufficient because concurrent requests are rejected.
use alloc::{format, string::String};

type Surface = Option<(u32, u16, u16)>;

#[derive(Default)]
pub(super) struct Picture {
    actual: Surface,
    sent: Surface,
    ack: Option<(u32, bool)>,
}

impl Picture {
    pub(super) fn next(&mut self) -> Option<String> {
        if self.actual == self.sent && self.ack.is_none() {
            return None;
        }
        self.sent = self.actual;
        let (key, w, h) = self.actual.unwrap_or_default();
        let (token, ok) = self.ack.take().unwrap_or_default();
        Some(format!("[6,{key},{w},{h},{token},{ok}]"))
    }
}

impl super::Session {
    pub(in crate::apps::browser) fn pip_state(&mut self, state: Surface) {
        self.picture.actual = state;
    }
    pub(in crate::apps::browser) fn pip_result(&mut self, token: u32, ok: bool) {
        self.picture.ack = Some((token, ok));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_cannot_mix_a_window_and_an_overlay_or_forge_an_ack() {
        use super::super::Change;
        let decode = |extra: &str| {
            Change::decode(&format!("[null,[],[],null,false,[[],null,{extra}],null,0]"))
        };
        assert_eq!(decode("null,[1,55]").unwrap().pip, Some((1, Some(55))));
        assert_eq!(decode("null,[6,0]").unwrap().pip, Some((6, None)));
        for bad in [
            r#""https://example.test/",[1,2]"#,
            "null,[0,2]",
            "null,[2,-1]",
            "null,[3,4,true]",
            "null,[2147483648,2]",
            "null,[1,4294967296]",
            "true,[2,3]",
            "null,[]",
            "null,[1,2],[3,4]",
        ] {
            assert!(decode(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reports_surface_edges_and_failed_requests_once() {
        let mut p = Picture::default();
        assert_eq!(p.next(), None);
        p.ack = Some((1, false));
        assert_eq!(p.next().as_deref(), Some("[6,0,0,0,1,false]"));
        assert_eq!(p.next(), None);
        p.actual = Some((3, 210, 120));
        p.ack = Some((2, true));
        assert_eq!(p.next().as_deref(), Some("[6,3,210,120,2,true]"));
        assert_eq!(p.next(), None);
        p.actual = Some((3, 320, 160));
        assert_eq!(p.next().as_deref(), Some("[6,3,320,160,0,false]"));
        p.actual = None;
        assert_eq!(p.next().as_deref(), Some("[6,0,0,0,0,false]"));
        assert_eq!(p.next(), None);
    }
}
