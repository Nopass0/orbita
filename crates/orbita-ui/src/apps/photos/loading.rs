//! Keep the original file identity until the worker returns. A retry
//! never rebuilds the prefix or blocks on a busy decoding thread.
use super::{Operation, Output, Pending, Photos, SystemPort, Task, ThumbnailRequest};
use crate::{
    gfx::bitmap::photos::{MAX_FILE, Work},
    system::FileSnapshot,
};
use alloc::{boxed::Box, vec::Vec};
use core::task::Poll;

pub(super) struct Load {
    task: Task,
    original: FileSnapshot,
    bytes: Vec<u8>,
    ready: Option<Work>,
}

impl Load {
    fn current(&self, sys: &dyn SystemPort) -> bool {
        self.task
            .file_path()
            .and_then(|path| sys.file_snapshot(path))
            == Some(self.original)
    }

    fn request(&mut self, sys: &mut dyn SystemPort) -> Poll<Option<ThumbnailRequest<Output>>> {
        if self.ready.is_none() {
            let Some(path) = self.task.file_path() else {
                return Poll::Ready(None);
            };
            match self.original.read_step(sys, path, &mut self.bytes) {
                Ok(true) => {}
                Ok(false) => return Poll::Pending,
                Err(_) => return Poll::Ready(None),
            }
            self.ready = self
                .task
                .clone()
                .with_file(core::mem::take(&mut self.bytes), sys.file_stamp(path));
        }
        if self.ready.is_none() {
            return Poll::Ready(None);
        }
        Poll::Ready(Some(sys.photo_work(&mut self.ready)))
    }
}

impl Pending {
    pub(super) fn progress(&self) -> Option<f32> {
        let load = self.load.as_ref()?;
        Some(if self.ticket.is_some() || load.ready.is_some() {
            1.
        } else {
            load.bytes.len() as f32 / load.original.size().max(1) as f32
        })
    }

    fn request(
        &mut self,
        sys: &mut dyn SystemPort,
        new_task: impl FnOnce() -> Option<Task>,
    ) -> Poll<Option<ThumbnailRequest<Output>>> {
        if let Some(load) = &mut self.load {
            return load.request(sys);
        }
        let Some(task) = new_task() else {
            return Poll::Ready(None);
        };
        if let Some(original) = task.file_path().and_then(|p| sys.file_snapshot(p)) {
            if original.size() > MAX_FILE as u64 {
                return Poll::Ready(None);
            }
            if original.size() > FileSnapshot::CHUNK as u64 {
                let mut load = Box::new(Load {
                    task,
                    original,
                    bytes: Vec::new(),
                    ready: None,
                });
                let result = load.request(sys);
                self.load = Some(load);
                return result;
            }
        }
        Poll::Ready(Some(sys.photo(task)))
    }

    pub(super) fn poll(
        &mut self,
        sys: &mut dyn SystemPort,
        new_task: impl FnOnce() -> Option<Task>,
    ) -> Poll<Option<Output>> {
        // copy_file_chunk verifies the selected inode and generation
        // itself. Avoid a second filesystem lookup on each copy. While
        // an AP is busy or has the bytes we still verify before accepting.
        if let Some(load) = &self.load
            && (self.ticket.is_some() || load.ready.is_some())
            && !load.current(sys)
        {
            return Poll::Ready(None);
        }
        if let Some(ticket) = &mut self.ticket {
            return ticket.poll();
        }
        let request = match self.request(sys, new_task) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(None) => return Poll::Ready(None),
            Poll::Ready(Some(request)) => request,
        };
        match request {
            ThumbnailRequest::Ready(r) => Poll::Ready(r),
            ThumbnailRequest::Pending(t) => {
                self.ticket = Some(t);
                Poll::Pending
            }
            ThumbnailRequest::Busy => Poll::Pending,
        }
    }
}

impl Photos {
    /// Drop all bytes and any right to receive the worker result. Only
    /// the immutable original identity can be used to resume after unlock.
    pub(crate) fn cancel_read(&mut self, closing: bool) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        if !matches!(pending.operation, Operation::Decode | Operation::Card(_)) {
            return;
        }
        pending.closed |= closing;
        pending.ticket = None;
        pending.polled_at = None;
        if let Some(load) = &mut pending.load {
            load.bytes = Vec::new();
            load.ready = None;
        }
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::system::{
        DemoSystem, DirEntry, ExecOutput, NullSystem, SysInfo, ThumbnailTicket, WallClock,
    };
    use alloc::string::String;
    use core::cell::Cell;

    const PATH: &str = "/home/user/large.ppm";

    fn task() -> Option<Task> {
        Some(Task::Open {
            path: String::from(PATH),
            small: false,
        })
    }

    fn image() -> Vec<u8> {
        let mut image = b"P3\n1 1\n255\n10 20 30\n".to_vec();
        image.resize(3 * FileSnapshot::CHUNK + 15, b' ');
        image
    }

    fn pending() -> Pending {
        Pending {
            operation: Operation::Decode,
            closed: false,
            polled_at: None,
            ticket: None,
            load: None,
        }
    }

    #[test]
    fn every_frame_copies_one_part_and_only_the_final_part_decodes() {
        let mut sys = DemoSystem::boxed();
        sys.write_file(PATH, &image()).unwrap();
        let mut work = pending();
        for n in 1..4 {
            assert!(work.poll(sys.as_mut(), task).is_pending());
            assert_eq!(
                work.load.as_ref().unwrap().bytes.len(),
                n * FileSnapshot::CHUNK
            );
            assert!(work.progress().unwrap() < 1.);
        }
        let Poll::Ready(Some(Output::Picture(picture))) = work.poll(sys.as_mut(), || panic!())
        else {
            panic!("the complete PPM was not decoded")
        };
        assert_eq!(picture.image.dimensions(), (1, 1));
        assert_eq!(picture.stamp, sys.file_stamp(PATH));
        assert!(work.load.as_ref().unwrap().bytes.is_empty());
    }

    struct Unreachable(alloc::rc::Rc<Cell<bool>>);
    impl ThumbnailTicket<Output> for Unreachable {
        fn poll(&mut self) -> Poll<Option<Output>> {
            panic!("stale reply")
        }
    }
    impl Drop for Unreachable {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    #[test]
    fn file_replacement_cannot_commit_an_old_prefix_or_late_reply() {
        let mut sys = DemoSystem::boxed();
        let mut bytes = image();
        for final_step in [false, true] {
            sys.write_file(PATH, &bytes).unwrap();
            let mut work = pending();
            assert!(work.poll(sys.as_mut(), task).is_pending());
            let discarded = alloc::rc::Rc::new(Cell::new(false));
            if final_step {
                work.ticket = Some(Box::new(Unreachable(discarded.clone())));
                assert_eq!(work.progress(), Some(1.));
            }
            bytes[11] = if bytes[11] == b'1' { b'2' } else { b'1' };
            sys.write_file(PATH, &bytes).unwrap();
            assert!(matches!(
                work.poll(sys.as_mut(), || panic!()),
                Poll::Ready(None)
            ));
            drop(work);
            assert_eq!(discarded.get(), final_step);
        }
    }

    #[test]
    fn partial_image_is_dropped_on_navigation_and_session_boundaries() {
        let mut sys = DemoSystem::boxed();
        sys.write_file(PATH, &image()).unwrap();
        let mut viewer = Photos::new(Some(PATH), sys.as_mut());
        viewer.schedule(Operation::Decode);
        assert!(
            viewer
                .pending
                .as_mut()
                .unwrap()
                .poll(sys.as_mut(), task)
                .is_pending()
        );
        assert!(viewer.pending.as_ref().unwrap().progress().unwrap() > 0.);
        viewer.cancel_read(false);
        assert_eq!(viewer.pending.as_ref().unwrap().progress(), Some(0.));
        assert!(
            viewer
                .pending
                .as_mut()
                .unwrap()
                .poll(sys.as_mut(), || panic!())
                .is_pending()
        );
        let step = viewer
            .pending
            .as_ref()
            .unwrap()
            .load
            .as_ref()
            .unwrap()
            .bytes
            .len();
        assert_eq!(step, FileSnapshot::CHUNK);
        viewer.library();
        assert!(viewer.pending.is_none());
        assert!(viewer.image.is_none());
    }

    struct BusyPort {
        sys: Box<dyn SystemPort>,
        calls: usize,
        copied: Cell<usize>,
    }
    impl SystemPort for BusyPort {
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
            unreachable!()
        }
        fn read_file(&mut self, _: &str) -> Result<Vec<u8>, String> {
            panic!("synchronous copy")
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
        fn file_snapshot(&self, path: &str) -> Option<FileSnapshot> {
            self.sys.file_snapshot(path)
        }
        fn file_stamp(&self, path: &str) -> Option<(u64, u64)> {
            self.sys.file_stamp(path)
        }
        fn copy_file_chunk(
            &self,
            path: &str,
            plan: FileSnapshot,
            dest: &mut Vec<u8>,
            max: usize,
        ) -> bool {
            assert_eq!(max, FileSnapshot::CHUNK);
            let before = dest.len();
            if !self.sys.copy_file_chunk(path, plan, dest, max) {
                return false;
            }
            self.copied.set(self.copied.get() + dest.len() - before);
            true
        }
        fn photo_work(&mut self, job: &mut Option<Work>) -> ThumbnailRequest<Output> {
            assert!(job.is_some());
            self.calls += 1;
            ThumbnailRequest::Busy
        }
    }

    #[test]
    fn seven_mib_preparation_bounds_work_per_frame() {
        // The framework does not assume an idle machine or assert timing.
        // Run this test with --nocapture for reproducible timing samples.
        extern crate std;
        use core::hint::black_box;
        use std::time::Instant;
        let mut sys = DemoSystem::boxed();
        let mut file = image();
        file.resize(7 * 1024 * 1024 + 1, b' ');
        sys.write_file(PATH, &file).unwrap();
        let mut port = BusyPort {
            sys,
            calls: 0,
            copied: Cell::new(0),
        };
        let (mut whole, mut split) = (Vec::new(), Vec::new());
        for _ in 0..11 {
            let start = Instant::now();
            let work = black_box(task().unwrap().snapshot(port.sys.as_mut()).unwrap());
            whole.push(start.elapsed().as_nanos());
            drop(work);
            let mut pending = pending();
            port.copied.set(0);
            port.calls = 0;
            for part in 0..29 {
                let start = Instant::now();
                assert!(pending.poll(&mut port, task).is_pending());
                split.push(start.elapsed().as_nanos());
                assert_eq!(
                    port.copied.get(),
                    file.len().min((part + 1) * FileSnapshot::CHUNK)
                );
            }
            // Simulate a second rejection after the work was prepared.
            // A retry reaches the same completed buffer, no additional copy.
            assert!(
                pending
                    .poll(&mut port, || panic!("recreated work"))
                    .is_pending()
            );
            assert_eq!(pending.progress(), Some(1.));
            assert_eq!(port.calls, 2);
            assert_eq!(port.copied.get(), file.len());
        }
        for (kind, mut times) in [("whole", whole), ("chunk", split)] {
            times.sort_unstable();
            std::println!(
                "photo-copy {kind} count={} p50_ns={} p95_ns={} max_ns={}",
                times.len(),
                times[times.len() / 2],
                times[95 * times.len() / 100],
                times.last().unwrap()
            );
        }
    }
}
