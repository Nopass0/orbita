//! A Rust WAT compiler compiled to the same sandbox's instruction set.
//! Its own memory ceiling and execution budget are independent of the
//! program being assembled. The compiler is never given a host import.

use super::{BINARY_LIMIT, Error, Poll, Vm, Work, engine, store};
use alloc::{string::String, vec::Vec};
use spin::Once;
use wasmi::{Linker, Memory, Module};

/// Maximum UTF-8 length of one WAT source file.
pub const SOURCE_LIMIT: usize = 32 * 1024;
const QUANTUM: u64 = 128 * 1024;
const FUEL: u64 = 1024 * QUANTUM;

fn compiler() -> Result<&'static Module, Error> {
    static MODULE: Once<Option<Module>> = Once::new();
    MODULE
        .call_once(|| {
            let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
                include_bytes!("../compiler/watc.wasm.zlib"),
                2 * 1024 * 1024,
            )
            .ok()?;
            let engine = engine(true);
            let module = Module::new(&engine, bytes.as_slice()).ok()?;
            if module.imports().len() != 0 {
                return None;
            }
            Some(module)
        })
        .as_ref()
        .ok_or(Error::Compiler)
}

/// A single bounded assembly. Compiled WAT can still contain malformed
/// instructions and forbidden imports. Pass the bytes through `Program::load`
/// before writing an output file or publishing a replacement.
pub struct Assembler {
    vm: Vm,
    memory: Memory,
    compile: Work<i64>,
}

impl Assembler {
    /// Copy a source into a fresh isolated compiler instance.
    pub fn start(source: &str) -> Result<Self, Error> {
        if source.is_empty() || source.len() > SOURCE_LIMIT {
            return Err(Error::Limit);
        }
        let module = compiler()?;
        let mut vm = store(module.engine(), true);
        vm.set_fuel(2 * 1024 * 1024).map_err(|_| Error::Compiler)?;
        let i = Linker::new(module.engine())
            .instantiate_and_start(&mut vm, module)
            .map_err(|_| Error::Compiler)?;
        let memory = i.get_memory(&vm, "memory").ok_or(Error::Compiler)?;
        let input = i
            .get_typed_func::<(), i32>(&vm, "input")
            .map_err(|_| Error::Compiler)?
            .call(&mut vm, ())
            .map_err(|_| Error::Compiler)? as u32 as usize;
        memory
            .write(&mut vm, input, source.as_bytes())
            .map_err(|_| Error::Compiler)?;
        let function = i
            .get_typed_func::<i32, i64>(&vm, "assemble")
            .map_err(|_| Error::Compiler)?;
        Ok(Self {
            vm,
            memory,
            compile: Work::new(function, source.len() as i32, FUEL),
        })
    }

    /// Advance one compiler slice. No I/O is performed.
    pub fn step(&mut self) -> Poll<Result<Vec<u8>, Error>> {
        let value = match self.compile.step(&mut self.vm, QUANTUM)? {
            Poll::Ready(value) => value as u64,
            Poll::Pending => return Poll::Pending,
        };
        let ptr = value as u32 as usize;
        let len = ((value >> 32) & 0x7fffffff) as usize;
        let failed = value >> 63 != 0;
        if !failed && (len == 0 || len > BINARY_LIMIT) {
            return Poll::Ready(Err(Error::Limit));
        }
        let data = self
            .memory
            .data(&self.vm)
            .get(ptr..ptr.saturating_add(len))
            .ok_or(Error::Compiler)?;
        if failed {
            let message = String::from_utf8_lossy(&data[..data.len().min(1024)])
                .chars()
                .map(|ch| {
                    if ch.is_control() && ch != '\n' {
                        ' '
                    } else {
                        ch
                    }
                })
                .collect();
            return Poll::Ready(Err(Error::Source(message)));
        }
        Poll::Ready(Ok(data.to_vec()))
    }
}
