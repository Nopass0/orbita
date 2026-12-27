use super::*;
use crate::{
    FrameInput, KeyEvent, Modifiers,
    apps::App,
    system::{DirEntry, ExecOutput, ShellPort, SysInfo, WallClock},
};
use alloc::{boxed::Box, rc::Rc};
use core::cell::RefCell;
use orbita_web::network::{MeasureProgress, TransferSample};

#[derive(Default)]
struct Trace {
    starts: Vec<String>,
    polls: usize,
    cancels: Vec<u64>,
    writes: usize,
}
struct Port {
    local: ShellPort,
    trace: Rc<RefCell<Trace>>,
    answer: Option<Result<HttpProgress, String>>,
    measurement: Option<Result<MeasureProgress, String>>,
    full: bool,
}
impl Port {
    fn new() -> Self {
        Self {
            local: ShellPort::demo("test", "gpu"),
            trace: Default::default(),
            answer: None,
            measurement: None,
            full: false,
        }
    }
}
impl SystemPort for Port {
    fn info(&self) -> SysInfo {
        self.local.info()
    }
    fn exec(&mut self, line: &str) -> ExecOutput {
        self.local.exec(line)
    }
    fn exec_at(&mut self, cwd: &mut String, line: &str) -> ExecOutput {
        self.local.exec_at(cwd, line)
    }
    fn cwd(&self) -> String {
        self.local.cwd()
    }
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
        self.local.list_dir(path)
    }
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.local.read_file(path)
    }
    fn read_optional(&mut self, path: &str, n: usize) -> Result<Option<Vec<u8>>, String> {
        self.local.read_optional(path, n)
    }
    fn write_file(&mut self, path: &str, b: &[u8]) -> Result<(), String> {
        self.local.write_file(path, b)
    }
    fn write_new(&mut self, path: &str, b: Vec<u8>) -> Result<(), String> {
        self.trace.borrow_mut().writes += 1;
        if self.full {
            return Err("NoSpace".into());
        }
        self.local.write_new(path, b)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.local.remove(path)
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.local.mkdir(path)
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        self.local.disk_usage()
    }
    fn clock(&self) -> Option<WallClock> {
        self.local.clock()
    }
    fn network(&self) -> String {
        self.local.network()
    }
    fn http_start(&mut self, url: &str) -> Result<u64, String> {
        let mut log = self.trace.borrow_mut();
        log.starts.push(url.into());
        Ok(10 + log.starts.len() as u64)
    }
    fn http_measure(&mut self, url: &str) -> Result<u64, String> {
        self.http_start(url)
    }
    fn http_measure_poll(&mut self, _: u64) -> Result<MeasureProgress, String> {
        self.trace.borrow_mut().polls += 1;
        self.measurement
            .take()
            .unwrap_or(Ok(MeasureProgress::Receiving {
                received: 1024,
                total: Some(12_000_000),
                elapsed_ms: 128,
            }))
    }
    fn http_poll(&mut self, _: u64) -> Result<HttpProgress, String> {
        self.trace.borrow_mut().polls += 1;
        self.answer.take().unwrap_or(Ok(HttpProgress::Receiving {
            received: 4,
            total: Some(8),
        }))
    }
    fn http_cancel(&mut self, id: u64) {
        self.trace.borrow_mut().cancels.push(id)
    }
}

const LANG: Language = Language::English;
const REQUEST: &str = "https://example.org/query?id=private answer.bin";
const PATH: &str = "/home/user/Загрузки/answer.bin";
fn complete(url: &str, status: u16, length: usize) -> Result<HttpProgress, String> {
    Ok(HttpProgress::Complete {
        url: url.into(),
        status,
        wire_length: Some(length),
        content_range: None,
        content_type: "application/octet-stream".into(),
        body: b"complete".to_vec(),
    })
}
fn session(port: &mut Port) -> Session {
    let mut s = Session::new(1, None, port);
    s.owner = Some(7);
    s
}

#[test]
fn reads_once_and_publishes_only_the_final_response() {
    let mut sys = Port::new();
    let mut tab = session(&mut sys);
    tab.run(
        &format!("download {REQUEST}"),
        &mut sys,
        &mut Default::default(),
        &mut Vec::new(),
    );
    assert!(!tab.lines.iter().any(|l| l.text.contains("private")));
    assert!(!tab.history.listing("").contains("private"));
    tab.start_download(&mut sys, REQUEST, LANG);
    assert!(tab.advance_download(&mut sys, 7, 1., LANG).is_none());
    assert!(sys.read_file(PATH).is_err());
    assert_eq!(tab.download.as_ref().unwrap().fraction(), Some(0.5));
    sys.answer = Some(complete("https://cdn.example.org/changed.exe", 200, 8));
    let notice = tab.advance_download(&mut sys, 7, 2., LANG).unwrap();
    assert_eq!(notice.status, Status::Success);
    assert_eq!(sys.read_file(PATH).unwrap(), b"complete");
    assert!(tab.advance_download(&mut sys, 7, 3., LANG).is_none());
    assert!(tab.download.is_none());
    let trace = sys.trace.borrow();
    assert_eq!((trace.starts.len(), trace.polls, trace.writes), (1, 2, 1));
    assert!(trace.cancels.is_empty());
}

#[test]
fn rejects_truncated_untrusted_and_duplicate_destinations() {
    let mut sys = Port::new();
    let mut tab = session(&mut sys);
    for line in [
        "https://test.example ../up",
        "https://test.example .hidden",
        "https://test.example x/y",
        "file:///private out",
        "https://login@host/path out",
        "https://host out; ls",
        "https://test.example backup.ZIP",
    ] {
        tab.start_download(&mut sys, line, LANG);
        assert!(tab.download.is_none(), "{line}");
    }
    assert!(sys.trace.borrow().starts.is_empty());
    for reply in [
        complete("https://example.org/", 206, 8),
        complete("https://example.org/", 200, 9),
        complete("https://example.org/", 500, 8),
        complete("http://example.org/", 200, 8),
        Err("interrupted".into()),
        Ok(HttpProgress::Receiving {
            received: usize::MAX,
            total: None,
        }),
        Ok(HttpProgress::Receiving {
            received: 8,
            total: Some(6),
        }),
    ] {
        tab.start_download(&mut sys, REQUEST, LANG);
        sys.answer = Some(reply);
        assert_eq!(
            tab.advance_download(&mut sys, 7, 1., LANG).unwrap().status,
            Status::Warning
        );
        assert!(tab.download.is_none());
        assert!(sys.read_file(PATH).is_err());
    }
    assert_eq!(sys.trace.borrow().writes, 0);
}

#[test]
fn capacity_and_destination_changes_fail_without_overwriting() {
    let mut sys = Port::new();
    let mut tab = session(&mut sys);
    sys.full = true;
    tab.start_download(&mut sys, REQUEST, LANG);
    sys.answer = Some(complete("https://example.org/", 200, 8));
    assert_eq!(
        tab.advance_download(&mut sys, 7, 1., LANG).unwrap().status,
        Status::Warning
    );
    assert!(sys.read_file(PATH).is_err());
    sys.full = false;
    tab.start_download(&mut sys, REQUEST, LANG);
    sys.write_file(PATH, b"original").unwrap();
    sys.answer = Some(complete("https://example.org/", 200, 8));
    assert_eq!(
        tab.advance_download(&mut sys, 7, 1., LANG).unwrap().status,
        Status::Warning
    );
    assert_eq!(sys.read_file(PATH).unwrap(), b"original");
    assert_eq!(sys.trace.borrow().writes, 1);
}

#[test]
fn unknown_totals_redirect_and_wire_decompression_have_separate_counts() {
    let mut sys = Port::new();
    let mut tab = session(&mut sys);
    tab.start_download(&mut sys, REQUEST, LANG);
    for (received, total) in [(4, None), (0, None), (12, Some(12))] {
        sys.answer = Some(Ok(HttpProgress::Receiving { received, total }));
        assert!(tab.advance_download(&mut sys, 7, 1., LANG).is_none());
        assert_eq!(
            tab.download.as_ref().unwrap().fraction().is_some(),
            total.is_some()
        );
    }
    sys.answer = Some(complete("https://example.org/", 200, 12));
    assert_eq!(
        tab.advance_download(&mut sys, 7, 2., LANG).unwrap().status,
        Status::Success
    );
    assert_eq!(sys.read_file(PATH).unwrap(), b"complete");
}

#[test]
fn wrong_owner_and_cancellation_consume_only_the_selected_ticket() {
    let mut sys = Port::new();
    let mut t = TerminalApp::new(&mut sys);
    t.owner = Some(7);
    t.start_download(&mut sys, REQUEST, LANG);
    t.sessions.push(session(&mut sys));
    t.sessions[1].start_download(&mut sys, "https://example.org two", LANG);
    assert!(!t.cancel_ticket(10, &mut sys));
    assert!(t.cancel_ticket(12, &mut sys));
    assert!(!t.cancel_ticket(12, &mut sys));
    assert_eq!(t.transfers().count(), 1);
    assert!(t.advance_download(&mut sys, 99, 2., LANG).is_none());
    t.cancel_downloads(&mut sys);
    assert_eq!(t.transfers().count(), 0);
    let trace = sys.trace.borrow();
    assert_eq!(trace.cancels, [12, 11]);
    assert_eq!((trace.writes, trace.polls), (0, 0));
}

fn frame(d: &mut Desktop, input: &str, key: Option<Key>, ctrl: bool) {
    let mods = Modifiers {
        ctrl,
        ..Default::default()
    };
    d.frame(&FrameInput {
        width: 854,
        height: 640,
        time: d.ui.now + 0.18,
        scale: 1.,
        text: input.into(),
        mods,
        keys: key
            .into_iter()
            .map(|key| KeyEvent {
                key,
                mods,
                down: true,
            })
            .collect(),
        ..Default::default()
    });
}

#[test]
fn desktop_and_tab_close_or_ctrl_c_release_the_ticket_only_once() {
    for action in [None, Some('w'), Some('c')] {
        let port = Port::new();
        let trace = port.trace.clone();
        let mut d = Desktop::new(Box::new(port));
        d.settings.look.animations = false;
        let id = d.open(AppKind::Terminal, None);
        for _ in 0..3 {
            frame(&mut d, "", None, false);
        }
        if action == Some('w') {
            frame(&mut d, "", Some(Key::Char('t')), true);
        }
        frame(
            &mut d,
            &format!("download {REQUEST}"),
            Some(Key::Enter),
            false,
        );
        frame(&mut d, "", None, false);
        assert_eq!(trace.borrow().starts.len(), 1);
        if let Some(c) = action {
            frame(&mut d, "", Some(Key::Char(c)), true);
        } else {
            d.close(id);
        }
        frame(&mut d, "", None, false);
        assert_eq!(trace.borrow().cancels, [11]);
        assert!(d.sys.read_file(PATH).is_err());
        if let Some(w) = d.windows.first()
            && let App::Terminal(t) = &w.app
        {
            assert!(t.transfers().next().is_none());
        }
    }
}

#[test]
fn speedtest_keeps_private_urls_out_of_history_notices_and_downloads() {
    let mut sys = Port::new();
    let mut tab = session(&mut sys);
    tab.run(
        "speedtest https://example.org/data?token=private",
        &mut sys,
        &mut Default::default(),
        &mut Vec::new(),
    );
    assert!(!tab.history.listing("").contains("private"));
    assert!(sys.read_file(PATH).is_err());
    tab.start_download(&mut sys, "cancel", LANG);
    tab.start_measure(&mut sys, "https://example.org/2", LANG);
    assert!(tab.advance_download(&mut sys, 7, 1., LANG).is_none());
    assert_eq!(tab.download.as_ref().unwrap().rate, Some(64));
    sys.measurement = Some(Ok(MeasureProgress::Complete(TransferSample {
        bytes: 12_000_000,
        elapsed_ms: 750,
        first_body_ms: 30,
    })));
    let notice = tab.advance_download(&mut sys, 7, 500., LANG).unwrap();
    assert_eq!(notice.status, Status::Success);
    assert!(tab.lines.iter().any(|l| l.text == "128.000 Mbit/s"));
    assert!(
        tab.lines
            .iter()
            .any(|l| l.text == "12000000 bytes  ·  750 ms  ·  first data 30 ms")
    );
    assert!(!tab.lines.iter().any(|l| l.text.contains("private")));
    assert!(tab.download.is_none());
    let trace = sys.trace.borrow();
    assert_eq!((trace.starts.len(), trace.polls, trace.writes), (1, 2, 0));
    assert!(trace.cancels.is_empty());
}

#[test]
fn failed_cancelled_and_unmeasurable_samples_produce_no_rates() {
    let mut sys = Port::new();
    let mut tab = session(&mut sys);
    for invalid in [
        "",
        "ftp://e.org/x",
        "https://example.org/ x",
        "https://example.org/;ls",
        "http://u:p@h/",
    ] {
        tab.start_measure(&mut sys, invalid, LANG);
        assert!(tab.download.is_none());
    }
    let url = "https://example.org/test";
    tab.start_measure(&mut sys, url, LANG);
    tab.start_measure(&mut sys, "cancel", LANG);
    assert_eq!(sys.trace.borrow().cancels, [11]);
    for answer in [
        Err("https://example.org/?private".into()),
        Ok(MeasureProgress::Complete(TransferSample {
            bytes: 4,
            elapsed_ms: 0,
            first_body_ms: 0,
        })),
        Ok(MeasureProgress::Receiving {
            received: 9,
            total: Some(5),
            elapsed_ms: 1,
        }),
    ] {
        tab.start_measure(&mut sys, url, LANG);
        sys.measurement = Some(answer);
        let notice = tab.advance_download(&mut sys, 7, 1., LANG).unwrap();
        assert_eq!(notice.status, Status::Warning);
    }
    assert_eq!(sys.trace.borrow().cancels, [11, 14]);
    assert!(
        !tab.lines
            .iter()
            .any(|l| l.text.contains("private") || l.text.contains("Mbit/s"))
    );
    assert_eq!(sys.trace.borrow().writes, 0);
}
