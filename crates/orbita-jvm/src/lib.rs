//! A bounded, in-process Java bytecode interpreter for Orbita.
//!
//! Programs have no host handles. Input consists solely of a class file or
//! JAR snapshot and immutable string arguments. A successful run returns its
//! buffered text. Every call, allocation and branch has a finite budget.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod class;
mod code;
mod execute;
mod jar;
#[cfg(feature = "storage")]
pub mod storage;

use alloc::{string::String, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};

/// Largest supported standalone class file or main class inside a JAR.
pub const MAX_CLASS: usize = 256 * 1024;
/// Largest JAR copied into a work request.
pub const MAX_JAR: usize = 512 * 1024;
/// Maximum terminal output in bytes including line separators.
pub const MAX_OUTPUT: usize = 16 * 1024;
/// Java profile advertised by the command line.
pub const VERSION: &str = "Orbita Java · bounded class 52-65 (Java 8-21) · no JNI";

/// Explicit command-line input format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// A single class with a public static main method.
    Class,
    /// An executable ZIP32 JAR with a Main-Class attribute.
    Jar,
}

impl Format {
    /// Maximum length checked before even allocating the input snapshot.
    pub fn limit(self) -> usize {
        match self {
            Self::Class => MAX_CLASS,
            Self::Jar => MAX_JAR,
        }
    }

    /// Case-insensitive expected extension. A misnamed file still has to
    /// satisfy the full parser for the selected format.
    pub fn accepts(self, path: &str) -> bool {
        path.rsplit_once('.').is_some_and(|(_, extension)| {
            extension.eq_ignore_ascii_case(match self {
                Self::Class => "class",
                Self::Jar => "jar",
            })
        })
    }
}

/// Static errors never include a path, Java-supplied constant or argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Invalid command line or unsupported argument value.
    Arguments,
    /// Absent or non-literal file outside the current profile.
    Storage,
    /// A structural count, resource or memory allocation is too large.
    Limit,
    /// Invalid or unsupported JAR or manifest.
    Archive,
    /// Inconsistent class-file structure or instruction bounds.
    Class,
    /// Class version or format not supported by this profile.
    Version,
    /// No valid public static main(String[]) or class name mismatch.
    Main,
    /// Unsupported class feature, method or instruction.
    Unsupported,
    /// Invalid operand, reference, stack, return value or local.
    State,
    /// Array access or numeric input was invalid.
    Value,
    /// Division or remainder by zero.
    Division,
    /// The call depth, execution time budget or output limit was exhausted.
    Budget,
    /// The originating terminal cancelled execution.
    Cancelled,
}

impl Error {
    /// Safe diagnostic in the selected terminal language.
    pub fn describe(self, russian: bool) -> &'static str {
        let (ru, en) = match self {
            Self::Arguments => (
                "java файл.class [аргументы] | java -jar файл.jar [аргументы]",
                "java file.class [args] | java -jar file.jar [args]",
            ),
            Self::Storage => (
                "Выберите локальный файл в домашней папке",
                "Select a local file in your home folder",
            ),
            Self::Limit => (
                "Превышен лимит размера или памяти Java",
                "Java file or memory limit exceeded",
            ),
            Self::Archive => (
                "Недопустимый формат JAR или манифеста",
                "Invalid JAR or manifest",
            ),
            Self::Class => ("Неверный формат класса Java", "Invalid Java class file"),
            Self::Version => (
                "Поддерживаются классы Java 8–21 без preview",
                "Requires a Java 8-21 class without preview features",
            ),
            Self::Main => (
                "Требуется public static void main(String[])",
                "Expected public static void main(String[])",
            ),
            Self::Unsupported => (
                "Нужна неподдерживаемая возможность Java",
                "Unsupported Java instruction or API",
            ),
            Self::State => (
                "Неверное состояние программы Java",
                "Invalid Java runtime state",
            ),
            Self::Value => ("Некорректное число или индекс", "Invalid number or index"),
            Self::Division => ("Деление на ноль", "Integer division by zero"),
            Self::Budget => (
                "Достигнут лимит инструкций, вызовов или вывода",
                "Java execution, call or output limit reached",
            ),
            Self::Cancelled => ("Выполнение Java отменено", "Java execution cancelled"),
        };
        if russian { ru } else { en }
    }
}

type Result<T> = core::result::Result<T, Error>;

/// Completed, isolated invocation. Output is committed only after success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// Captured System.out text.
    pub text: String,
    /// Count of executed JVM instructions.
    pub instructions: u32,
}

/// Independently owned cancellation signal for a queued or running task.
#[derive(Clone)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    /// Stop accepting work at the next instruction budget checkpoint.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Immutable input safe to transfer to a background core. Cloning a task
/// to retry a busy queue shares the original bytes and signal.
#[derive(Clone)]
pub struct Task {
    source: Arc<Vec<u8>>,
    format: Format,
    args: Arc<Vec<String>>,
    signal: Cancellation,
}

impl Task {
    /// Validate input bounds without running the program.
    pub fn new(format: Format, source: Vec<u8>, args: &[String]) -> Result<Self> {
        if source.len() > format.limit() {
            return Err(Error::Limit);
        }
        if args.len() > 32
            || args
                .iter()
                .any(|s| s.len() > 512 || s.chars().any(char::is_control))
            || args.iter().map(String::len).sum::<usize>() > 4096
        {
            return Err(Error::Arguments);
        }
        Ok(Self {
            source: Arc::new(source),
            format,
            args: Arc::new(args.to_vec()),
            signal: Cancellation(Arc::new(AtomicBool::new(false))),
        })
    }

    /// A handle for the terminal to cancel this invocation without blocking.
    pub fn cancellation(&self) -> Cancellation {
        self.signal.clone()
    }

    /// Execute one background invocation under strict resource limits.
    pub fn run(self) -> Result<Output> {
        self.execute(131072)
    }

    /// A smaller execution budget for scripts and single-core machines.
    pub fn run_inline(self) -> Result<Output> {
        self.execute(16384)
    }

    fn execute(self, budget: u32) -> Result<Output> {
        self.signal.check()?;
        let main;
        let (bytes, name) = match self.format {
            Format::Class => (self.source.as_slice(), None),
            Format::Jar => {
                main = jar::load(&self.source)?;
                (main.1.as_slice(), Some(main.0.as_str()))
            }
        };
        self.signal.check()?;
        let program = class::parse(bytes, name)?;
        self.signal.check()?;
        execute::run(&program, &self.args, &self.signal, budget)
    }
}

#[cfg(test)]
mod tests;
