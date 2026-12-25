//! Optional Servo surface for an explicitly requested HTTP(S) URL.
//! Engine startup, PNG validation and conversion all run on the window's
//! worker. The desktop receives only the bounded SDK frame and page reply.
use super::{Document, Language, Role, Url, css::Viewport, net};
use elf::graphics::Servo;
use orbita_sdk::view::media;
use std::{io::Cursor, time::Instant};

mod driver;

/// Time the private transport only in an explicitly selected test profile.
/// Keep URLs, actions, script bodies, cookies and session IDs out of serial.
struct Connection {
    session: elf::graphics::Session,
    diagnostics: bool,
}

fn operation(path: &str) -> &'static str {
    match path.rsplit('/').next() {
        Some("session") => "session",
        Some("url") => "url",
        Some("rect") => "window/rect",
        Some("sync") => "execute/sync",
        Some("timeouts") => "timeouts",
        Some("screenshot") => "screenshot",
        Some("title") => "title",
        Some("source") => "source",
        Some("actions") => "actions",
        _ => "other",
    }
}

impl driver::Transport for Connection {
    fn advance(&mut self, milliseconds: u32) -> Result<(), String> {
        if !self.diagnostics {
            return self.session.advance(milliseconds);
        }
        let started = Instant::now();
        let result = self.session.advance(milliseconds);
        println!(
            "browser: advance slice={milliseconds} ms={}",
            started.elapsed().as_millis()
        );
        result
    }

    fn request(&mut self, method: &str, path: &str, body: &str) -> Result<(u16, Vec<u8>), String> {
        if !self.diagnostics {
            return self.session.request(method, path, body);
        }
        let started = Instant::now();
        let result = self.session.request(method, path, body);
        let elapsed = started.elapsed().as_millis();
        let (status, bytes) = result
            .as_ref()
            .map_or((0, 0), |(status, data)| (*status, data.len()));
        println!(
            "browser: driver {method} {} status={status} bytes={bytes} ms={elapsed}",
            operation(path)
        );
        result
    }
}

const WIDTH: u32 = media::MAX_PICTURE_WIDTH;
const HEIGHT: u32 = media::MAX_HEIGHT;
const MAX_PNG: usize = 4 << 20;
pub(super) const SETTLE_MS: u32 = 240;
pub(super) const RESUME_MS: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Size(u32, u32);

impl Default for Size {
    fn default() -> Self {
        Self(WIDTH, HEIGHT)
    }
}

impl Size {
    fn checked(view: Viewport) -> Option<Self> {
        let (w, h) = (u32::from(view.width), u32::from(view.height));
        ((16..=media::MAX_BROWSER_WIDTH).contains(&w)
            && (16..=media::MAX_BROWSER_HEIGHT).contains(&h))
        .then_some(Self(w, h))
    }

    fn viewport(self) -> Viewport {
        Viewport {
            width: self.0 as u16,
            height: self.1 as u16,
            dark: false,
            reduced_motion: false,
        }
    }
}

pub(super) fn address(value: &str) -> Option<Url> {
    let raw = value.strip_prefix("servo:")?;
    if value.len() > 4096 || raw.contains(['\\', '\n', '\r', '\t']) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (net::valid(&url) && url.as_str().len() <= 4090).then_some(url)
}

/// One verified profile per browser. Interactive pages share one private
/// renderer and its navigation state until the user leaves Servo.
#[derive(Default)]
pub(super) struct Session {
    driver: Option<driver::Driver<Connection>>,
    engine: Option<Servo>,
    pub(super) fixture: bool,
    pub(super) interactive: bool,
    pub(super) media: bool,
    audio_ready: bool,
    size: Size,
    pending: Option<String>,
    started: Option<Instant>,
    last_frame: Option<driver::Snapshot>,
}

impl Session {
    pub(super) fn select(&mut self, preferred: crate::preference::Engine) {
        use crate::preference::Engine;
        if self.media != (preferred == Engine::Media)
            || self.interactive != (preferred != Engine::Native)
        {
            self.leave();
        }
        self.interactive = preferred != Engine::Native;
        self.media = preferred == Engine::Media;
    }

    /// Let the UI measure the visible area once, before loading any content.
    /// The second message can only specify dimensions, never a replacement URL.
    pub(super) fn measure(&mut self, value: &str) -> bool {
        self.pending = address(value).map(|_| value.to_owned());
        self.pending.is_some()
    }

    pub(super) fn measured(&mut self, value: &str) -> Option<String> {
        let pending = self.pending.take()?;
        self.size = Size::checked(Viewport::decode(value)?)?;
        Some(pending)
    }

    pub(super) fn inspect(&mut self, doc: &mut Document, request: &str) {
        if !matches!(request.split_once('\n'), Some(("source" | "elements", _)))
            || !matches!(doc.page.runs.as_slice(),[run] if run.role==Role::Image && run.target=="servo:live")
        {
            return;
        }
        if let (Some(driver), Some(expected)) = (self.driver.as_mut(), address(&doc.page.url)) {
            doc.inspector.capture_dom(|| driver.source(&expected));
        }
    }

    pub(super) fn leave(&mut self) {
        self.last_frame = None;
        self.driver = None;
        self.engine = None;
        self.audio_ready = false;
        self.pending = None;
        self.started = None;
    }

    pub(super) fn loading(&self) -> bool {
        self.driver.as_ref().is_some_and(driver::Driver::loading)
    }

    pub(super) fn next_tick(&self, settle: bool) -> Option<u32> {
        self.driver
            .as_ref()
            .and_then(|driver| driver.next_tick(settle))
    }

    pub(super) fn resume(&mut self, lang: Language) -> Result<Option<Document>, String> {
        let driver = self.driver.as_mut().ok_or("No pending Servo navigation")?;
        let Some(frame) = driver.resume().map_err(|message| {
            if message == driver::NAVIGATION_TIMEOUT {
                lang.text(
                    "Истекло время ожидания страницы Servo. Попробуйте обновить её.",
                    "The Servo page timed out. Try reloading it.",
                )
                .to_owned()
            } else {
                message
            }
        })?
        else {
            return Ok(None);
        };
        let start = self.started.take().unwrap_or_else(Instant::now);
        self.present_live(frame, lang, start, media::present_browser)
            .map(Some)
    }

    pub(super) fn open(&mut self, address: &str, lang: Language) -> Result<Document, String> {
        let url = web_url(address, lang)?;
        let started = Instant::now();
        if self.loading() {
            // A new address supersedes the old one. Do not let a late
            // redirect, POST or screenshot from the old session survive.
            self.driver = None;
        }
        self.started = None;
        self.last_frame = None;
        if self.engine.is_none() {
            let engine = match (self.media, self.fixture) {
                (true, true) => Servo::from_media_fixture(),
                (true, false) => Servo::with_media(),
                (false, true) => Servo::from_fixture(),
                (false, false) => Servo::new(),
            };
            self.engine = Some(engine.map_err(|error| {
                if self.fixture {
                    println!("browser: profile unavailable");
                }
                profile_error(self.media, lang, &error)
            })?);
            self.audio_ready = self.media && media::browser_audio_pending().is_some();
            if self.fixture {
                println!(
                    "browser: profile loaded ms={}",
                    started.elapsed().as_millis()
                );
                if self.media {
                    println!("browser: audio available={}", self.audio_ready);
                }
            }
        }
        let engine = self.engine.as_mut().unwrap();
        let Size(w, h) = self.size;
        if self.interactive {
            if self.driver.is_none() {
                let bootstrap = Instant::now();
                let connection = Connection {
                    session: engine.start(w, h)?,
                    diagnostics: self.fixture,
                };
                if self.fixture {
                    println!("browser: ELF mapped ms={}", bootstrap.elapsed().as_millis());
                }
                let mut driver = driver::Driver::connect(connection, self.size)?;
                if self.media {
                    driver.enable_media();
                }
                self.driver = Some(driver);
            }
            let driver = self.driver.as_mut().unwrap();
            driver.set_size(self.size)?;
            let Some(frame) = driver.begin(&url)? else {
                self.started = Some(started);
                return Ok(loading_document(&url, lang));
            };
            self.present_live(frame, lang, started, media::present_browser)
        } else {
            let png = engine.render(url.as_str(), w, h)?;
            publish(
                &driver::Snapshot {
                    url,
                    title: String::new(),
                    png,
                    size: self.size,
                },
                lang,
                false,
                started,
                media::present_browser,
            )
        }
    }

    /// Reflow the live page without repeating the navigation or its form data.
    pub(super) fn resize(
        &mut self,
        view: Viewport,
        lang: Language,
    ) -> Result<Option<Document>, String> {
        let Some(size) = Size::checked(view) else {
            return Ok(None);
        };
        let Some(driver) = self.driver.as_mut() else {
            return Ok(None);
        };
        if driver.size() == size {
            return Ok(None);
        }
        let started = Instant::now();
        driver.set_size(size)?;
        self.size = size;
        let frame = driver.refresh()?;
        let mut doc = self.present_live(frame, lang, started, media::present_browser)?;
        doc.page.next_tick = self.next_tick(false);
        Ok(Some(doc))
    }

    /// One extra capture gives delayed navigation, fetch and paint callbacks
    /// a turn after an action. The UI only requests this for an idle,
    /// foreground window. Only active media schedules continuous refreshes.
    pub(super) fn update(
        &mut self,
        payload: Option<&str>,
        lang: Language,
    ) -> Option<Result<Document, String>> {
        let driver = self.driver.as_mut()?;
        let started = Instant::now();
        let result = if let Some(text) = payload {
            driver.input(driver::Input::parse(text, driver.size())?)
        } else {
            driver.refresh()
        };
        if result
            .as_ref()
            .is_ok_and(|frame| self.last_frame.as_ref() == Some(frame))
        {
            if self.fixture {
                println!("browser: unchanged ms={}", started.elapsed().as_millis());
            }
            return None;
        }
        Some(result.and_then(|frame| {
            let mut doc = self.present_live(frame, lang, started, media::present_browser)?;
            doc.page.next_tick = self.next_tick(payload.is_some());
            Ok(doc)
        }))
    }

    /// Retain the single encoded PNG by ownership. On an unchanged tick
    /// neither the decoder nor VIEW_FRAME nor the compositor needs to run.
    fn present_live(
        &mut self,
        frame: driver::Snapshot,
        lang: Language,
        started: Instant,
        present: impl FnOnce(&[u8], u32, u32) -> bool,
    ) -> Result<Document, String> {
        self.last_frame = None;
        let mut doc = if self.fixture {
            let decode = Instant::now();
            publish(&frame, lang, true, started, |rgb, w, h| {
                let decode_ms = decode.elapsed().as_millis();
                let submit = Instant::now();
                let accepted = present(rgb, w, h);
                let submit_ms = submit.elapsed().as_millis();
                let total_ms = started.elapsed().as_millis();
                println!(
                    "browser: surface {w}x{h} decoded={decode_ms} submitted={submit_ms} ms={total_ms} accepted={accepted}"
                );
                accepted
            })?
        } else {
            publish(&frame, lang, true, started, present)?
        };
        if self.media && !self.audio_ready {
            doc.page
                .status
                .push_str(lang.text(" · Звук недоступен", " · Audio output unavailable"));
        }
        doc.page.next_tick = self.next_tick(true);
        self.last_frame = Some(frame);
        Ok(doc)
    }
}

fn profile_error(media: bool, lang: Language, detail: &str) -> String {
    let package = if media { "servo-media" } else { "servo" };
    let begin = lang.text(
        "Профиль Servo недоступен. Установите его в терминале командой",
        "The Servo profile is unavailable. In Terminal, run",
    );
    let switch = lang.text(
        "Для просмотра без установки нажмите значок планеты и выберите «Движок Орбита».",
        "To continue without installing, open the planet menu and select Orbita engine.",
    );
    format!("{begin} elf install {package}. {switch} ({detail})")
}

fn loading_document(url: &Url, lang: Language) -> Document {
    let mut doc = Document::default();
    doc.page.url = format!("servo:{url}");
    doc.page.title = lang.text("Загрузка…", "Loading…").into();
    doc.page.status = lang
        .text("Servo · Загрузка страницы…", "Servo · Loading page…")
        .into();
    doc.page.next_tick = Some(RESUME_MS);
    doc.push(Role::Note, "Servo", "");
    doc.push(Role::Break, "", "");
    doc.push(
        Role::Heading,
        lang.text("Загрузка страницы…", "Loading page…"),
        "",
    );
    doc.push(Role::Gap, "", "");
    doc.push(Role::Note, url.host_str().unwrap_or_default(), "");
    doc
}

fn web_url(value: &str, lang: Language) -> Result<Url, String> {
    address(value).ok_or_else(|| {
        lang.text(
            "Укажите адрес servo:https://example.org/",
            "Enter an address like servo:https://example.org/",
        )
        .to_owned()
    })
}

#[cfg(test)]
fn render(
    value: &str,
    lang: Language,
    run: impl FnOnce(&str, u32, u32) -> Result<Vec<u8>, String>,
    present: impl FnOnce(&[u8], u32, u32) -> bool,
) -> Result<Document, String> {
    let url = web_url(value, lang)?;
    let started = Instant::now();
    let png = run(url.as_str(), WIDTH, HEIGHT)?;
    publish(
        &driver::Snapshot {
            url,
            title: String::new(),
            png,
            size: Size::default(),
        },
        lang,
        false,
        started,
        present,
    )
}

fn publish(
    frame: &driver::Snapshot,
    lang: Language,
    live: bool,
    started: Instant,
    present: impl FnOnce(&[u8], u32, u32) -> bool,
) -> Result<Document, String> {
    let driver::Snapshot {
        url,
        title,
        png,
        size,
    } = frame;
    let invalid = || {
        lang.text(
            "Servo вернул некорректный кадр.",
            "Servo returned an invalid frame.",
        )
        .to_string()
    };
    if png.len() > MAX_PNG || !net::valid(url) || url.as_str().len() > 4090 {
        return Err(invalid());
    }
    let mut input = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.0);
    limits.max_image_height = Some(size.1);
    limits.max_alloc = Some(16 << 20);
    input.limits(limits);
    let frame = input.decode().map_err(|_| invalid())?;
    let (w, h) = (frame.width(), frame.height());
    if *size != Size(w, h) {
        return Err(invalid());
    }
    let rgb = packed_rgb(frame);
    if !present(&rgb, w, h) {
        return Err(lang
            .text(
                "Окно не приняло кадр Servo.",
                "The window rejected the Servo frame.",
            )
            .to_owned());
    }
    let mut doc = Document::default();
    doc.page.url = format!("servo:{url}");
    doc.page.next_tick = live.then_some(SETTLE_MS);
    doc.page.appearance.viewport = live.then(|| size.viewport());
    let label = if title.trim().is_empty() {
        url.host_str().unwrap_or_default()
    } else {
        title.trim()
    };
    const SUFFIX: &str = " · Servo";
    let title = crate::html::short(label, 512 - SUFFIX.len());
    doc.page.title = format!("{title}{SUFFIX}");
    // The renderer can also paint an error page. The frame alone does not
    // establish HTTP status, a final URL, or successful certificate checks.
    doc.page.status = format!("Servo · {w}×{h} · {} ms", started.elapsed().as_millis());
    doc.push(
        Role::Image,
        "Servo",
        if live { "servo:live" } else { "servo:surface" },
    );
    Ok(doc)
}

/// Headless Servo has already composited the page. Drop its alpha channel
/// in the decoder's own buffer, avoiding a second Full HD allocation.
fn packed_rgb(frame: image::DynamicImage) -> Vec<u8> {
    if let image::DynamicImage::ImageRgba8(image) = frame {
        let mut data = image.into_raw();
        let pixels = data.len() / 4;
        for i in 0..pixels {
            let [r, g, b] = [data[4 * i], data[4 * i + 1], data[4 * i + 2]];
            data[3 * i..3 * i + 3].copy_from_slice(&[r, g, b]);
        }
        data.truncate(3 * pixels);
        data
    } else {
        frame.into_rgb8().into_raw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_profiles_offer_the_right_installer_and_a_local_engine() {
        let media = profile_error(true, Language::Russian, "unavailable");
        assert!(media.contains("elf install servo-media."));
        assert!(media.contains("Движок Орбита"));
        let normal = profile_error(false, Language::English, "unavailable");
        assert!(normal.contains("elf install servo."));
        assert!(normal.contains("Orbita engine"));
    }

    #[test]
    fn pending_navigation_carries_no_stale_pixels_or_confidential_query() {
        let target = Url::parse("https://example.org/path?private=value").unwrap();
        let page = loading_document(&target, Language::English).page;
        assert_eq!(page.url, "servo:https://example.org/path?private=value");
        assert_eq!(page.next_tick, Some(RESUME_MS));
        assert!(!page.secure);
        assert!(page.appearance.viewport.is_none());
        assert!(page.runs.iter().any(|r| r.text == "example.org"));
        assert!(
            page.runs.iter().all(|r| r.role != Role::Image
                && r.target.is_empty()
                && !r.text.contains("private"))
        );
        assert!(page.encode().is_some());
    }

    #[test]
    fn fixture_metrics_use_static_labels_only() {
        assert_eq!(
            operation("/session/private-id/execute/sync"),
            "execute/sync"
        );
        assert_eq!(operation("/session/private-id/screenshot"), "screenshot");
        assert_eq!(operation("/session/private-id"), "other");
        assert_eq!(operation("/session/private-id/url?private"), "other");
        assert_eq!(operation("/session/private-id/actions"), "actions");
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(width, height, image::Rgb([7, 21, 41]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn measurement_is_single_use_and_rejects_unsolicited_or_out_of_range_sizes() {
        let mut session = Session::default();
        assert!(session.measured("1160,714,0,0").is_none());
        let url = "servo:https://example.org/";
        for invalid in [
            "",
            "0,0,0,0",
            "16,15,0,0",
            "1921,1080,0,0",
            "1920,1081,0,0",
            url,
        ] {
            assert!(session.measure(url));
            assert!(session.measured(invalid).is_none());
            assert!(session.measured("1160,714,0,0").is_none());
        }
        assert!(session.measure(url));
        assert_eq!(session.measured("1740,1071,0,0").as_deref(), Some(url));
        assert_eq!(session.size, Size(1740, 1071));
        assert!(session.measured("1160,714,0,0").is_none());
        assert!(session.measure(url));
        assert!(!session.measure("https://example.org/"));
        assert!(session.measured("1160,714,0,0").is_none());
    }

    #[test]
    fn measuring_never_launches_the_engine_or_replays_a_stale_request() {
        let mut browser = crate::Browser::new(None, Language::English);
        assert_eq!(
            browser.handle("open", "servo:https://example.org/"),
            "servo-measure"
        );
        assert!(browser.servo.driver.is_none() && browser.servo.engine.is_none());
        assert!(
            browser
                .handle("servo-view", "1920,1081,0,0")
                .starts_with("error\n")
        );
        assert!(
            browser
                .handle("servo-view", "1920,1080,0,0")
                .starts_with("error\n")
        );
        assert_eq!(
            browser.handle("open", "servo:https://example.org/"),
            "servo-measure"
        );
        browser.handle("open", "orbita:home");
        assert!(
            browser
                .handle("servo-view", "980,640,0,0")
                .starts_with("error\n")
        );
        assert_eq!(browser.document.page.url, "orbita:home");
        assert!(browser.servo.driver.is_none() && browser.servo.engine.is_none());
    }

    #[test]
    fn frame_cache_compares_pixels_metadata_and_size_and_keeps_only_accepted_images() {
        let mut session = Session::default();
        let frame = || driver::Snapshot {
            url: Url::parse("https://example.org/").unwrap(),
            title: "Page".into(),
            size: Size(32, 16),
            png: png(32, 16),
        };
        let original = frame();
        let ptr = original.png.as_ptr();
        session
            .present_live(original, Language::English, Instant::now(), |_, _, _| true)
            .unwrap();
        let cached = session.last_frame.as_ref().unwrap();
        assert_eq!(cached.png.as_ptr(), ptr);
        assert!(cached == &frame());
        let mut changed = frame();
        changed.url.set_fragment(Some("next"));
        assert!(cached != &changed);
        let mut changed = frame();
        changed.title.push('!');
        assert!(cached != &changed);
        let mut changed = frame();
        changed.size = Size(31, 16);
        assert!(cached != &changed);
        let mut changed = frame();
        changed.png[20] ^= 1;
        assert!(cached != &changed);
        assert!(
            session
                .present_live(frame(), Language::English, Instant::now(), |_, _, _| false)
                .is_err()
        );
        assert!(session.last_frame.is_none());
        session
            .present_live(frame(), Language::English, Instant::now(), |_, _, _| true)
            .unwrap();
        session.leave();
        assert!(session.last_frame.is_none());
    }

    #[test]
    fn conversion_reuses_the_rgba_buffer_without_changing_rgb_values() {
        let pixels = vec![1, 2, 3, 255, 4, 5, 6, 0, 7, 8, 9, 180, 10, 11, 12, 255];
        let ptr = pixels.as_ptr();
        let frame = image::RgbaImage::from_raw(2, 2, pixels).unwrap();
        let rgb = packed_rgb(image::DynamicImage::ImageRgba8(frame));
        assert_eq!(rgb.as_ptr(), ptr);
        assert_eq!(rgb, (1..=12).collect::<Vec<_>>());
    }

    #[test]
    fn full_hd_rgba_screenshot_fits_the_decoder_budget() {
        let size = Size(1920, 1080);
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1920, 1080, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let doc = publish(
            &driver::Snapshot {
                url: Url::parse("https://example.org/").unwrap(),
                title: "Full HD".into(),
                png: bytes.into_inner(),
                size,
            },
            Language::English,
            true,
            Instant::now(),
            |rgb, w, h| {
                assert_eq!((w, h), (1920, 1080));
                assert_eq!(rgb.len(), 6_220_800);
                assert_eq!(&rgb[rgb.len() - 3..], &[1, 2, 3]);
                true
            },
        )
        .unwrap();
        assert_eq!(doc.page.appearance.viewport, Some(size.viewport()));
    }

    #[test]
    fn only_explicit_web_urls_can_select_servo() {
        for value in [
            "https://example.org/",
            "servo:file:///tmp/test",
            "servo:orbita:history",
            "servo:javascript:1",
            "servo:https://name:pass@example.org",
            "servo:https://example.org/\nx",
        ] {
            assert!(
                render(
                    value,
                    Language::English,
                    |_, _, _| unreachable!(),
                    |_, _, _| unreachable!()
                )
                .is_err()
            );
        }
    }

    #[test]
    fn frame_delivery_preserves_all_pixels_and_does_not_claim_tls() {
        let doc = render(
            "servo:https://EXAMPLE.org",
            Language::English,
            |url, w, h| {
                assert_eq!(url, "https://example.org/");
                assert_eq!((w, h), (1280, 720));
                Ok(png(w, h))
            },
            |rgb, w, h| {
                assert_eq!(rgb.len(), (w * h * 3) as usize);
                assert_eq!(&rgb[rgb.len() - 3..], &[7, 21, 41]);
                true
            },
        )
        .unwrap();
        assert_eq!(doc.page.url, "servo:https://example.org/");
        assert_eq!(doc.page.runs[0].target, "servo:surface");
        assert!(!doc.page.secure);
        assert!(doc.page.encode().unwrap().len() < 1024);
    }

    #[test]
    fn long_multibyte_titles_still_fit_the_workspace_when_labelled_servo() {
        let doc = publish(
            &driver::Snapshot {
                title: "Тест".repeat(80),
                url: Url::parse("https://example.org/").unwrap(),
                png: png(16, 16),
                size: Size(16, 16),
            },
            Language::English,
            true,
            Instant::now(),
            |_, _, _| true,
        )
        .unwrap();
        assert!(doc.page.title.ends_with(" · Servo"));
        assert!(doc.page.title.len() <= 512);
        assert!(doc.page.encode().is_some());
    }

    #[test]
    fn live_frames_expose_final_address_title_and_a_deferred_paint() {
        let doc = publish(
            &driver::Snapshot {
                title: "Search results".into(),
                url: Url::parse("https://example.org/results").unwrap(),
                png: png(WIDTH, HEIGHT),
                size: Size::default(),
            },
            Language::English,
            true,
            Instant::now(),
            |_, _, _| true,
        )
        .unwrap();
        assert_eq!(doc.page.title, "Search results · Servo");
        assert_eq!(doc.page.url, "servo:https://example.org/results");
        assert_eq!(doc.page.runs[0].target, "servo:live");
        assert_eq!(doc.page.next_tick, Some(240));
        assert!(!doc.page.secure);
        assert!(doc.page.encode().is_some());
    }

    #[test]
    fn invalid_or_unpublished_frames_are_not_presented_as_documents() {
        let url = "servo:http://127.0.0.1/";
        for bytes in [
            vec![],
            png(16, 16),
            png(WIDTH + 1, 16),
            vec![0; MAX_PNG + 1],
        ] {
            assert!(
                render(
                    url,
                    Language::English,
                    |_, _, _| Ok(bytes),
                    |_, _, _| unreachable!()
                )
                .is_err()
            );
        }
        assert!(
            render(
                url,
                Language::English,
                |_, w, h| Ok(png(w, h)),
                |_, _, _| false
            )
            .is_err()
        );
    }
}
