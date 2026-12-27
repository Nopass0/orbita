//! User-supplied HTTP speed test. The result contains only numbers. Never
//! pass a signed URL, network error text or a partial body to a notice.
use super::*;
use orbita_web::network::{MeasureProgress, TransferSample};

impl Transfer {
    pub(super) fn title(&self, lang: Language) -> &str {
        match self.path.as_deref() {
            Some(path) => path.rsplit('/').next().unwrap_or(""),
            None => lang.text("Скорость сети", "Network speed"),
        }
    }

    pub(super) fn busy(&self, lang: Language) -> &'static str {
        if self.path.is_some() {
            lang.text(
                "Загрузка уже идёт · download cancel",
                "Download running · download cancel",
            )
        } else {
            lang.text(
                "Идёт замер · speedtest cancel",
                "Measuring · speedtest cancel",
            )
        }
    }

    pub(super) fn speed(rate: u128, lang: Language) -> String {
        format!(
            "{}.{:03} {}",
            rate / 1000,
            rate % 1000,
            lang.text("Мбит/с", "Mbit/s")
        )
    }

    fn result(&self, sample: TransferSample, lang: Language) -> Option<(String, String)> {
        if sample.bytes < self.received || self.total.is_some_and(|n| n != sample.bytes) {
            return None;
        }
        let rate = sample.mean_kbps()?;
        let speed = Self::speed(rate, lang);
        let ms = lang.text("мс", "ms");
        let detail = format!(
            "{} {}  ·  {} {ms}  ·  {} {} {ms}",
            sample.bytes,
            lang.text("байт", "bytes"),
            sample.elapsed_ms,
            lang.text("первые данные", "first data"),
            sample.first_body_ms,
        );
        Some((speed, detail))
    }
}

impl Session {
    pub(in crate::apps::terminal) fn start_measure(
        &mut self,
        sys: &mut dyn SystemPort,
        command: &str,
        lang: Language,
    ) {
        if command == "cancel" {
            if self.download.as_ref().is_some_and(|job| job.path.is_none()) {
                self.cancel_download(sys);
            } else {
                self.output(
                    lang.text("Нет активного замера", "No active measurement"),
                    Tone::Dim,
                );
            }
            return;
        }
        if let Some(active) = &self.download {
            self.output(active.busy(lang), Tone::Warn);
            return;
        }
        let Some((owner, url)) = self.owner.zip(Address::parse(command)).filter(|_| {
            !command.contains([';', '|', '>', '<', '\0', '$', '\'', '"', '\x60', '\\'])
                && !command.contains(char::is_whitespace)
        }) else {
            self.output("speedtest URL", Tone::Error);
            sys.program_status(1);
            return;
        };
        let Ok(ticket) = sys.http_measure(url.as_str()) else {
            self.output(
                lang.text("Замер недоступен", "Measurement unavailable"),
                Tone::Error,
            );
            sys.program_status(1);
            return;
        };
        self.download = Some(Transfer {
            ticket,
            owner,
            path: None,
            secure: url.secure(),
            received: 0,
            total: None,
            since: None,
            rate: None,
        });
        self.output(
            lang.text("Замер скорости загрузки…", "Measuring download speed…"),
            Tone::Dim,
        );
        sys.program_status(0);
    }

    pub(super) fn advance_measure(
        &mut self,
        sys: &mut dyn SystemPort,
        mut job: Transfer,
        now: f64,
        lang: Language,
    ) -> Option<Notice> {
        let result = match sys.http_measure_poll(job.ticket) {
            Ok(MeasureProgress::Receiving {
                received,
                total,
                elapsed_ms,
            }) => {
                if job.progress(received, total, now) {
                    job.rate = TransferSample {
                        bytes: received,
                        elapsed_ms,
                        first_body_ms: 0,
                    }
                    .mean_kbps();
                    self.download = Some(job);
                    return None;
                }
                sys.http_cancel(job.ticket);
                None
            }
            Ok(MeasureProgress::Complete(sample)) => job.result(sample, lang),
            Err(_) => None,
        };
        let notice = match result {
            Some((speed, detail)) => {
                self.output(&speed, Tone::Ok);
                self.output(&detail, Tone::Dim);
                Notice::new(job.title(lang), &speed, Status::Success)
            }
            None => {
                let reason = lang.text("Не удалось измерить скорость", "Measurement failed");
                self.output(reason, Tone::Error);
                Notice::new(job.title(lang), reason, Status::Warning)
            }
        };
        self.trim_scrollback();
        Some(notice.from_app(AppKind::Terminal))
    }
}
