//! Use the same real movie and short non-musical PCM sample as the player.
//! A standards-compliant RIFF JUNK chunk raises the size without creating
//! new picture or audio data.
use super::*;
use crate::{
    FrameInput, KeyEvent,
    shell::{Settings, Stats},
    system::{DirEntry, ExecOutput, NullSystem, SysInfo, WallClock},
    ui::Ui,
};
use alloc::rc::Rc;
use core::cell::Cell;

const PATH: &str = "/home/user/movie.avi";
const WAV: &str = "/home/user/test.wav";

fn padded(source: &[u8]) -> Vec<u8> {
    let mut file = source.to_vec();
    let padding = CHUNK as u32 * 3;
    file.extend_from_slice(b"JUNK");
    file.extend_from_slice(&padding.to_le_bytes());
    file.resize(file.len() + padding as usize, 0);
    let size = file.len() as u32 - 8;
    file[4..8].copy_from_slice(&size.to_le_bytes());
    file
}

struct Host {
    data: Vec<u8>,
    generation: u64,
    counts: Rc<Cell<[usize; 4]>>,
    busy: usize,
}

impl Host {
    fn new() -> Self {
        Self {
            data: padded(super::super::avi::DEMO),
            generation: 1,
            counts: Rc::new(Cell::new([0; 4])),
            busy: 2,
        }
    }
}

struct Reply(Option<DecodeJob>, Rc<Cell<[usize; 4]>>);
impl ThumbnailTicket<DecodeReply> for Reply {
    fn poll(&mut self) -> Poll<Option<DecodeReply>> {
        let mut n = self.1.get();
        n[2] += 1;
        self.1.set(n);
        if n[2] == 1 {
            return Poll::Pending;
        }
        Poll::Ready(self.0.take().map(DecodeJob::run))
    }
}
impl Drop for Reply {
    fn drop(&mut self) {
        let mut n = self.1.get();
        n[3] += 1;
        self.1.set(n);
    }
}

impl SystemPort for Host {
    fn info(&self) -> SysInfo {
        NullSystem.info()
    }
    fn exec(&mut self, s: &str) -> ExecOutput {
        NullSystem.exec(s)
    }
    fn exec_at(&mut self, cwd: &mut String, s: &str) -> ExecOutput {
        NullSystem.exec_at(cwd, s)
    }
    fn cwd(&self) -> String {
        NullSystem.cwd()
    }
    fn list_dir(&mut self, _: &str) -> Result<Vec<DirEntry>, String> {
        Ok(Vec::new())
    }
    fn read_file(&mut self, _: &str) -> Result<Vec<u8>, String> {
        panic!("synchronous read")
    }
    fn write_file(&mut self, _: &str, _: &[u8]) -> Result<(), String> {
        unreachable!()
    }
    fn remove(&mut self, _: &str) -> Result<(), String> {
        unreachable!()
    }
    fn mkdir(&mut self, _: &str) -> Result<(), String> {
        unreachable!()
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        (0, 0)
    }
    fn clock(&self) -> Option<WallClock> {
        None
    }
    fn network(&self) -> String {
        String::new()
    }
    fn file_snapshot(&self, _: &str) -> Option<FileSnapshot> {
        Some(FileSnapshot::new(
            3,
            self.generation,
            self.data.len() as u64,
        ))
    }
    fn copy_file_chunk(
        &self,
        path: &str,
        snapshot: FileSnapshot,
        dest: &mut Vec<u8>,
        max: usize,
    ) -> bool {
        assert_eq!(max, CHUNK);
        if self.file_snapshot(path) != Some(snapshot) {
            return false;
        }
        let end = (dest.len() + max).min(self.data.len());
        dest.extend_from_slice(&self.data[dest.len()..end]);
        let mut n = self.counts.get();
        n[0] += 1;
        self.counts.set(n);
        true
    }
    fn video(&mut self, job: &mut Option<DecodeJob>) -> ThumbnailRequest<DecodeReply> {
        let mut n = self.counts.get();
        n[1] += 1;
        self.counts.set(n);
        if self.busy > 0 {
            self.busy -= 1;
            assert!(job.is_some());
            return ThumbnailRequest::Busy;
        }
        ThumbnailRequest::Pending(Box::new(Reply(job.take(), self.counts.clone())))
    }
}

#[test]
fn opening_yields_on_each_copy_busy_retry_pause_and_worker_poll() {
    let mut sys = Host::new();
    let mut app = VideoApp::new(Some(PATH), &mut sys);
    assert_eq!(sys.counts.get(), [0; 4]);
    assert!(app.opening.is_some() && !app.standalone());
    let mut ui = Ui::new();
    let mut input = FrameInput {
        width: 480,
        height: 960,
        scale: 1.,
        ..Default::default()
    };
    let mut events = Vec::new();
    let mut key = |app: &mut VideoApp, sys: &mut Host, key| {
        input.time += 1.;
        input.keys.clear();
        for down in [true, false] {
            input.keys.push(KeyEvent {
                key,
                down,
                mods: input.mods,
            });
        }
        ui.begin(&input);
        app.ui(
            &mut AppCx {
                ui: &mut ui,
                sys,
                settings: &mut Settings::default(),
                stats: &Stats::default(),
                requests: &mut events,
                focused: true,
                wid: 3,
            },
            if key == Key::Enter {
                // The player can be resized to the compact status view
                // between pause and resume. Keyboard control must remain.
                Rect::new(0., 0., 120., 62.)
            } else {
                Rect::new(0., 0., 480., 960.)
            },
        );
        ui.end();
    };
    assert!(app.poll_open(&mut sys, 1.));
    assert!(app.poll_open(&mut sys, 1.));
    assert_eq!(sys.counts.get(), [1, 0, 0, 0]);
    key(&mut app, &mut sys, Key::Space);
    for now in 2..9 {
        assert!(!app.poll_open(&mut sys, now as f64));
    }
    assert_eq!(sys.counts.get(), [1, 0, 0, 0]);
    key(&mut app, &mut sys, Key::Enter);
    for now in 9..14 {
        assert!(app.poll_open(&mut sys, now as f64));
    }
    // Three submissions still share exactly four copied portions.
    assert_eq!(sys.counts.get(), [4, 3, 0, 0]);
    assert!(app.poll_open(&mut sys, 14.));
    assert!(app.suspend(true));
    assert!(!app.poll_open(&mut sys, 15.));
    assert_eq!(sys.counts.get(), [4, 3, 1, 0]);
    assert!(app.suspend(false));
    assert!(app.poll_open(&mut sys, 16.));
    assert_eq!(sys.counts.get(), [4, 3, 2, 1]);
    let p = app.player.unwrap();
    assert_eq!(p.movie.duration(), 4.);
    assert_eq!(p.position, 0.);
    assert!(p.playing && p.last.is_none());
}

#[test]
fn path_replacement_and_cancellation_discard_an_async_reply_and_no_new_audio_starts() {
    for replaced in [true, false] {
        let mut sys = Host::new();
        sys.busy = 0;
        sys.data = padded(include_bytes!("../fixtures/spiral.wav"));
        let mut app = VideoApp::new(Some(WAV), &mut sys);
        assert!(app.standalone() && app.playing_item().is_none());
        for t in 0..5 {
            assert!(app.poll_open(&mut sys, t as f64));
        }
        assert_eq!(sys.counts.get(), [4, 1, 1, 0]);
        if replaced {
            sys.generation += 1;
            assert!(app.poll_open(&mut sys, 5.));
            assert!(matches!(app.player, Err(Error::Open)));
            assert_eq!(app.take_queue_failure().as_deref(), Some("test.wav"));
        } else {
            app.cancel_open();
            assert_eq!(sys.counts.get(), [4, 1, 1, 1]);
            assert!(!app.poll_open(&mut sys, 5.));
            assert!(app.opening.as_ref().unwrap().source.bytes.is_empty());
            app.toggle_playback();
            assert!(app.poll_open(&mut sys, 6.));
            assert_eq!(sys.counts.get(), [5, 1, 1, 1]);
        }
        assert!(app.playing_item().is_none());
        assert!(app.service_audio(&mut sys, 7., true, true).1.is_none());
    }
}

#[cfg(feature = "system")]
#[test]
fn actual_volume_checks_generation_and_updates_after_escape_or_closing() {
    use crate::{apps::AppKind, shell::Desktop};
    for phone in [true, false] {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        if phone {
            d.enable_phone();
        }
        d.settings.mixer.pcm = true;
        d.settings.sounds = false;
        d.settings.look.animations = false;
        let wav = padded(include_bytes!("../fixtures/spiral.wav"));
        d.sys.write_file(WAV, &wav).unwrap();
        let original = d.sys.file_snapshot(WAV).unwrap();
        let mut prefix = Vec::new();
        assert!(d.sys.copy_file_chunk(WAV, original, &mut prefix, CHUNK));
        d.sys.write_file(WAV, &wav).unwrap();
        assert!(!d.sys.copy_file_chunk(WAV, original, &mut prefix, CHUNK));
        assert_eq!(prefix.len(), CHUNK);
        d.open(AppKind::Video, Some(WAV));
        let mut input = FrameInput {
            width: 480,
            height: 1040,
            scale: 1.,
            ..Default::default()
        };
        for i in 0..8 {
            input.time = i as f64 * 0.02;
            input.keys.clear();
            if i == 1 {
                input.keys.push(KeyEvent {
                    key: Key::Escape,
                    down: true,
                    mods: input.mods,
                });
            }
            d.frame(&input);
            assert!(
                !d.audio.prepare(&mut d.settings),
                "cancelled before decoding"
            );
        }
        let player = d.open(AppKind::Video, Some(WAV));
        for i in 8..16 {
            input.time = i as f64 * 0.02;
            d.frame(&input);
        }
        assert!(d.audio.prepare(&mut d.settings));
        d.close(player);
        assert!(!d.audio.prepare(&mut d.settings));
    }
}
