//! A snapshot of the audio rows the user selected. Later search and
//! sort changes in Photos never reorder a queue that is already playing.
mod rows;
mod sheet;
use super::{Player, VideoApp, audio_extension, opening::Import};
use crate::{
    geom::{Rect, Vec2},
    icons::Icon,
    system::{SystemPort, parent_path},
    tokens::text,
    ui::{MenuItem, Ui, id, id2},
};
use alloc::{boxed::Box, string::String, vec::Vec};
use core::task::Poll;
use orbita_abi::appearance::Language;
pub(crate) use rows::LibraryQueue;
pub(in crate::apps) use rows::Row;

/// Per window, cap retained filenames at 96 × 1024 bytes. Only one
/// additional file may be in the process of being indexed.
pub(in crate::apps) const LIMIT: usize = 96;
pub(super) const MENU: u64 = 14;

struct Transfer {
    target: usize,
    source: Import,
}

fn valid(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 1024
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && path
            .split('/')
            .skip(1)
            .all(|part| !matches!(part, "" | "." | ".."))
        && path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| audio_extension(ext))
}

#[derive(Default)]
pub(super) struct Queue {
    paths: Vec<String>,
    rows: Vec<Row>,
    sheet: Option<Box<sheet::Sheet>>,
    index: usize,
    continue_playing: bool,
    pending: Option<Box<Transfer>>,
    pub(super) failed: Option<String>,
}

impl Queue {
    fn from_paths(paths: Vec<String>, current: &str) -> Self {
        if paths.len() > LIMIT || paths.iter().any(|p| !valid(p)) {
            return Self::default();
        }
        let Some(index) = paths.iter().position(|p| p == current) else {
            return Self::default();
        };
        Self {
            paths,
            index,
            continue_playing: true,
            ..Default::default()
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.paths.len() > 1
    }

    pub(super) fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.sheet = None;
        self.pending = None;
        self.failed = None;
    }

    fn next(&self) -> bool {
        self.continue_playing && self.index + 1 < self.paths.len()
    }

    fn cursor(&self) -> usize {
        self.pending.as_ref().map_or(self.index, |t| t.target)
    }

    fn request(&mut self, player: &mut Player, target: usize, play: bool) {
        if target >= self.paths.len() {
            return;
        }
        player.finished = false;
        player.playing = play;
        player.last = None;
        self.failed = None;
        if self.index == target {
            self.pending = None;
            player.seek(0.);
        } else if self.pending.as_ref().is_none_or(|t| t.target != target) {
            self.pending = Some(Box::new(Transfer {
                target,
                source: Import::default(),
            }));
        }
    }

    /// Explicit traversal wraps. Automatic traversal stops after the
    /// last track. Advancing while paused leaves the new file paused.
    pub(super) fn skip(&mut self, player: &mut Player, forward: bool) {
        let total = self.paths.len();
        if total < 2 {
            return;
        }
        let step = if forward { 1 } else { total - 1 };
        let play = player.playing;
        self.request(player, (self.cursor() + step) % total, play);
    }

    pub(super) fn auto(&mut self, player: &mut Player) {
        if self.pending.is_none() && core::mem::take(&mut player.finished) && self.next() {
            self.request(player, self.index + 1, true);
        }
    }

    pub(super) fn menu(&mut self, ui: &mut Ui, scope: u64, rect: Rect, lang: Language, body: Rect) {
        if !self.enabled() || self.show_panel(ui, scope, body) {
            return;
        }
        let mut items = Vec::with_capacity(self.paths.len() + 2);
        for (index, path) in self.paths.iter().enumerate() {
            let name = path.rsplit('/').next().unwrap_or(path);
            let label = ui.p.ellipsize(&text::BODY_MD, name, 204.);
            items.push(MenuItem::new(&label, None).checked(index == self.cursor()));
        }
        items.push(MenuItem::sep());
        items.push(
            MenuItem::new(
                lang.text("Играть по порядку", "Continue to next track"),
                Some(Icon::IList),
            )
            .checked(self.continue_playing),
        );
        ui.open_keyboard_popup(
            id2(scope, MENU),
            Vec2::new(rect.right() - 276., rect.bottom() + 4.),
            276.,
            items,
        );
    }

    pub(super) fn pick(&mut self, ui: &mut Ui, scope: u64, player: &mut Player) -> bool {
        let Some(choice) = ui.take_popup_result(id2(scope, MENU)) else {
            return false;
        };
        if choice == self.paths.len() + 1 {
            self.continue_playing = !self.continue_playing;
        } else if choice < self.paths.len() {
            self.request(player, choice, true);
        } else {
            return false;
        }
        true
    }
}

impl VideoApp {
    /// The shell only offers an order taken from the foreground media
    /// library. Directly opening a file never opts another folder into it.
    pub(crate) fn set_queue(&mut self, path: &str, paths: Vec<String>) {
        if !self.controls.queue.enabled() && self.recording_matches(path) {
            self.controls.queue = Queue::from_paths(paths, path);
        }
    }

    pub(crate) fn set_library_queue(&mut self, path: &str, source: LibraryQueue) {
        if self.controls.queue.enabled() {
            return;
        }
        self.set_queue(path, source.paths);
        let q = &mut self.controls.queue;
        if source.labels.len() == q.paths.len() {
            q.rows = source.labels;
        }
    }

    #[cfg(all(test, feature = "system"))]
    pub(crate) fn queue_panel_info(&self) -> Option<(usize, &str, bool)> {
        let q = &self.controls.queue;
        if !q.panel_open() {
            return None;
        }
        Some((
            q.paths.len(),
            q.paths.get(q.cursor())?.as_str(),
            q.continue_playing,
        ))
    }

    pub(crate) fn take_queue_failure(&mut self) -> Option<String> {
        self.controls.queue.failed.take()
    }

    /// Commit an indexed file atomically. In particular the player,
    /// stream cursor, title, metadata and album highlight advance together.
    pub(super) fn progress_queue(&mut self, sys: &mut dyn SystemPort) -> Poll<bool> {
        let Ok(previous) = self.player.as_mut() else {
            return Poll::Ready(false);
        };
        if previous.movie.audio_only.is_none() || previous.suspended {
            return Poll::Ready(false);
        }
        let queue = &mut self.controls.queue;
        queue.auto(previous);
        let Some(transfer) = queue.pending.as_mut() else {
            return Poll::Ready(false);
        };
        let target = transfer.target;
        let path = &queue.paths[target];
        let Poll::Ready(result) = transfer.source.poll(sys, path, true) else {
            return Poll::Pending;
        };
        queue.pending = None;
        let Ok(movie) = result else {
            queue.failed = path.rsplit('/').next().map(String::from);
            previous.playing = false;
            return Poll::Ready(false);
        };
        let mut next = Player::new(movie);
        next.pipeline.want_tags = true;
        next.speed = previous.speed;
        next.preserve_pitch = previous.preserve_pitch;
        next.repeat = previous.repeat;
        next.playing = previous.playing;
        next.revision = previous.revision.wrapping_add(1);
        self.folder = parent_path(path);
        self.name = path.rsplit('/').next().unwrap_or(path).into();
        self.file_id = Some(id(path));
        self.controls.scrub = Default::default();
        queue.index = target;
        self.player = Ok(next);
        Poll::Ready(true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DecodeJob, DecodeReply, Error, Movie};
    use super::*;
    use alloc::{borrow::Cow, vec};
    const WAV: &[u8] = include_bytes!("fixtures/spiral.wav");
    const FIRST: &str = "/home/user/first.wav";
    const NEXT: &str = "/home/user/next.wav";

    fn pair() -> Queue {
        Queue::from_paths(vec![FIRST.into(), NEXT.into()], FIRST)
    }

    #[test]
    fn queue_only_admits_absolute_audio_rows_and_checks_the_current_file() {
        assert!(pair().enabled());
        for invalid in [
            "a.wav",
            "/music/../system/item.wav",
            "/a.avi",
            "/home//music.wav",
            "/home/secret.aac/other",
            "/home/\u{202e}name.wav",
            "//file.wav",
            "/a\nb.mp3",
        ] {
            assert!(
                !Queue::from_paths(vec![FIRST.into(), invalid.into()], FIRST).enabled(),
                "{invalid}"
            );
        }
        assert!(!Queue::from_paths(vec![FIRST.into(), NEXT.into()], "/other.wav").enabled());
        assert!(!Queue::from_paths(vec![FIRST.into(); LIMIT + 1], FIRST).enabled());
    }

    #[test]
    fn queue_explicit_end_or_loop_does_not_advance_and_rapid_skip_cancels() {
        let mut list = pair();
        let mut p = Player::new(Movie::parse(Cow::Borrowed(WAV)).unwrap());
        let end = p.movie.duration();
        p.seek(end);
        list.auto(&mut p);
        assert!(!list.loading() && !p.playing);
        p.toggle();
        p.repeat = true;
        p.tick(0., false);
        p.tick(end + 0.1, false);
        list.auto(&mut p);
        assert!(!list.loading() && p.playing);
        list.skip(&mut p, true);
        assert_eq!(list.cursor(), 1);
        assert!(list.loading());
        list.skip(&mut p, false);
        assert_eq!(list.cursor(), 0);
        assert!(!list.loading() && p.playing);
        p.repeat = false;
        list.continue_playing = false;
        p.tick(2., false);
        p.tick(2. + end, false);
        list.auto(&mut p);
        assert!(!list.loading() && !p.playing);
    }

    #[test]
    fn queue_worker_never_accepts_a_video_with_a_recording_suffix() {
        let job = DecodeJob::index(super::super::avi::DEMO.to_vec(), true);
        assert!(matches!(
            DecodeReply::indexed(Some(job.run())),
            Err(Error::Codec)
        ));
        let job = DecodeJob::index(WAV.to_vec(), true);
        assert!(
            DecodeReply::indexed(Some(job.run()))
                .unwrap()
                .audio_only
                .is_some()
        );
        assert!(DecodeReply::indexed(None).is_err());
    }

    #[cfg(feature = "system")]
    #[test]
    fn queue_on_home_replaces_stream_once_preserves_rate_and_stops_on_the_last_file() {
        let mut sys = crate::system::DemoSystem::boxed();
        for path in [FIRST, NEXT] {
            sys.write_file(path, WAV).unwrap();
        }
        let mut app = VideoApp::new(Some(FIRST), sys.as_mut());
        app.set_queue(FIRST, vec![FIRST.into(), NEXT.into()]);
        let faster = super::super::NORMAL_SPEED + 1;
        app.player.as_mut().unwrap().speed = faster;
        app.player.as_mut().unwrap().preserve_pitch = false;
        let (_, first) = app.service_audio(sys.as_mut(), 0., true, true);
        // The recordings use the exact same PCM fixture. Advancing the
        // old cursor distinguishes it from a fresh one at the same rate.
        let start = first.unwrap().unwrap();
        let mut cursor = start.clone();
        assert!(cursor.next_sample().is_some());
        let (active, second) = app.service_audio(sys.as_mut(), 2., true, true);
        assert!(active && app.recording_matches(NEXT));
        let next = second.unwrap().unwrap();
        assert_ne!(cursor, next);
        assert_eq!(start, next);
        assert_eq!(app.player.as_ref().unwrap().speed, faster);
        assert!(!app.player.as_ref().unwrap().preserve_pitch);
        let (_, unchanged) = app.service_audio(sys.as_mut(), 2.1, true, true);
        assert!(unchanged.is_none());
        let (active, stopped) = app.service_audio(sys.as_mut(), 5., true, true);
        assert!(!active && stopped.unwrap().is_none());
        assert!(app.recording_matches(NEXT));
        assert!(!app.playing_item().unwrap().1);
    }

    #[cfg(feature = "system")]
    #[test]
    fn queue_cancels_for_authentication_and_handles_removed_targets() {
        let mut sys = crate::system::DemoSystem::boxed();
        sys.write_file(FIRST, WAV).unwrap();
        let mut app = VideoApp::new(Some(FIRST), sys.as_mut());
        app.set_queue(FIRST, vec![FIRST.into(), NEXT.into()]);
        app.controls.queue.skip(app.player.as_mut().unwrap(), true);
        assert!(app.controls.queue.loading());
        app.suspend(true);
        app.suspend(false);
        assert!(!app.controls.queue.loading());
        assert!(!app.playing_item().unwrap().1);
        app.controls.queue.skip(app.player.as_mut().unwrap(), true);
        let (playing, _) = app.service_audio(sys.as_mut(), 1., true, true);
        assert!(!playing && app.recording_matches(FIRST));
        assert_eq!(app.take_queue_failure().as_deref(), Some("next.wav"));
        assert!(app.take_queue_failure().is_none());
        sys.write_file(NEXT, WAV).unwrap();
        app.controls.queue.skip(app.player.as_mut().unwrap(), true);
        let (playing, _) = app.service_audio(sys.as_mut(), 2., true, true);
        assert!(!app.playing_item().unwrap().1);
        assert!(playing && app.recording_matches(NEXT)); // one repaint to reveal the new, paused item
    }
}
