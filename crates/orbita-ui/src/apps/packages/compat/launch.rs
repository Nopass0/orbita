//! One program, one immutable snapshot and one explicit user decision.
//! Java archives are checked on the worker before confirmation. Neither
//! the file manager nor a second launcher request can enter main.
use super::arguments::Arguments;
use super::*;
use crate::{apps::program::Program, system::ThumbnailRequest};
use alloc::boxed::Box;
use core::task::Poll;
use orbita_compat::{DialogAnswer, Info, Task};
use orbita_jvm as java;

pub(in crate::apps::packages) fn candidate(path: &str) -> bool {
    orbita_compat::candidate(path) || java::Format::document(path).is_some()
}

pub(in crate::apps::packages) fn installer(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        ["deb", "rpm", "appimage", "msi"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

pub(in crate::apps::packages) enum Fault {
    Installer,
    Binary(orbita_compat::Error),
    Java(java::Error),
}

impl Fault {
    pub(super) fn describe(&self, lang: Language) -> String {
        let ru = lang == Language::Russian;
        match self {
            Self::Installer => String::from(lang.text(
                "Этот формат пакета пока не поддерживается",
                "This package format is not supported yet",
            )),
            Self::Binary(e) => e.diagnostic(ru),
            Self::Java(e) => String::from(e.describe(ru)),
        }
    }
}

struct Check(java::Task);
impl Program for Check {
    type Output = java::Info;
    type Error = java::Error;
    const TIMEOUT: Self::Error = Self::Error::Budget;
    const FAILED: Self::Error = Self::Error::State;
    fn schedule(
        &self,
        sys: &mut dyn SystemPort,
    ) -> ThumbnailRequest<Result<Self::Output, Self::Error>> {
        sys.java_review(self.0.clone())
    }
    fn cancel(&self) {
        self.0.cancellation().cancel()
    }
}

pub(in crate::apps::packages) struct Inspection {
    name: String,
    task: java::Task,
    work: Execution<Check>,
}

#[derive(Clone)]
pub(in crate::apps::packages) enum Reviewed {
    Binary {
        task: Task,
        info: Info,
        show_imports: bool,
        portable: Option<alloc::sync::Arc<orbita_compat::Portable>>,
        input: Option<Box<input::Binding>>,
        arguments: Box<Arguments>,
    },
    Java {
        task: java::Task,
        name: String,
        info: java::Info,
        arguments: Box<Arguments>,
    },
}

enum Worker {
    Binary(Execution<Task>, Option<Task>),
    Java(Execution<java::Task>),
}

pub(in crate::apps::packages) struct Invocation {
    work: Worker,
    name: String,
    format: &'static str,
    review: Option<Box<Reviewed>>,
}

/// One suspended question. The foreground window owns its ordinal.
/// No worker is held while the user reads the question.
pub(in crate::apps::packages) struct Prompt {
    pub(super) message: orbita_compat::Message,
    pub(super) turn: u16,
    pub(super) flow: prompt::Flow,
    pub(super) task: Task,
    review: Option<Box<Reviewed>>,
    format: &'static str,
}

pub(in crate::apps::packages) enum Panel {
    Read(String),
    Checking(Inspection),
    Review(Reviewed),
    Confirm(Reviewed),
    Input(Box<input::Picker>),
    Running(Invocation),
    Prompt(Box<Prompt>),
    Done(output::Transcript),
    Failed(Fault),
}

fn size(n: usize, l: Language) -> String {
    let (scale, unit) = if n >= 1024 * 1024 {
        (1024 * 1024, l.text("МиБ", "MiB"))
    } else if n >= 1024 {
        (1024, l.text("КиБ", "KiB"))
    } else {
        return format!("{n} {}", l.text("Б", "B"));
    };
    let tenths = (n * 10 + scale / 2) / scale;
    if tenths % 10 == 0 {
        format!("{} {unit}", tenths / 10)
    } else {
        format!("{}{}{} {unit}", tenths / 10, l.text(",", "."), tenths % 10)
    }
}

impl Reviewed {
    fn badge(&self) -> &'static str {
        match self {
            Self::Binary { info, .. } => match info.platform {
                orbita_compat::Platform::Linux => "Linux",
                orbita_compat::Platform::Windows => "Windows",
            },
            Self::Java { .. } => "JVM",
        }
    }

    pub(super) fn name(&self) -> &str {
        match self {
            Self::Binary { task, .. } => task.name(),
            Self::Java { name, .. } => name,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Binary { info, .. } => info.title(),
            Self::Java { info, .. } => match info.format {
                java::Format::Class => "Java · Class",
                java::Format::Jar => "Java · JAR",
            },
        }
    }

    pub(super) fn imports(&self) -> &[&'static str] {
        match self {
            Self::Binary { info, .. } => &info.imports,
            Self::Java { .. } => &[],
        }
    }

    pub(super) fn field(&self, field: usize, l: Language) -> (&'static str, String) {
        match (field, self) {
            (0, Self::Binary { info, .. }) => {
                let arch = if info.bits == 32 { "x86" } else { "x64" };
                (l.text("Формат", "Format"), format!("{} · {arch}", self.title()))
            }
            (0, _) => (l.text("Формат", "Format"), String::from(self.title())),
            (1, program) => {
                let bytes = match program {
                    Self::Binary { info, .. } => info.size,
                    Self::Java { info, .. } => info.size,
                };
                (l.text("Файл", "File"), size(bytes, l))
            }
            (2, Self::Binary { info, .. }) => (l.text("Память", "Memory"), size(info.mapped, l)),
            (2, Self::Java { info, .. }) => (
                l.text("Классы", "Classes"),
                format!(
                    "{}  ·  {} {}",
                    info.classes,
                    l.text("Методы", "Methods"),
                    info.methods
                ),
            ),
            (_, Self::Java { info, .. }) => (l.text("Запуск", "Main"), info.main_class.clone()),
            (_, Self::Binary { info, .. }) => (
                l.text("Интерфейс", "Interface"),
                String::from(info.interface),
            ),
        }
    }

    pub(super) fn arguments(&mut self) -> &mut Arguments {
        match self {
            Self::Binary { arguments, .. } | Self::Java { arguments, .. } => arguments,
        }
    }

    pub(in crate::apps::packages) fn start(&self, sys: &mut dyn SystemPort) -> Option<Panel> {
        let work = match self {
            Self::Binary {
                task,
                info,
                arguments,
                input,
                ..
            } => {
                let task = task.with_arguments(arguments.values()?).ok()?;
                let window = info.requires_window();
                let task = match (window, input) {
                    (true, Some(binding)) => binding.attach_window(task, sys),
                    (true, None) => task.with_window(),
                    (false, Some(binding)) => binding.attach(task, sys),
                    (false, None) => Ok(task),
                };
                let task = match task {
                    Ok(task) => task,
                    Err(error) => return Some(Panel::unavailable(error)),
                };
                if window {
                    Worker::Binary(Execution::new(task.clone()), Some(task))
                } else {
                    Worker::Binary(Execution::new(task), None)
                }
            }
            Self::Java {
                task, arguments, ..
            } => Worker::Java(Execution::new(
                task.with_arguments(arguments.values()?).ok()?,
            )),
        };
        Some(Panel::Running(Invocation {
            work,
            name: String::from(self.name()),
            format: self.title(),
            review: Some(Box::new(self.without_input())),
        }))
    }
}

impl Panel {
    pub(in crate::apps::packages) fn badge(&self) -> &'static str {
        match self {
            Self::Read(path) if java::Format::document(path).is_some() => "JVM",
            Self::Checking(_) | Self::Failed(Fault::Java(_)) => "JVM",
            Self::Review(program) | Self::Confirm(program) => program.badge(),
            // The path can now refer to another file. Keep the badge from
            // the same immutable review that was submitted to the worker.
            Self::Input(picker) => picker.program().badge(),
            Self::Running(job) => job.review.as_deref().map_or("Orbita", Reviewed::badge),
            Self::Prompt(_) => "Windows",
            Self::Done(result) => result.review.as_deref().map_or("Orbita", Reviewed::badge),
            Self::Failed(Fault::Installer) => "Orbita",
            _ => "x86 / x64",
        }
    }

    /// A foreground button choice continues the original task exactly
    /// once. No file is reopened, and no program text becomes an action.
    pub(in crate::apps::packages) fn answer(&mut self, choice: DialogAnswer) -> Option<Self> {
        let Self::Prompt(prompt) = self else {
            return None;
        };
        if let Err(e) = prompt.task.answer(choice) {
            // A delayed answer must leave the current question visible.
            if e == orbita_compat::Error::Arguments {
                return None;
            }
            return Some(Self::Failed(Fault::Binary(e)));
        }
        Some(Self::Running(Invocation {
            work: Worker::Binary(
                Execution::new(prompt.task.clone()),
                Some(prompt.task.clone()),
            ),
            name: String::from(prompt.task.name()),
            format: prompt.format,
            review: prompt.review.take(),
        }))
    }

    fn read(path: &str, sys: &mut dyn SystemPort) -> Result<Self, Fault> {
        if installer(path) {
            return Err(Fault::Installer);
        }
        if let Some(format) = java::Format::document(path) {
            let task = sys.java_snapshot(format, path).map_err(Fault::Java)?;
            let name = String::from(path.rsplit('/').next().unwrap_or(""));
            return Ok(Self::Checking(Inspection {
                work: Execution::new(Check(task.clone())),
                task,
                name,
            }));
        }
        let stamp = sys.share_snapshot(path);
        let reviewed = sys.compat_review(path).map_err(Fault::Binary)?;
        let document = reviewed.info.accepts_window_document();
        let input = if document || !reviewed.info.requires_window() {
            input::Binding::capture(sys, path, stamp, document)
        } else {
            None
        };
        Ok(Self::Review(Reviewed::Binary {
            task: reviewed.task,
            info: reviewed.info,
            show_imports: false,
            portable: reviewed.portable,
            input,
            arguments: Default::default(),
        }))
    }

    pub(in crate::apps::packages) fn poll(
        &mut self,
        sys: &mut dyn SystemPort,
        now: f64,
    ) -> Poll<Self> {
        match self {
            Self::Read(path) => Poll::Ready(Self::read(path, sys).unwrap_or_else(Self::Failed)),
            Self::Checking(check) => check.work.poll(sys, now).map(|result| match result {
                Ok(info) => Self::Review(Reviewed::Java {
                    task: check.task.clone(),
                    name: core::mem::take(&mut check.name),
                    arguments: Default::default(),
                    info,
                }),
                Err(e) => Self::Failed(Fault::Java(e)),
            }),
            Self::Running(job) => {
                let reply = match &mut job.work {
                    Worker::Binary(work, bound) => match work.poll(sys, now) {
                        Poll::Ready(Err(orbita_compat::Error::AwaitingUser)) => {
                            let Some(task) = bound.take() else {
                                return Poll::Ready(Self::Failed(Fault::Binary(
                                    orbita_compat::Error::Service,
                                )));
                            };
                            let question = match task.message_with_turn() {
                                Ok((message, turn)) => Self::Prompt(Box::new(Prompt {
                                    message,
                                    turn,
                                    flow: Default::default(),
                                    task,
                                    review: job.review.take(),
                                    format: job.format,
                                })),
                                Err(e) => Self::Failed(Fault::Binary(e)),
                            };
                            return Poll::Ready(question);
                        }
                        result => result.map_err(Fault::Binary),
                    },
                    Worker::Java(work) => work
                        .poll(sys, now)
                        .map_ok(|out| Output::plain(out.text, String::new(), 0, out.instructions))
                        .map_err(Fault::Java),
                };
                reply.map(|result| match result {
                    Ok(out) => Self::Done(output::Transcript::new(
                        core::mem::take(&mut job.name),
                        job.format,
                        out,
                        job.review.take(),
                    )),
                    Err(e) => Self::Failed(e),
                })
            }
            _ => Poll::Pending,
        }
    }
}
