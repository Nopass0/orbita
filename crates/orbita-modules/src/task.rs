//! One immutable request for a background worker. Each step owns exactly
//! one sandbox. Dropping a job never changes the active module registry.
use super::{Assembler, Call, Error, Output, Poll, Program};
use alloc::{boxed::Box, sync::Arc, vec::Vec};

/// An input snapshot. Cloning it does not clone source bytes or code.
#[derive(Clone)]
pub enum Input {
    /// Compile the source, validate the resulting module and make a trial call.
    Source(Arc<str>),
    /// Validate an existing module and make a trial call.
    Binary(Arc<[u8]>),
    /// Invoke already validated code in a fresh store.
    Loaded(Program),
}

/// An immutable build or invocation submitted to a worker.
#[derive(Clone)]
pub struct Task {
    /// Immutable input owned by the current user session.
    pub input: Input,
    /// Signed argument passed to `run`.
    pub argument: i32,
}

/// Successful result. Only the caller can persist or publish the candidate.
pub struct Candidate {
    /// Program ready for future calls. No mutable guest state is shared.
    pub program: Program,
    /// Newly assembled binary, present only for a source request.
    pub binary: Option<Vec<u8>>,
    /// Validated return value and optional text from the trial invocation.
    pub output: Output,
}

enum State {
    Start(Input),
    Assemble(Box<Assembler>),
    Load(Vec<u8>),
    Invoke(Program, Box<Call>, Option<Vec<u8>>),
    Finished,
}

/// A resumable task suitable for polling in an event loop on a single CPU.
pub struct Job {
    state: State,
    argument: i32,
}

impl Task {
    /// Create a resumable job without allocating or invoking the compiler.
    pub fn begin(self) -> Job {
        Job {
            state: State::Start(self.input),
            argument: self.argument,
        }
    }

    /// Finish a task on a dedicated worker. The caller retains ownership
    /// of all filesystem and session actions. This is a bounded computation.
    pub fn execute(self) -> Result<Candidate, Error> {
        let mut job = self.begin();
        loop {
            if let Poll::Ready(result) = job.step() {
                return result;
            }
        }
    }
}

impl Job {
    /// Advance the active stage by one quantum. No busy wait or I/O.
    pub fn step(&mut self) -> Poll<Result<Candidate, Error>> {
        let invoke = |p: Program, bytes| {
            let call = p.begin(self.argument)?;
            Ok::<_, Error>(State::Invoke(p, Box::new(call), bytes))
        };
        self.state = match core::mem::replace(&mut self.state, State::Finished) {
            State::Start(Input::Source(text)) => {
                State::Assemble(Box::new(Assembler::start(&text)?))
            }
            State::Start(Input::Binary(bytes)) => invoke(Program::load(&bytes)?, None)?,
            State::Start(Input::Loaded(p)) => invoke(p, None)?,
            State::Assemble(mut compiler) => match compiler.step()? {
                Poll::Pending => State::Assemble(compiler),
                Poll::Ready(bytes) => State::Load(bytes),
            },
            State::Load(bytes) => invoke(Program::load(&bytes)?, Some(bytes))?,
            State::Invoke(program, mut call, binary) => match call.step()? {
                Poll::Pending => State::Invoke(program, call, binary),
                Poll::Ready(output) => {
                    return Poll::Ready(Ok(Candidate {
                        program,
                        binary,
                        output,
                    }));
                }
            },
            State::Finished => return Poll::Ready(Err(Error::Finished)),
        };
        Poll::Pending
    }
}
