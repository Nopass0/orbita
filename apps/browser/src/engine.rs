//! One isolated QuickJS runtime per document or CLI command. The source-only
//! web loader is installed only during a browser turn. CLI realms have no
//! loader. No JS native objects, file, process or system bindings are exposed.
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr::NonNull,
    time::{Duration, Instant},
};

const SOURCES: usize = 32;
const WEB_SOURCES: usize = 208;
const BYTES: usize = 512 * 1024;
const RESULT: usize = 224 * 1024;
const TIME: Duration = Duration::from_millis(500);

/// Execution policy for one script. Strict mode is used for the CLI and for
/// host-side lifecycle code. The two web modes report errors to the page.
#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum Mode {
    Strict,
    Classic,
    Module,
    /// Preload an HTML string as data, without JS quoting or compilation.
    Document,
    /// Run document tasks with a native microtask checkpoint between tasks.
    Tasks,
}

/// Source and origin label, copied into the engine for the current turn.
#[derive(Clone, Copy)]
pub(crate) struct Script<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub mode: Mode,
}

impl<'a> Script<'a> {
    pub fn strict(code: &'a str) -> Self {
        Self {
            code,
            name: "orbita:runtime",
            mode: Mode::Strict,
        }
    }

    pub fn tasks() -> Self {
        Self {
            code: "__runTask",
            name: "orbita:tasks",
            mode: Mode::Tasks,
        }
    }
}

#[repr(C)]
struct RawScript {
    code: *const c_char,
    name: *const c_char,
    kind: u8,
}

type Resolve = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> *const c_char;
type Loader<'a> = dyn FnMut(Option<&str>, &str) -> Option<String> + 'a;
struct Turn<'a> {
    deadline: Instant,
    loader: Option<&'a mut Loader<'a>>,
    result: Option<CString>,
}

unsafe extern "C" {
    fn orbita_js_open(heap: usize, seed: u64) -> *mut c_void;
    fn orbita_js_close(realm: *mut c_void);
    fn orbita_js_eval(
        realm: *mut c_void,
        sources: *const RawScript,
        count: usize,
        output: *mut u8,
        capacity: usize,
        expired: unsafe extern "C" fn(*const c_void) -> i32,
        turn: *mut c_void,
        resolve: Option<Resolve>,
        parse: Option<Resolve>,
    ) -> usize;
}

unsafe extern "C" fn expired(opaque: *const c_void) -> i32 {
    // SAFETY: all callbacks run synchronously on this thread, never during
    // evaluation of a different callback or after the C entry point returns.
    let turn = unsafe { &*opaque.cast::<Turn<'_>>() };
    i32::from(Instant::now() >= turn.deadline)
}

unsafe extern "C" fn resolve(
    opaque: *mut c_void,
    base: *const c_char,
    request: *const c_char,
) -> *const c_char {
    // SAFETY: QuickJS supplies immutable NUL-terminated strings. engine.c
    // does not store the turn pointer and copies results before reentry.
    let turn = unsafe { &mut *opaque.cast::<Turn<'_>>() };
    let Some(loader) = turn.loader.as_deref_mut() else {
        return std::ptr::null();
    };
    let base = if base.is_null() {
        None
    } else {
        let Ok(base) = unsafe { CStr::from_ptr(base) }.to_str() else {
            return std::ptr::null();
        };
        Some(base)
    };
    if request.is_null() {
        return std::ptr::null();
    }
    let Ok(request) = unsafe { CStr::from_ptr(request) }.to_str() else {
        return std::ptr::null();
    };
    if request.len() > 4096 {
        return std::ptr::null();
    }
    let start = Instant::now();
    if start >= turn.deadline {
        return std::ptr::null();
    }
    let result = loader(base, request);
    // Network reads have their own I/O deadlines and request count. Only
    // actual loads (never name lookups) can suspend the JS watchdog.
    if base.is_none() {
        turn.deadline = turn
            .deadline
            .checked_add(start.elapsed())
            .unwrap_or(turn.deadline);
    }
    turn.result = result.and_then(|s| CString::new(s).ok());
    turn.result
        .as_ref()
        .map_or(std::ptr::null(), |s| s.as_ptr())
}

unsafe extern "C" fn parse(
    opaque: *mut c_void,
    head: *const c_char,
    input: *const c_char,
) -> *const c_char {
    // SAFETY: web_parse validates both lengths and provides NUL terminated
    // strings for this callback. The result is copied before JS can resume.
    let turn = unsafe { &mut *opaque.cast::<Turn<'_>>() };
    let head = unsafe { CStr::from_ptr(head) }.to_str().ok();
    let input = unsafe { CStr::from_ptr(input) }.to_str().ok();
    turn.result = head
        .zip(input)
        .filter(|_| Instant::now() < turn.deadline)
        .and_then(|(head, input)| crate::scripts::parse_web(head, input))
        .and_then(|s| CString::new(s).ok());
    turn.result
        .as_ref()
        .map_or(std::ptr::null(), |v| v.as_ptr())
}

/// Evaluate a strict CLI batch. Any exception, timeout or invalid UTF-8 fails.
pub fn execute(scripts: &[&str], result: &str) -> Option<String> {
    if scripts.len() > SOURCES {
        return None;
    }
    let batch = scripts
        .iter()
        .map(|s| Script::strict(s))
        .collect::<Vec<_>>();
    Realm::new(3).ok()?.evaluate(&batch, result, None)
}

/// An exclusively owned, thread-local QuickJS interpreter. Drop on evaluation
/// failure or navigation. Memory is never shared with a subsequent document.
pub(crate) struct Realm(NonNull<c_void>, &'static str);

impl Drop for Realm {
    fn drop(&mut self) {
        // SAFETY: NonNull is returned only by orbita_js_open and owned once.
        unsafe { orbita_js_close(self.0.as_ptr()) }
    }
}

impl Realm {
    pub(crate) fn new(mib: usize) -> Result<Self, &'static str> {
        Self::open(mib, getrandom::u64())
    }

    fn open(mib: usize, seed: Result<u64, getrandom::Error>) -> Result<Self, &'static str> {
        const MEMORY: &str = "error  Could not allocate the document JavaScript runtime";
        // QuickJS requires a nonzero state for Math.random. It is distinct
        // from the generator used for TLS and is never used for secrets.
        let seed = seed
            .ok()
            .filter(|v| *v != 0)
            .ok_or("error  JavaScript needs a secure random source")?;
        let bytes = mib.checked_mul(1024 * 1024).ok_or(MEMORY)?;
        // SAFETY: engine.c validates the size and reports failure as NULL.
        NonNull::new(unsafe { orbita_js_open(bytes, seed) })
            .map(|raw| Self(raw, ""))
            .ok_or(MEMORY)
    }

    pub(crate) fn failure(&self) -> &'static str {
        self.1
    }

    pub(crate) fn evaluate<'a>(
        &mut self,
        scripts: &[Script<'_>],
        result: &str,
        loader: Option<&'a mut Loader<'a>>,
    ) -> Option<String> {
        self.1 = "error  JavaScript input or response is invalid or too large";
        let web = loader.is_some();
        let initial_large_page = web
            && scripts
                .iter()
                .any(|s| s.code.len() > 384 * 1024 && !matches!(s.mode, Mode::Strict));
        let large_bundle = web
            && scripts.iter().any(|s| {
                matches!(s.mode, Mode::Module | Mode::Classic) && s.code.len() > 1024 * 1024
            });
        let deadline = Instant::now().checked_add(if large_bundle {
            Duration::from_millis(2400)
        } else if initial_large_page {
            Duration::from_millis(1200)
        } else {
            TIME
        })?;
        let maximum = if web { WEB_SOURCES } else { SOURCES };
        if scripts.len() > maximum || result.is_empty() {
            return None;
        }
        let mut budget = if web { 6 * 1024 * 1024 } else { BYTES };
        let mut storage = Vec::with_capacity(scripts.len() + 1);
        let mut sources = Vec::with_capacity(scripts.len() + 1);
        for script in scripts.iter().copied().chain([Script::strict(result)]) {
            budget = budget.checked_sub(script.code.len())?;
            let code = CString::new(script.code).ok()?;
            let name = CString::new(script.name).ok()?;
            sources.push(RawScript {
                code: code.as_ptr(),
                name: name.as_ptr(),
                kind: script.mode as u8,
            });
            storage.push((code, name));
        }
        let capacity = if web { 640 * 1024 } else { RESULT };
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(capacity).ok()?;
        let mut turn = Turn {
            deadline,
            loader,
            result: None,
        };
        // SAFETY: storage owns all strings through return. The C call reads
        // exactly sources.len() records, writes at most capacity bytes and
        // clears both the loader and watchdog before returning. Values above
        // capacity are failure codes and never interpreted as output lengths.
        let len = unsafe {
            orbita_js_eval(
                self.0.as_ptr(),
                sources.as_ptr(),
                sources.len(),
                bytes.as_mut_ptr(),
                capacity,
                expired,
                (&raw mut turn).cast(),
                if web { Some(resolve) } else { None },
                if web { Some(parse) } else { None },
            )
        };
        if len > capacity {
            self.1 = match usize::MAX - len {
                1 if Instant::now() >= turn.deadline => "error  JavaScript time limit reached",
                1 => "error  JavaScript instruction limit reached",
                2 => "error  JavaScript heap exhausted",
                3 => "error  JavaScript Promise job limit reached",
                4 => "error  JavaScript response exceeds the output budget",
                _ => "error  JavaScript failed while initializing or updating the document",
            };
            return None;
        }
        // SAFETY: the successful call initialized len bytes.
        unsafe {
            bytes.set_len(len);
        }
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
    fn math_random_is_seeded_per_realm_without_a_clock_fallback() {
        for seed in [Ok(0), Err(getrandom::Error::UNSUPPORTED)] {
            let error = Realm::open(3, seed).err().unwrap();
            assert!(error.contains("secure random source"));
        }
        let sequence = |seed| {
            Realm::open(3, Ok(seed))
                .unwrap()
                .evaluate(&[], "[Math.random(), Math.random()].join(',')", None)
                .unwrap()
        };
        assert_eq!(sequence(42), sequence(42));
        assert_ne!(sequence(42), sequence(43));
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
    fn runtime_limits_report_a_category_without_replaying_an_exception() {
        for (code, category) in [
            ("new ArrayBuffer(8 * 1024 * 1024)", "heap"),
            ("'x'.repeat(230000)", "output"),
            ("for(;;){}", "limit reached"),
        ] {
            let mut realm = Realm::new(3).unwrap();
            assert!(realm.evaluate(&[], code, None).is_none());
            assert!(
                realm.failure().contains(category),
                "{code}: {}",
                realm.failure()
            );
        }
        let mut realm = Realm::new(3).unwrap();
        let job = Script::strict("function q(){Promise.resolve().then(q)};q()");
        assert!(realm.evaluate(&[job], "1", None).is_none());
        assert!(realm.failure().contains("Promise"));
    }

    #[test]
    fn repeated_allocations_release_large_buffers_inside_the_same_run() {
        let script =
            "let sum=0;for(let i=0;i<64;i++){let b=new Uint8Array(131072);b[42]=i;sum+=b[42]}";
        assert_eq!(execute(&[script], "sum").as_deref(), Some("2016"));
    }
}
