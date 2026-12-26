//! One-shot handoff for a large, admitted external classic script. Only
//! UTF-8 source crosses into Wasm. Bytecode stays in the compiler's realm.
use super::{
    BASE_SOURCE_BYTES, Caller, DOM_FUEL, Error, Host, Mode, PARSE_FUEL_PER_BYTE, Poll, Realm,
    SCRIPT_FUEL, String,
};

/// Maximum UTF-8 length of one external classic script.
pub const BUNDLE_BYTES: usize = 2 * 1024 * 1024;
/// Keep smaller scripts on the existing single-call path.
pub const BUNDLE_THRESHOLD: usize = 256 * 1024;
const COMPILE: i32 = 6;
pub(super) const EXECUTE: i32 = 7;
pub(super) const READY: i32 = 2;

pub(super) struct Budget {
    combined: u64,
    normal: u64,
}

impl Budget {
    fn new(bytes: usize, normal: u64) -> Self {
        let source = bytes.saturating_sub(BASE_SOURCE_BYTES) as u64 * PARSE_FUEL_PER_BYTE;
        Self {
            combined: normal.max(source + SCRIPT_FUEL),
            normal,
        }
    }

    // Keep the existing per-byte cost including a small reserve for
    // execution. Extra source credit can never fund an arbitrary loop,
    // a later module, the promise queue or a second call to the compiler.
    pub(super) fn execution(self, left: u64) -> u64 {
        (left + SCRIPT_FUEL).min(self.normal).min(DOM_FUEL)
    }
}

pub(super) fn receive(mut c: Caller<Host>, ptr: i32, n: i32) -> i32 {
    let Some(text) = c.data_mut().bundle.take() else {
        return -1;
    };
    let Some(memory) = c.get_export("memory").and_then(|m| m.into_memory()) else {
        return -1;
    };
    if n as usize != text.len() || memory.write(&mut c, ptr as usize, text.as_bytes()).is_err() {
        return -1;
    }
    n
}

impl Realm {
    /// Stage an external classic script admitted by the browser. Only this
    /// entry point accepts a source larger than the ordinary DOM mailbox.
    /// [Self::resume] continues the same compilation or executes its result.
    pub fn start_bundle(
        &mut self,
        text: String,
        unix_ms: u64,
        source: u16,
    ) -> Poll<Result<String, Error>> {
        if text.len() <= BUNDLE_THRESHOLD {
            return self.start_source(&text, Mode::Script, unix_ms, source);
        }
        if self.stopped {
            return Poll::Ready(Err(Error::Stopped));
        }
        if self.suspended() {
            return Poll::Ready(Err(Error::Busy));
        }
        let len = text.len();
        if len > BUNDLE_BYTES {
            return Poll::Ready(Err(Error::Input));
        }
        let id = self.begin(&text, Mode::Script, source);
        let budget = Budget::new(len, self.remaining);
        self.remaining = budget.combined - SCRIPT_FUEL;
        self.compilation = Some(budget);
        self.store.data_mut().bundle = Some(text);
        self.step(Some((len as i32, COMPILE | id)), unix_ms)
    }

    /// True only during compilation, never while guest JavaScript executes.
    pub fn compiling_bundle(&self) -> bool {
        self.compilation.is_some() && self.suspended()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MESSAGE_BYTES, SEED_BYTES};
    const TIME: u64 = 1700000000000;

    fn finish(ctx: &mut Realm, mut step: Poll<Result<String, Error>>) -> Result<String, Error> {
        loop {
            match step {
                Poll::Ready(r) => return r,
                Poll::Pending => step = ctx.resume(TIME),
            }
        }
    }

    #[test]
    fn a_large_source_compiles_once_then_runs_without_exposing_the_compiler() {
        let mut ctx = Realm::new([1; SEED_BYTES]).unwrap();
        let tail = "';globalThis.started=(globalThis.started||0)+1; Promise.resolve(name.length).then(n=>globalThis.size=n);";
        let mut code = String::from("const name='");
        let count = 1_809_726 - code.len() - tail.len();
        code.push_str(&"x".repeat(count));
        code.push_str(tail);
        let mut step = ctx.start_bundle(code, TIME, 0);
        let mut calls = 0;
        while ctx.compiling_bundle() {
            assert!(step.is_pending());
            assert_eq!(
                ctx.start("1", Mode::Value, TIME),
                Poll::Ready(Err(Error::Busy))
            );
            step = ctx.resume(TIME);
            calls += 1;
        }
        assert!(calls > 1 && step.is_pending());
        assert!(ctx.store.data().bundle.is_none());
        assert!(ctx.remaining <= DOM_FUEL);
        assert_eq!(
            ctx.start_bundle(String::from("2"), TIME, 0),
            Poll::Ready(Err(Error::Busy))
        );
        assert_eq!(finish(&mut ctx, step).unwrap(), "");
        let result = ctx.start(
            "[started,size,typeof read_bundle].join()",
            Mode::Value,
            TIME,
        );
        assert_eq!(
            finish(&mut ctx, result).unwrap(),
            alloc::format!("1,{count},undefined")
        );
    }

    #[test]
    fn ordinary_mailboxes_and_errors_stay_isolated_from_large_source_input() {
        let mut ctx = Realm::new([2; SEED_BYTES]).unwrap();
        assert_eq!(
            ctx.start_bundle(" ".repeat(BUNDLE_BYTES + 1), TIME, 0),
            Poll::Ready(Err(Error::Input))
        );
        for mode in [Mode::Script, Mode::Module, Mode::Message, Mode::Value] {
            assert_eq!(
                ctx.start(&" ".repeat(MESSAGE_BYTES + 1), mode, TIME),
                Poll::Ready(Err(Error::Input))
            );
        }
        let code = alloc::format!(
            "/*{}*/ globalThis.happened=1; function (",
            "x".repeat(MESSAGE_BYTES)
        );
        let step = ctx.start_bundle(code, TIME, 0);
        assert!(
            matches!(finish(&mut ctx,step),Err(Error::Exception(ref message)) if message.contains("SyntaxError"))
        );
        let step = ctx.start("typeof happened", Mode::Value, TIME);
        assert_eq!(finish(&mut ctx, step).unwrap(), "undefined");
        let code = alloc::format!("/*{}*/ while(true){{}}", "y".repeat(MESSAGE_BYTES));
        let step = ctx.start_bundle(code, TIME, 0);
        assert_eq!(finish(&mut ctx, step), Err(Error::Timeout));
        assert_eq!(
            ctx.start("1", Mode::Value, TIME),
            Poll::Ready(Err(Error::Stopped))
        );
    }

    #[test]
    fn resumed_compilation_cannot_reset_the_parser_deadline() {
        let mut ctx = Realm::new([3; SEED_BYTES]).unwrap();
        let code = alloc::format!("/*{}*/ globalThis.ok=true", "x".repeat(MESSAGE_BYTES));
        assert!(ctx.start_bundle(code, TIME, 0).is_pending() && ctx.compiling_bundle());
        ctx.remaining = 0;
        assert_eq!(ctx.resume(TIME), Poll::Ready(Err(Error::Timeout)));
        assert_eq!(
            ctx.start("", Mode::Script, TIME),
            Poll::Ready(Err(Error::Stopped))
        );
    }
}
