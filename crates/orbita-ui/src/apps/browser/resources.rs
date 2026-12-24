//! Subresources have distinct tickets and never enter history or Downloads.
//! GET and typed POST requests stay within the document's origin. Local HTML
//! may use inline data. It cannot access sibling files or network hosts.
use super::{
    HttpProgress, SystemPort, document::Document, dom::Tree, location, profile::Preferences,
    worker::Work,
};
use crate::{
    apps::video::Embedded,
    gfx::bitmap::photos::{Animation, web_motion, web_photo},
    system::Thumbnail,
};
use alloc::{
    collections::{BTreeMap, VecDeque},
    string::String,
    vec::Vec,
};
use base64ct::{Base64, Encoding};
use core::{
    sync::atomic::{AtomicUsize, Ordering},
    task::Poll,
};
use orbita_web::Address;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Preview {
    pub extension: &'static str,
    video: bool,
}
impl Preview {
    /// Only recognized formats get a native preview or a media extension.
    /// A remote path, header or suggested filename cannot select an executable.
    pub fn detect(mime: &str, path: &str, data: &[u8]) -> Option<Self> {
        let suggested = if mime.is_empty() || mime == "application/octet-stream" {
            path.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("")
        } else {
            ""
        };
        let (extension, video) = if data.starts_with(b"\x89PNG\r\n\x1a\n")
            && (mime == "image/png" || suggested == "png")
        {
            ("png", false)
        } else if data.starts_with(&[255, 216, 255])
            && (mime == "image/jpeg" || matches!(suggested, "jpg" | "jpeg"))
        {
            ("jpg", false)
        } else if (data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"))
            && (mime == "image/gif" || suggested == "gif")
        {
            ("gif", false)
        } else if data.starts_with(b"RIFF")
            && data.get(8..12) == Some(b"WEBP")
            && (mime == "image/webp" || suggested == "webp")
        {
            ("webp", false)
        } else if data.starts_with(b"RIFF")
            && data.get(8..12) == Some(b"AVI ")
            && (mime == "video/x-msvideo" || suggested == "avi")
        {
            ("avi", true)
        } else if data.get(4..8) == Some(b"ftyp") && (mime == "video/mp4" || suggested == "mp4") {
            ("mp4", true)
        } else if data.get(4..8) == Some(b"ftyp")
            && (mime == "video/quicktime" || suggested == "mov")
        {
            ("mov", true)
        } else if data.starts_with(b"#EXTM3U")
            && (matches!(
                mime,
                "application/vnd.apple.mpegurl" | "application/x-mpegurl"
            ) || suggested == "m3u8")
        {
            ("m3u8", true)
        } else {
            return None;
        };
        Some(Self { extension, video })
    }
}

const REQUESTS: usize = 48;
const PARALLEL: usize = 2;
const TOTAL: usize = 8 * 1024 * 1024;
const STYLES: usize = 768 * 1024;
const SCRIPT_BYTES: usize = 2 * 1024 * 1024;
const FETCH_BYTES: usize = 128 * 1024;
const INLINE_BYTES: usize = 384 * 1024;
const PAGE_PIXELS: usize = 1536 * 1024;
const ALL_PIXELS: usize = 4 * 1024 * 1024;
const MAX_VIDEO: usize = 4 * 1024 * 1024;

// Image memory is charged to the decoded surface, not the encoded body.
// A hidden tab retains its charge until navigation or close.
static PIXELS: AtomicUsize = AtomicUsize::new(0);

pub(super) struct Picture {
    pub image: Thumbnail,
    motion: Option<Animation>,
    started: Option<f64>,
    pixels: usize,
}

impl Picture {
    fn decode(data: &[u8], budget: usize) -> Option<Self> {
        let motion = web_motion(data, budget, budget);
        let (image, pixels) = if let Some(frames) = &motion {
            (frames.at(0.).clone(), frames.pixels())
        } else {
            let image = web_photo(data, budget)?;
            let (w, h) = image.1.dimensions();
            (image, w.checked_mul(h)?)
        };
        PIXELS
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                count.checked_add(pixels).filter(|n| *n <= ALL_PIXELS)
            })
            .ok()?;
        Some(Self {
            image,
            motion,
            started: None,
            pixels,
        })
    }
    pub fn dimensions(&self) -> (usize, usize) {
        self.motion
            .as_ref()
            .map_or_else(|| self.image.1.dimensions(), Animation::dimensions)
    }
    pub fn frame(&mut self, ui: &mut crate::ui::Ui) -> Thumbnail {
        if ui.look.animations
            && let Some(frames) = &self.motion
        {
            let elapsed = ui.now - *self.started.get_or_insert(ui.now);
            if frames.playing(elapsed) {
                ui.anims.mark_active();
            }
            frames.at(elapsed).clone()
        } else {
            self.image.clone()
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        PIXELS.fetch_sub(self.pixels, Ordering::Relaxed);
    }
}

pub(super) enum Surface {
    Picture(Picture),
    Movie(alloc::boxed::Box<Embedded>),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Role {
    Sheet,
    Script,
    Import,
    Image,
    Movie,
    Part,
    Fetch,
}

struct Playlist {
    key: u32,
    urls: VecDeque<String>,
    bytes: Vec<u8>,
}

#[derive(Debug)]
struct Request {
    key: u32,
    role: Role,
    url: String,
    body: Option<orbita_web::Post>,
}

struct Loading {
    request: Request,
    ticket: u64,
}

struct Decode {
    request: Request,
    work: Work<Option<Picture>>,
}

pub(super) struct Reply {
    pub id: u32,
    pub status: u16,
    pub url: String,
    pub mime: String,
    pub text: String,
}

impl Reply {
    fn rejected(id: u32) -> Self {
        Self {
            id,
            status: 0,
            url: String::new(),
            mime: String::new(),
            text: String::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct Resources {
    queue: VecDeque<Request>,
    loading: Vec<Loading>,
    decode: Option<Decode>,
    playlist: Option<Playlist>,
    seen: BTreeMap<(Role, u32), String>,
    pub surfaces: BTreeMap<u32, Surface>,
    pub scripts: BTreeMap<u32, (String, String)>,
    // At most one suspended import per realm. The outer option denotes a
    // ready reply. A missing source in a ready reply is a rejected request.
    pub imported: Option<Option<(String, String)>>,
    pub replies: VecDeque<Reply>,
    pub failures: usize,
    used: usize,
    css_bytes: usize,
    script_bytes: usize,
    attempts: usize,
    scanned: bool,
    cancelled: bool,
}

fn data_image(source: &str) -> Option<Vec<u8>> {
    if source.len() > INLINE_BYTES {
        return None;
    }
    let (head, body) = source.split_once(',')?;
    if !matches!(
        head,
        "data:image/png;base64"
            | "data:image/jpeg;base64"
            | "data:image/webp;base64"
            | "data:image/gif;base64"
    ) {
        return None;
    }
    Base64::decode_vec(body).ok()
}

pub(super) fn same_origin(page: &str, value: &str) -> Option<String> {
    if value.len() > location::LIMIT {
        return None;
    }
    let address = Address::parse(page)?;
    let url = address.resolve(value.trim())?;
    if address.same_origin(&url) {
        Some(url.into_string())
    } else {
        None
    }
}

fn candidate<'a>(t: &'a Tree, i: usize, p: Preferences, initial: bool) -> Option<(Role, &'a str)> {
    let n = &t.nodes[i];
    let role = match n.tag.as_str() {
        "link"
            if p.css
                && !n.has("disabled")
                && n.get("rel")
                    .split_ascii_whitespace()
                    .any(|s| s.eq_ignore_ascii_case("stylesheet")) =>
        {
            return Some((Role::Sheet, n.attr("href")?));
        }
        "script" if p.scripts && initial && n.script() => Role::Script,
        "img" if p.images => Role::Image,
        "video" if p.images => Role::Movie,
        _ => return None,
    };
    let url = n.attr("src").or_else(|| {
        if role == Role::Movie {
            t.children(i)
                .map(|i| &t.nodes[i])
                .find(|v| v.tag == "source")
                .and_then(|s| s.attr("src"))
        } else if role == Role::Image {
            n.attr("srcset")
                .and_then(|raw| raw.split_ascii_whitespace().next())
        } else {
            None
        }
    })?;
    (!url.is_empty()).then_some((role, url))
}

impl Resources {
    pub fn preview(
        &mut self,
        media: Preview,
        url: &str,
        bytes: &[u8],
    ) -> Result<Document, super::Problem> {
        const CSS: &str = include_str!("../../../../../assets/apps/browser/v1/viewer.css");
        let element = if media.video {
            "<video controls></video>"
        } else {
            "<img>"
        };
        let class = if media.video { "movie" } else { "picture" };
        let mut doc = Document::html(
            &alloc::format!("<style>{CSS}</style><body class={class}>{element}</body>"),
            true,
        )?;
        let key = doc
            .tree
            .nodes
            .iter()
            .find(|n| matches!(n.tag.as_str(), "img" | "video"))
            .ok_or(super::Problem::Invalid)?
            .key;
        self.scanned = true;
        let role = if media.video {
            Role::Movie
        } else {
            Role::Image
        };
        self.seen.insert((role, key), url.into());
        self.receive(
            &mut doc,
            Request {
                key,
                role,
                url: url.into(),
                body: None,
            },
            200,
            url.into(),
            "",
            bytes.to_vec(),
        );
        if !self.busy() && self.surfaces.is_empty() {
            return Err(super::Problem::Binary);
        }
        Ok(doc)
    }

    pub fn scan(&mut self, doc: &mut Document, page: &str, prefs: Preferences) {
        if self.cancelled {
            return;
        }
        let initial = !self.scanned;
        self.scanned = true;
        // Reconcile old keys before admitting new requests. Removing a
        // source also drops its frame budget and any active mixer stream.
        if !initial {
            self.seen.retain(|&(role, key), url| {
                if role == Role::Part {
                    return true;
                }
                let Some(i) = doc.tree.index(key) else {
                    return false;
                };
                let Some((candidate_role, value)) =
                    candidate(&doc.tree, i, prefs, role == Role::Script)
                else {
                    return false;
                };
                candidate_role == role
                    && (value == url.as_str()
                        || same_origin(page, value).as_deref() == Some(url.as_str()))
            });
            if let Some(playlist) = &self.playlist
                && !self.seen.contains_key(&(Role::Movie, playlist.key))
            {
                self.seen.remove(&(Role::Part, playlist.key));
                self.playlist = None;
            }
            self.surfaces.retain(|&key, surface| {
                let role = match surface {
                    Surface::Picture(_) => Role::Image,
                    Surface::Movie(_) => Role::Movie,
                };
                self.seen.contains_key(&(role, key))
            });
            doc.styles
                .retain(|&key, _| self.seen.contains_key(&(Role::Sheet, key)));
            doc.sizes.retain(|&key, _| self.surfaces.contains_key(&key));
        }
        for i in 0..doc.tree.nodes.len() {
            let node = &doc.tree.nodes[i];
            let Some((role, value)) = candidate(&doc.tree, i, prefs, initial) else {
                continue;
            };
            if self.attempts >= REQUESTS {
                break;
            }
            let key = node.key;
            if self.seen.contains_key(&(role, key)) {
                continue;
            }
            let url = if role == Role::Image
                && value.starts_with("data:image/")
                && value.len() <= INLINE_BYTES
            {
                Some(String::from(value))
            } else {
                same_origin(page, value)
            };
            let Some(url) = url else {
                self.failures += 1;
                continue;
            };
            if matches!(role, Role::Movie | Role::Image) {
                self.surfaces.remove(&key);
                doc.sizes.remove(&key);
            }
            if role == Role::Sheet {
                doc.styles.remove(&key);
            }
            self.seen.insert((role, key), url.clone());
            self.attempts += 1;
            self.queue.push_back(Request {
                key,
                role,
                url,
                body: None,
            });
        }
        self.queue.make_contiguous().sort_by_key(|q| q.role);
    }

    pub fn module(&mut self, page: &str, value: &str) {
        self.imported = None;
        if !self.cancelled
            && self.attempts < REQUESTS
            && let Some(url) = same_origin(page, value)
        {
            self.attempts += 1;
            self.queue.push_front(Request {
                key: 0,
                role: Role::Import,
                url,
                body: None,
            });
        } else {
            self.imported = Some(None);
        }
    }

    pub fn fetch(&mut self, sys: &mut dyn SystemPort, page: &str, request: super::script::Fetch) {
        let (id, path, body) = match request {
            super::script::Fetch::Abort(id) => {
                // Script request IDs have no correspondence with system
                // tickets. Cancellation cannot affect a different tab,
                // navigation, image, import or player.
                let abort = |r: &Request| r.role == Role::Fetch && r.key == id;
                self.queue.retain(|r| !abort(r));
                self.replies.retain(|r| r.id != id);
                self.loading.retain(|r| {
                    if !abort(&r.request) {
                        return true;
                    }
                    sys.http_cancel(r.ticket);
                    false
                });
                return;
            }
            super::script::Fetch::Request { id, path, body } => (id, path, body),
        };
        let value = path.as_str();
        if !self.cancelled
            && self.attempts < REQUESTS
            && let Some(url) = same_origin(page, value)
        {
            self.attempts += 1;
            self.queue.push_back(Request {
                key: id,
                role: Role::Fetch,
                url,
                body,
            });
        } else {
            self.replies.push_back(Reply::rejected(id));
        }
    }

    pub fn busy(&self) -> bool {
        !self.queue.is_empty() || !self.loading.is_empty() || self.decode.is_some()
    }

    pub fn blocking(&self) -> bool {
        self.queue
            .iter()
            .chain(self.loading.iter().map(|a| &a.request))
            .any(|r| matches!(r.role, Role::Sheet | Role::Script))
    }

    /// A setting change revokes the queued and in-flight work it owns.
    /// Keep unrelated network tickets, sources and script state alive.
    pub fn restrict(&mut self, sys: &mut dyn SystemPort, prefs: Preferences) {
        let allowed = |role: Role| match role {
            Role::Script | Role::Import | Role::Fetch => prefs.scripts,
            Role::Image | Role::Movie | Role::Part => prefs.images,
            Role::Sheet => prefs.css,
        };
        self.loading.retain(|r| {
            if allowed(r.request.role) {
                return true;
            }
            sys.http_cancel(r.ticket);
            false
        });
        self.queue.retain(|r| allowed(r.role));
        self.seen.retain(|&(role, _), _| allowed(role));
        if !prefs.images {
            self.freeze();
            self.surfaces.clear();
            self.decode = None;
            self.playlist = None;
        }
        if !prefs.scripts {
            self.scripts.clear();
            self.imported = None;
            self.replies.clear();
        }
    }

    pub fn cancel(&mut self, sys: &mut dyn SystemPort) {
        for pending in self.loading.drain(..) {
            sys.http_cancel(pending.ticket);
        }
        self.queue.clear();
        self.decode = None;
        self.playlist = None;
        self.scripts.clear();
        self.imported = None;
        self.replies.clear();
        self.cancelled = true;
    }

    fn failed(&mut self, req: Request) {
        if req.role == Role::Part && self.playlist.as_ref().is_some_and(|s| s.key == req.key) {
            self.playlist = None;
        }
        if req.role == Role::Import {
            self.imported = Some(None);
        }
        if req.role == Role::Fetch {
            self.replies.push_back(Reply::rejected(req.key));
        }
        self.failures += 1;
    }

    fn current(&self, doc: &Document, req: &Request) -> bool {
        matches!(req.role, Role::Fetch | Role::Import)
            || doc.tree.index(req.key).is_some()
                && self.seen.get(&(req.role, req.key)) == Some(&req.url)
    }

    fn budget(&self) -> usize {
        let used = self
            .surfaces
            .values()
            .map(|s| match s {
                Surface::Picture(p) => p.pixels,
                _ => 0,
            })
            .sum();
        PAGE_PIXELS
            .saturating_sub(used)
            .min(ALL_PIXELS.saturating_sub(PIXELS.load(Ordering::Relaxed)))
    }

    fn begin_playlist(&mut self, key: u32, url: &str, body: &[u8]) -> bool {
        use crate::apps::video::hls::Manifest;
        let Some(manifest) = Manifest::parse(body) else {
            return false;
        };
        if self.attempts + manifest.parts.len() > REQUESTS {
            return false;
        }
        // Validate the complete manifest before starting the first segment.
        // Relative references use the final origin-checked playlist address.
        let Some(urls) = manifest
            .parts
            .iter()
            .map(|s| same_origin(url, s))
            .collect::<Option<VecDeque<_>>>()
        else {
            return false;
        };
        self.attempts += urls.len();
        self.playlist = Some(Playlist {
            key,
            urls,
            bytes: Vec::new(),
        });
        self.next_part()
    }
    fn next_part(&mut self) -> bool {
        let Some(playlist) = self.playlist.as_mut() else {
            return false;
        };
        let Some(url) = playlist.urls.pop_front() else {
            return false;
        };
        let key = playlist.key;
        self.seen.insert((Role::Part, key), url.clone());
        self.queue.push_front(Request {
            key,
            role: Role::Part,
            url,
            body: None,
        });
        true
    }
    fn movie(&mut self, doc: &mut Document, key: u32, body: Vec<u8>) -> bool {
        if let Some(player) = Embedded::parse(body) {
            doc.resize_media(key, player.size());
            self.surfaces
                .insert(key, Surface::Movie(alloc::boxed::Box::new(player)));
            true
        } else {
            false
        }
    }

    fn receive(
        &mut self,
        doc: &mut Document,
        req: Request,
        status: u16,
        url: String,
        ty: &str,
        body: Vec<u8>,
    ) {
        if !self.current(doc, &req) {
            return;
        }
        let key = req.key;
        let n = body.len();
        self.used = self.used.saturating_add(n);
        if self.used > TOTAL || req.role != Role::Fetch && !(200..300).contains(&status) {
            self.failed(req);
            return;
        }
        let mime = ty
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match req.role {
            Role::Sheet
                if (mime.is_empty() || mime == "text/css") && n + self.css_bytes <= STYLES =>
            {
                if let Ok(text) = String::from_utf8(body) {
                    self.css_bytes += n;
                    doc.styles.insert(key, text);
                    doc.restyle(true);
                    return;
                }
            }
            Role::Script | Role::Import
                if n <= orbita_js::MESSAGE_BYTES
                    && n + self.script_bytes <= SCRIPT_BYTES
                    && matches!(
                        mime.as_str(),
                        "text/javascript"
                            | "application/javascript"
                            | "application/ecmascript"
                            | "text/ecmascript"
                    ) =>
            {
                if let Ok(text) = String::from_utf8(body) {
                    self.script_bytes += n;
                    if req.role == Role::Import {
                        self.imported = Some(Some((url, text)));
                    } else {
                        self.scripts.insert(key, (url, text));
                    }
                    return;
                }
            }
            Role::Fetch if n <= FETCH_BYTES => {
                if let Ok(text) = String::from_utf8(body) {
                    self.replies.push_back(Reply {
                        id: key,
                        status,
                        url,
                        mime,
                        text,
                    });
                    return;
                }
            }
            Role::Image
                if self.decode.is_none()
                    && (mime.is_empty()
                        || mime.starts_with("image/")
                        || mime == "application/octet-stream") =>
            {
                let budget = self.budget();
                if budget > 0 {
                    self.decode = Some(Decode {
                        request: req,
                        work: Work::new(move |_| Picture::decode(&body, budget)),
                    });
                    return;
                }
            }
            Role::Movie
                if n <= MAX_VIDEO
                    && self.playlist.is_none()
                    && !self
                        .surfaces
                        .values()
                        .any(|v| matches!(v, Surface::Movie(_))) =>
            {
                if body.starts_with(b"#EXTM3U") {
                    if self.begin_playlist(key, &url, &body) {
                        return;
                    }
                } else if self.movie(doc, key, body) {
                    return;
                }
            }
            Role::Part => {
                if let Some(stream) = self.playlist.as_mut().filter(|p| p.key == key)
                    && !body.is_empty()
                    && stream.bytes.len() + n <= MAX_VIDEO
                {
                    stream.bytes.extend_from_slice(&body);
                    if self.next_part() {
                        return;
                    }
                    if let Some(stream) = self.playlist.take()
                        && self.movie(doc, key, stream.bytes)
                    {
                        return;
                    }
                }
            }
            _ => {}
        }
        self.failed(req);
    }

    pub fn poll(&mut self, sys: &mut dyn SystemPort, doc: &mut Document, page: &str) -> bool {
        if self.cancelled || !self.busy() {
            return false;
        }
        if let Some(active) = &mut self.decode {
            if let Poll::Ready(result) = active.work.poll(sys) {
                let active = self.decode.take().unwrap();
                if let Ok(Some(image)) = result
                    && self.current(doc, &active.request)
                {
                    let key = active.request.key;
                    doc.resize_media(key, image.dimensions());
                    self.surfaces.insert(key, Surface::Picture(image));
                } else {
                    self.failed(active.request);
                }
            }
        }
        let mut index = 0;
        while index < self.loading.len() {
            if self.decode.is_some() && self.loading[index].request.role == Role::Image {
                index += 1;
                continue;
            }
            let outcome = sys.http_poll(self.loading[index].ticket);
            if matches!(outcome, Ok(HttpProgress::Receiving { .. })) {
                index += 1;
                continue;
            }
            let pending = self.loading.swap_remove(index);
            match outcome {
                Ok(HttpProgress::Complete {
                    status,
                    url,
                    content_type,
                    body,
                }) if same_origin(page, &url).is_some() => {
                    self.receive(doc, pending.request, status, url, &content_type, body)
                }
                _ => self.failed(pending.request),
            }
        }
        while self.loading.len() < PARALLEL {
            if self.decode.is_some() && self.queue.front().is_some_and(|q| q.role == Role::Image) {
                break;
            }
            let Some(mut request) = self.queue.pop_front() else {
                break;
            };
            if !self.current(doc, &request) {
                continue;
            }
            if self.used >= TOTAL {
                self.failed(request);
                continue;
            }
            if request.role == Role::Image && request.url.starts_with("data:") {
                if let Some(bytes) = data_image(&request.url) {
                    self.receive(doc, request, 200, String::new(), "image/", bytes);
                } else {
                    self.failed(request);
                }
                continue;
            }
            let result = match request.body.take() {
                Some(post) if request.role == Role::Fetch => {
                    sys.http_post(&request.url, page, post)
                }
                Some(_) => {
                    self.failed(request);
                    continue;
                }
                None => sys.http_resource(&request.url, page),
            };
            match result {
                Ok(ticket) => self.loading.push(Loading { ticket, request }),
                Err(_) => self.failed(request),
            }
        }
        true
    }
}
