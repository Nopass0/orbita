//! Subresources have distinct tickets and never enter history or Downloads.
//! External GETs and preflighted script POSTs require anonymous HTTPS,
//! explicit control of the destination, settings and CORS. Local HTML
//! may use inline data. It cannot access sibling files or network hosts.
mod backgrounds;
pub(super) mod canvas;
pub(super) mod captions;
pub(super) use captions::CaptionReply;
mod classic;
#[cfg(feature = "web-timing")]
mod diagnostics;
#[cfg(feature = "web-timing")]
use diagnostics::Missing;
mod integrity;
mod late;
mod links;
mod live;
mod origin;
mod pictures;
mod preload;
mod responses;
mod scripts;
use responses::{Body, Reply};
mod shared_images;
mod single_media;
mod sheets;
pub(super) mod source;
mod sources;
mod stream;
mod vector;
use super::charset::Charset;
use super::css::Viewport;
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
    collections::{BTreeMap, BTreeSet, VecDeque},
    string::String,
    sync::Arc,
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
        } else if (mime == "image/svg+xml" || suggested == "svg") && vector::looks_like_svg(data) {
            ("svg", false)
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
        } else if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
            && (mime == "video/webm" || suggested == "webm")
        {
            ("webm", true)
        } else if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
            && (mime == "audio/webm" || suggested == "weba")
        {
            ("weba", true)
        } else if data.starts_with(b"RIFF")
            && data.get(8..12) == Some(b"WAVE")
            && (matches!(mime, "audio/wav" | "audio/x-wav" | "audio/wave") || suggested == "wav")
        {
            ("wav", true)
        } else if data.starts_with(b"OggS")
            && (matches!(mime, "audio/ogg" | "audio/opus") || matches!(suggested, "ogg" | "opus"))
        {
            ("opus", true)
        } else if data.get(4..8) == Some(b"ftyp")
            && (matches!(mime, "audio/mp4" | "audio/x-m4a") || suggested == "m4a")
        {
            ("m4a", true)
        } else if data.first() == Some(&0xff)
            && data.get(1).is_some_and(|n| n & 0xf7 == 0xf1)
            && (matches!(mime, "audio/aac" | "audio/aacp") || suggested == "aac")
        {
            ("aac", true)
        } else if data.starts_with(b"fLaC")
            && (matches!(mime, "audio/flac" | "audio/x-flac") || suggested == "flac")
        {
            ("flac", true)
        } else if (data.starts_with(b"ID3")
            || data.first() == Some(&0xff) && data.get(1).is_some_and(|n| n & 0xe6 == 0xe2))
            && (matches!(mime, "audio/mpeg" | "audio/mp3") || suggested == "mp3")
        {
            ("mp3", true)
        } else if (mime == "application/dash+xml" || suggested == "mpd")
            && crate::apps::video::dash::recognizes(data)
        {
            ("mpd", true)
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
// Modules and their hints retain the full graph allowance on documents
// declaring a module graph. Only parser classic scripts may use a portion
// of it on a page without such declarations.
const IMPORT_RESERVE: usize = preload::HINTS;
// A single document can fill six lanes. The network owner budgets the
// remaining capacity across other tabs and direct navigation.
const PARALLEL: usize = orbita_web::HTTP_SLOTS - 2;
// A watch page can request 4.5 MiB of CSS and 5 MiB of scripts before
// its first picture. These are admission ceilings, never preallocations.
const TOTAL: usize = 12 * 1024 * 1024;
// The same document-wide budget includes every stylesheet and import.
// Compiled rule, declaration and candidate counts remain independent.
const STYLES: usize = TOTAL / 2;
#[cfg(test)]
use super::script::CLASSIC_BYTES;
use super::script::{ClassicBudget, SCRIPT_BYTES};
const INLINE_BYTES: usize = 384 * 1024;
const PAGE_PIXELS: usize = 1536 * 1024;
const ALL_PIXELS: usize = 4 * 1024 * 1024;
const MAX_VIDEO: usize = 4 * 1024 * 1024;

// Image memory is charged to the decoded surface, not the encoded body.
// A hidden tab retains its charge until navigation or close.
static PIXELS: AtomicUsize = AtomicUsize::new(0);

struct PixelCharge(usize);

#[derive(Clone)]
pub(super) struct Picture {
    pub image: Thumbnail,
    motion: Option<Animation>,
    started: Option<f64>,
    charge: Arc<PixelCharge>,
}

impl Picture {
    fn decode(data: &[u8], budget: usize, mask: Option<u32>) -> Option<Self> {
        let vector = vector::looks_like_svg(data);
        if !vector && mask.is_some() {
            return None;
        }
        let motion = if vector {
            None
        } else {
            web_motion(data, budget, budget)
        };
        let (image, pixels) = if let Some(frames) = &motion {
            (frames.at(0.).clone(), frames.pixels())
        } else {
            let image = if vector {
                use crate::gfx::bitmap::{crc32, svg};
                let bitmap = svg::render_masked(
                    data,
                    svg::Options {
                        pixels: budget,
                        ..Default::default()
                    },
                    mask,
                )?;
                let tag = crc32(data) ^ mask.unwrap_or(0).rotate_left(9);
                (tag as usize, alloc::sync::Arc::new(bitmap))
            } else {
                web_photo(data, budget)?
            };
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
            charge: Arc::new(PixelCharge(pixels)),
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

impl Drop for PixelCharge {
    fn drop(&mut self) {
        PIXELS.fetch_sub(self.0, Ordering::Relaxed);
    }
}

pub(super) enum Surface {
    Picture(Picture),
    Movie(alloc::boxed::Box<Embedded>),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Role {
    Sheet,
    StyleImport,
    Script,
    Import,
    Image,
    Poster,
    Background,
    Caption,
    Movie,
    Part,
    Fetch,
}

impl Role {
    fn label(self) -> &'static str {
        match self {
            Self::Sheet | Self::StyleImport => "CSS",
            Self::Script | Self::Import => "JS",
            Self::Image | Self::Poster | Self::Background => "Img",
            Self::Movie => "Media",
            Self::Caption => "VTT",
            Self::Part => "Part",
            Self::Fetch => "Fetch",
        }
    }
}
use integrity::{Integrity, Verify};
use origin::Destination;
use stream::Playlist;
pub(super) use stream::Quality;

#[derive(Debug)]
struct Request {
    key: u32,
    role: Role,
    url: String,
    body: Option<orbita_web::Post>,
    headers: Option<alloc::boxed::Box<orbita_web::FetchHeaders>>,
    range: Option<orbita_web::ByteRange>,
    anonymous: bool,
    integrity: Option<Integrity>,
}

impl Request {
    fn local(key: u32, role: Role, url: String) -> Self {
        Self {
            key,
            role,
            url,
            body: None,
            headers: None,
            range: None,
            anonymous: false,
            integrity: None,
        }
    }
}

struct Loading {
    method: &'static str,
    started: u64,
    request: Request,
    ticket: u64,
}

struct Decode {
    request: Request,
    work: Work<Option<Picture>>,
}

#[derive(Default)]
pub(super) struct Resources {
    pub(super) sockets: super::sockets::Pool,
    pub(super) pip: Option<super::pip::Overlay>,
    pub(super) fullscreen: Option<super::fullscreen::Video>,
    pub(super) visible_video: Option<u32>,
    pub network: super::inspect::Network,
    group: u64,
    pub(super) client: orbita_web::BrowserClient,
    pub(super) now: u64,
    queue: VecDeque<Request>,
    loading: Vec<Loading>,
    verifying: Vec<Verify>,
    external: bool,
    pub foreign_scripts: bool,
    decode: Option<Decode>,
    playlist: Option<Playlist>,
    prime_preview: bool,
    pub(super) captions: captions::Captions,
    source: Option<source::Binding>,
    pub(super) source_reply: Option<source::Reply>,
    live: live::Dispatcher,
    seen: BTreeMap<(Role, u32), String>,
    // Policy refusals have no network request or canonical URL. Remember
    // them by source so an error listener cannot form a redraw/error loop.
    denied: BTreeMap<(Role, u32), String>,
    pub surfaces: BTreeMap<u32, Surface>,
    pub(super) canvases: BTreeMap<u32, Picture>,
    pub(super) posters: BTreeMap<u32, Picture>,
    backgrounds: backgrounds::Pool,
    pub scripts: BTreeMap<u32, (String, String)>,
    // At most one suspended import per realm. The outer option denotes a
    // ready reply. A missing source in a ready reply is a rejected request.
    pub imported: Option<Option<(String, String)>>,
    preloads: preload::Preloads,
    pub replies: VecDeque<Reply>,
    bodies: BTreeMap<u32, Body>,
    pub images: VecDeque<super::script::Event>,
    links: links::Links,
    pub failures: usize,
    #[cfg(feature = "web-timing")]
    diagnostics: diagnostics::Assets,
    // Keep the original 12 MiB shared allowance. The extra space for
    // classic responses cannot exceed one negotiated source per document.
    used: usize,
    classic_extension: usize,
    script_budget: Option<ClassicBudget>,
    css_bytes: usize,
    pending_style_since: Option<u64>,
    waiting_for_styles: Option<u64>,
    style_count: u32,
    style_encodings: BTreeMap<u32, Charset>,
    script_bytes: usize,
    classic_bytes: usize,
    attempts: usize,
    reserved_imports: usize,
    classic_tickets: BTreeSet<u32>,
    // Only parser-admitted external classic scripts can bypass startup.
    // Keep their original, validated integrity metadata across DOM edits.
    async_classics: BTreeMap<u32, scripts::AsyncClassic>,
    async_completed: usize,
    late: late::Allowance,
    vector_jobs: usize,
    scanned: bool,
    viewport: Option<Viewport>,
    responsive: bool,
    cancelled: bool,
}

fn data_image(source: &str) -> Option<Vec<u8>> {
    if source.len() > INLINE_BYTES {
        return None;
    }
    let (head, body) = source.split_once(',')?;
    if matches!(
        head,
        "data:image/svg+xml" | "data:image/svg+xml;utf8" | "data:image/svg+xml;charset=utf-8"
    ) {
        return vector::unescape(body);
    }
    if !matches!(
        head,
        "data:image/png;base64"
            | "data:image/jpeg;base64"
            | "data:image/webp;base64"
            | "data:image/gif;base64"
            | "data:image/svg+xml;base64"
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

/// A poster is an independent, same-origin picture owned by a video.
/// It may arrive before the video or exist without a playable source.
fn poster(tree: &Tree, i: usize, page: &str) -> Option<String> {
    let n = &tree.nodes[i];
    if n.tag != "video" {
        return None;
    }
    let raw = n.attr("poster")?.trim();
    if raw.starts_with("data:image/") {
        return (raw.len() <= INLINE_BYTES).then(|| String::from(raw));
    }
    if raw.is_empty() {
        return None;
    }
    same_origin(page, raw)
}

fn candidate<'a>(
    t: &'a Tree,
    i: usize,
    p: Preferences,
    initial: bool,
    view: Option<Viewport>,
    inline: &'a BTreeMap<u32, String>,
) -> Option<(Role, &'a str)> {
    let n = &t.nodes[i];
    match n.tag.as_str() {
        "link"
            if p.css
                && n.css_enabled()
                && n.get("rel")
                    .split_ascii_whitespace()
                    .any(|s| s.eq_ignore_ascii_case("stylesheet")) =>
        {
            Some((Role::Sheet, n.attr("href")?))
        }
        "script" if p.scripts && initial => Some((Role::Script, scripts::external_source(n)?)),
        "img" if p.images => Some((Role::Image, pictures::url(t, i, view)?)),
        "svg" if p.images => Some((Role::Image, inline.get(&n.key)?)),
        "video" | "audio" if p.images => Some((Role::Movie, sources::url(t, i, view)?)),
        _ => None,
    }
}

impl Resources {
    pub fn preview(
        &mut self,
        media: Preview,
        url: &str,
        bytes: &[u8],
        visible: bool,
    ) -> Result<Document, super::Problem> {
        const CSS: &str = include_str!("../../../../../assets/apps/browser/v1/viewer.css");
        if media.video && bytes.len() > MAX_VIDEO {
            return Err(super::Problem::Binary);
        }
        let audio = crate::apps::video::audio_extension(media.extension);
        let element = if audio {
            "<audio controls></audio>"
        } else if media.video {
            "<video controls></video>"
        } else {
            "<img>"
        };
        let class = if audio {
            "recording"
        } else if media.video {
            "movie"
        } else {
            "picture"
        };
        let mut doc = Document::html(
            &alloc::format!("<style>{CSS}</style><body class={class}>{element}</body>"),
            true,
        )?;
        let key = doc
            .tree
            .nodes
            .iter()
            .find(|n| matches!(n.tag.as_str(), "img" | "video" | "audio"))
            .ok_or(super::Problem::Invalid)?
            .key;
        self.scanned = true;
        let role = if media.video {
            Role::Movie
        } else {
            Role::Image
        };
        self.seen.insert((role, key), url.into());
        // Only a direct foreground viewer can request a poster here.
        // Never speculatively decode arbitrary <video> elements.
        self.prime_preview = visible && media.extension == "webm";
        self.receive(
            &mut doc,
            Request::local(key, role, url.into()),
            200,
            url.into(),
            if media.extension == "mpd" {
                "application/dash+xml"
            } else {
                ""
            },
            bytes.to_vec(),
        );
        self.prime_preview = false;
        if !self.busy() && self.surfaces.is_empty() && self.live_key().is_none() {
            return Err(super::Problem::Binary);
        }
        Ok(doc)
    }

    /// Use the first actual content viewport for picture selection, then
    /// react to changes of width, density, theme and media conditions.
    pub fn viewport(
        &mut self,
        sys: &mut dyn SystemPort,
        doc: &mut Document,
        page: &str,
        prefs: Preferences,
        mut view: Viewport,
    ) {
        view.hover = None;
        view.active = None;
        view.focus = None;
        if self.viewport.replace(view) == Some(view)
            || !self.responsive
            || !prefs.images
            || self.cancelled
        {
            return;
        }
        let before = doc.sizes.len();
        self.scan(doc, page, prefs);
        if before != doc.sizes.len() {
            doc.invalidate_media();
        }
        let current = |request: &Request| {
            !matches!(
                request.role,
                Role::Image | Role::Poster | Role::Movie | Role::Part | Role::Caption
            ) || self.seen.get(&(request.role, request.key)) == Some(&request.url)
        };
        self.loading.retain(|pending| {
            if current(&pending.request) {
                true
            } else {
                sys.http_cancel(pending.ticket);
                false
            }
        });
        self.queue.retain(current);
        if self
            .decode
            .as_ref()
            .is_some_and(|decode| !current(&decode.request))
        {
            self.decode = None;
        }
    }

    // A synthesized SVG or local CSS mask costs a decode, never a network
    // operation. A small document-lifetime allowance keeps those jobs from
    // starving a later navigation. Beyond it the original limit still applies.
    fn vector_slot(&self, role: Role, value: &str) -> bool {
        self.vector_jobs < vector::INLINE_SVGS
            && matches!(role, Role::Image | Role::Background)
            && value.len() <= INLINE_BYTES
            && value
                .strip_prefix("data:image/svg+xml")
                .is_some_and(|suffix| suffix.starts_with([',', ';']))
    }

    // Keep background keys disjoint from ordinary tickets. The key is
    // never reused even when a DOM update revokes an earlier surface.
    fn admit(&mut self, local_svg: bool) -> u32 {
        if local_svg {
            self.vector_jobs += 1;
            (REQUESTS + self.vector_jobs) as u32
        } else {
            self.attempts += 1;
            self.attempts as u32
        }
    }

    pub fn scan(&mut self, doc: &mut Document, page: &str, prefs: Preferences) {
        self.scan_with_source(doc, page, prefs, None);
    }

    pub fn scan_with_source(
        &mut self,
        doc: &mut Document,
        page: &str,
        prefs: Preferences,
        attaching: Option<u32>,
    ) {
        if self.cancelled {
            return;
        }
        self.prune_canvases(&doc.tree);
        self.external = prefs.external;
        // The page's origin stays authoritative. base[href] is confined
        // to that origin and only affects relative resource names.
        let base = doc.tree.base(page);
        let page = base.as_ref();
        let initial = !self.scanned;
        self.scanned = true;
        #[cfg(feature = "web-timing")]
        if initial && prefs.scripts {
            self.diagnostics.missing = Some(Default::default());
        }
        let view = self.viewport;
        self.responsive = false;
        let inline = if prefs.images {
            vector::inline(doc, view)
        } else {
            BTreeMap::new()
        };
        // Reconcile old keys before admitting new requests. Removing a
        // source also drops its frame budget and any active mixer stream.
        if !initial {
            self.seen.retain(|&(role, key), url| {
                if matches!(role, Role::Part | Role::Caption | Role::Background) {
                    return true;
                }
                let Some(i) = doc.tree.index(key) else {
                    return false;
                };
                if role == Role::Poster {
                    return prefs.images && poster(&doc.tree, i, page).as_ref() == Some(url);
                }
                let Some((candidate_role, value)) =
                    candidate(&doc.tree, i, prefs, role == Role::Script, view, &inline)
                else {
                    return false;
                };
                if role == Role::Script
                    && let Some(original) = self.async_classics.get(&key)
                        .or_else(|| self.late.extended(key))
                    && !original.matches(&doc.tree.nodes[i])
                {
                    return false;
                }
                let external = prefs.external
                    && !doc.tree.nodes[i]
                        .get("crossorigin")
                        .trim()
                        .eq_ignore_ascii_case("use-credentials");
                candidate_role == role
                    && ((role == Role::Image
                        && value.starts_with("data:image/")
                        && value == url.as_str())
                        || (role == Role::Movie
                            && prefs.scripts
                            && value.starts_with("blob:")
                            && value == url.as_str())
                        || Destination::resolve(page, value, role, external)
                            .is_some_and(|d| d.url == *url))
            });
            self.reconcile_source();
            if let Some(playlist) = &self.playlist
                && !self.seen.contains_key(&(Role::Movie, playlist.key))
            {
                self.seen.remove(&(Role::Part, playlist.key));
                self.playlist = None;
            }
            self.scripts
                .retain(|&key, _| self.seen.contains_key(&(Role::Script, key)));
            self.denied.retain(|&(role, key), value| {
                doc.tree
                    .index(key)
                    .and_then(|i| candidate(&doc.tree, i, prefs, false, view, &inline))
                    .is_some_and(|(next_role, next)| role == next_role && value == next)
            });
            self.reconcile_links();
            self.images.retain(|event| {
                let role = if event.kind == "mediaerror" {
                    Role::Movie
                } else {
                    Role::Image
                };
                self.denied.contains_key(&(role, event.target))
                    || self
                        .seen
                        .get(&(role, event.target))
                        .is_some_and(|url| event.value.as_ref().is_none_or(|s| s == url))
            });
            self.posters
                .retain(|&key, _| self.seen.contains_key(&(Role::Poster, key)));
            self.surfaces.retain(|&key, surface| {
                let role = match surface {
                    Surface::Picture(_) => Role::Image,
                    Surface::Movie(_) => Role::Movie,
                };
                self.seen.contains_key(&(role, key))
            });
            if self
                .pip
                .is_some_and(|overlay| !self.seen.contains_key(&(Role::Movie, overlay.key)))
            {
                // A new URL reusing the same DOM node needs its own activation.
                self.pip = None;
            }
            if self
                .fullscreen
                .as_ref()
                .is_some_and(|video| !self.seen.contains_key(&(Role::Movie, video.key)))
            {
                self.fullscreen = None;
                self.visible_video = None;
            }
            doc.styles
                .retain(|&key, _| self.seen.contains_key(&(Role::Sheet, key)));
            doc.sizes.retain(|&key, _| {
                self.surfaces.contains_key(&key) || self.posters.contains_key(&key)
            });
        }
        doc.imports.retain(|&key, items| {
            prefs.css
                && match &items.inline {
                    Some(source) => doc.tree.index(key).is_some_and(|i| {
                        let n = &doc.tree.nodes[i];
                        n.tag == "style" && n.css_enabled() && n.text == *source
                    }),
                    None => doc.styles.contains_key(&key),
                }
        });
        let mut hints = Vec::new();
        let mut classic_only = None;
        #[cfg(feature = "web-timing")]
        {
            self.diagnostics.media.elements = [0; 3];
        }
        for i in 0..doc.tree.nodes.len() {
            let node = &doc.tree.nodes[i];
            #[cfg(feature = "web-timing")]
            if node.tag == "video" {
                self.diagnostics.media.elements[0] += 1;
            }
            if initial && prefs.scripts && hints.len() < preload::HINTS && preload::candidate(node)
            {
                hints.push(node);
            }
            if prefs.css
                && node.tag == "style"
                && node.css_enabled()
                && !doc.imports.contains_key(&node.key)
                && let Some(items) = self.css_root(page, &node.text, true, doc.charset)
            {
                doc.imports.insert(node.key, items);
            }
            self.responsive |= node.tag == "svg"
                || pictures::responsive(&doc.tree, i)
                || sources::responsive(&doc.tree, i);
            if prefs.images
                && self.attempts < REQUESTS
                && !self.seen.contains_key(&(Role::Poster, node.key))
                && let Some(url) = poster(&doc.tree, i, page)
            {
                self.seen.insert((Role::Poster, node.key), url.clone());
                self.attempts += 1;
                self.queue
                    .push_back(Request::local(node.key, Role::Poster, url));
            }
            let Some((role, value)) = candidate(&doc.tree, i, prefs, initial, view, &inline) else {
                continue;
            };
            #[cfg(feature = "web-timing")]
            if node.tag == "video" {
                self.diagnostics.media.elements[1] += 1;
                self.diagnostics.media.elements[2] += u32::from(value.starts_with("blob:"));
            }
            let key = node.key;
            if self.seen.contains_key(&(role, key)) {
                continue;
            }
            let notify = role == Role::Sheet && prefs.scripts && !initial;
            let inline_svg = self.vector_slot(role, value);
            let overflow = !inline_svg && self.attempts >= REQUESTS;
            let late_sheet = overflow && notify && self.can_extend_sheets();
            if overflow
                && !late_sheet
                && !(initial
                    && role == Role::Script
                    && self.can_extend_classics()
                    && *classic_only.get_or_insert_with(|| classic::only(&doc.tree)))
            {
                #[cfg(feature = "web-timing")]
                self.diagnostics.reject(
                    role,
                    key,
                    if self.used >= TOTAL {
                        Missing::Body
                    } else {
                        Missing::RequestLimit
                    },
                );
                if notify {
                    self.refuse_link(key, value);
                }
                continue;
            }
            // A pending attachment must pass a separate, exact-origin
            // check. No object URL is submitted to the network stack.
            if role == Role::Movie && value.starts_with("blob:") && attaching == Some(key) {
                continue;
            }
            let destination = if role == Role::Image
                && value.starts_with("data:image/")
                && value.len() <= INLINE_BYTES
            {
                Some(Destination {
                    url: String::from(value),
                    anonymous: false,
                })
            } else {
                let external = prefs.external
                    && !node
                        .get("crossorigin")
                        .trim()
                        .eq_ignore_ascii_case("use-credentials");
                Destination::resolve(page, value, role, external)
            };
            let Some(Destination { url, anonymous }) = destination else {
                #[cfg(feature = "web-timing")]
                {
                    self.diagnostics.policy += 1;
                    self.diagnostics.reject(role, key, Missing::Policy);
                }
                if notify {
                    self.refuse_link(key, value);
                }
                if matches!(role, Role::Image | Role::Movie)
                    && value.len() <= location::LIMIT
                    && self.denied.len() < REQUESTS
                {
                    if self.denied.contains_key(&(role, key)) {
                        continue;
                    }
                    self.denied.insert((role, key), String::from(value));
                    if self.images.len() < REQUESTS {
                        self.images.push_back(super::script::Event {
                            kind: if role == Role::Image {
                                "image"
                            } else {
                                "mediaerror"
                            },
                            target: key,
                            ..Default::default()
                        });
                    }
                }
                self.failures += 1;
                continue;
            };
            let integrity = if matches!(role, Role::Sheet | Role::Script) {
                let Ok(integrity) = Integrity::parse(node.get("integrity")) else {
                    #[cfg(feature = "web-timing")]
                    {
                        self.diagnostics.integrity += 1;
                        self.diagnostics.reject(role, key, Missing::Integrity);
                    }
                    if notify {
                        self.refuse_link(key, value);
                    }
                    self.failures += 1;
                    continue;
                };
                integrity
            } else {
                None
            };
            if self.denied.remove(&(role, key)).is_some() {
                self.images.retain(|event| event.target != key);
                self.links.discard(key);
            }
            if matches!(role, Role::Movie | Role::Image) {
                self.surfaces.remove(&key);
                doc.sizes.remove(&key);
            }
            if role == Role::Sheet {
                doc.styles.remove(&key);
                if notify {
                    self.links.start(key);
                }
            }
            self.seen.insert((role, key), url.clone());
            if initial
                && role == Role::Script
                && node.has("async")
                && !node.get("type").trim().eq_ignore_ascii_case("module")
            {
                self.async_classics
                    .insert(key, scripts::AsyncClassic::new(node));
            }
            // Charge a validated URL and integrity descriptor exactly once,
            // including a request that later fails or is revoked.
            if late_sheet {
                self.late.sheets += 1;
            } else if overflow {
                self.classic_tickets.insert(key);
            } else {
                self.admit(inline_svg);
            }
            self.queue.push_back(Request {
                key,
                role,
                url,
                body: None,
                headers: None,
                range: None,
                anonymous,
                integrity,
            });
        }
        for node in hints {
            self.preload(page, node);
        }
        self.scan_captions(doc, page, prefs);
        self.queue.make_contiguous().sort_by_key(|q| q.role);
    }

    pub fn busy(&self) -> bool {
        !self.queue.is_empty()
            || !self.loading.is_empty()
            || !self.verifying.is_empty()
            || self.captions.busy()
            || self.decode.is_some()
            || self.source.as_ref().is_some_and(source::Binding::busy)
            || self.playlist.as_ref().is_some_and(Playlist::indexing)
    }

    pub fn blocking(&self) -> bool {
        self.queue
            .iter()
            .chain(self.loading.iter().map(|a| &a.request))
            .chain(self.verifying.iter().map(|a| &a.request))
            .any(|r| {
                matches!(r.role, Role::Sheet | Role::StyleImport)
                    || r.role == Role::Script && !self.parser_async(r.key)
            })
    }

    /// A setting change revokes the queued and in-flight work it owns.
    /// Keep unrelated network tickets, sources and script state alive.
    pub fn restrict(&mut self, sys: &mut dyn SystemPort, prefs: Preferences) {
        self.pending_style_since = None;
        if !prefs.css {
            self.waiting_for_styles = None;
        }
        self.external = prefs.external;
        self.revoke_fetches(prefs.external, prefs.scripts);
        self.sockets.restrict(sys, prefs.external, prefs.scripts);
        let allowed = |role: Role| match role {
            Role::Script | Role::Import | Role::Fetch => prefs.scripts,
            Role::Image | Role::Poster | Role::Movie | Role::Part | Role::Caption => prefs.images,
            Role::Sheet | Role::StyleImport => prefs.css,
            Role::Background => prefs.css && prefs.images,
        };
        let mut import_aborted = self.preloads.restrict(prefs.external, prefs.scripts);
        let mut permitted = |r: &Request| {
            let keep = allowed(r.role) && (!r.anonymous || prefs.external);
            import_aborted |= !keep && r.role == Role::Import && r.key == 0;
            if !keep && r.role == Role::Script && self.async_classics.contains_key(&r.key) {
                self.seen.remove(&(r.role, r.key));
            }
            keep
        };
        self.loading.retain(|r| {
            if permitted(&r.request) {
                return true;
            }
            sys.http_cancel(r.ticket);
            false
        });
        self.queue.retain(&mut permitted);
        self.verifying.retain(|v| permitted(&v.request));
        if import_aborted {
            self.imported = Some(None);
        }
        if !prefs.external && self.decode.as_ref().is_some_and(|d| d.request.anonymous) {
            self.decode = None;
        }
        if !prefs.images || !prefs.css {
            self.backgrounds = Default::default();
            if self
                .decode
                .as_ref()
                .is_some_and(|d| d.request.role == Role::Background)
            {
                self.decode = None;
            }
        }
        if !prefs.external {
            self.revoke_foreign_scripts();
            for key in core::mem::take(&mut self.backgrounds.anonymous) {
                self.backgrounds.images.remove(&key);
                self.seen.remove(&(Role::Background, key));
            }
        }
        self.seen.retain(|&(role, _), _| allowed(role));
        if !prefs.css || !prefs.scripts {
            self.links = Default::default();
            self.denied.retain(|&(role, _), _| role != Role::Sheet);
        }
        if !prefs.images || !prefs.scripts {
            self.drop_source(prefs.scripts);
            self.images.clear();
        }
        if !prefs.images {
            self.captions = Default::default();
            self.freeze();
            self.close_live(sys);
            self.surfaces.clear();
            self.posters.clear();
            self.denied.retain(|&(role, _), _| role == Role::Sheet);
            self.decode = None;
            self.playlist = None;
        }
        if !prefs.scripts {
            self.scripts.clear();
            self.late.discard_scripts();
            self.async_classics.clear();
            self.imported = None;
        }
    }

    pub fn cancel(&mut self, sys: &mut dyn SystemPort) {
        self.sockets.restrict(sys, false, false);
        self.freeze();
        self.captions = Default::default();
        self.drop_source(false);
        self.close_live(sys);
        for pending in self.loading.drain(..) {
            sys.http_cancel(pending.ticket);
        }
        self.queue.clear();
        self.backgrounds = Default::default();
        self.posters.clear();
        self.verifying.clear();
        self.images.clear();
        self.links = Default::default();
        self.denied.clear();
        self.decode = None;
        if let Some(stream) = self.playlist.take() {
            self.surfaces.remove(&stream.key);
            self.seen.remove(&(Role::Part, stream.key));
        }
        self.scripts.clear();
        self.async_classics.clear();
        self.late.discard_scripts();
        self.imported = None;
        self.preloads = Default::default();
        self.replies.clear();
        self.bodies.clear();
        self.cancelled = true;
        self.waiting_for_styles = None;
        if self.group != 0 {
            sys.http_close_assets(core::mem::take(&mut self.group));
        }
    }

    pub fn loaded_movie(&self) -> Option<(u32, &str, &Embedded)> {
        self.surfaces.iter().find_map(|(&key, surface)| {
            let Surface::Movie(player) = surface else {
                return None;
            };
            let url = self.seen.get(&(Role::Movie, key))?;
            Some((key, url.as_str(), player.as_ref()))
        })
    }

    fn image_event(&mut self, request: &Request, dimensions: (usize, usize)) {
        if self.images.len() >= REQUESTS
            || self.seen.get(&(Role::Image, request.key)) != Some(&request.url)
        {
            return;
        }
        self.images.push_back(super::script::Event {
            kind: "image",
            target: request.key,
            value: (request.url.len() <= location::LIMIT).then(|| request.url.clone()),
            position: [dimensions.0 as i32, dimensions.1 as i32],
            ..Default::default()
        });
    }

    fn failed(&mut self, req: Request) {
        if req.role == Role::Script {
            self.finish_async_script(req.key);
        }
        self.finish_link(&req, false);
        if req.role == Role::Caption && self.seen.get(&(req.role, req.key)) == Some(&req.url) {
            self.captions.failed(req.key);
        }
        if req.role == Role::Part
            && self.seen.get(&(Role::Part, req.key)) == Some(&req.url)
            && let Some(stream) = self.playlist.as_mut().filter(|p| p.key == req.key)
            && stream.abandon()
        {
            self.seen.remove(&(Role::Part, req.key));
            return;
        }
        if req.role == Role::Part
            && self.seen.get(&(Role::Part, req.key)) == Some(&req.url)
            && let Some(stream) = self.playlist.as_mut().filter(|p| p.key == req.key)
            && stream.recover()
            && self.next_part()
        {
            return;
        }
        if req.role == Role::Image {
            self.image_event(&req, (0, 0));
            self.fail_followers(&req);
        }
        if matches!(req.role, Role::Movie | Role::Part)
            && self.images.len() < REQUESTS
            && self.seen.get(&(req.role, req.key)) == Some(&req.url)
            && let Some(url) = self.seen.get(&(Role::Movie, req.key))
        {
            self.images.push_back(super::script::Event {
                kind: "mediaerror",
                target: req.key,
                value: Some(url.clone()),
                ..Default::default()
            });
        }
        if req.role == Role::Part
            && self.playlist.as_ref().is_some_and(|s| s.key == req.key)
            && self.seen.get(&(Role::Part, req.key)) == Some(&req.url)
        {
            self.playlist = None;
            self.seen.remove(&(Role::Part, req.key));
            self.surfaces.remove(&req.key);
        }
        if req.role == Role::Import {
            self.finish_module(&req, None);
        }
        if req.role == Role::Fetch {
            self.replies.push_back(Reply::rejected(req.key));
        }
        self.failures += 1;
    }

    fn current(&self, doc: &Document, req: &Request) -> bool {
        if req.role == Role::Background {
            return self.seen.get(&(Role::Background, req.key)) == Some(&req.url);
        }
        if req.role == Role::StyleImport {
            return doc.imports.values().any(|root| {
                root.rules
                    .iter()
                    .any(|rule| rule.current(req.key, &req.url))
            });
        }
        matches!(req.role, Role::Fetch | Role::Import)
            || doc.tree.index(req.key).is_some_and(|i| {
                req.role != Role::Script
                    || self.late.extended(req.key).is_none_or(|original| {
                        req.classic(doc) && original.matches(&doc.tree.nodes[i])
                    })
            }) && self.seen.get(&(req.role, req.key)) == Some(&req.url)
    }

    fn budget(&self) -> usize {
        let used = self.decoded_pixels();
        PAGE_PIXELS
            .saturating_sub(used)
            .min(ALL_PIXELS.saturating_sub(PIXELS.load(Ordering::Relaxed)))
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
        self.queue.push_front(Request::local(key, Role::Part, url));
        true
    }

    fn receive(
        &mut self,
        doc: &mut Document,
        mut req: Request,
        status: u16,
        url: String,
        ty: &str,
        body: Vec<u8>,
    ) {
        if !self.current(doc, &req) {
            return;
        }
        let n = body.len();
        // Debit raw bytes before SRI and never refund failed verification.
        // A script still pays the larger of raw/UTF-8 sizes on admission.
        let extended = if status == 200
            && req.classic(doc)
            && orbita_web::javascript_mime(ty)
            && n <= self.script_room(true)
        {
            n.min(self.classic_extension_left())
        } else {
            0
        };
        self.classic_extension += extended;
        self.used = self.used.saturating_add(n - extended);
        if self.used > TOTAL || !(200..300).contains(&status) {
            #[cfg(feature = "web-timing")]
            if !(200..300).contains(&status) {
                self.diagnostics.http += 1;
                self.diagnostics.rejected_request(&req, Missing::Http);
            } else {
                self.diagnostics.total += 1;
                self.diagnostics.rejected_request(&req, Missing::Body);
            }
            self.failed(req);
            return;
        }
        // Raw bytes must pass SRI before any legacy text conversion.
        let mime = String::from(ty);
        if let Some(metadata) = req.integrity.take() {
            if (req.role == Role::Sheet && n + self.css_bytes > STYLES)
                || (matches!(req.role, Role::Script | Role::Import)
                    && n > self.script_room(req.classic(doc)))
            {
                #[cfg(feature = "web-timing")]
                {
                    self.rejected_type_or_size(req.role, n, req.classic(doc));
                    self.diagnostics.rejected_request(&req, Missing::Body);
                }
                self.failed(req);
            } else {
                self.verifying
                    .push(Verify::new(req, url, mime, body, metadata));
            }
            return;
        }
        self.install(doc, req, url, mime, body);
    }
    fn install(
        &mut self,
        doc: &mut Document,
        req: Request,
        url: String,
        ty: String,
        body: Vec<u8>,
    ) {
        let mime = ty
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let key = req.key;
        let n = body.len();
        let classic = req.classic(doc);
        match req.role {
            Role::Caption
                if matches!(
                    mime.as_str(),
                    "text/vtt" | "text/plain" | "application/octet-stream" | ""
                ) && !req.anonymous
                    && same_origin(&req.url, &url).is_some() =>
            {
                if self.captions.accept(key, body) {
                    return;
                }
            }
            Role::Sheet | Role::StyleImport
                if ((!req.anonymous && mime.is_empty()) || mime == "text/css")
                    && n + self.css_bytes <= STYLES =>
            {
                let inherited = if req.role == Role::StyleImport {
                    self.style_encodings.remove(&key).unwrap_or(doc.charset)
                } else {
                    doc.charset
                };
                let charset = Charset::sheet(&body, &ty, inherited);
                if let Ok(text) = charset.owned(body, STYLES - self.css_bytes) {
                    self.css_bytes += text.len().max(n);
                    if req.role == Role::StyleImport {
                        if !self.css_response(doc, key, url, text, charset) {
                            self.failed(req);
                            return;
                        }
                    } else {
                        let items = if req.anonymous {
                            None
                        } else {
                            self.css_root(&url, &text, false, charset)
                        };
                        // Even without @import a file may refer to local artwork.
                        // Remember its final URL without granting import access.
                        let included = items.unwrap_or_else(|| super::css::imports::Included {
                            base: url,
                            inline: None,
                            rules: Vec::new(),
                        });
                        doc.imports.insert(key, included);
                        doc.styles.insert(key, text);
                        self.finish_link(&req, true);
                    }
                    self.queue.make_contiguous().sort_by_key(|q| q.role);
                    self.pending_style_since.get_or_insert(self.now);
                    self.publish_styles(doc);
                    return;
                }
                #[cfg(feature = "web-timing")]
                {
                    self.diagnostics.encoding += 1;
                    self.failed(req);
                    return;
                }
            }
            Role::Script | Role::Import
                if n <= self.script_room(classic) && orbita_web::javascript_mime(&mime) =>
            {
                // JavaScript modules always use UTF-8. Classic scripts
                // may inherit their document's original character set.
                let charset = if req.role == Role::Script
                    && let Some(node) = doc.tree.nodes.iter().find(|node| node.key == key)
                    && !node.get("type").trim().eq_ignore_ascii_case("module")
                {
                    Charset::classic(&body, &ty, node.get("charset"), doc.charset)
                } else {
                    Charset::default()
                };
                let limit = self.script_room(classic);
                if let Ok(text) = charset.owned(body, limit) {
                    let charge = text.len().max(n);
                    self.script_bytes += charge;
                    if classic {
                        self.classic_bytes =
                            (self.classic_bytes + charge).min(self.script_budget().reserve());
                    }
                    #[cfg(feature = "web-timing")]
                    {
                        self.diagnostics.loaded += 1;
                    }
                    if req.role == Role::Import {
                        self.finish_module(&req, Some((url, text)));
                    } else {
                        self.foreign_scripts |= req.anonymous;
                        self.scripts.insert(key, (url, text));
                        self.finish_async_script(key);
                    }
                    return;
                }
                #[cfg(feature = "web-timing")]
                {
                    self.diagnostics.encoding += 1;
                    self.diagnostics.rejected_request(&req, Missing::Body);
                    self.failed(req);
                    return;
                }
            }
            Role::Image | Role::Poster | Role::Background
                if self.decode.is_none()
                    && (mime.starts_with("image/")
                        || !req.anonymous
                            && (mime.is_empty() || mime == "application/octet-stream")) =>
            {
                let budget = self.budget();
                if budget > 0 {
                    let mask = if req.role == Role::Background {
                        self.backgrounds.masks.get(&key).copied()
                    } else {
                        None
                    };
                    self.decode = Some(Decode {
                        request: req,
                        work: Work::new(move |_| Picture::decode(&body, budget, mask)),
                    });
                    return;
                }
            }
            Role::Movie
                if n <= MAX_VIDEO
                    && self.source.is_none()
                    && self.playlist.is_none()
                    && self.live_key().is_none()
                    && !self
                        .surfaces
                        .values()
                        .any(|v| matches!(v, Surface::Movie(_))) =>
            {
                if body.starts_with(b"#EXTM3U") {
                    if self.begin_playlist(key, &url, &body) {
                        return;
                    }
                } else if mime == "application/dash+xml"
                    || url.split('?').next().is_some_and(|p| p.ends_with(".mpd"))
                {
                    if self.begin_dash(key, &url, &body) {
                        return;
                    }
                } else {
                    self.playlist = Some(Playlist::single(req, body, self.prime_preview));
                    return;
                }
            }
            Role::Part if self.playlist.as_ref().is_some_and(Playlist::selecting) => {
                if self.begin_playlist(key, &url, &body) {
                    return;
                }
            }
            Role::Part => {
                if let Some(stream) = self.playlist.as_mut().filter(|p| p.key == key)
                    && stream.accept(&req, body)
                    && (stream.indexing() || self.next_part())
                {
                    return;
                }
            }
            _ => {}
        }
        #[cfg(feature = "web-timing")]
        {
            self.rejected_type_or_size(req.role, n, classic);
            self.diagnostics.rejected_request(&req, Missing::Body);
        }
        self.failed(req);
    }

    pub(super) fn identity(&mut self) -> orbita_web::BrowserClient {
        let mut identity = self.client;
        identity.document = self.asset_group();
        identity
    }

    pub(super) fn fresh_group() -> Option<u64> {
        // Independent of element keys, URLs, and tab slots. Never
        // allow a stale socket to migrate to a later document.
        use core::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()
    }

    #[cfg(feature = "v8-callbacks")]
    pub(super) fn owns_active_group(&self, group: u64) -> bool {
        group != 0 && !self.cancelled && self.group == group
    }

    fn asset_group(&mut self) -> u64 {
        if self.group == 0 {
            self.group = Self::fresh_group().unwrap_or(0);
        }
        self.group
    }

    pub fn poll(&mut self, sys: &mut dyn SystemPort, doc: &mut Document, page: &str) -> bool {
        if self.cancelled {
            return false;
        }
        let rolling = self.poll_live(sys, doc, page);
        if !self.busy() {
            // A settings change may have removed the last network ticket.
            let waiting = self.waiting_for_styles();
            self.publish_styles(doc);
            return rolling || waiting;
        }
        if !self.captions.poll(sys) {
            self.failures += 1;
        }
        self.poll_source(sys, doc);
        self.poll_prefix(sys, doc);
        let mut index = 0;
        while index < self.verifying.len() {
            let Poll::Ready(body) = self.verifying[index].poll(sys) else {
                index += 1;
                continue;
            };
            let done = self.verifying.swap_remove(index);
            if !self.current(doc, &done.request) {
                continue;
            }
            if let Some(body) = body {
                self.install(doc, done.request, done.url, done.mime, body);
            } else {
                #[cfg(feature = "web-timing")]
                {
                    self.diagnostics.integrity += 1;
                    self.diagnostics
                        .rejected_request(&done.request, Missing::Integrity);
                }
                self.failed(done.request);
            }
        }
        if let Some(active) = &mut self.decode {
            if let Poll::Ready(result) = active.work.poll(sys) {
                let active = self.decode.take().unwrap();
                if let Ok(Some(image)) = result
                    && self.current(doc, &active.request)
                {
                    let key = active.request.key;
                    if active.request.role == Role::Background {
                        self.backgrounds.images.insert(key, image);
                    } else if active.request.role == Role::Poster {
                        if !self.surfaces.contains_key(&key) {
                            doc.resize_media(key, image.dimensions());
                        }
                        self.posters.insert(key, image);
                    } else {
                        self.image_event(&active.request, image.dimensions());
                        doc.resize_media(key, image.dimensions());
                        self.surfaces.insert(key, Surface::Picture(image));
                    }
                } else {
                    #[cfg(feature = "web-timing")]
                    {
                        self.diagnostics.pictures += 1;
                    }
                    self.failed(active.request);
                }
            }
        }
        let mut index = 0;
        while index < self.loading.len() {
            if self.decode.is_some()
                && matches!(
                    self.loading[index].request.role,
                    Role::Image | Role::Poster | Role::Background
                )
            {
                index += 1;
                continue;
            }
            let outcome = sys.http_poll(self.loading[index].ticket);
            if matches!(outcome, Ok(HttpProgress::Receiving { .. })) {
                index += 1;
                continue;
            }
            let pending = self.loading.swap_remove(index);
            use super::inspect::Reply;
            let complete = outcome.as_ref().is_ok_and(|reply| {
                self.playlist
                    .as_ref()
                    .is_none_or(|stream| stream.accepts_reply(&pending.request, reply))
            });
            let response = match &outcome {
                Ok(reply @ HttpProgress::Complete { url, .. })
                    if (!pending.request.anonymous || pending.method != "POST"
                        || pending.request.url == *url)
                        && pending.request.valid_reply(page, url, self.external) =>
                {
                    Reply::Response(reply)
                }
                Ok(_) => Reply::Blocked,
                Err(error) => Reply::Failed(error),
            };
            let accepted = matches!(response, Reply::Response(_));
            self.network.record(
                &pending.request.url,
                pending.request.role.label(),
                pending.method,
                response,
                (pending.started, self.now),
            );
            match outcome {
                Ok(HttpProgress::Complete {
                    status,
                    url,
                    content_type,
                    body,
                    content_range,
                    wire_length,
                }) if accepted && status != 0 => {
                    if pending.request.role == Role::Fetch {
                        let _delivered = self.finish_fetch(
                            pending.request,
                            status,
                            url,
                            content_type,
                            wire_length,
                            content_range,
                            body,
                        );
                        #[cfg(feature = "web-request-profile")]
                        {
                            use diagnostics::PostOutcome;
                            let result = if !_delivered {
                                PostOutcome::Body
                            } else if (200..300).contains(&status) {
                                PostOutcome::Accepted2xx
                            } else {
                                PostOutcome::AcceptedOther
                            };
                            self.note_post_outcome(pending.method, result);
                        }
                        continue;
                    }
                    // Preserve the actual status in Network and charge bytes
                    // even if a single-file plan receives a partial object.
                    if !complete {
                        if self.current(doc, &pending.request) {
                            self.used = self.used.saturating_add(body.len());
                            #[cfg(feature = "web-timing")]
                            {
                                self.diagnostics.http += 1;
                                self.diagnostics
                                    .rejected_request(&pending.request, Missing::Http);
                            }
                            self.failed(pending.request);
                        }
                        continue;
                    }
                    if pending.request.role == Role::Part
                        && status == 200
                        && self.current(doc, &pending.request)
                        && let Some(stream) = self
                            .playlist
                            .as_mut()
                            .filter(|p| p.key == pending.request.key)
                    {
                        stream.transfer(self.now.saturating_sub(pending.started), body.len());
                    }
                    self.receive(doc, pending.request, status, url, &content_type, body)
                }
                _ => {
                    #[cfg(feature = "web-timing")]
                    if outcome.is_err() {
                        self.diagnostics.transport += 1;
                        self.diagnostics
                            .rejected_request(&pending.request, Missing::Transport);
                    } else {
                        self.diagnostics.policy += 1;
                        self.diagnostics
                            .rejected_request(&pending.request, Missing::Policy);
                    }
                    #[cfg(feature = "web-request-profile")]
                    if pending.request.role == Role::Fetch {
                        use diagnostics::PostOutcome;
                        self.note_post_outcome(
                            pending.method,
                            if outcome.is_err() {
                                PostOutcome::Transport
                            } else {
                                PostOutcome::Policy
                            },
                        );
                    }
                    self.failed(pending.request)
                }
            }
        }
        while self.loading.len() + self.verifying.len() < PARALLEL {
            // Check before dequeueing. Taking an owned POST body or consuming
            // a module on a full network stack would lose the request.
            if !self.queue.is_empty() && sys.http_resource_slots() == 0 {
                break;
            }
            let Some(mut request) = self.next_dispatch() else {
                break;
            };
            if !self.current(doc, &request) || self.reuse_picture(doc, &request) {
                continue;
            }
            if self.movie_taken(doc, &request) {
                // The decoder cannot install a second owner. Keep its usual
                // per-element rejection without transferring this body again.
                self.failed(request);
                continue;
            }
            let method = if request.body.is_some() {
                "POST"
            } else {
                "GET"
            };
            let classic = request.classic(doc);
            if classic {
                self.select_script_budget(|| (sys.wide_classic_scripts(), sys.large_classic_scripts()));
            }
            if self.used >= TOTAL && (!classic || self.classic_page_room() == 0)
                || request.role == Role::Script
                    && self.late.extended(request.key).is_some()
                    && self.script_room(true) == 0
            {
                #[cfg(feature = "web-timing")]
                {
                    self.diagnostics.total += 1;
                    self.diagnostics.rejected_request(&request, Missing::Body);
                }
                // Another response can consume the remaining page budget
                // after this POST was admitted but before its first flight.
                #[cfg(feature = "web-request-profile")]
                if request.role == Role::Fetch {
                    self.note_post_outcome(method, diagnostics::PostOutcome::Body);
                }
                self.failed(request);
                continue;
            }
            if matches!(request.role, Role::Image | Role::Poster | Role::Background)
                && request.url.starts_with("data:")
            {
                if let Some(bytes) = data_image(&request.url) {
                    self.receive(doc, request, 200, String::new(), "image/", bytes);
                } else {
                    self.failed(request);
                }
                continue;
            }
            let client = self.identity();
            let Some(action) = request.transport(page, doc, self, client.document) else {
                #[cfg(feature = "web-request-profile")]
                if request.role == Role::Fetch {
                    self.note_post_outcome(method, diagnostics::PostOutcome::Policy);
                }
                #[cfg(feature = "web-timing")]
                self.diagnostics.rejected_request(&request, Missing::Policy);
                self.failed(request);
                continue;
            };
            let result = sys.http_browser(&request.url, client, action);
            match result {
                Ok(ticket) => self.loading.push(Loading {
                    method,
                    started: self.now,
                    ticket,
                    request,
                }),
                Err(reason) => {
                    #[cfg(feature = "web-request-profile")]
                    if request.role == Role::Fetch {
                        self.note_post_outcome(method, diagnostics::PostOutcome::Transport);
                    }
                    self.network.record(
                        &request.url,
                        request.role.label(),
                        method,
                        super::inspect::Reply::Failed(&reason),
                        (self.now, self.now),
                    );
                    #[cfg(feature = "web-timing")]
                    {
                        self.diagnostics.transport += 1;
                        self.diagnostics
                            .rejected_request(&request, Missing::Transport);
                    }
                    self.failed(request)
                }
            }
        }
        self.publish_styles(doc);
        true
    }
}

#[cfg(all(test, feature = "v8-callbacks"))]
#[test]
fn callback_hints_never_create_or_migrate_an_asset_group() {
    let mut resources = Resources::default();
    assert!(!resources.owns_active_group(1));
    assert_eq!(resources.group, 0);
    let group = resources.asset_group();
    assert_ne!(group, 0);
    assert!(resources.owns_active_group(group));
    assert!(!resources.owns_active_group(0));
    assert!(!resources.owns_active_group(group.wrapping_add(1)));
    resources.cancelled = true;
    assert!(!resources.owns_active_group(group));
}
