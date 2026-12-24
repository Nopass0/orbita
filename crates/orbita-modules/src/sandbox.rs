//! A compiled extension contains no mutable per-call state. Fresh stores
//! keep failed calls from corrupting the next one and retire all memory
//! when a user changes accounts or cancels a job.

use super::{Error, Poll, Vm, Work, engine, store};
use alloc::string::String;
use wasmi::{Instance, Linker, Memory, Module, TypedFunc};
use wasmparser::{Parser, Payload};

/// Upper limit for a single uncompressed extension binary, including data.
pub const BINARY_LIMIT: usize = 32 * 1024;
const MESSAGE: usize = 384;
const QUANTUM: u64 = 32 * 1024;
const FUEL: u64 = 32 * QUANTUM;

/// A fully validated, isolated extension. The caller decides when to
/// publish it. Calling it never gives access to the shell or its files.
#[derive(Debug, Clone)]
pub struct Program {
    module: Module,
}

/// Successful extension output. Text is untrusted plain Unicode.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Output {
    /// The signed result from `run`.
    pub value: i32,
    /// Up to 384 UTF-8 bytes returned by the optional `text` entry point.
    pub text: String,
}

// Limit structural amplification before passing untrusted code to the
// validator and interpreter. In particular a tiny locals declaration can
// otherwise specify a huge value stack. This is a deliberately small ABI.
fn preflight(bytes: &[u8]) -> Result<(), Error> {
    if bytes.is_empty() || bytes.len() > BINARY_LIMIT {
        return Err(Error::Limit);
    }
    let mut total = 0u32;
    for section in Parser::new(0).parse_all(bytes) {
        match section.map_err(|_| Error::Invalid)? {
            Payload::StartSection { .. }
            | Payload::TagSection(_)
            | Payload::TableSection(_)
            | Payload::ElementSection(_) => return Err(Error::Invalid),
            Payload::ImportSection(s) if s.count() != 0 => return Err(Error::Invalid),
            Payload::TypeSection(s) if s.count() > 128 => return Err(Error::Limit),
            Payload::GlobalSection(s) if s.count() > 64 => return Err(Error::Limit),
            Payload::FunctionSection(s) if s.count() > 128 => return Err(Error::Limit),
            Payload::ExportSection(s) if s.count() > 24 => return Err(Error::Limit),
            Payload::DataSection(s) if s.count() > 128 => return Err(Error::Limit),
            Payload::MemorySection(s) => {
                if s.count() > 1 {
                    return Err(Error::Limit);
                }
                for entry in s {
                    let mem = entry.map_err(|_| Error::Invalid)?;
                    if mem.initial > 1
                        || mem.maximum.is_some_and(|n| n > 1)
                        || mem.memory64
                        || mem.shared
                        || mem.page_size_log2.is_some()
                    {
                        return Err(Error::Limit);
                    }
                }
            }
            Payload::CodeSectionEntry(func) => {
                if func.range().len() > 8192 {
                    return Err(Error::Limit);
                }
                for group in func.get_locals_reader().map_err(|_| Error::Invalid)? {
                    let (count, _) = group.map_err(|_| Error::Invalid)?;
                    total = total.saturating_add(count);
                    if total > 4096 || count > 512 {
                        return Err(Error::Limit);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

impl Program {
    /// Validate untrusted bytes and the export signatures. No guest code
    /// runs during this operation, including any attempted start function.
    pub fn load(bytes: &[u8]) -> Result<Self, Error> {
        preflight(bytes)?;
        let engine = engine(false);
        let module = Module::new(&engine, bytes).map_err(|_| Error::Invalid)?;
        if module.imports().len() != 0 {
            return Err(Error::Invalid);
        }
        let program = Self { module };
        program.begin(0)?;
        Ok(program)
    }

    /// Begin a fresh, fuel-limited invocation. Dropping it cancels the job.
    pub fn begin(&self, input: i32) -> Result<Call, Error> {
        let engine = self.module.engine();
        let mut vm = store(engine, false);
        vm.set_fuel(QUANTUM).map_err(|_| Error::Limit)?;
        let instance = Linker::new(engine)
            .instantiate_and_start(&mut vm, &self.module)
            .map_err(|_| Error::Invalid)?;
        let function = instance
            .get_typed_func::<i32, i32>(&vm, "run")
            .map_err(|_| Error::Interface)?;
        let text = Text::optional(&instance, &vm)?;
        Ok(Call {
            vm,
            run: Work::new(function, input, FUEL),
            text,
        })
    }
}

struct Text {
    getter: TypedFunc<(), i64>,
    memory: Memory,
}

impl Text {
    fn optional(i: &Instance, vm: &Vm) -> Result<Option<Self>, Error> {
        if i.get_export(vm, "text").is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            getter: i.get_typed_func(vm, "text").map_err(|_| Error::Interface)?,
            memory: i.get_memory(vm, "memory").ok_or(Error::Interface)?,
        }))
    }

    fn read(self, vm: &mut Vm) -> Result<String, Error> {
        vm.set_fuel(QUANTUM).map_err(|_| Error::Trap)?;
        let location = self.getter.call(&mut *vm, ()).map_err(|_| Error::Trap)? as u64;
        let offset = location as u32 as usize;
        let len = (location >> 32) as usize;
        if len > MESSAGE {
            return Err(Error::Limit);
        }
        let data = self
            .memory
            .data(vm)
            .get(offset..offset.saturating_add(len))
            .ok_or(Error::Trap)?;
        let text = core::str::from_utf8(data).map_err(|_| Error::Trap)?;
        if text.chars().any(forbidden) {
            return Err(Error::Invalid);
        }
        Ok(String::from(text))
    }
}

fn forbidden(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A resumable invocation. The result is available exactly once.
pub struct Call {
    vm: Vm,
    run: Work<i32>,
    text: Option<Text>,
}

impl Call {
    /// Execute one bounded slice. At most 32 polls can be required.
    pub fn step(&mut self) -> Poll<Result<Output, Error>> {
        let value = match self.run.step(&mut self.vm, QUANTUM)? {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(value) => value,
        };
        let text = self
            .text
            .take()
            .map(|t| t.read(&mut self.vm))
            .transpose()?
            .unwrap_or_default();
        Poll::Ready(Ok(Output { value, text }))
    }
}
