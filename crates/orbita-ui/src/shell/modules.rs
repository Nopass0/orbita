//! Session-owned user extensions. Only an explicit successful watch
//! receives local editor saves. Source, output, and executable instances
//! are never transferred to the next account. Workers cannot touch a
//! volume, send notifications, or replace running code themselves.
use super::*;
use crate::system::{ThumbnailRequest, ThumbnailTicket};
use alloc::{collections::VecDeque, sync::Arc};
use core::task::Poll;
use orbita_modules::{BINARY_LIMIT, Candidate, Error, Input, Program, SOURCE_LIMIT, Task};

mod command;
mod dispatch;
#[cfg(all(test, feature = "system"))]
mod tests;
use command::{Command, Op, binary, parse, source};

const MAX_ACTIVE: usize = 8;
const MAX_JOBS: usize = 8;
const SAMPLE: &[u8] = include_bytes!("modules/sample.wat");
type Reply = Result<Candidate, Error>;

struct Slot {
    name: String,
    program: Program,
    generation: u64,
    watcher: Option<i32>,
}

struct Request {
    owner: Option<u64>,
    op: Op,
    name: String,
    arg: i32,
    from_editor: bool,
}

struct Active {
    req: Request,
    task: Task,
    previous: Option<Vec<u8>>,
    ticket: Option<Box<dyn ThumbnailTicket<Reply>>>,
    progress: Option<u64>,
    started: f64,
}

#[derive(Default)]
pub(super) struct Modules {
    slots: Vec<Slot>,
    queue: VecDeque<Request>,
    active: Option<Active>,
    generation: u64,
}

impl Modules {
    fn find(&self, name: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.name == name)
    }

    fn begin(&self, req: Request, sys: &mut dyn SystemPort, now: f64) -> Result<Active, String> {
        let name = req.name.as_str();
        if self.slots.len() >= MAX_ACTIVE
            && self.find(name).is_none()
            && !matches!(req.op, Op::Run | Op::Build)
        {
            return Err("module: stop an active module first".into());
        }
        let mut previous = None;
        let input = match req.op {
            Op::Run => Input::Loaded(
                self.find(name)
                    .ok_or("module: load or reload first")?
                    .program
                    .clone(),
            ),
            Op::Load => Input::Binary(
                sys.read_optional(&binary(name), BINARY_LIMIT)?
                    .ok_or("module: cannot read .wasm")?
                    .into(),
            ),
            Op::Build | Op::Reload | Op::Watch => {
                let data = sys
                    .read_optional(&source(name), SOURCE_LIMIT)?
                    .ok_or("module: cannot read .wat")?;
                let text = core::str::from_utf8(&data).map_err(|_| "module: expected UTF-8")?;
                previous = sys.read_optional(&binary(name), BINARY_LIMIT)?;
                Input::Source(Arc::from(text))
            }
        };
        let task = Task {
            input,
            argument: req.arg,
        };
        Ok(Active {
            req,
            task,
            previous,
            ticket: None,
            progress: None,
            started: now,
        })
    }

    fn finish(
        &mut self,
        sys: &mut dyn SystemPort,
        job: &Active,
        done: Candidate,
    ) -> Result<String, String> {
        let name = &job.req.name;
        let dest = binary(name);
        match &job.task.input {
            Input::Source(text) => {
                if sys.read_optional(&source(name), SOURCE_LIMIT)?.as_deref()
                    != Some(text.as_bytes())
                    || sys.read_optional(&dest, BINARY_LIMIT)? != job.previous
                {
                    return Err("module: file changed during build".into());
                }
                let bytes = done.binary.ok_or("module: missing compiler output")?;
                if job.previous.as_deref() != Some(bytes.as_slice()) {
                    sys.write_file(&dest, &bytes)?;
                }
            }
            Input::Binary(bytes) => {
                if sys.read_optional(&dest, BINARY_LIMIT)?.as_deref() != Some(bytes.as_ref()) {
                    return Err("module: file changed during load".into());
                }
            }
            Input::Loaded(_) => {}
        }
        let output = done.output;
        if job.req.op == Op::Build {
            return Ok(format!("{dest} · {output}"));
        }
        if job.req.op == Op::Run {
            return Ok(format!("{name}({}) = {output}", job.req.arg));
        }
        let watcher = match job.req.op {
            Op::Watch => Some(job.req.arg),
            Op::Reload => self.find(name).and_then(|s| s.watcher),
            _ => None,
        };
        let generation = self.generation.saturating_add(1);
        self.generation = generation;
        let slot = Slot {
            name: name.clone(),
            program: done.program,
            generation,
            watcher,
        };
        if let Some(current) = self.slots.iter_mut().find(|s| s.name == *name) {
            *current = slot;
        } else {
            self.slots.push(slot);
        }
        let live = if watcher.is_some() { " · watch" } else { "" };
        Ok(format!("{name} v{generation}{live} · {output}"))
    }
}

impl Desktop {
    /// One event per save regardless of the number of views onto this file.
    pub(super) fn module_saved(&mut self, path: &str) {
        let Some(name) = command::saved(path) else {
            return;
        };
        let Some(arg) = self.modules.find(name).and_then(|s| s.watcher) else {
            return;
        };
        // If another save is already waiting it will read the latest contents.
        // Superseded running work can finish on the AP but cannot publish.
        self.cancel_module_work(|job| job.name == name && job.from_editor);
        let req = Request {
            owner: None,
            op: Op::Watch,
            name: name.into(),
            arg,
            from_editor: true,
        };
        if let Err(e) = self.submit_module(req) {
            self.module_message(None, Err(e), Some(path));
        }
    }

    fn submit_module(&mut self, req: Request) -> Result<(), String> {
        if self.modules.queue.len() >= MAX_JOBS {
            return Err("module: queue full".into());
        }
        self.modules.queue.push_back(req);
        self.ui.anims.mark_active();
        Ok(())
    }

    fn cancel_module_work(&mut self, remove: impl Fn(&Request) -> bool) {
        self.modules.queue.retain(|r| !remove(r));
        if self
            .modules
            .active
            .as_ref()
            .is_some_and(|job| remove(&job.req))
            && let Some(job) = self.modules.active.take()
        {
            self.clear_module_progress(job.progress);
        }
    }

    fn clear_module_progress(&mut self, key: Option<u64>) {
        if let Some(key) = key {
            self.dismiss_toast(key);
            self.notices.retain(|n| n.id != key);
        }
    }
}
