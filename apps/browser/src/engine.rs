//! One isolated QuickJS runtime per document or CLI command. The only data crossing
//! this boundary are script source, a result expression and bounded UTF-8.
//! The host exposes neither native objects nor a module loader.
use std::{
    ffi::{CString, c_char, c_void},
    ptr::NonNull,
    time::{Duration, Instant},
};

const SOURCES: usize = 32;
const BYTES: usize = 512 * 1024;
const RESULT: usize = 224 * 1024;
const TIME: Duration = Duration::from_millis(500);

unsafe extern "C" {
    fn orbita_js_open() -> *mut c_void;
    fn orbita_js_close(realm: *mut c_void);
    fn orbita_js_eval(
        realm: *mut c_void,
        sources: *const *const c_char,
        count: usize,
        output: *mut u8,
        capacity: usize,
        expired: unsafe extern "C" fn(*const c_void) -> i32,
        deadline: *const c_void,
    ) -> usize;
}

unsafe extern "C" fn expired(opaque: *const c_void) -> i32 {
    // SAFETY: the interpreter is called synchronously on this thread. It
    // neither retains this pointer nor invokes this function during teardown.
    let deadline = unsafe { &*opaque.cast::<Instant>() };
    i32::from(Instant::now() >= *deadline)
}

/// Evaluate classic scripts in order, draining bounded promise jobs between
/// scripts. The final expression should return a string (e.g. via JSON.stringify).
/// Failure, resource limits or an invalid UTF-8 result discard the entire realm.
pub fn execute(scripts: &[&str], result: &str) -> Option<String> {
    Realm::new()?.evaluate(scripts, result)
}

/// An exclusively owned, thread-local QuickJS interpreter. Drop on evaluation
/// failure or navigation. Memory is never shared with a subsequent document.
pub(crate) struct Realm(NonNull<c_void>);

impl Drop for Realm {
    fn drop(&mut self) {
        // SAFETY: NonNull is returned only by orbita_js_open and owned once.
        unsafe { orbita_js_close(self.0.as_ptr()) }
    }
}

impl Realm {
    pub(crate) fn new() -> Option<Self> {
        // SAFETY: no inputs and allocation failure is represented by NULL.
        NonNull::new(unsafe { orbita_js_open() }).map(Self)
    }

    pub(crate) fn evaluate(&mut self, scripts: &[&str], result: &str) -> Option<String> {
        let deadline = Instant::now().checked_add(TIME)?;
        if scripts.len() > SOURCES || result.is_empty() {
            return None;
        }
        let mut budget = BYTES;
        let mut sources = Vec::with_capacity(scripts.len() + 1);
        for source in scripts.iter().copied().chain([result]) {
            budget = budget.checked_sub(source.len())?;
            sources.push(CString::new(source).ok()?);
        }
        let pointers = sources.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(RESULT).ok()?;
        // SAFETY: each source is a live NUL-terminated CString. engine.c reads
        // count pointers, writes at most RESULT bytes and owns all interpreter
        // values until it returns. SIZE_MAX denotes a rejected execution.
        let len = unsafe {
            orbita_js_eval(
                self.0.as_ptr(),
                pointers.as_ptr(),
                pointers.len(),
                bytes.as_mut_ptr(),
                RESULT,
                expired,
                (&raw const deadline).cast(),
            )
        };
        if len > RESULT {
            return None;
        }
        // SAFETY: len bytes have been initialized by the successful C call.
        unsafe { bytes.set_len(len) };
        String::from_utf8(bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_ecmascript_and_promise_jobs_share_only_the_current_realm() {
        let scripts = [
            "const label = 'Привет!'; globalThis.n = 1; Promise.resolve(41).then(x => { n += x });",
            "const view = { ...{ label }, value: [n, 2].map(x => x * 2) };",
        ];
        assert_eq!(
            execute(&scripts, "JSON.stringify(view)").as_deref(),
            Some(r#"{"label":"Привет!","value":[84,4]}"#)
        );
        assert_eq!(execute(&[], "typeof n").as_deref(), Some("undefined"));
        assert_eq!(execute(&[], "'🚀'").as_deref(), Some("🚀"));
    }

    #[test]
    fn no_os_loader_network_file_or_process_bindings() {
        assert_eq!(execute(&[], "['os','std','process','require','fetch','XMLHttpRequest','Deno','WebSocket','readFile','console','Atomics'].every(k => !(k in globalThis))")
            .as_deref(),Some("true"));
        assert_eq!(execute(&["import x from './other.js'"], "x"), None);
        assert_eq!(execute(&["throw Error('no')"], "'partial'"), None);
        assert_eq!(execute(&["if ("], "'partial'"), None);
    }

    #[test]
    fn length_memory_stack_and_job_limits_are_per_execution() {
        for source in [
            "new ArrayBuffer(4 * 1024 * 1024)",
            "function f(x){return f(x+1)}; f(0)",
            "function q(){Promise.resolve().then(q)};q()",
        ] {
            assert_eq!(execute(&[source], "1"), None, "{source}");
        }
        assert_eq!(execute(&[""; SOURCES + 1], "''"), None);
        assert_eq!(execute(&[], &" ".repeat(BYTES + 1)), None);
        assert_eq!(execute(&[], "'x'.repeat(230000)"), None);
        assert_eq!(execute(&[], "'\\0'").as_deref(), Some("\0"));
        assert_eq!(execute(&[], "1\0+1"), None);
        assert_eq!(execute(&[], "6 * 7").as_deref(), Some("42"));
    }

    #[test]
    fn interrupt_aborts_unbounded_script_and_yields_a_clean_runtime() {
        let started = Instant::now();
        assert_eq!(execute(&["for(;;){}"], "1"), None);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(execute(&[], "'done'").as_deref(), Some("done"));
    }

    #[test]
    fn repeated_allocations_release_large_buffers_inside_the_same_run() {
        let script =
            "let sum=0;for(let i=0;i<64;i++){let b=new Uint8Array(131072);b[42]=i;sum+=b[42]}";
        assert_eq!(execute(&[script], "sum").as_deref(), Some("2016"));
    }
}
