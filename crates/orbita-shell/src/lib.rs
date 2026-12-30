#![no_std]

//! Orbita shell: parser and interactive command runtime.
//!
//! This crate provides:
//!
//! - [`ShellParser`] — a real tokenizer/parser for shell scripts
//!   (quotes, escapes, `;` sequences, `|` pipelines, `<`/`>`/`>>`
//!   redirections, `VAR=value` assignments, `$VAR` expansion).
//! - `ShellRuntime` (default feature `runtime`) — execution of parsed scripts against an
//!   in-memory volume (`MemoryVolume` in orbita-fs) with a growing
//!   builtin command set, plus the real package manager (`pkg`).
//!
//! The unused `builtin`/`session`/`tty` contract sketches were removed;
//! dispatch lives in the `runtime` module and the kernel wires the terminal directly.

extern crate alloc;

mod command;
mod parser;
#[cfg(feature = "runtime")]
mod runtime;

pub use command::{
    CommandArg, CommandLine, CommandName, CommandPipeline, CommandWord, Connector, ParsedCommand,
    RedirectKind, RedirectSpec, ShellAssignment, ShellCommandError, ShellScript, SimpleCommand,
};
#[cfg(feature = "runtime")]
pub mod arith;
#[cfg(feature = "runtime")]
pub mod design;
#[cfg(feature = "runtime")]
pub mod interp;
#[cfg(feature = "runtime")]
pub mod manual;
#[cfg(feature = "runtime")]
pub mod table;
pub mod serial;
pub use parser::{ParseError, ShellParser};
#[cfg(feature = "runtime")]
#[doc(inline)]
pub use runtime::{Question, TerminalInput};
#[cfg(feature = "runtime")]
pub use runtime::{WindowRead, WindowSource, WindowTurn, ConsoleOutput, FetchCommand, interactive_install, interactive_compat, interactive_compat_job, interactive_java, ManualRemoval, NoopShellHost, ServerCommand, VpnCommand, ShellEnvironment, ShellHost, ShellOutput, ShellRuntime, ShellSystemInfo, builtin_command_names};
