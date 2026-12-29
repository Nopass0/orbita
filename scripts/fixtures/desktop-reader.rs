//! Isolated host checks for reader_root.rs. Use the real startup identity.
//! Simulate the hardware checks at each boundary. UEFI boot and ring 3 are
//! tested separately with an ordinary Weston and Telegram executable.
extern crate alloc;

#[path = "../../crates/orbita-process/src/startup.rs"]
pub mod startup;
use startup::Startup;
#[path = "../../crates/orbita-kernel/src/abi/foreign/reader_root.rs"]
mod reader_root;

mod native {
    pub const BASE: u64 = 80 << 39;
    pub const PAGE: u64 = 4096;
    pub const STACK_BASE: u64 = BASE + (16 << 20);
    pub const STACK_SIZE: u64 = 2 << 20;
}

const ROOT: u64 = 0x12000;
const TOP: u64 = native::STACK_BASE + native::STACK_SIZE;
const STACK: u64 = 2 * native::PAGE;

thread_local! {
    static FAILURE: core::cell::Cell<&'static str> = const { core::cell::Cell::new("") };
}

fn available(point: &str) -> bool {
    FAILURE.get() != point
}
mod desktop {
    pub fn stack_bsp() -> bool {
        super::available("bsp")
    }
}
mod paging_setup {
    pub fn kernel_root_active() -> bool {
        super::available("kernel")
    }
}
mod scheduler {
    pub fn foreground_free() -> bool {
        super::available("foreground")
    }
    pub fn direct_context(root: u64) -> bool {
        root == super::ROOT && super::available("direct")
    }
    pub fn owns_context(root: u64) -> bool {
        root == super::ROOT && super::available("owner")
    }
}
mod cpu {
    pub fn read_cr3() -> u64 {
        if super::available("cr3") {
            super::ROOT
        } else {
            super::ROOT + 4096
        }
    }
}
mod source_io {
    pub fn owner(root: u64) -> bool {
        root == super::ROOT && super::available("stopped")
    }
}
struct CloneFrames;
impl CloneFrames {
    fn new() -> Self {
        Self
    }
}
struct Private(u64);
impl Private {
    fn address(&self) -> u64 {
        self.0
    }
    fn validate(&self, _: &CloneFrames) -> bool {
        available("tables")
    }
}
struct Root {
    direct: Option<Private>,
}
pub trait Host: Send {
    fn write(&mut self, address: u64, bytes: &[u8]) -> bool;
    fn read(&self, address: u64, length: usize) -> Option<&[u8]>;
    fn nanos(&self) -> u64;
    fn unix(&self) -> Option<u64>;
    fn random(&mut self, bytes: &mut [u8]) -> bool;
}
struct Memory {
    root: u64,
    bytes: Vec<u8>,
}
impl Host for Memory {
    fn write(&mut self, _: u64, bytes: &[u8]) -> bool {
        if !available("memory") {
            return false;
        }
        self.bytes.extend_from_slice(bytes);
        true
    }
    fn read(&self, _: u64, _: usize) -> Option<&[u8]> {
        unreachable!()
    }
    fn nanos(&self) -> u64 {
        10
    }
    fn unix(&self) -> Option<u64> {
        unreachable!()
    }
    fn random(&mut self, _: &mut [u8]) -> bool {
        unreachable!()
    }
}

fn launch() -> Startup {
    let mut s = Startup::new("/sys/source-reader.orbimg", [], [])
        .unwrap()
        .with_identity(1000, 1000);
    s.bounding_capabilities = 0;
    s
}

#[test]
fn reader_needs_an_idle_original_desktop() {
    let mut s = launch();
    let eligible = |s: &Startup| reader_root::eligible(s, native::BASE, STACK);
    for refusal in ["bsp", "kernel", "foreground"] {
        FAILURE.set(refusal);
        assert!(!eligible(&s), "{refusal}");
        assert!(!reader_root::idle());
    }
    FAILURE.set("");
    assert_eq!(eligible(&s), !cfg!(feature = "parallel-quantum"));
    assert!(!reader_root::eligible(&s, 0x400000, STACK));
    assert!(!reader_root::eligible(&s, native::BASE + 1, STACK));
    for n in [0, STACK - 1, STACK + 1, native::STACK_SIZE] {
        assert!(!reader_root::eligible(&s, native::BASE, n));
    }
    for uid in [0, 999, u32::MAX] {
        assert!(!eligible(&launch().with_identity(uid, uid)));
    }
    macro_rules! reject {
        ($($field:ident),+) => { $({
            let mut other = launch();
            other.$field += 1;
            assert!(!eligible(&other), stringify!($field));
        })+ };
    }
    reject!(
        uid,
        gid,
        real_uid,
        saved_uid,
        real_gid,
        saved_gid,
        capabilities,
        effective_capabilities,
        inheritable_capabilities,
        ambient_capabilities,
        bounding_capabilities
    );
    s.environment.push(1);
    assert!(!eligible(&s));
    s.environment.clear();
    s.cwd.clear();
    assert!(!eligible(&s));
    s = launch();
    s.pid = 0;
    assert!(!eligible(&s));
}

#[test]
fn stopped_disk_reader_must_still_own_its_tables_before_any_copy() {
    let guard = Root {
        direct: Some(Private(ROOT)),
    };
    let mut memory = Memory {
        root: ROOT,
        bytes: vec![],
    };
    assert!(guard.owns_reader(ROOT));
    assert!(!guard.owns_reader(0));
    assert!(!Root { direct: None }.owns_reader(ROOT));
    assert!(
        !Root {
            direct: Some(Private(ROOT + 4096))
        }
        .owns_reader(ROOT)
    );
    let mut dest = reader_root::Destination {
        guard: &guard,
        root: ROOT,
        memory: &mut memory,
    };
    for phase in [
        "bsp", "stopped", "cr3", "direct", "owner", "tables", "memory",
    ] {
        FAILURE.set(phase);
        assert!(!dest.write(TOP - STACK, &[1]), "{phase}");
    }
    FAILURE.set("");
    dest.memory.root += 4096;
    assert!(!dest.write(TOP - STACK, &[1]));
    dest.memory.root = ROOT;
    for address in [native::BASE, TOP - STACK - 1, TOP - 1, TOP, u64::MAX] {
        assert!(!dest.write(address, &[1, 2]));
    }
    assert!(!dest.write(TOP - 1, &[]));
    assert_eq!(dest.read(TOP - 1, 1), None);
    assert!(dest.memory.bytes.is_empty());
    assert!(dest.write(TOP - STACK, &[1, 2]));
    assert!(dest.write(TOP - 1, &[3]));
    assert_eq!(dest.memory.bytes, [1, 2, 3]);
}
