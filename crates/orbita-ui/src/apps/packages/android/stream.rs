//! A normal package card for a signed source larger than the snapshot
//! limit. The only retained state is immutable, revocable review data.
//! Never retain an execution, pending tap, dialog or exception across visits.
use super::*;
use orbita_apk::storage::{StreamAction, StreamReview, StreamStop};

type Verified = Result<Box<StreamReview>, Error>;

struct Pending {
    action: StreamAction,
    started_ms: Option<u64>,
    card: Option<Box<StreamReview>>,
    request: ThumbnailRequest<Verified>,
    shown: bool,
}

impl Pending {
    fn start(
        action: StreamAction,
        started_ms: Option<u64>,
        mut card: Option<Box<StreamReview>>,
        sys: &mut dyn SystemPort,
    ) -> Self {
        // The explicit touch has already passed focus and source checks.
        // Only offer work here. Never verify inline on the input frame.
        let request = sys.android_stream_verify(&mut card, false);
        Self {
            action,
            started_ms,
            card,
            request,
            shown: false,
        }
    }

    fn poll(&mut self, sys: &mut dyn SystemPort) -> Poll<Verified> {
        if matches!(self.request, ThumbnailRequest::Busy) {
            // Present one busy frame before running on the calling CPU.
            let allow_inline = core::mem::replace(&mut self.shown, true);
            self.request = sys.android_stream_verify(&mut self.card, allow_inline);
        }
        match &mut self.request {
            ThumbnailRequest::Busy => Poll::Pending,
            ThumbnailRequest::Pending(ticket) => ticket.poll(),
            ThumbnailRequest::Ready(result) => Poll::Ready(result.take()),
        }
        .map(|result| result.unwrap_or(Err(Error::Storage)))
    }
}

struct Cache {
    source: String,
    preview: Box<orbita_apk::Preview>,
    logo: Option<icon_pack::Tile>,
    review: Box<StreamReview>,
}

#[derive(Default)]
pub(super) struct Card {
    inspected: bool,
    scanning: Option<Box<dyn ThumbnailTicket<orbita_apk::PreviewScan>>>,
    pending: Option<Pending>,
    rearm: bool,
    review: Option<Box<StreamReview>>,
    cache: Option<Box<Cache>>,
    deleting: bool,
    stopped: Option<StreamStop>,
}

impl Card {
    pub(super) fn leave(&mut self, old: Page) {
        if let (
            Page::Metadata {
                source,
                preview,
                logo,
            },
            Some(review),
        ) = (old, self.review.take())
            && review.registered()
            && review.current(&source)
        {
            self.cache = Some(Box::new(Cache {
                source,
                preview,
                logo,
                review,
            }));
        }
        // A worker owns neither the confirmation nor the right to
        // publish a result after this page disappears.
        self.scanning = None;
        self.pending = None;
        self.rearm = false;
        self.inspected = false;
        self.deleting = false;
        self.stopped = None;
    }

    pub(super) fn evict_stale(&mut self) {
        if self
            .cache
            .as_ref()
            .is_some_and(|v| !v.review.current(&v.source))
        {
            self.cache = None;
        }
    }

    fn restore(&mut self, job: &Job) -> Option<Cache> {
        if !matches!(job.work, Work::Read)
            || job.remove
            || job.candidate.is_some()
            || job.sent_text.is_some()
        {
            return None;
        }
        // Starting a different inspection evicts the prior DEX index.
        let cached = self.cache.take()?;
        cached.review.current(&job.path).then_some(*cached)
    }

    pub(super) fn scanning(&self) -> bool {
        self.scanning.is_some()
    }

    pub(super) fn linking(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn status(&self) -> Option<Status<'_>> {
        Some(Status {
            registered: self.review.as_ref()?.registered(),
            deleting: self.deleting,
            stopped: self.stopped.as_ref(),
        })
    }
}

impl Android {
    pub(super) fn stream_catalog(
        &mut self,
        sys: &mut dyn SystemPort,
        items: &mut Vec<Entry>,
    ) -> Result<(), Error> {
        for path in sys.android_stream_catalog()? {
            let Some(name) = path.rsplit('/').next().filter(|_| user_apk(&path)) else {
                return Err(Error::Storage);
            };
            items.push(Entry {
                name: String::from(name),
                path,
                installed: true,
            });
        }
        Ok(())
    }

    pub(super) fn restore_stream(&mut self, now: f64) -> bool {
        let Page::Loading(job) = &self.page else {
            return false;
        };
        let Some(Cache {
            source,
            preview,
            logo,
            review,
        }) = self.stream.restore(job)
        else {
            return false;
        };
        self.set(Page::Metadata {
            source,
            preview,
            logo,
        });
        self.stream.inspected = true;
        self.stream.review = Some(review);
        self.armed_at = now + 0.42;
        true
    }

    pub(super) fn checked_stream(&mut self, cx: &mut AppCx) -> Result<(), Error> {
        let Page::Metadata {
            preview, source, ..
        } = &mut self.page
        else {
            return Err(Error::State);
        };
        if core::mem::take(&mut self.stream.rearm) {
            self.sequence = self.sequence.wrapping_add(1);
            self.armed_at = cx.ui.now + 0.55;
        }
        if let Some(job) = &mut self.stream.pending {
            if !cx.focused || self.visibility.is_some() {
                return Err(Error::Changed);
            }
            let Poll::Ready(result) = job.poll(cx.sys) else {
                cx.ui.anims.mark_active();
                return Ok(());
            };
            let review = result?;
            if !review.current(source) || review.needs_dex() {
                return Err(Error::Changed);
            }
            let action = job.action;
            let start = job.started_ms;
            self.stream.pending = None;
            self.stream.review = Some(review);
            return self.apply_stream(cx, action, start);
        }
        if !self.stream.inspected {
            self.stream.inspected = true;
            self.stream.review = cx.sys.android_stream_review(source, preview)?.map(Box::new);
            if self.stream.review.is_some() {
                self.sequence = self.sequence.wrapping_add(1);
                self.armed_at = cx.ui.now + 0.42;
            }
        }
        if self
            .stream
            .review
            .as_ref()
            .is_some_and(|r| !r.current(source))
        {
            return Err(Error::Changed);
        }
        Ok(())
    }

    pub(super) fn stream_event(&mut self, cx: &mut AppCx, event: &Event) -> bool {
        let Page::Metadata { source, .. } = &self.page else {
            return false;
        };
        let Some(review) = self.stream.review.as_mut() else {
            return false;
        };
        if !matches!(event, Event::Confirm | Event::Remove)
            && !(matches!(event, Event::Back) && self.stream.deleting)
        {
            return false;
        }
        if !cx.focused || self.visibility.is_some() || !(cx.ui.now >= self.armed_at) {
            return true;
        }
        if !review.current(source) {
            self.set(Page::Failed(Error::Changed));
            return true;
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.armed_at = cx.ui.now + 0.55;
        self.scroll = 0.;
        match event {
            Event::Back => self.stream.deleting = false,
            Event::Remove if review.registered() => self.stream.deleting = true,
            Event::Confirm => {
                let action = if self.stream.deleting {
                    StreamAction::Remove
                } else if review.registered() {
                    StreamAction::Open
                } else {
                    StreamAction::Install
                };
                let started_ms = cx.sys.android_uptime_ms();
                if action != StreamAction::Remove && review.needs_dex() {
                    self.stream.pending = Some(Pending::start(
                        action,
                        started_ms,
                        self.stream.review.take(),
                        cx.sys,
                    ));
                    cx.ui.anims.mark_active();
                } else if let Err(e) = self.apply_stream(cx, action, started_ms) {
                    self.set(Page::Failed(e));
                }
            }
            _ => (),
        }
        true
    }

    fn apply_stream(
        &mut self,
        cx: &mut AppCx,
        action: StreamAction,
        started_ms: Option<u64>,
    ) -> Result<(), Error> {
        let review = self.stream.review.as_mut().ok_or(Error::Changed)?;
        match (
            action,
            cx.sys.android_stream_apply(review, action, started_ms, cx.settings.android_time_zone())?,
        ) {
            (StreamAction::Install, None) if review.registered() => (),
            (StreamAction::Open, Some(stop)) => self.stream.stopped = Some(stop),
            (StreamAction::Remove, None) => {
                self.stream = Card::default();
                self.catalog(cx.sys);
                return Ok(());
            }
            _ => return Err(Error::State),
        }
        // A synchronous verifier or native process may outlast the entire
        // tap guard. Start a new interval from the next presented frame.
        self.sequence = self.sequence.wrapping_add(1);
        self.armed_at = f64::INFINITY;
        self.stream.rearm = true;
        cx.ui.anims.mark_active();
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Status<'a> {
    pub registered: bool,
    pub deleting: bool,
    stopped: Option<&'a StreamStop>,
}

impl Status<'_> {
    pub(super) fn heading(self, l: Language) -> &'static str {
        match self.stopped {
            Some(StreamStop::Attached) => l.text("Application подключена", "Application attached"),
            Some(StreamStop::Providers { .. }) => {
                l.text("Нужен запуск провайдеров", "Providers required")
            }
            Some(StreamStop::ProvidersComplete { .. } | StreamStop::ApplicationEntered { .. }) => {
                l.text("Провайдеры завершили запуск", "Providers finished startup")
            }
            Some(StreamStop::Created) => l.text("onCreate завершён", "onCreate returned"),
            Some(StreamStop::Dependency { .. }) => {
                l.text("Нет реализации метода", "Method unavailable")
            }
            Some(StreamStop::Exception { .. }) => {
                l.text("Исключение в приложении", "Application exception")
            }
            None if self.registered => l.text("Привязано к исходному APK", "Linked to source APK"),
            None => l.text("Установка без копии APK", "Install without copying APK"),
        }
    }

    pub(super) fn note(
        self,
        l: Language,
        ink: Color,
        danger: Color,
    ) -> (&'static str, &'static str, Color) {
        if self.deleting {
            (
                l.text("Убрать привязку?", "Unlink application?"),
                l.text("Исходный APK останется", "The original APK will remain"),
                danger,
            )
        } else if self.stopped.is_some() {
            (
                l.text("Запуск остановлен", "Startup stopped"),
                l.text("До Activity не дошли", "Activity was not reached"),
                danger,
            )
        } else if self.registered {
            (
                l.text("Запуск Application", "Start Application"),
                l.text("Без разрешений и Activity", "No grants or Activity"),
                ink,
            )
        } else {
            (
                l.text("Привязать к файлу", "Link to file"),
                l.text("Оставьте APK на месте", "Keep the APK in place"),
                ink,
            )
        }
    }

    pub(super) fn details(self, columns: usize) -> Vec<String> {
        let Some(stop) = self.stopped else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let detail = match stop {
            StreamStop::Attached | StreamStop::Created => return rows,
            StreamStop::Providers { count } => format!("ContentProvider × {count}"),
            StreamStop::ProvidersComplete { count } => format!("onCreate × {count}"),
            StreamStop::ApplicationEntered {
                providers,
                method,
                pending,
            } => {
                rows.push(format!("onCreate × {providers}"));
                let detail = format!("Application.onCreate #{method} → #{pending}");
                let count = detail.chars().count();
                if count <= columns {
                    detail
                } else if count - 2 <= columns {
                    format!("Application.onCreate #{method}→#{pending}")
                } else if columns >= "Application.onCreate".len() {
                    rows.push(String::from("Application.onCreate"));
                    format!("#{method} → #{pending}")
                } else {
                    detail
                }
            }
            StreamStop::Dependency {
                method,
                owner,
                name,
            } => {
                rows.push(format!("DEX #{method}"));
                format!("{owner} → {name}")
            }
            StreamStop::Exception {
                method,
                unit,
                message,
            } => {
                rows.push(format!("DEX #{method} +{unit}"));
                message.clone()
            }
        };
        let mut text = detail.as_str();
        while !text.is_empty() {
            let at = text
                .char_indices()
                .nth(columns.max(1))
                .map_or(text.len(), |(at, _)| at);
            rows.push(String::from(&text[..at]));
            text = &text[at..];
        }
        rows
    }
}

impl Card {
    pub(super) fn advance(
        &mut self,
        preview: &mut orbita_apk::Preview,
        sys: &mut dyn SystemPort,
    ) -> Result<bool, Error> {
        if let Some(ticket) = &mut self.scanning {
            let Poll::Ready(result) = ticket.poll() else {
                return Ok(false);
            };
            self.scanning = None;
            result.ok_or(Error::Storage)?.restore(preview)?;
        }
        if !self.inspected {
            match sys.android_stream_scan(preview)? {
                ThumbnailRequest::Busy => return Ok(false),
                ThumbnailRequest::Pending(ticket) => {
                    self.scanning = Some(ticket);
                    return Ok(false);
                }
                ThumbnailRequest::Ready(Some(job)) => job.restore(preview)?,
                ThumbnailRequest::Ready(None) => {}
            }
        }
        // No spare worker or a small preview. Yield after
        // the first 64 KiB on a slow source, including clock failure.
        let start = sys.android_uptime_ms();
        for _ in 0..64 {
            if preview.advance_page() {
                return Ok(true);
            }
            if !start
                .zip(sys.android_uptime_ms())
                .is_some_and(|(first, now)| {
                    now.checked_sub(first).is_some_and(|elapsed| elapsed < 4)
                })
            {
                break;
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
#[test]
fn provider_returns_keep_the_application_and_activity_boundary_visible() {
    let stop = StreamStop::ProvidersComplete { count: 4 };
    let status = Status {
        registered: true,
        deleting: false,
        stopped: Some(&stop),
    };
    assert_eq!(
        status.heading(Language::Russian),
        "Провайдеры завершили запуск"
    );
    assert_eq!(
        status.heading(Language::English),
        "Providers finished startup"
    );
    assert_eq!(status.details(32), ["onCreate × 4"]);
    assert_eq!(
        status.note(Language::Russian, Color::WHITE, Color::BLACK).1,
        "До Activity не дошли"
    );
    assert_eq!(
        status.note(Language::English, Color::WHITE, Color::BLACK).1,
        "Activity was not reached"
    );
}

#[cfg(test)]
#[test]
fn inherited_callback_entry_never_claims_callback_return_or_activity() {
    let stop = StreamStop::ApplicationEntered {
        providers: 4,
        method: 9446,
        pending: 9492,
    };
    let status = Status {
        registered: true,
        deleting: false,
        stopped: Some(&stop),
    };
    assert_eq!(
        status.heading(Language::Russian),
        "Провайдеры завершили запуск"
    );
    assert_eq!(
        status.details(50),
        ["onCreate × 4", "Application.onCreate #9446 → #9492"]
    );
    assert_eq!(
        status.note(Language::English, Color::WHITE, Color::BLACK).1,
        "Activity was not reached"
    );
    assert_eq!(
        status.details(32),
        ["onCreate × 4", "Application.onCreate #9446→#9492"]
    );
    assert_eq!(
        status.details(26),
        ["onCreate × 4", "Application.onCreate", "#9446 → #9492"]
    );
    let returned = StreamStop::Created;
    let completed = Status {
        stopped: Some(&returned),
        ..status
    };
    assert_ne!(
        status.heading(Language::English),
        completed.heading(Language::English)
    );
}
#[cfg(test)]
#[test]
fn a_local_dex_check_still_presents_one_busy_frame() {
    let mut sys = crate::system::NullSystem;
    let mut job = Pending::start(StreamAction::Install, Some(7), None, &mut sys);
    assert!(matches!(job.request, ThumbnailRequest::Busy));
    assert!(job.poll(&mut sys).is_pending());
    // The empty request fails only when the port is allowed to run inline.
    assert!(matches!(
        job.poll(&mut sys),
        Poll::Ready(Err(Error::Storage))
    ));
}

#[cfg(test)]
#[test]
fn an_offloaded_dex_result_is_polled_on_the_first_frame_without_resubmission() {
    struct Finished;
    impl ThumbnailTicket<Verified> for Finished {
        fn poll(&mut self) -> Poll<Option<Verified>> {
            Poll::Ready(Some(Err(Error::Changed)))
        }
    }
    let mut job = Pending {
        action: StreamAction::Open,
        started_ms: Some(8),
        card: None,
        request: ThumbnailRequest::Pending(Box::new(Finished)),
        shown: false,
    };
    let result = job.poll(&mut crate::system::NullSystem);
    assert!(matches!(result, Poll::Ready(Err(Error::Changed))));
}

#[cfg(test)]
#[test]
fn switching_focus_and_returning_before_the_next_poll_cancels_a_pending_confirmation() {
    use core::sync::atomic::{AtomicBool, Ordering};

    struct Waiting(Arc<AtomicBool>);
    impl<T> ThumbnailTicket<T> for Waiting {
        fn poll(&mut self) -> Poll<Option<T>> {
            panic!("a revoked ticket cannot be polled")
        }
    }
    impl Drop for Waiting {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let dropped = Arc::new(AtomicBool::new(false));
    let mut window = Packages::default();
    window.android.stream.pending = Some(Pending {
        action: StreamAction::Install,
        started_ms: Some(7),
        card: None,
        request: ThumbnailRequest::Pending(Box::new(Waiting(dropped.clone()))),
        shown: true,
    });
    window.revoke_drop();
    assert!(!window.android.stream.linking());
    assert!(dropped.load(Ordering::Relaxed));
    assert!(matches!(window.android.page, Page::Failed(Error::Changed)));

    for lose_focus in [true, false] {
        let mut window = Packages::default();
        dropped.store(false, Ordering::Relaxed);
        window.android.stream.scanning = Some(Box::new(Waiting(dropped.clone())));
        if lose_focus {
            window.revoke_drop();
            assert!(matches!(window.android.page, Page::Failed(Error::Changed)));
        } else {
            window.android.set(Page::Hidden);
        }
        assert!(!window.android.stream.scanning());
        assert!(dropped.load(Ordering::Relaxed));
    }
}
