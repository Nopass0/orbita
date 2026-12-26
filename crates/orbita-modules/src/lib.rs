//! Orbita extension ABI 1. No native imports, automatic entry points,
//! shared memories, filesystem or network. An untrusted extension receives
//! a signed 32-bit value and returns a signed result plus optional UTF-8.
//! Compilation and evaluation yield when their per-frame fuel runs out.
//! A successful candidate can be swapped into a running shell only after
//! its first complete call. Keep the previous program on any error.
#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

extern crate alloc;

mod assemble;
mod sandbox;
mod task;
pub use assemble::{Assembler, SOURCE_LIMIT};
pub use sandbox::{BINARY_LIMIT, Call, Output, Program};
pub use task::{Candidate, Input, Job, Task};

use alloc::string::String;
use core::fmt;
use wasmi::{
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder, TypedFunc, TypedResumableCall,
    TypedResumableCallOutOfFuel, WasmResults,
};

/// Folder shared by the editor, shell and module loader for this profile.
pub const FOLDER: &str = "/home/user/Modules";

/// A module identifier denotes one literal filename in the profile.
/// Reject ambiguous paths before combining the name and extension.
pub fn identifier(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Recognize a literal module source. A similarly named file in any
/// other folder is just a document and cannot activate a watch.
pub fn source_name(path: &str) -> Option<&str> {
    path.strip_prefix(FOLDER)?
        .strip_prefix('/')?
        .strip_suffix(".wat")
        .filter(|n| identifier(n))
}

impl fmt::Display for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.value)?;
        if !self.text.is_empty() {
            write!(f, " {}", self.text)?;
        }
        Ok(())
    }
}

/// Execute one small, already compiled program in a script or pipe.
/// This never invokes the assembler, retries a long call, or publishes
/// the temporary program into the interactive session.
pub fn evaluate_binary(bytes: &[u8], input: i32) -> Result<Output, Error> {
    match Program::load(bytes)?.begin(input)?.step() {
        Poll::Ready(output) => output,
        Poll::Pending => Err(Error::Timeout),
    }
}

/// Failures reported to the owning editor or terminal, without exposing
/// host paths or converting extension output to a shell command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// The bundled toolchain could not be initialized.
    Compiler,
    /// Empty input or a source, module, or ABI item above its limit.
    Limit,
    /// The text assembler diagnosed malformed WAT.
    Source(String),
    /// Malformed WebAssembly or forbidden capabilities.
    Invalid,
    /// Missing or mistyped ABI export.
    Interface,
    /// A function trapped or its return value points outside memory.
    Trap,
    /// An operation exhausted its total execution allowance.
    Timeout,
    /// A job has already reported its final result.
    Finished,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Compiler => "WAT toolchain unavailable",
            Self::Limit => "extension resource limit",
            Self::Source(message) => return f.write_str(message),
            Self::Invalid => "invalid or unsupported WebAssembly",
            Self::Interface => "expected run(i32) -> i32 and optional text() -> i64",
            Self::Trap => "extension stopped",
            Self::Timeout => "extension budget exhausted",
            Self::Finished => "job already completed",
        })
    }
}

fn engine(compiler: bool) -> Engine {
    let mut cfg = Config::default();
    cfg.consume_fuel(true)
        .allow_start_fn(false)
        .ignore_custom_sections(true)
        .wasm_multi_memory(false)
        .wasm_custom_page_sizes(false)
        .set_max_recursion_depth(if compiler { 512 } else { 64 })
        .set_max_stack_height(if compiler { 1024 * 1024 } else { 32 * 1024 })
        .set_max_cached_stacks(1);
    if !compiler {
        cfg.wasm_reference_types(false)
            .wasm_tail_call(false)
            .wasm_multi_value(false)
            .wasm_extended_const(false)
            .enforced_limits(wasmi::EnforcedLimits::strict());
    }
    Engine::new(&cfg)
}

type Vm = Store<StoreLimits>;
fn store(engine: &Engine, compiler: bool) -> Vm {
    let limits = StoreLimitsBuilder::new()
        .instances(1)
        .memories(1)
        .memory_size(if compiler { 8 << 20 } else { 1 << 16 })
        .tables(usize::from(compiler))
        .table_elements(if compiler { 4096 } else { 0 })
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(engine, limits);
    store.limiter(|limits| limits);
    store
}

// WASM instructions that operate on many bytes can consume an entire
// slice. Include the first slice in the same fixed upper bound as resumes.
// A caller cannot get an unlimited budget by repeatedly polling.
struct Work<T: WasmResults> {
    function: TypedFunc<i32, T>,
    input: i32,
    pending: Option<TypedResumableCallOutOfFuel<T>>,
    left: u64,
}

use core::task::Poll;
impl<T: WasmResults> Work<T> {
    fn new(function: TypedFunc<i32, T>, input: i32, fuel: u64) -> Self {
        Self {
            function,
            input,
            pending: None,
            left: fuel,
        }
    }

    fn step(&mut self, store: &mut Vm, quantum: u64) -> Poll<Result<T, Error>> {
        if self.left == 0 {
            return Poll::Ready(Err(Error::Finished));
        }
        // A single bulk-memory operation or first translation can cost
        // more than an ordinary slice. Avoid repeatedly yielding on the
        // exact same instruction without increasing the total allowance.
        let needed = self.pending.as_ref().map_or(0, |call| call.required_fuel());
        let slice = quantum.max(needed).min(self.left);
        let left = self.left - slice;
        self.left = 0;
        store.set_fuel(slice).map_err(|_| Error::Trap)?;
        let call = match self.pending.take() {
            Some(call) => call.resume(store),
            None => self.function.call_resumable(store, self.input),
        }
        .map_err(|_| Error::Trap)?;
        match call {
            TypedResumableCall::Finished(value) => Poll::Ready(Ok(value)),
            TypedResumableCall::OutOfFuel(call) if left > 0 => {
                self.left = left;
                self.pending = Some(call);
                Poll::Pending
            }
            TypedResumableCall::OutOfFuel(_) => Poll::Ready(Err(Error::Timeout)),
            TypedResumableCall::HostTrap(_) => Poll::Ready(Err(Error::Trap)),
        }
    }
}
