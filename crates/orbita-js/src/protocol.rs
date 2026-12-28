//! Engine-independent, owned document messages.
use alloc::{string::String, vec::Vec};

/// Maximum size of a standard message or any output, in UTF-8 bytes.
/// Larger external classic scripts use a separate bundle allowance.
pub const MESSAGE_BYTES: usize = 512 * 1024;
/// Initial randomness requested by QuickJS-NG for its hash keys and Math.random.
/// Web Crypto never consumes this seed or the state used by Math.random.
pub const SEED_BYTES: usize = 64;

/// Maximum UTF-8 length of one external classic script.
pub const BUNDLE_BYTES: usize = orbita_web::CLASSIC_SCRIPT_BYTES;
/// Keep smaller scripts on the existing single-call path.
pub const BUNDLE_THRESHOLD: usize = 256 * 1024;

/// Select script semantics without giving page scripts an output channel.
#[derive(Clone, Copy)]
#[repr(i32)]
pub enum Mode {
    /// A classic inline or external script. Discard its return value.
    Script = 0,
    /// Return a UTF-8 string, used for the browser's serialized DOM mailbox.
    Value = 1,
    /// A strict ECMAScript module. No system module loader is installed.
    Module = 2,
    /// Install the embedded, ahead-of-time-compiled browser DOM. This
    /// operation accepts an empty input only, never external bytecode.
    Browser = 3,
    /// Parse page input strictly as JSON and pass it to the built-in event loop.
    Message = 4,
    /// Set the base URL used by subsequent scripts. Empty resets to an
    /// opaque filename with no network or filesystem module resolution.
    Base = 5,
}

/// Native colour and PNG conversions. Both receive only the supplied bytes.
#[derive(Clone, Copy)]
pub struct CanvasCodec {
    pub color: fn(&str) -> Option<[u8; 4]>,
    pub png: fn(u32, u32, &[u8]) -> Option<String>,
}

/// A complete straight-alpha image for a canvas in the current document.
pub struct CanvasFrame {
    pub key: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A pure CSS feature or media query supplied by a document.
pub enum StyleQuery {
    Supports,
    Media {
        width: u16,
        height: u16,
        density: u16,
        dark: bool,
        coarse: bool,
        reduced_motion: bool,
    },
}

/// A function that tests a validated, bounded CSS query.
pub type StyleTest = fn(&str, StyleQuery) -> bool;

/// A synchronous JavaScript caller. No paths or URL secrets are copied.
pub struct CallSite {
    pub function: String,
    pub line: u32,
}

/// A top-frame parameter or local slot, with an inert preview.
pub struct Local {
    pub argument: bool,
    pub name: String,
    pub value: String,
}

/// Read-only debugger data held only while the owning call is paused.
#[derive(Default)]
pub struct Trace {
    pub frames: Vec<CallSite>,
    pub locals: Vec<Local>,
}
