//! Optional Servo surface for an explicitly requested HTTP(S) URL.
//! Engine startup, PNG validation and conversion all run on the window's
//! worker. The desktop receives only the bounded SDK frame and page reply.
use super::{Document, Language, Role, Url, net};
use elf::graphics::Servo;
use orbita_sdk::view::media;
use std::{io::Cursor, time::Instant};

mod driver;

impl driver::Transport for elf::graphics::Session {
    fn request(&mut self, method: &str, path: &str, body: &str) -> Result<(u16, Vec<u8>), String> {
        self.request(method, path, body)
    }
}

const WIDTH: u32 = media::MAX_PICTURE_WIDTH;
const HEIGHT: u32 = media::MAX_HEIGHT;
const MAX_PNG: usize = 4 << 20;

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
    driver: Option<driver::Driver<elf::graphics::Session>>,
    engine: Option<Servo>,
    pub(super) fixture: bool,
    pub(super) interactive: bool,
}

impl Session {
    pub(super) fn leave(&mut self) {
        self.driver = None;
        self.engine = None;
    }

    pub(super) fn open(&mut self, address: &str, lang: Language) -> Result<Document, String> {
        let url = web_url(address, lang)?;
        let started = Instant::now();
        if self.engine.is_none() {
            let engine = if self.fixture {
                Servo::from_fixture()
            } else {
                Servo::new()
            };
            self.engine = Some(engine.map_err(|e| format!("{} {e}",
                    lang.text("Не удалось открыть профиль Servo. Установите его командой elf install servo.",
                        "Could not load the Servo profile. Install it with elf install servo.")))?);
        }
        let engine = self.engine.as_mut().unwrap();
        if self.interactive {
            if self.driver.is_none() {
                self.driver = Some(driver::Driver::connect(engine.start(WIDTH, HEIGHT)?)?);
            }
            let frame = self.driver.as_mut().unwrap().open(&url)?;
            publish(frame, lang, true, started, media::present)
        } else {
            let png = engine.render(url.as_str(), WIDTH, HEIGHT)?;
            publish(
                driver::Snapshot {
                    url,
                    title: String::new(),
                    png,
                },
                lang,
                false,
                started,
                media::present,
            )
        }
    }

    /// One extra capture gives delayed navigation, fetch and paint callbacks
    /// a turn after an action. The UI only requests this for an idle,
    /// foreground window. A refresh never schedules another one.
    pub(super) fn update(
        &mut self,
        payload: Option<&str>,
        lang: Language,
    ) -> Option<Result<Document, String>> {
        let driver = self.driver.as_mut()?;
        let started = Instant::now();
        let result = if let Some(text) = payload {
            driver.input(driver::Input::parse(text)?)
        } else {
            driver.snapshot()
        };
        Some(result.and_then(|frame| {
            let mut doc = publish(frame, lang, true, started, media::present)?;
            if payload.is_none() {
                doc.page.next_tick = None;
            }
            Ok(doc)
        }))
    }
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
        driver::Snapshot {
            url,
            title: String::new(),
            png,
        },
        lang,
        false,
        started,
        present,
    )
}

fn publish(
    frame: driver::Snapshot,
    lang: Language,
    live: bool,
    started: Instant,
    present: impl FnOnce(&[u8], u32, u32) -> bool,
) -> Result<Document, String> {
    let driver::Snapshot { url, title, png } = frame;
    let invalid = || {
        lang.text(
            "Servo вернул некорректный кадр.",
            "Servo returned an invalid frame.",
        )
        .to_string()
    };
    if png.len() > MAX_PNG || !net::valid(&url) || url.as_str().len() > 4090 {
        return Err(invalid());
    }
    let mut input = image::ImageReader::with_format(Cursor::new(&png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(WIDTH);
    limits.max_image_height = Some(HEIGHT);
    limits.max_alloc = Some(16 << 20);
    input.limits(limits);
    let frame = input.decode().map_err(|_| invalid())?;
    let (w, h) = (frame.width(), frame.height());
    if w != WIDTH || h != HEIGHT {
        return Err(invalid());
    }
    let rgb = frame.into_rgb8();
    if !present(rgb.as_raw(), w, h) {
        return Err(lang
            .text(
                "Окно не приняло кадр Servo.",
                "The window rejected the Servo frame.",
            )
            .to_owned());
    }
    let mut doc = Document::default();
    doc.page.url = format!("servo:{url}");
    doc.page.next_tick = live.then_some(240);
    let label = if title.trim().is_empty() {
        url.host_str().unwrap_or_default()
    } else {
        title.trim()
    };
    doc.page.title = format!("{label} · Servo");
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

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(width, height, image::Rgb([7, 21, 41]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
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
    fn live_frames_expose_final_address_title_and_a_deferred_paint() {
        let doc = publish(
            driver::Snapshot {
                title: "Search results".into(),
                url: Url::parse("https://example.org/results").unwrap(),
                png: png(WIDTH, HEIGHT),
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
