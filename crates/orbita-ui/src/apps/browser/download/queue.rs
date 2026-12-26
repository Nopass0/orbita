//! A native click requests a download. A separate Save writes it. One
//! in-memory queue travels with each window library, separate in private
//! mode. Retire all its HTTP tickets before dropping the last owner.
use super::{Android, ArchiveName, names, remote_label};
use crate::{
    apps::browser::{MAX_DOCUMENT, Panel, Problem, Tab, forms, location, resources, save_response},
    system::{HttpProgress, SystemPort},
};
use alloc::{string::String, vec::Vec};
use orbita_web::{Address, BrowserClient, BrowserRequest};

const MAX_JOBS: usize = 3;
const MAX_READY: usize = orbita_apk::MAX_APK;

#[derive(Default)]
pub(in crate::apps::browser) struct Queue {
    pub(super) jobs: Vec<Job>,
    next: u64,
    pub(super) expanded: bool,
    pub(super) full: bool,
}

pub(super) struct Job {
    pub(super) id: u64,
    url: String,
    pub(super) state: State,
}

pub(super) enum State {
    Receiving {
        ticket: u64,
        received: usize,
        total: Option<usize>,
    },
    Ready {
        bytes: Vec<u8>,
        ext: &'static str,
    },
    Failed(Problem),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Archive {
    Zip,
    Wheel,
    Gzip,
    TarGz,
    Apk,
}
fn archive(url: &str) -> Option<Archive> {
    let path = url.split(['?', '#']).next()?.rsplit('/').next()?;
    if path.is_empty() || path.len() > 255 {
        return None;
    }
    let name = path.to_ascii_lowercase();
    for (ext, kind) in [
        (".zip", Archive::Zip),
        (".whl", Archive::Wheel),
        (".tar.gz", Archive::TarGz),
        (".tgz", Archive::TarGz),
        (".gz", Archive::Gzip),
        (".apk", Archive::Apk),
    ] {
        if name.len() > ext.len() && name.ends_with(ext) {
            return Some(kind);
        }
    }
    None
}

pub(in crate::apps::browser) fn candidate(
    page: &str,
    href: &str,
    url: &str,
    download: bool,
) -> bool {
    !href.is_empty()
        && !href.starts_with('#')
        && (archive(url).is_some() || download && resources::same_origin(page, url).is_some())
}

impl Job {
    pub(super) fn label(&self) -> Option<&str> {
        remote_label(&self.url)
    }
    fn start(url: &str, client: BrowserClient, sys: &mut dyn SystemPort) -> State {
        match sys.http_browser(url, client, BrowserRequest::Navigate) {
            Ok(ticket) => State::Receiving {
                ticket,
                received: 0,
                total: None,
            },
            Err(reason) => State::Failed(Problem::Transport(reason)),
        }
    }

    // No filename, redirect or MIME alone can grant an executable type.
    // The catalog rechecks the entire APK after a separate user action.
    fn extension(&self, url: &str, mime: &str, bytes: &[u8]) -> Result<&'static str, Problem> {
        if self.url.starts_with("https://") && !url.starts_with("https://")
            || url.len() > location::LIMIT
            || Address::parse(url).is_none()
        {
            return Err(Problem::Invalid);
        }
        let ty = mime
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let path = url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if Android::detect(&ty, &path, bytes).is_some() {
            return Ok("apk");
        }
        if bytes.len() > MAX_DOCUMENT {
            return Err(Problem::Limit);
        }
        let zip = names::zip(bytes);
        let gz = names::gzip(bytes);
        match archive(&self.url).or_else(|| archive(url)) {
            Some(Archive::Wheel) if zip => Ok("whl"),
            Some(Archive::Zip) if zip => Ok("zip"),
            Some(Archive::Gzip) if gz => Ok("gz"),
            Some(Archive::TarGz) if gz => Ok("tar.gz"),
            Some(_) => Err(Problem::Binary),
            None if zip => Ok("zip"),
            None if gz => Ok("gz"),
            None if ty == "text/plain" => Ok("txt"),
            None => Ok("bin"),
        }
    }
    fn finish(&self, reply: HttpProgress, room: usize) -> Result<State, Problem> {
        let HttpProgress::Complete {
            url,
            status,
            content_type,
            body,
            content_range,
            ..
        } = reply
        else {
            return Err(Problem::Invalid);
        };
        if !(200..300).contains(&status) || status == 206 || content_range.is_some() {
            return Err(Problem::Status(status));
        }
        if body.len() > room {
            return Err(Problem::Limit);
        }
        let ext = self.extension(&url, &content_type, &body)?;
        Ok(State::Ready { bytes: body, ext })
    }
    fn release(&self, sys: &mut dyn SystemPort) {
        if let State::Receiving { ticket, .. } = self.state {
            sys.http_cancel(ticket);
        }
    }
}

impl Queue {
    pub(in crate::apps::browser) fn empty(&self) -> bool {
        self.jobs.is_empty()
    }
    pub(in crate::apps::browser) fn active(
        &self,
    ) -> impl Iterator<Item = (u64, usize, Option<usize>)> + '_ {
        self.jobs.iter().filter_map(|job| match job.state {
            State::Receiving {
                ticket,
                received,
                total,
            } => Some((ticket, received, total)),
            _ => None,
        })
    }
    pub(in crate::apps::browser) fn release(&mut self, sys: &mut dyn SystemPort) {
        for job in self.jobs.drain(..) {
            job.release(sys);
        }
        self.expanded = false;
        self.full = false;
    }
    pub(in crate::apps::browser) fn cancel(
        &mut self,
        ticket: u64,
        sys: &mut dyn SystemPort,
    ) -> bool {
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|j| matches!(j.state,State::Receiving{ticket:id,..} if id==ticket))
        else {
            return false;
        };
        job.release(sys);
        job.state = State::Failed(Problem::Cancelled);
        true
    }
    pub(super) fn dismiss(&mut self, index: usize, sys: &mut dyn SystemPort) {
        self.jobs.remove(index).release(sys);
        self.full = false;
    }
    pub(in crate::apps::browser) fn poll(&mut self, sys: &mut dyn SystemPort) -> bool {
        if self.jobs.is_empty() {
            return false;
        }
        let mut room = MAX_READY;
        for job in &self.jobs {
            if let State::Ready { bytes, .. } = &job.state {
                room = room.saturating_sub(bytes.len());
            }
        }
        let mut changed = false;
        for job in &mut self.jobs {
            let State::Receiving {
                ticket,
                received,
                total,
            } = &mut job.state
            else {
                continue;
            };
            job.state = match sys.http_poll(*ticket) {
                Ok(HttpProgress::Receiving {
                    received: n,
                    total: known,
                }) => {
                    changed |= (*received, *total) != (n, known);
                    *received = n;
                    *total = known;
                    continue;
                }
                Ok(reply) => job.finish(reply, room).unwrap_or_else(State::Failed),
                Err(reason) => State::Failed(Problem::Transport(reason)),
            };
            if let State::Ready { bytes, .. } = &job.state {
                room = room.saturating_sub(bytes.len());
            }
            self.expanded = true;
            changed = true;
        }
        changed
    }
}

impl crate::apps::browser::BrowserApp {
    // No page, click handler or SDK request can supply an Android grant.
    // Launch a new native downloads page, never reuse tabs or private jobs.
    pub(crate) fn android_download(
        grant: crate::apps::packages::ConfirmedDownload,
        sys: &mut dyn SystemPort,
        settings: &crate::shell::Settings,
        phone: bool,
    ) -> Option<Self> {
        let mut browser = Self::launch(Some(Panel::Downloads.address()), sys, settings, phone);
        let [tab] = browser.tabs.as_mut_slice() else {
            return None;
        };
        tab.enqueue_apk(grant.consume(), sys).then_some(browser)
    }
}

impl Tab {
    fn enqueue_apk(&mut self, address: Address, sys: &mut dyn SystemPort) -> bool {
        if !address.secure()
            || address.as_str().len() > location::LIMIT
            || archive(address.as_str()) != Some(Archive::Apk)
            || self.private
            || self.session.hidden
            || self.panel != Panel::Downloads
            || self.url() != Panel::Downloads.address()
            || !self.owns_library
            || self.pending.is_some()
            || !self.files.empty()
        {
            return false;
        }
        let id = self.files.next;
        let Some(next) = id.checked_add(1) else {
            return false;
        };
        let url = address.into_string();
        let state = Job::start(&url, self.identity(), sys);
        self.files.jobs.push(Job { url, id, state });
        self.files.next = next;
        self.files.expanded = true;
        true
    }

    pub(in crate::apps::browser) fn enqueue_file(
        &mut self,
        mut url: String,
        sys: &mut dyn SystemPort,
    ) -> bool {
        if self.session.hidden
            || self.panel != Panel::Page
            || !self.owns_library
            || self.pending.is_some()
            || Address::parse(self.url()).is_none()
            || Address::parse(&url).is_none()
            || self.url().starts_with("https://") && !url.starts_with("https://")
            || url.len() > location::LIMIT
        {
            self.forms.status = Some(forms::Status::Link);
            return false;
        }
        if let Some(i) = url.find('#') {
            url.truncate(i);
        }
        self.files.expanded = true;
        if let Some(i) = self.files.jobs.iter().position(|j| j.url == url) {
            self.files.jobs[i..].rotate_left(1);
            self.files.full = false;
            return true;
        }
        if self.files.jobs.len() >= MAX_JOBS {
            self.files.full = true;
            return true;
        }
        let id = self.files.next;
        self.files.next = id.wrapping_add(1);
        let state = Job::start(&url, self.identity(), sys);
        self.files.jobs.push(Job { url, id, state });
        true
    }

    pub(super) fn retry_file(&mut self, i: usize, sys: &mut dyn SystemPort) {
        let client = self.identity();
        let job = &mut self.files.jobs[i];
        if matches!(job.state, State::Failed(_)) {
            job.state = Job::start(&job.url, client, sys);
        }
    }

    pub(super) fn save_file(
        &mut self,
        i: usize,
        sys: &mut dyn SystemPort,
    ) -> Option<Result<String, String>> {
        let job = self.files.jobs.get(i)?;
        let State::Ready { bytes, ext } = &job.state else {
            return None;
        };
        let archive = job
            .label()
            .and_then(|label| ArchiveName::parse(label, bytes))
            .filter(|name| name.matches(ext));
        let result = save_response(sys, "Orbita", ext, bytes, archive);
        if let Ok(path) = &result {
            self.track_download(sys, path);
            self.files.dismiss(i, sys);
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests;
