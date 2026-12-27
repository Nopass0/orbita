//! One user-selected download per terminal tab. A ticket belongs to one
//! window until the terminal consumes it or explicitly releases it.
use super::*;
use crate::{apps::browser::DOWNLOADS, system::HttpProgress};
use orbita_abi::appearance::Language;
use orbita_web::Address;
#[path = "download/measure.rs"]
mod measure;
#[cfg(all(test, feature = "system"))]
#[path = "download/tests.rs"]
mod tests;
#[path = "download/view.rs"]
mod view;

const LIMIT: usize = orbita_apk::MAX_APK;

pub(super) struct Transfer {
    ticket: u64,
    owner: u64,
    path: Option<String>,
    secure: bool,
    received: usize,
    total: Option<usize>,
    since: Option<f64>,
    rate: Option<u128>,
}

/// The final URL and response headers never choose a local path.
fn destination(name: &str) -> Option<String> {
    if name.is_empty()
        || name.len() > 160
        || name.trim() != name
        || name.starts_with('.')
        || name.ends_with('.')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ' | '(' | ')'))
    {
        return None;
    }
    Some(format!("{DOWNLOADS}/{name}"))
}

fn available(sys: &mut dyn SystemPort, path: &str, lang: Language) -> Result<(), String> {
    let name = path.rsplit('/').next().unwrap_or("");
    // Recheck the literal chain at publication too. Directory enumeration
    // additionally catches a name differing only in ASCII case.
    if !matches!(sys.read_optional(path, 0), Ok(None))
        || sys
            .list_dir(DOWNLOADS)?
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(name))
    {
        return Err(lang
            .text(
                "Имя занято или путь недоступен",
                "Name taken or unavailable",
            )
            .into());
    }
    Ok(())
}

impl Transfer {
    fn begin(
        sys: &mut dyn SystemPort,
        owner: u64,
        lang: Language,
        line: &str,
    ) -> Result<Self, String> {
        let usage = "download URL NAME";
        if line.contains([
            '\n', '\r', '\0', ';', '|', '>', '<', '`', '$', '\\', '\'', '"',
        ]) {
            return Err(usage.into());
        }
        let (url, name) = line.split_once(char::is_whitespace).ok_or(usage)?;
        let address = Address::parse(url).ok_or(usage)?;
        let path = destination(name.trim_start()).ok_or_else(|| {
            String::from(lang.text(
                "Укажите имя без пути, например report.txt",
                "Choose a file name without a path, e.g. report.txt",
            ))
        })?;
        // All preflight checks happen before reserving a transport slot.
        sys.mkdir(DOWNLOADS)?;
        available(sys, &path, lang)?;
        let ticket = sys.http_start(address.as_str())?;
        Ok(Self {
            ticket,
            owner,
            path: Some(path),
            secure: address.secure(),
            received: 0,
            total: None,
            since: None,
            rate: None,
        })
    }

    fn progress(&mut self, received: usize, total: Option<usize>, now: f64) -> bool {
        if total.is_some_and(|n| received > n)
            || self.path.is_some() && (received > LIMIT || total.is_some_and(|n| n > LIMIT))
        {
            return false;
        }
        // Each redirect reports a new zero-length, unknown-size hop.
        if received == 0 && total.is_none() && self.received != 0 {
            self.since = None
        } else if received < self.received {
            return false;
        }
        self.since.get_or_insert(now);
        self.received = received;
        self.total = total;
        true
    }

    fn save(
        &self,
        sys: &mut dyn SystemPort,
        answer: HttpProgress,
        lang: Language,
    ) -> Result<usize, String> {
        let invalid = lang.text("Неполный ответ HTTP", "Incomplete HTTP response");
        let HttpProgress::Complete {
            url,
            status,
            wire_length,
            content_range,
            body,
            ..
        } = answer
        else {
            return Err(invalid.into());
        };
        if status != 200 || content_range.is_some() {
            return Err(format!("HTTP {status}"));
        }
        if Address::parse(&url).is_none_or(|next| self.secure && !next.secure()) {
            return Err(lang
                .text("Небезопасная переадресация", "Unsafe redirect")
                .into());
        }
        // An encoded response has been announced with its complete wire
        // length in Receiving before the transport starts decompression.
        // The stored body may legitimately have a different length.
        if body.len() > LIMIT
            || self.total.is_some() && self.total != wire_length
            || wire_length.is_some_and(|n| {
                n > LIMIT
                    || n < self.received
                    || (n != body.len() && !(self.total == Some(n) && self.received == n && n != 0))
            })
        {
            return Err(invalid.into());
        }
        let count = body.len();
        let path = self.path.as_deref().ok_or(invalid)?;
        available(sys, path, lang)?;
        sys.write_new(path, body)?;
        Ok(count)
    }
}

impl Session {
    pub(super) fn start_download(
        &mut self,
        sys: &mut dyn SystemPort,
        command: &str,
        lang: Language,
    ) {
        if command == "cancel" {
            if self.download.as_ref().is_none_or(|job| job.path.is_none())
                || !self.cancel_download(sys)
            {
                self.output(
                    lang.text("Нет активной загрузки", "No active download"),
                    Tone::Dim,
                )
            }
            return;
        }
        if let Some(active) = &self.download {
            self.output(active.busy(lang), Tone::Warn);
            return;
        }
        let Some(owner) = self.owner else {
            self.output("download URL NAME", Tone::Error);
            return;
        };
        match Transfer::begin(sys, owner, lang, command) {
            Ok(t) => {
                let name = t.title(lang);
                self.output(
                    &format!("{}  ·  {name}", lang.text("Загрузка", "Downloading")),
                    Tone::Dim,
                );
                self.download = Some(t);
                sys.program_status(0);
            }
            Err(message) => {
                self.output(&message, Tone::Error);
                sys.program_status(1);
            }
        }
    }

    pub(super) fn cancel_download(&mut self, sys: &mut dyn SystemPort) -> bool {
        if let Some(job) = self.download.take() {
            sys.http_cancel(job.ticket);
            self.output(
                if job.path.is_some() {
                    "download  ·  ^C"
                } else {
                    "speedtest  ·  ^C"
                },
                Tone::Warn,
            );
            self.trim_scrollback();
            return true;
        }
        false
    }

    fn advance_download(
        &mut self,
        sys: &mut dyn SystemPort,
        owner: u64,
        now: f64,
        lang: Language,
    ) -> Option<Notice> {
        let mut job = self.download.take()?;
        if self.owner != Some(owner) || job.owner != owner {
            sys.http_cancel(job.ticket);
            return None;
        }
        if job.path.is_none() {
            return self.advance_measure(sys, job, now, lang);
        }
        let result = match sys.http_poll(job.ticket) {
            Ok(HttpProgress::Receiving { received, total }) => {
                if job.progress(received, total, now) {
                    self.download = Some(job);
                    return None;
                }
                sys.http_cancel(job.ticket);
                Err(String::from(lang.text(
                    "Некорректный размер загрузки",
                    "Invalid download size",
                )))
            }
            // A terminal transport response has already retired the ticket.
            Ok(complete) => job.save(sys, complete, lang),
            Err(error) => Err(error),
        };
        let notice = match result {
            Ok(bytes) => {
                let path = job.path.as_deref()?;
                let name = path.rsplit('/').next().unwrap_or("");
                let detail = format!("{name}  ·  {bytes} {}", lang.text("байт", "bytes"));
                self.output(
                    &format!(
                        "{}  ·  {}  ·  {bytes} {}",
                        lang.text("Сохранено", "Saved"),
                        path,
                        lang.text("байт", "bytes")
                    ),
                    Tone::Ok,
                );
                Notice::new(
                    lang.text("Файл сохранён", "Download saved"),
                    &detail,
                    Status::Success,
                )
                .with_file(path)
            }
            Err(error) => {
                self.output(&format!("download  ·  {error}"), Tone::Error);
                Notice::new(
                    lang.text("Загрузка не завершена", "Download failed"),
                    &error,
                    Status::Warning,
                )
            }
        };
        self.trim_scrollback();
        Some(notice.from_app(AppKind::Terminal))
    }
}

impl TerminalApp {
    pub(crate) fn transfers(&self) -> impl Iterator<Item = (u64, usize, Option<usize>)> + '_ {
        self.sessions.iter().filter_map(|tab| {
            tab.download
                .as_ref()
                .filter(|job| job.path.is_some())
                .map(|job| (job.ticket, job.received, job.total))
        })
    }
    pub(crate) fn cancel_downloads(&mut self, sys: &mut dyn SystemPort) {
        for tab in &mut self.sessions {
            tab.cancel_download(sys);
        }
    }
    pub(crate) fn cancel_ticket(&mut self, ticket: u64, sys: &mut dyn SystemPort) -> bool {
        self.sessions.iter_mut().any(|tab| {
            tab.download
                .as_ref()
                .is_some_and(|job| job.ticket == ticket)
                && tab.cancel_download(sys)
        })
    }
    pub(crate) fn poll_downloads(
        &mut self,
        sys: &mut dyn SystemPort,
        owner: u64,
        now: f64,
        lang: Language,
        notices: &mut Vec<Notice>,
    ) -> bool {
        let mut changed = false;
        for tab in &mut self.sessions {
            if tab.download.is_some() {
                changed = true;
                if let Some(notice) = tab.advance_download(sys, owner, now, lang) {
                    notices.push(notice)
                }
            }
        }
        changed
    }
}
