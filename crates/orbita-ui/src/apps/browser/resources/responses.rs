//! Fetch headers cross the script boundary once. Larger validated bodies
//! stay outside the VM until a reader asks for a bounded chunk. One reader
//! cannot drain a navigation, another document's response or any OS file.
use super::super::script::Fetch;
#[cfg(feature = "web-request-profile")]
use super::diagnostics::Admission;
use super::{Destination, Request, Resources, Role, SystemPort, TOTAL};
use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use base64ct::{Base64, Encoding};
use core::sync::atomic::{AtomicUsize, Ordering};
use orbita_web::ContentRange;

const CHUNK: usize = 32 * 1024;
const DOCUMENT_BYTES: usize = 2 * 1024 * 1024;
const BUFFER_BYTES: usize = 4 * 1024 * 1024;
const READERS: usize = 4;
static RESIDENT: AtomicUsize = AtomicUsize::new(0);

pub(super) struct Body {
    data: Vec<u8>,
    at: usize,
    anonymous: bool,
}
impl Drop for Body {
    fn drop(&mut self) {
        RESIDENT.fetch_sub(self.data.capacity(), Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(in crate::apps::browser) struct Reply {
    pub id: u32,
    pub status: u16,
    pub url: String,
    pub mime: String,
    pub text: String,
    pub binary: bool,
    pub content_range: Option<String>,
    pub deferred: Option<usize>,
    pub anonymous: bool,
    pub wire_length: Option<usize>,
}

impl Reply {
    pub(super) fn rejected(id: u32) -> Self {
        Self {
            id,
            ..Default::default()
        }
    }

    fn inline(&mut self, data: Vec<u8>) {
        // Text is safe through JSON only when Rust has verified UTF-8.
        // Binary values, including embedded zero bytes, cross losslessly.
        let bytes = match String::from_utf8(data) {
            Ok(text)
                if !text
                    .bytes()
                    .any(|b| b < 32 && !matches!(b, b'\r' | b'\n' | b'\t')) =>
            {
                self.text = text;
                return;
            }
            Ok(text) => text.into_bytes(),
            Err(err) => err.into_bytes(),
        };
        self.text = Base64::encode_string(&bytes);
        self.binary = true;
    }
}

impl Resources {
    fn read_body(&mut self, id: u32) {
        // A script cannot force speculative pulls by repeating a request
        // before consuming its previous reply.
        if self.cancelled || self.replies.iter().any(|r| r.id == id) || self.replies.len() >= 32 {
            return;
        }
        let Some(stream) = self.bodies.get_mut(&id) else {
            self.replies.push_back(Reply::rejected(id));
            return;
        };
        let end = (stream.at + CHUNK).min(stream.data.len());
        let text = Base64::encode_string(&stream.data[stream.at..end]);
        self.replies.push_back(Reply {
            id,
            status: 200,
            binary: true,
            text,
            anonymous: stream.anonymous,
            ..Default::default()
        });
        stream.at = end;
        if end == stream.data.len() {
            self.bodies.remove(&id);
        }
    }

    fn retain_body(&mut self, id: u32, data: Vec<u8>, anonymous: bool) -> bool {
        if self.bodies.len() >= READERS
            || self.bodies.contains_key(&id)
            || self.bodies.values().map(|b| b.data.len()).sum::<usize>() + data.len()
                > DOCUMENT_BYTES
        {
            return false;
        }
        if RESIDENT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
                old.checked_add(data.capacity())
                    .filter(|&n| n <= BUFFER_BYTES)
            })
            .is_err()
        {
            return false;
        }
        self.bodies.insert(
            id,
            Body {
                data,
                at: 0,
                anonymous,
            },
        );
        true
    }

    pub(super) fn finish_fetch(
        &mut self,
        req: Request,
        status: u16,
        url: String,
        mime: String,
        wire_length: Option<usize>,
        content_range: Option<ContentRange>,
        data: Vec<u8>,
    ) -> bool {
        let id = req.key;
        let n = data.len();
        self.used = self.used.saturating_add(n);
        if self.used > TOTAL
            || n > DOCUMENT_BYTES
            || mime.len() > 2048
            || status == 206
                && (req.range.is_none()
                    || !req.anonymous && content_range.is_none()
                    || wire_length.is_some_and(|len| len != n))
            || content_range.is_some_and(|meta| {
                req.range
                    .and_then(|r| r.response(status, &meta.to_string()))
                    != Some(meta)
                    || meta.bytes().is_some_and(|len| len != n as u64)
            })
        {
            self.failed(req);
            return false;
        }
        let mut reply = Reply {
            id,
            status,
            url,
            mime,
            wire_length,
            content_range: content_range.map(|meta| meta.to_string()),
            anonymous: req.anonymous,
            ..Default::default()
        };
        if n <= CHUNK {
            reply.inline(data);
        } else if self.retain_body(id, data, req.anonymous) {
            reply.deferred = Some(n);
        } else {
            self.failed(req);
            return false;
        }
        self.replies.push_back(reply);
        true
    }

    pub(super) fn revoke_fetches(&mut self, external: bool, scripts: bool) {
        if !scripts {
            self.bodies.clear();
            self.replies.clear();
        } else if !external {
            self.bodies.retain(|_, body| !body.anonymous);
            for reply in &mut self.replies {
                if reply.anonymous {
                    *reply = Reply::rejected(reply.id);
                }
            }
            for request in self
                .queue
                .iter()
                .chain(self.loading.iter().map(|l| &l.request))
            {
                if request.anonymous && request.role == Role::Fetch {
                    self.replies.push_back(Reply::rejected(request.key));
                }
            }
        }
    }

    pub(in crate::apps::browser) fn fetch(
        &mut self,
        sys: &mut dyn SystemPort,
        page: &str,
        request: Fetch,
    ) {
        let (id, path, body, headers, range, cors) = match request {
            Fetch::Abort(id) => {
                // IDs are private to this JS realm. Only the native loading
                // table can map one to the document's network ticket.
                let abort = |r: &Request| r.role == Role::Fetch && r.key == id;
                self.queue.retain(|r| !abort(r));
                self.replies.retain(|r| r.id != id);
                self.bodies.remove(&id);
                self.loading.retain(|item| {
                    if !abort(&item.request) {
                        return true;
                    }
                    sys.http_cancel(item.ticket);
                    false
                });
                return;
            }
            Fetch::Read(id) => return self.read_body(id),
            Fetch::Request {
                id,
                path,
                body,
                headers,
                range,
                cors,
            } => (id, path, body, headers, range, cors),
        };
        if self.replies.len() >= 32
            || self.bodies.contains_key(&id)
            || self.replies.iter().any(|r| r.id == id)
            || self
                .queue
                .iter()
                .chain(self.loading.iter().map(|l| &l.request))
                .any(|r| r.role == Role::Fetch && r.key == id)
        {
            #[cfg(feature = "web-request-profile")]
            self.note_fetch(body.is_some(), Admission::Busy);
            return;
        }
        #[cfg(feature = "web-request-profile")]
        let mut refused = if self.cancelled {
            Admission::Cancelled
        } else {
            Admission::Destination
        };
        if !self.cancelled
            && (body.is_none() || range.is_none())
            && let Some(Destination { url, anonymous }) = Destination::resolve(
                page,
                &path,
                Role::Fetch,
                self.external && cors,
            )
            // A request marked as an anonymous POST cannot fall back
            // to a local submission if the broker resolved another origin.
            && (body.is_none() || cors == anonymous)
            && {
                #[cfg(feature = "web-request-profile")]
                {
                    refused = Admission::Budget;
                }
                self.admit_late(Role::Fetch)
            }
        {
            #[cfg(feature = "web-request-profile")]
            self.note_fetch(
                body.is_some(),
                if body.is_some() {
                    Admission::Post
                } else if anonymous {
                    Admission::Anonymous
                } else {
                    Admission::Local
                },
            );
            self.queue.push_back(Request {
                anonymous,
                range,
                body,
                headers,
                ..Request::local(id, Role::Fetch, url)
            });
        } else {
            #[cfg(feature = "web-request-profile")]
            {
                self.note_fetch(body.is_some(), refused);
                if body.is_some() && matches!(refused, Admission::Destination) {
                    self.note_post_refusal(page, &path, range.is_some(), cors);
                }
            }
            self.replies.push_back(Reply::rejected(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use orbita_web::ByteRange;

    fn range_request(key: u32) -> Request {
        let mut request = Request::local(
            key,
            Role::Fetch,
            String::from("https://cdn.example.org/file"),
        );
        request.range = ByteRange::parse("bytes=10-");
        request
    }

    #[test]
    fn pending_pull_has_one_bounded_copy_and_is_dropped_on_revocation() {
        let mut r = Resources::default();
        let mut req = range_request(1);
        req.anonymous = true;
        let n = CHUNK * 2 + 1;
        r.finish_fetch(
            req,
            206,
            String::new(),
            String::new(),
            Some(n),
            None,
            vec![0; n],
        );
        assert_eq!(r.replies.pop_front().unwrap().deferred, Some(n));
        assert_eq!(r.bodies[&1].at, 0);
        r.read_body(1);
        r.read_body(1);
        assert_eq!(r.bodies[&1].at, CHUNK);
        assert_eq!(r.replies.len(), 1);
        let reply = r.replies.pop_front().unwrap();
        assert!(reply.binary);
        assert_eq!(Base64::decode_vec(&reply.text).unwrap(), vec![0; CHUNK]);
        r.read_body(1);
        assert_eq!(r.bodies[&1].at, CHUNK * 2);
        r.revoke_fetches(false, true);
        assert!(r.bodies.is_empty());
        let denied = r.replies.pop_front().unwrap();
        assert_eq!(denied.status, 0);
        assert!(denied.text.is_empty());
        r.read_body(1);
        assert_eq!(r.replies.pop_front().unwrap().status, 0);
    }

    #[test]
    fn untrusted_port_cannot_promote_a_bad_interval_to_a_usable_body() {
        let mut r = Resources::default();
        for (id, raw) in [(1, "bytes 10-12/13"), (2, "bytes 1-4/5")] {
            let req = range_request(id);
            let requested = if id == 1 {
                req.range.unwrap()
            } else {
                ByteRange::parse("bytes=1-").unwrap()
            };
            let meta = requested.response(206, raw).unwrap();
            r.finish_fetch(
                req,
                206,
                String::new(),
                String::new(),
                Some(4),
                Some(meta),
                vec![7; 4],
            );
            assert_eq!(r.replies.pop_front().unwrap().status, 0);
        }
        r.finish_fetch(
            range_request(3),
            206,
            String::new(),
            String::new(),
            None,
            None,
            vec![0; CHUNK + 1],
        );
        assert_eq!(r.replies.pop_front().unwrap().status, 0);
        assert!(r.bodies.is_empty());
        assert_eq!(r.failures, 3);
    }

    #[test]
    fn last_block_releases_storage_and_the_same_id_in_another_document_is_untouched() {
        let mut a = Resources::default();
        let mut b = Resources::default();
        for (r, byte) in [(&mut a, 1), (&mut b, 2)] {
            assert!(r.retain_body(41, vec![byte; CHUNK + 4], false));
        }
        a.read_body(41);
        assert_eq!(a.bodies[&41].at, CHUNK);
        assert_eq!(b.bodies[&41].at, 0);
        a.replies.clear();
        a.read_body(41);
        assert!(a.bodies.is_empty());
        assert_eq!(Base64::decode_vec(&a.replies[0].text).unwrap(), [1; 4]);
        b.revoke_fetches(true, false);
        assert!(b.replies.is_empty() && b.bodies.is_empty());
        assert_eq!(a.replies.len(), 1);
    }
}
