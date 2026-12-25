//! Coordinator for the GUI session. Read immutable sources on the owner
//! thread and do not perform any file I/O on a background CPU.
use super::*;

impl Desktop {
    pub(in crate::shell) fn module_command(&mut self, owner: Option<u64>, args: &str) {
        let result = self.module_action(owner, args);
        if !matches!(result, Ok(None)) {
            self.module_message(owner, result.map(Option::unwrap_or_default), None);
        }
    }

    fn module_action(&mut self, owner: Option<u64>, args: &str) -> Result<Option<String>, String> {
        if self.sign_in_active() {
            return Err("module: locked".into());
        }
        let result = match parse(args)? {
            Command::Help => command::HELP.into(),
            Command::Sample => {
                // Returning to the workshop must not reset the user's work.
                let path = source("thermo");
                if self.sys.read_optional(&path, SOURCE_LIMIT)?.is_none() {
                    self.module_action(owner, "new thermo")?;
                }
                self.open(AppKind::Editor, Some(&path));
                return Ok(None);
            }
            Command::Create(name) => {
                self.sys.mkdir(command::FOLDER)?;
                let path = source(name);
                if self.sys.read_optional(&path, SOURCE_LIMIT)?.is_some()
                    || self
                        .sys
                        .read_optional(&binary(name), BINARY_LIMIT)?
                        .is_some()
                {
                    return Err("module: name already in use".into());
                }
                // Never overwrite a user's source or a separately installed binary.
                self.sys.write_file(&path, SAMPLE)?;
                format!("{path}\nmodule edit {name}\nmodule watch {name} 20")
            }
            Command::Edit(name) => {
                let path = source(name);
                self.sys
                    .read_optional(&path, SOURCE_LIMIT)?
                    .ok_or("module: cannot open .wat")?;
                self.open(AppKind::Editor, Some(&path));
                path
            }
            Command::Submit(op, name, arg) => {
                // Saving then building in the same editor frame can enqueue
                // an automatic watch first. Publish this revision only once.
                if matches!(op, Op::Watch | Op::Reload) {
                    self.cancel_module_work(|r| r.from_editor && r.name == name);
                }
                self.submit_module(Request {
                    owner,
                    op,
                    name: name.into(),
                    arg,
                    from_editor: false,
                })?;
                return Ok(None);
            }
            Command::Stop(name) => {
                self.cancel_module_work(|job| job.name == name);
                self.modules.slots.retain(|s| s.name != name);
                format!("module {name} · stopped")
            }
            Command::Unwatch(name) => {
                self.cancel_module_work(|job| job.name == name && job.op == Op::Watch);
                if let Some(slot) = self.modules.slots.iter_mut().find(|s| s.name == name) {
                    slot.watcher = None;
                }
                format!("module {name} · watch off")
            }
            Command::Cancel => {
                self.cancel_module_work(|_| true);
                "module: cancelled".into()
            }
            Command::List => {
                let mut lines = Vec::new();
                for slot in &self.modules.slots {
                    let watch = if slot.watcher.is_some() {
                        " · watch"
                    } else {
                        ""
                    };
                    lines.push(format!("{} v{}{}", slot.name, slot.generation, watch));
                }
                if let Some(active) = self.modules.active.as_ref() {
                    lines.push(format!("{} · running", active.req.name));
                }
                for item in &self.modules.queue {
                    lines.push(format!("{} · queued", item.name));
                }
                // Expose source names even before the first build. Avoid expanding
                // arbitrary filenames from the user's folder into terminal output.
                if let Ok(entries) = self.sys.list_dir(command::FOLDER) {
                    for file in entries {
                        let Some(name) = file.name.strip_suffix(".wat") else {
                            continue;
                        };
                        if self.modules.find(name).is_none()
                            && command::saved(&source(name)).is_some()
                        {
                            lines.push(file.name);
                        }
                        if lines.len() >= 64 {
                            break;
                        }
                    }
                }
                if lines.is_empty() {
                    "module new thermo".into()
                } else {
                    lines.join("\n")
                }
            }
        };
        Ok(Some(result))
    }

    pub(super) fn module_message(
        &mut self,
        owner: Option<u64>,
        message: Result<String, String>,
        path: Option<&str>,
    ) {
        let ok = message.is_ok();
        let message = message.unwrap_or_else(|e| e);
        let mut delivered = false;
        if let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| Some(win_key(w.id, 0)) == owner && !w.closing)
            && let App::Terminal(t) = &mut w.app
        {
            for line in message.lines() {
                t.command_result(line.into(), ok);
            }
            delivered = !w.minimized;
        }
        if !delivered || self.phone.is_some() || path.is_some() {
            let lang = self.settings.language;
            let title = if ok {
                lang.text("Модули", "Modules")
            } else {
                lang.text("Ошибка модуля", "Module error")
            };
            let status = if ok { Status::Success } else { Status::Warning };
            let line = message.lines().next().unwrap_or("");
            let mut n = Notice::new(title, line, status).from_app(AppKind::Terminal);
            if let Some(path) = path {
                n = n.with_file(path);
            }
            self.notify(n);
        }
    }

    /// A queued task gets at most one scheduling attempt or resumable slice
    /// per frame. A failed AP submission never turns into a synchronous build.
    pub(in crate::shell) fn poll_modules(&mut self) {
        let mut job = match self.modules.active.take() {
            Some(job) => job,
            None => {
                let Some(req) = self.modules.queue.pop_front() else {
                    return;
                };
                let owner = req.owner;
                match self.modules.begin(req, self.sys.as_mut(), self.ui.now) {
                    Ok(job) => job,
                    Err(e) => {
                        self.module_message(owner, Err(e), None);
                        self.ui.anims.mark_active();
                        return;
                    }
                }
            }
        };
        let state = if let Some(ticket) = job.ticket.as_mut() {
            ticket.poll()
        } else {
            match self.sys.module_task(job.task.clone()) {
                ThumbnailRequest::Busy => Poll::Pending,
                ThumbnailRequest::Ready(result) => Poll::Ready(result),
                ThumbnailRequest::Pending(ticket) => {
                    job.ticket = Some(ticket);
                    Poll::Pending
                }
            }
        };
        self.ui.anims.mark_active();
        let result = match state {
            Poll::Pending if job.ticket.is_none() && self.ui.now - job.started > 10. => {
                Err(String::from("module: worker busy"))
            }
            Poll::Pending => {
                if job.progress.is_none() && self.ui.now - job.started > 0.16 {
                    let mut n = Notice::new(
                        self.settings
                            .language
                            .text("Обработка модуля", "Processing module"),
                        &job.req.name,
                        Status::Info,
                    )
                    .from_app(AppKind::Terminal);
                    n.progress = Some(0);
                    n.indeterminate = true;
                    job.progress = Some(self.next_notice);
                    self.notify(n);
                }
                self.modules.active = Some(job);
                return;
            }
            Poll::Ready(None) => Err(String::from("module: worker failed")),
            Poll::Ready(Some(Err(e))) => Err(format!("{} · {e}", job.req.name)),
            Poll::Ready(Some(Ok(done))) => self.modules.finish(self.sys.as_mut(), &job, done),
        };
        self.clear_module_progress(job.progress);
        let edit = matches!(job.req.op, Op::Build | Op::Reload | Op::Watch);
        let path = edit.then(|| source(&job.req.name));
        self.module_message(job.req.owner, result, path.as_deref());
    }
}
