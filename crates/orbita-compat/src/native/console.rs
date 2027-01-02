//! Register-level services for a single foreground console process. There
//! are no implicit file handles, network access or inherited privileges.
use super::{Platform, Program, STACK_SIZE, WinCall};
#[cfg(test)]
use super::{GATES, STACK_BASE, STRIDE};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};

#[cfg(feature = "source-desktop-disk")]
mod disk;

const OUTPUT_LIMIT: usize = 1 << 20;
const STDOUT: u64 = 0x104;
const STDERR: u64 = 0x108;
const BAD_FD: u64 = -9i64 as u64;
const FAULT: u64 = -14i64 as u64;
const INVALID: u64 = -22i64 as u64;
const NOSYS: u64 = -38i64 as u64;

/// Services implemented by the current process's kernel. A caller must
/// validate the supplied address independently on every memory operation.
pub trait Host: Send {
    /// Reserve zeroed non-executable private memory. None can be reported
    /// to Windows as an allocation failure. If a page-table update failed,
    /// the host must discard the root before any return to user mode.
    fn allocate(&mut self, _length: u64) -> Option<u64> {
        None
    }
    /// Reserve a private address range without installing any pages.
    fn reserve_windows(&mut self, _length: u64) -> Option<u64> {
        None
    }
    /// Commit only missing pages from one reservation and preserve existing
    /// bytes. An invalid interval returns the Windows address error.
    fn commit_windows(&mut self, _address: u64, _length: u64) -> Result<u64, crate::Error> {
        Err(crate::Error::Service)
    }
    /// Query the current Windows task's own private layout.
    fn query_windows(&self, _address: u64) -> Result<super::WinRegion, crate::Error> {
        Err(crate::Error::Service)
    }
    /// Release a previous whole allocation of this process.
    fn release(&mut self, _address: u64) -> bool {
        false
    }
    /// Borrow bytes from this suspended process, never kernel memory.
    fn read(&self, address: u64, length: usize) -> Option<&[u8]>;
    /// Write to a checked mutable mapping. A failed operation changes nothing.
    fn write(&mut self, address: u64, bytes: &[u8]) -> bool;
    /// The kernel's online logical processor count (dense set from zero)
    /// and x86 CPUID.1:EAX signature. No data implies an unavailable service.
    fn processors(&self) -> Option<(u32, u32)> {
        None
    }
    /// Monotonic nanoseconds since the clock origin.
    fn nanos(&self) -> u64;
    /// UTC seconds from a valid RTC.
    fn unix(&self) -> Option<u64>;
    /// UTC nanoseconds since 1970. A host with only whole seconds may
    /// return its RTC reading. Missing or unrepresentable dates fail.
    fn unix_nanos(&self) -> Option<u64> {
        self.unix()?.checked_mul(1_000_000_000)
    }
    /// Obtain random data from the operating system.
    fn random(&mut self, bytes: &mut [u8]) -> bool;
}

/// Result returned to the kernel trap handler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// Return the supplied value through [Console::result_registers].
    /// On PE32, a wide integer uses both EAX and EDX.
    Resume(u64),
    /// Stop the process without returning to user code.
    Exit(i32),
}

/// A checked memory map that outlives the source executable. Page permissions
/// can only become more restrictive after the initial load.
pub struct AddressSpace {
    // Start, exclusive end and the exact R/W/X rights from the mapping plan.
    areas: Vec<(u64, u64, u32)>,
    stack: u64,
}
impl AddressSpace {
    pub(super) fn windows_areas(&self) -> &[(u64, u64, u32)] {
        &self.areas
    }

    /// Seal a page-aligned subrange of writable data after self-relocation.
    /// The kernel must apply read-only PTEs before returning to user mode.
    /// Neither the stack nor executable mappings may be changed here.
    pub fn seal(&mut self, start: u64, len: u64) -> bool {
        let Some(end) = start.checked_add(len) else {
            return false;
        };
        if !start.is_multiple_of(super::PAGE)
            || !len.is_multiple_of(super::PAGE)
            || len == 0
            || self.areas.len() > 1024
            || self.areas.try_reserve(2).is_err()
        {
            return false;
        }
        // The map is sorted by address. PIE data lives above the stack,
        // low fixed images below it. Only the loader identifies the stack.
        let Some(index) = self.areas.iter().position(|&(lo, hi, rights)| {
            lo != self.stack && rights & 2 != 0 && lo <= start && end <= hi
        }) else {
            return false;
        };
        let (lo, hi, rights) = self.areas[index];
        self.areas[index] = (start, end, rights & !2);
        if hi != end {
            self.areas.insert(index + 1, (end, hi, rights));
        }
        if lo != start {
            self.areas.insert(index, (lo, start, rights));
        }
        true
    }

    /// Is the entire byte range mapped with the requested access? No
    /// syscall is allowed to write through the code or import table.
    pub fn allows(&self, address: u64, len: usize, write: bool) -> bool {
        let Some(end) = address.checked_add(len as u64) else {
            return false;
        };
        let mut next = address;
        for &(lo, hi, rights) in &self.areas {
            if next >= hi {
                continue;
            }
            if next < lo || write && rights & 2 == 0 {
                return false;
            }
            if end <= hi {
                return true;
            }
            next = hi;
        }
        false
    }
}

impl Program<'_> {
    /// Access ranges for the kernel, derived solely from validated mappings.
    pub fn address_space(&self) -> AddressSpace {
        let mut areas = Vec::with_capacity(self.regions.len() + 1);
        areas.extend(self.regions.iter().map(|r| {
            (r.address, r.address + r.length, r.rights)
        }));
        let stack = self.stack_base();
        areas.push((stack, stack + STACK_SIZE, 3));
        areas.sort_unstable_by_key(|r| r.0);
        AddressSpace { areas, stack }
    }
}

#[cfg(feature = "source-plan")]
impl Program<'_> {
    fn reader_text(&self) -> bool {
        let [text] = self.regions.as_slice() else {
            return false;
        };
        self.platform == Platform::Linux
            && self.stack_base() == super::STACK_BASE
            && self.imports.is_empty()
            && self.phdr.is_none()
            && self.tls_directory.is_none()
            && text.prefix == 0
            && !text.data.is_empty()
            && text.data.len() as u64 <= super::PAGE
            && matches!(text.data, alloc::borrow::Cow::Borrowed(_))
            && (text.address, text.length, text.rights) == (self.entry, super::PAGE, 5)
    }

    /// Relocate the authenticated position-independent one-page reader.
    /// The kernel must pin its entire image first. This checks the mapping,
    /// not the identity or position independence of an arbitrary executable.
    /// Only the two addresses change. The text remains borrowed and RX.
    #[cfg(feature = "source-high-page")]
    pub fn into_sparse_reader(mut self) -> crate::Result<Self> {
        const _: () = assert!(super::BASE + super::PAGE < super::GATES
            && super::GATES < super::STACK_BASE);
        if self.entry != 0x400000 || !self.reader_text() {
            return Err(crate::Error::Layout);
        }
        self.entry = super::BASE;
        self.regions[0].address = self.entry;
        Ok(self)
    }

    /// Restrict both the hardware stack and the checked syscall ranges for
    /// the one-shot reader. The kernel first pins the entire reader by hash.
    /// No file-selected client or ordinary v2 command requests this profile.
    pub fn reader_address_space(&self, initial: &super::Stack) -> crate::Result<(AddressSpace, u64)> {
        const TOP: u64 = super::STACK_BASE + STACK_SIZE;
        const BYTES: u64 = 2 * super::PAGE;
        // reader.S reserves 5120 bytes and makes no calls or pushes.
        const SCRATCH: u64 = 5120;
        let valid_entry = self.entry == 0x400000
            || cfg!(feature = "source-high-page") && self.entry == super::BASE;
        if !valid_entry || !self.reader_text()
            || initial.pointer().checked_add(initial.data().len() as u64) != Some(TOP)
            || initial.pointer() < TOP - BYTES + SCRATCH
        {
            return Err(crate::Error::Layout);
        }
        let mut space = self.address_space();
        let stack = space.areas.last_mut().ok_or(crate::Error::Layout)?;
        if *stack != (super::STACK_BASE, TOP, 3) {
            return Err(crate::Error::Layout);
        }
        stack.0 = TOP - BYTES;
        space.stack = stack.0;
        Ok((space, BYTES))
    }
}

#[cfg(all(test, feature = "source-plan"))]
#[test]
fn reader_stack_is_a_fixed_guarded_suffix_in_both_access_maps() {
    use super::{PAGE, image};
    let mut tiny = Vec::from(image::MAGIC);
    for word in [1u32, 0x400000, 1, 0, 0, 0, 0x400000, 1, PAGE as u32, 5] {
        tiny.extend_from_slice(&word.to_le_bytes());
    }
    tiny.push(0xcc);
    let program = image::read(&tiny).unwrap();
    let stack = program.stack(b"/pkg/source-reader.orbimg\0", b"", 1000, 1000, Some([7; 16])).unwrap();
    let (mut fixed, bytes) = program.reader_address_space(&stack).unwrap();
    let top = STACK_BASE + STACK_SIZE;
    let base = top - bytes;
    assert_eq!(bytes, 8192);
    assert!(fixed.allows(base, bytes as usize, true));
    assert!(fixed.allows(stack.pointer() - 5120, 5120, true));
    assert!(fixed.allows(stack.pointer(), stack.data().len(), true));
    assert!(!fixed.allows(base - 1, 1, false));
    assert!(!fixed.allows(base - 1, 2, true));
    assert!(!fixed.allows(top - 1, 2, false));
    assert!(!fixed.allows(top, 1, true));
    assert!(!fixed.allows(STACK_BASE, 1, false));
    assert!(!fixed.seal(base, PAGE));
    assert!(!fixed.seal(base + PAGE, PAGE));
    assert!(fixed.allows(program.entry(), 1, false));
    assert!(!fixed.allows(program.entry(), 1, true));
    assert!(program.address_space().allows(STACK_BASE, STACK_SIZE as usize, true));
    let mut args = alloc::vec![b'a'; 3072];
    args.push(0);
    let large = program.stack(&args, b"", 1000, 1000, None).unwrap();
    assert!(program.reader_address_space(&large).is_err());
    let command = Program::parse(include_bytes!("../../tests/examples/hello.elf")).unwrap();
    assert!(command.reader_address_space(&stack).is_err());
}

#[cfg(all(test, feature = "source-high-page"))]
#[test]
fn sparse_reader_borrows_one_immutable_page_and_keeps_both_guards() {
    use super::{BASE, GATES, PAGE, image};
    let hex = include_str!("../../../../scripts/fixtures/source-command/reader.orbimg.hex");
    let mut bytes = Vec::new();
    for line in hex.split_ascii_whitespace() {
        for pair in line.as_bytes().chunks(2) {
            bytes.push(u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap());
        }
    }
    assert_eq!(bytes.len(), image::source::READER_BYTES);
    let low = || image::read(&bytes).unwrap();
    let high = low().into_sparse_reader().unwrap();
    assert_eq!(low().entry(), 0x400000);
    assert_eq!(high.entry(), BASE);
    let [text] = high.regions() else { panic!() };
    assert_eq!((text.address(), text.length(), text.rights()), (BASE, PAGE, 5));
    assert_eq!(text.initial(), (0, &bytes[48..]));
    assert_eq!(text.initial().1.len(), 4085);
    assert_eq!(text.data().as_ptr(), bytes[48..].as_ptr());
    let stack = high.stack(b"/sys/source-reader.orbimg\0", b"", 1000, 1000, None).unwrap();
    let (space, len) = high.reader_address_space(&stack).unwrap();
    for bad in [0x400000, BASE - 1, BASE + PAGE, GATES, STACK_BASE] {
        assert!(!space.allows(bad, 1, false));
    }
    assert!(space.allows(BASE, PAGE as usize, false));
    assert!(!space.allows(BASE, 1, true));
    assert!(!space.allows(BASE + PAGE - 1, 2, false));
    let top = STACK_BASE + STACK_SIZE;
    assert_eq!(len, 2 * PAGE);
    assert!(space.allows(top - len, len as usize, true));
    assert!(!space.allows(top - len - 1, 1, false));
    assert!(!space.allows(top, 1, false));
    assert!(high.into_sparse_reader().is_err());

    let bad: [fn(&mut Program<'_>); 10] = [
        |p| p.entry += 1,
        |p| p.regions[0].address += PAGE,
        |p| p.regions[0].length += PAGE,
        |p| p.regions[0].prefix = 1,
        |p| p.regions[0].rights = 7,
        |p| p.regions[0].data = alloc::borrow::Cow::Borrowed(&[]),
        |p| p.phdr = Some((p.entry, 1)),
        |p| p.tls_directory = Some(1),
        |p| p.platform = Platform::Windows,
        |p| p.regions.clear(),
    ];
    for change in bad {
        let mut invalid = low();
        change(&mut invalid);
        assert!(invalid.into_sparse_reader().is_err());
    }
    let command = Program::parse(include_bytes!("../../tests/examples/hello.elf")).unwrap();
    assert!(command.into_sparse_reader().is_err());
}

/// Captured standard streams and OS-visible identity for exactly one launch.
pub struct Console {
    platform: Platform,
    imports: Vec<WinCall>,
    ia32: bool,
    pid: u32,
    uid: u32,
    gid: u32,
    #[cfg(feature = "source-plan")]
    reader: Option<super::image::source::Gate>,
    #[cfg(feature = "source-desktop-disk")]
    disk: Option<disk::Input>,
    input: Option<(Arc<Vec<u8>>, usize)>,
    output: Vec<u8>,
    errors: Vec<u8>,
    last_error: u32,
    services: Option<Box<super::services::Services>>,
    wall: Option<(u64, u64)>,
}

impl Console {
    /// Bind identity and imports before the first instruction.
    pub fn new(image: &Program<'_>, pid: u32, uid: u32, gid: u32) -> Self {
        Self {
            platform: image.platform,
            imports: image.imports.clone(),
            ia32: image.ia32(),
            pid,
            uid,
            gid,
            #[cfg(feature = "source-plan")]
            reader: None,
            #[cfg(feature = "source-desktop-disk")]
            disk: None,
            input: None,
            output: Vec::new(),
            errors: Vec::new(),
            last_error: 0,
            services: None,
            wall: None,
        }
    }

    /// Pin exactly the bytes redirected by the shell. No filesystem handle
    /// crosses the launch boundary. For Windows call this before binding
    /// process parameters. Reviewed tasks already have a separate input.
    pub fn bind_stdin(&mut self, input: Arc<Vec<u8>>) -> crate::Result<()> {
        #[cfg(feature = "source-desktop-disk")]
        if self.disk.is_some() {
            return Err(crate::Error::Service);
        }
        if self.services.is_some() || self.input.is_some() {
            return Err(crate::Error::Service);
        }
        self.input = Some((input, 0));
        Ok(())
    }

    /// Whether successful Windows imports return in IA-32 user mode.
    pub fn ia32(&self) -> bool {
        self.ia32
    }

    /// Complete an accepted import. Only a 64-bit integer returned to a
    /// PE32 caller uses EDX:EAX. Preserve RDX for every other result.
    #[inline]
    pub fn result_registers(&self, index: u64, value: u64, rdx: u64) -> (u64, u64) {
        if self.ia32 && self.imports.get(index as usize) == Some(&WinCall::TickCount64) {
            (u64::from(value as u32), value >> 32)
        } else {
            (value, rdx)
        }
    }

    /// Bind Windows process parameters and, for reviewed commands, only the
    /// immutable input selected by the user. Call before entering ring 3.
    pub fn bind_windows(
        &mut self,
        stack: &super::Stack,
        task: Option<&crate::Task>,
    ) -> crate::Result<()> {
        if self.platform != Platform::Windows || self.services.is_some() || (task.is_some() && self.input.is_some()) {
            return Err(crate::Error::Service);
        }
        if self.ia32 || task.is_some() || self.imports.iter().any(|call| call.extended()) {
            let mut services = super::services::Services::windows(
                stack,
                task,
                &self.imports,
                self.input.take().map(|(bytes, _)| bytes),
            )?;
            if let Some(slot) = super::win64::random_slot(&self.imports, self.ia32) {
                let direct = slot < self.imports.len();
                if !direct {
                    self.imports
                        .try_reserve_exact(1)
                        .map_err(|_| crate::Error::Limit)?;
                    self.imports.push(WinCall::SystemRandom);
                }
                services.bind_random(self.ia32, slot, direct);
            }
            self.services = Some(Box::new(services));
        }
        Ok(())
    }

    /// Bind an ordinary foreground Win64 console to a working directory.
    /// Reviewed tasks cannot attach this profile to their existing services.
    /// Only directory names and issued handles enter the process state.
    #[cfg(feature = "storage")]
    pub fn bind_windows_desktop(&mut self, stack: &super::Stack, cwd: &str) -> crate::Result<()> {
        if self.ia32 {
            return Err(crate::Error::Service);
        }
        self.bind_windows(stack, None)?;
        if let Some(windows) = &mut self.services {
            windows.desktop = Some(crate::platform::desktop::Files::new(cwd));
        }
        Ok(())
    }

    /// A live file operation can unwind only from its exact accepted gate.
    #[cfg(feature = "storage")]
    pub fn desktop_call(&self, index: u64, rip: u64, handle: u64) -> bool {
        self.platform == Platform::Windows && !self.ia32
            && self.services.as_ref().is_some_and(|w| w.desktop.is_some())
            && self.imports.get(index as usize).is_some_and(|call| {
                Some(rip) == super::gate_return(false, self.imports.len(), index)
                    && crate::platform::desktop::Files::handles(call.api(), handle)
            })
    }

    /// Complete an authenticated file import on the stopped foreground root.
    #[cfg(feature = "storage")]
    pub fn windows_desktop(
        &mut self, host: &mut impl Host, index: u64, rip: u64, rsp: u64, args: [u64; 4],
        home: &mut orbita_fs::DesktopFiles<'_>,
    ) -> Action {
        if self.uid != home.login_uid() || !self.desktop_call(index, rip, args[0]) {
            return Action::Exit(126);
        }
        let Some(windows) = &mut self.services else {
            return Action::Exit(126);
        };
        windows.desktop(host, self.imports[index as usize], args, rsp, home)
    }

    /// Bind an input pipe to the reviewed Linux ABI. This does not install
    /// the writable scratch filesystem used by ordinary direct commands.
    pub fn bind_linux(&mut self, task: &crate::Task) -> crate::Result<()> {
        #[cfg(feature = "source-desktop-disk")]
        if self.disk.is_some() {
            return Err(crate::Error::Service);
        }
        if self.platform != Platform::Linux || self.services.is_some() || self.input.is_some() {
            return Err(crate::Error::Service);
        }
        self.services = Some(Box::new(super::services::Services::pipes(task)?));
        Ok(())
    }

    /// Take a single validated MessageBox request while the thread is
    /// stopped at its own import gate. Its return value is supplied by the UI.
    pub fn question(&mut self) -> Option<crate::Message> {
        self.services.as_mut()?.question()
    }

    /// The foreground handler services anonymous memory separately.
    /// The restricted reader must pass every request through the pipe gate.
    pub fn allows_anonymous_memory(&self) -> bool {
        #[cfg(feature = "source-plan")]
        if self.reader.is_some() {
            return false;
        }
        true
    }

    /// The one-shot reader can inspect a bounded prefix and at most one
    /// metadata range of this immutable input. It never gets client streams.
    #[cfg(feature = "source-plan")]
    pub fn bind_source(&mut self, source: Arc<Vec<u8>>) -> crate::Result<()> {
        if self.platform != Platform::Linux || source.len() > crate::MAX_FILE {
            return Err(crate::Error::Limit);
        }
        self.bind_stdin(source)?;
        self.reader = Some(super::image::source::Gate::default());
        Ok(())
    }

    /// Bind only a separately authenticated desktop reader. Its first read
    /// and terminal profile are both incompatible with the command reader.
    #[cfg(feature = "source-desktop")]
    pub fn bind_desktop_source(&mut self, source: Arc<Vec<u8>>) -> crate::Result<()> {
        if self.platform != Platform::Linux {
            return Err(crate::Error::Format);
        }
        let gate = super::image::source::Gate::desktop(source.len())?;
        self.bind_stdin(source)?;
        self.reader = Some(gate);
        Ok(())
    }

    /// Return a borrowed desktop plan only after the reader retired. The
    /// caller still has to recheck access and supply the pinned system linker.
    #[cfg(feature = "source-desktop")]
    pub fn desktop_launch<T>(
        self,
        status: i32,
        run: impl FnOnce(super::image::source::DesktopImage<'_>, usize) -> T,
    ) -> crate::Result<T> {
        if status != 0 || !self.errors.is_empty() || self.services.is_some() {
            return Err(crate::Error::Format);
        }
        let gate = self.reader.ok_or(crate::Error::Format)?;
        let (version, used) = self.input.ok_or(crate::Error::Format)?;
        gate.finish_desktop(&version, used, &self.output, run)
    }

    /// Bytes copied by all approved positional reader operations.
    #[cfg(feature = "source-plan")]
    pub fn source_extra_bytes(&self) -> usize {
        self.reader.as_ref().map_or(0, |reader| reader.extra_bytes())
    }

    /// Consume the successful reader and its pinned input together. There
    /// is no API for attaching a reply to another version or pathname.
    #[cfg(feature = "source-plan")]
    pub fn source_image<T>(
        self,
        status: i32,
        run: impl FnOnce(super::image::ConsoleImage<'_>, usize) -> T,
    ) -> crate::Result<T> {
        self.source_launch(status, |launch, used| {
            Ok(run(launch.into_static()?, used))
        })?
    }

    /// Consume the reply without allowing a linked command to bypass its
    /// interpreter. Compatibility callers can still request only static plans.
    #[cfg(feature = "source-plan")]
    pub fn source_launch<T>(
        self,
        status: i32,
        run: impl FnOnce(super::image::source::Launch<'_>, usize) -> T,
    ) -> crate::Result<T> {
        if status != 0 || !self.errors.is_empty() || self.services.is_some() {
            return Err(crate::Error::Format);
        }
        let gate = self.reader.ok_or(crate::Error::Format)?;
        let (version, used) = self.input.ok_or(crate::Error::Format)?;
        gate.finish(&version, used, &self.output, run)
    }

    /// Apply the reviewed-output UTF-8 and control-character policy. Zero
    /// instructions means the hardware executed the program without a counter.
    pub fn finish_reviewed(self, status: i32) -> crate::Result<crate::Output> {
        self.services.ok_or(crate::Error::Service)?.finish(status)
    }

    /// Take separate byte streams. Decoding after exit keeps UTF-8 working
    /// across writes and avoids inserting artificial newlines.
    pub fn into_streams(self) -> (Vec<u8>, Vec<u8>) {
        if let Some(services) = self.services {
            return services.streams();
        }
        (self.output, self.errors)
    }

    fn append(&mut self, stderr: bool, data: &[u8]) -> bool {
        if data.len() > OUTPUT_LIMIT - self.output.len() - self.errors.len() {
            return false;
        }
        let out = if stderr {
            &mut self.errors
        } else {
            &mut self.output
        };
        if out.try_reserve(data.len()).is_err() {
            return false;
        }
        out.extend_from_slice(data);
        true
    }

    fn write(&mut self, host: &impl Host, fd: u64, address: u64, len: u64) -> u64 {
        if !matches!(fd, 1 | 2) {
            return BAD_FD;
        }
        if len == 0 {
            return 0;
        }
        let length =
            len.min((OUTPUT_LIMIT - self.output.len() - self.errors.len()) as u64) as usize;
        if length == 0 {
            return -28i64 as u64;
        }
        let Some(bytes) = host.read(address, length) else {
            return FAULT;
        };
        if !self.append(fd == 2, bytes) {
            return -12i64 as u64;
        }
        length as u64
    }

    fn writev(&mut self, host: &impl Host, fd: u64, address: u64, count: u64) -> u64 {
        if !matches!(fd, 1 | 2) {
            return BAD_FD;
        }
        if count > 1024 {
            return INVALID;
        }
        if count == 0 {
            return 0;
        }
        let Some(table) = host.read(address, count as usize * 16) else {
            return FAULT;
        };
        let mut written = 0;
        for row in table.as_chunks::<16>().0.iter() {
            let at = u64::from_le_bytes(row[..8].try_into().unwrap());
            let len = u64::from_le_bytes(row[8..].try_into().unwrap());
            let n = self.write(host, fd, at, len);
            if (n as i64) < 0 {
                return if written == 0 { n } else { written };
            }
            written += n;
            if n != len {
                break;
            }
        }
        written
    }

    // The RTC provides whole seconds. Anchor it to the process clock
    // once to retain subsecond precision and avoid I/O on hot timer paths.
    fn realtime(&mut self, host: &impl Host) -> Option<(u64, u64)> {
        let now = host.nanos();
        let (seconds, start) = match self.wall {
            Some(pair) => pair,
            None => {
                let pair = (host.unix()?, now);
                self.wall = Some(pair);
                pair
            }
        };
        let elapsed = now.saturating_sub(start);
        Some((
            seconds.checked_add(elapsed / 1_000_000_000)?,
            elapsed % 1_000_000_000,
        ))
    }

    /// Dispatch Linux x86-64 register arguments. Unrecognized calls return
    /// ENOSYS and can never fall through to an Orbita SDK operation.
    pub fn linux(&mut self, host: &mut impl Host, nr: u64, args: [u64; 6]) -> Action {
        if self.platform != Platform::Linux {
            return Action::Exit(126);
        }
        #[cfg(feature = "source-desktop-disk")]
        if self.desktop_disk_request(nr) {
            // A missed unwind must never fall back to ordinary stdin.
            if let Some(reader) = self.reader.as_mut() {
                reader.deny_disk();
            }
            return Action::Exit(126);
        }
        #[cfg(feature = "source-plan")]
        if let Some(reader) = &mut self.reader {
            if nr == 17 {
                return if reader.read_extra(self.input.as_ref(), args, |bytes| host.write(args[1], bytes)) {
                    Action::Resume(args[2])
                } else {
                    Action::Exit(126)
                };
            }
            if !reader.accept(nr, args) {
                return Action::Exit(126);
            }
        }
        if let Some(services) = &mut self.services {
            return services.linux(host, nr, args);
        }
        let [a, b, c, d, _, _] = args;
        let result = match nr {
            0 if a == 0 => {
                let Some((bytes, offset)) = &mut self.input else {
                    return Action::Resume(0);
                };
                let rest = &bytes[*offset..];
                let count = rest.len().min(c as usize).min(OUTPUT_LIMIT);
                if count > 0 && !host.write(b, &rest[..count]) {
                    return Action::Resume(FAULT);
                }
                *offset += count;
                count as u64
            }
            0 => BAD_FD,
            1 => self.write(host, a, b, c),
            20 => self.writev(host, a, b, c),
            39 | 186 => self.pid as u64,
            60 | 231 => return Action::Exit((a & 255) as i32),
            63 => {
                let mut out = [0; 390];
                for (field, word) in out.as_chunks_mut::<65>().0.iter_mut().zip([
                    "Linux",
                    "orbita",
                    "6.1.0-orbita",
                    "#1 Orbita native ABI",
                    "x86_64",
                    "(none)",
                ]) {
                    field[..word.len()].copy_from_slice(word.as_bytes());
                }
                if host.write(a, &out) { 0 } else { FAULT }
            }
            96 => {
                if a != 0 {
                    let Some((sec, nanos)) = self.realtime(host) else {
                        return Action::Resume(-5i64 as u64);
                    };
                    let mut pair = [0; 16];
                    pair[..8].copy_from_slice(&sec.to_le_bytes());
                    pair[8..].copy_from_slice(&(nanos / 1000).to_le_bytes());
                    if !host.write(a, &pair) {
                        return Action::Resume(FAULT);
                    }
                }
                if b == 0 || host.write(b, &[0; 8]) {
                    0
                } else {
                    FAULT
                }
            }
            102 | 107 => self.uid as u64,
            104 | 108 => self.gid as u64,
            201 => {
                let Some((seconds, _)) = self.realtime(host) else {
                    return Action::Resume(-5i64 as u64);
                };
                if a == 0 || host.write(a, &seconds.to_le_bytes()) {
                    seconds
                } else {
                    FAULT
                }
            }
            228 | 229 => {
                let (sec, nanos) = match (nr, a) {
                    (229, 0 | 5) => (1, 0),
                    (229, 1 | 4 | 6 | 7) => (0, 1),
                    (228, 0 | 5) => {
                        let Some(time) = self.realtime(host) else {
                            return Action::Resume(-5i64 as u64);
                        };
                        time
                    }
                    (228, 1 | 4 | 6 | 7) => {
                        let ns = host.nanos();
                        (ns / 1_000_000_000, ns % 1_000_000_000)
                    }
                    _ => return Action::Resume(INVALID),
                };
                let mut bytes = [0; 16];
                bytes[..8].copy_from_slice(&sec.to_le_bytes());
                bytes[8..].copy_from_slice(&nanos.to_le_bytes());
                if (b == 0 && nr == 229) || host.write(b, &bytes) {
                    0
                } else {
                    FAULT
                }
            }
            // Static libc queries the existing stack quota via prlimit64.
            // Neither changes nor cross-process requests are permitted.
            302 if a != 0 && a != u64::from(self.pid) => -3i64 as u64,
            302 if c != 0 => -1i64 as u64,
            302 if b == 3 => {
                let mut limits = [0; 16];
                limits[..8].copy_from_slice(&STACK_SIZE.to_le_bytes());
                limits[8..].copy_from_slice(&STACK_SIZE.to_le_bytes());
                if d == 0 || host.write(d, &limits) {
                    0
                } else {
                    FAULT
                }
            }
            302 => INVALID,
            318 if c & !7 == 0 && c & 6 != 6 => {
                let mut bytes = [0; 256];
                let len = b.min(bytes.len() as u64) as usize;
                if len == 0 {
                    0
                } else if !host.random(&mut bytes[..len]) {
                    -11i64 as u64
                } else if host.write(a, &bytes[..len]) {
                    len as u64
                } else {
                    FAULT
                }
            }
            318 => INVALID,
            _ => NOSYS,
        };
        Action::Resume(result)
    }

    fn error(&mut self, number: u32) -> Action {
        self.last_error = number;
        Action::Resume(0)
    }

    /// Identify a checked Windows operation by its process-local slot.
    pub fn windows_import(&self, index: u64) -> Option<WinCall> {
        if self.platform != Platform::Windows {
            return None;
        }
        self.imports.get(usize::try_from(index).ok()?).copied()
    }

    /// After a rejected service, identify the static ABI operation without
    /// exposing command lines, input bytes, addresses, or a dialog's text.
    pub fn rejected_import(&self, index: u64) -> Option<&'static str> {
        if !self.services.as_ref()?.failed() {
            return None;
        }
        Some(self.windows_import(index)?.api().name())
    }

    /// Dispatch only a checked static or process-local operation. The fifth
    /// Win64 argument is above the return address and four home slots.
    pub fn windows(
        &mut self,
        host: &mut impl Host,
        index: u64,
        rip: u64,
        rsp: u64,
        [a, b, c, d]: [u64; 4],
    ) -> Action {
        let Some(&call) = self.imports.get(index as usize) else {
            return Action::Exit(126);
        };
        if self.platform != Platform::Windows
            || Some(rip) != super::gate_return(self.ia32, self.imports.len(), index)
        {
            return Action::Exit(126);
        }
        if self.ia32 {
            let Some(windows) = &mut self.services else {
                return Action::Exit(126);
            };
            return windows.call32(host, call, rsp);
        }
        if let Some(windows) = &mut self.services {
            return windows.call(host, call, [a, b, c, d], rsp);
        }
        let value = match call {
            WinCall::Exit => return Action::Exit(a as i32),
            WinCall::LastError => self.last_error as u64,
            WinCall::SetError => {
                self.last_error = a as u32;
                0
            }
            WinCall::Handle => match a as i32 {
                -11 => STDOUT,
                -12 => STDERR,
                _ => {
                    self.last_error = 6;
                    u64::MAX
                }
            },
            _ if call.extended() => return Action::Exit(126),
            _ if !matches!(a, STDOUT | STDERR) => return self.error(6),
            WinCall::Type => 2, // FILE_TYPE_CHAR
            WinCall::Mode => {
                if !host.write(b, &3u32.to_le_bytes()) {
                    return self.error(998);
                }
                1
            }
            WinCall::Write | WinCall::Console | WinCall::WideConsole => {
                let Some(fifth) = rsp.checked_add(40).and_then(|p| host.read(p, 8)) else {
                    return self.error(998);
                };
                if fifth != [0; 8] || (d == 0 && call == WinCall::Write) {
                    return self.error(87);
                }
                let count = c as u32 as usize;
                let width = if call == WinCall::WideConsole { 2 } else { 1 };
                if count > OUTPUT_LIMIT / width {
                    return self.error(8);
                }
                let bytes = if count == 0 {
                    &[][..]
                } else {
                    let Some(buf) = host.read(b, count * width) else {
                        return self.error(998);
                    };
                    buf
                };
                let utf8;
                let data = if width == 2 {
                    let words = bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&p| u16::from_le_bytes(p));
                    utf8 = char::decode_utf16(words)
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect::<String>();
                    utf8.as_bytes()
                } else {
                    bytes
                };
                let old = if a == STDERR {
                    self.errors.len()
                } else {
                    self.output.len()
                };
                if !self.append(a == STDERR, data) {
                    return self.error(8);
                }
                if d != 0 && !host.write(d, &(count as u32).to_le_bytes()) {
                    if a == STDERR {
                        self.errors.truncate(old);
                    } else {
                        self.output.truncate(old);
                    }
                    return self.error(998);
                }
                1
            }
            _ => return Action::Exit(126),
        };
        Action::Resume(value)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "storage")]
    mod desktop;
    use super::*;
    use alloc::vec;

    struct Memory([u8; 1024]);
    impl Host for Memory {
        fn read(&self, address: u64, length: usize) -> Option<&[u8]> {
            self.0.get(address as usize..)?.get(..length)
        }
        fn write(&mut self, address: u64, bytes: &[u8]) -> bool {
            let Some(dest) = self
                .0
                .get_mut(address as usize..)
                .and_then(|b| b.get_mut(..bytes.len()))
            else {
                return false;
            };
            dest.copy_from_slice(bytes);
            true
        }
        fn nanos(&self) -> u64 {
            2_000_000_003
        }
        fn unix(&self) -> Option<u64> {
            Some(54321)
        }
        fn random(&mut self, bytes: &mut [u8]) -> bool {
            bytes.fill(5);
            true
        }
    }

    fn linux() -> Console {
        let p = Program::parse(include_bytes!("../../tests/examples/hello.elf")).unwrap();
        Console::new(&p, 42, 1000, 1001)
    }
    fn windows() -> Console {
        let p = Program::parse(include_bytes!("../../tests/examples/hello.exe")).unwrap();
        Console::new(&p, 43, 1000, 1001)
    }

    #[test]
    fn direct_linux_input_is_binary_and_failed_reads_do_not_advance_it() {
        let bytes = Arc::new(vec![b'a', 0xff, 0, b'b']);
        let mut h = Memory([0; 1024]);
        for _ in 0..2 {
            let mut c = linux();
            c.bind_stdin(bytes.clone()).unwrap();
            assert!(c.bind_stdin(Arc::new(vec![])).is_err());
            assert_eq!(c.linux(&mut h, 0, [0, 100, 1, 0, 0, 0]), Action::Resume(1));
            assert_eq!(c.linux(&mut h, 0, [0, 1024, 4, 0, 0, 0]), Action::Resume(FAULT));
            assert_eq!(c.linux(&mut h, 0, [0, 101, u64::MAX, 0, 0, 0]), Action::Resume(3));
            assert_eq!(c.linux(&mut h, 0, [0, u64::MAX, 1, 0, 0, 0]), Action::Resume(0));
            assert_eq!(&h.0[100..104], bytes.as_slice());
        }
    }

    #[test]
    fn direct_windows_readfile_uses_only_the_pinned_binary_stream() {
        let program = Program::parse(include_bytes!("../../tests/examples/reader.exe")).unwrap();
        let stack = program.stack(b"reader.exe\0", b"", 0, 0, None).unwrap();
        let mut c = Console::new(&program, 44, 1000, 1000);
        let input = Arc::new(vec![0, 0xff, 4]);
        c.bind_stdin(input.clone()).unwrap();
        c.bind_windows(&stack, None).unwrap();
        assert!(c.bind_stdin(Arc::new(vec![])).is_err());
        let mut h = Memory([0; 1024]);
        let i = program.imports().iter().position(|&a| a == WinCall::Read).unwrap() as u64;
        for expected in [3u32, 0] {
            assert_eq!(c.windows(&mut h, i, GATES + i * STRIDE + 10, 0, [0x100, 128, 9, 64]),
                Action::Resume(1));
            assert_eq!(&h.0[64..68], &expected.to_le_bytes());
        }
        assert_eq!(&h.0[128..131], input.as_slice());
    }

    #[test]
    fn win64_only_the_selected_document_can_be_read_through_imports() {
        let task = crate::Task::new(
            "reader.exe",
            include_bytes!("../../tests/examples/reader.exe").to_vec(),
            &[],
        )
        .unwrap()
        .with_input("note.txt", b"private".to_vec())
        .unwrap();
        let bytes = task.native_image().unwrap().unwrap();
        let executable = super::super::image::read(&bytes).unwrap();
        let stack = executable.stack(b"reader.exe\0", b"", 0, 0, None).unwrap();
        let mut c = Console::new(&executable, 44, 1000, 1000);
        c.bind_windows(&stack, Some(&task)).unwrap();
        let mut h = Memory([0; 1024]);
        let mut call = |h: &mut Memory, api, args| {
            let i = executable.imports().iter().position(|&a| a == api).unwrap() as u64;
            c.windows(h, i, GATES + i * STRIDE + 10, 0, args)
        };
        let open = [96, 0x80000000, 1, 0];
        h.write(40, &3u64.to_le_bytes());
        h.write(96, b"o\0t\0h\0e\0r\0\0\0");
        assert_eq!(call(&mut h, WinCall::Open, open), Action::Resume(u64::MAX));
        h.write(96, b"n\0o\0t\0e\0.\0t\0x\0t\0\0\0");
        let Action::Resume(handle) = call(&mut h, WinCall::Open, open) else {
            panic!()
        };
        assert_ne!(handle, u64::MAX);
        h.write(40, &[0; 8]);
        assert_eq!(
            call(&mut h, WinCall::Read, [handle, 160, 12, 72]),
            Action::Resume(1)
        );
        assert_eq!(h.read(72, 4).unwrap(), 7u32.to_le_bytes());
        assert_eq!(h.read(160, 7).unwrap(), b"private");
        assert_eq!(
            call(&mut h, WinCall::Close, [handle, 0, 0, 0]),
            Action::Resume(1)
        );
        assert_eq!(
            call(&mut h, WinCall::Read, [handle, 160, 12, 72]),
            Action::Resume(0)
        );
        assert_eq!(
            call(&mut h, WinCall::Write, [1, 160, 7, 76]),
            Action::Resume(1)
        );
        assert_eq!(c.finish_reviewed(5).unwrap().stdout, "private");
    }

    #[test]
    fn win64_bad_read_buffer_traps_and_a_mismatched_review_cannot_start() {
        let task = crate::Task::new(
            "reader.exe",
            include_bytes!("../../tests/examples/reader.exe").to_vec(),
            &[],
        )
        .unwrap()
        .with_stdin(b"bytes".to_vec())
        .unwrap();
        let bytes = task.native_image().unwrap().unwrap();
        let executable = super::super::image::read(&bytes).unwrap();
        let mut c = Console::new(&executable, 44, 1000, 1000);
        let wrong = executable
            .stack(b"reader.exe\0extra\0", b"", 0, 0, None)
            .unwrap();
        assert_eq!(
            c.bind_windows(&wrong, Some(&task)),
            Err(crate::Error::Changed)
        );
        let stack = executable.stack(b"reader.exe\0", b"", 0, 0, None).unwrap();
        c.bind_windows(&stack, Some(&task)).unwrap();
        let mut h = Memory([0; 1024]);
        let i = executable
            .imports()
            .iter()
            .position(|&a| a == WinCall::Read)
            .unwrap() as u64;
        assert_eq!(
            c.windows(
                &mut h,
                i,
                GATES + STRIDE * i + 10,
                0,
                [0x100, u64::MAX - 1, 4, 16]
            ),
            Action::Exit(126)
        );
        assert_eq!(c.finish_reviewed(126), Err(crate::Error::Address));
    }

    #[test]
    fn reviewed_linux_has_a_private_input_cursor_and_enforces_text_output() {
        let task = crate::Task::new(
            "gunzip",
            include_bytes!("../../../../assets/test-kit/hello.orbimg").to_vec(),
            &[],
        )
        .unwrap()
        .with_stdin(b"bytes".to_vec())
        .unwrap();
        let data = task.native_image().unwrap().unwrap();
        let p = super::super::image::read(&data).unwrap();
        assert!(
            p.regions()
                .iter()
                .all(|r| !r.data().starts_with(b"\x7fELF"))
        );
        let converted = crate::Task::new("gunzip.orbimg", data.clone().into_owned(), &[]).unwrap();
        assert!(matches!(
            converted.native_image(),
            Some(Ok(alloc::borrow::Cow::Borrowed(_)))
        ));
        let mut h = Memory([0; 1024]);
        for _ in 0..2 {
            let mut c = Console::new(&p, 44, 1000, 1000);
            c.bind_linux(&task).unwrap();
            assert!(c.bind_linux(&task).is_err());
            assert_eq!(c.linux(&mut h, 0, [0, 80, 2, 0, 0, 0]), Action::Resume(2));
            assert_eq!(c.linux(&mut h, 0, [0, 82, 8, 0, 0, 0]), Action::Resume(3));
            assert_eq!(c.linux(&mut h, 0, [0, 85, 5, 0, 0, 0]), Action::Resume(0));
            assert_eq!(c.linux(&mut h, 1, [1, 80, 5, 0, 0, 0]), Action::Resume(5));
            assert_eq!(c.linux(&mut h, 60, [42, 0, 0, 0, 0, 0]), Action::Exit(42));
            assert_eq!(c.finish_reviewed(42).unwrap().stdout, "bytes");
        }
        let mut c = linux();
        c.bind_linux(&task).unwrap();
        assert_eq!(c.linux(&mut h, 1, [1, 0, 4, 0, 0, 0]), Action::Resume(4));
        assert_eq!(c.finish_reviewed(0), Err(crate::Error::Output));
    }

    #[test]
    fn reviewed_linux_cannot_use_an_sdk_number_or_an_unselected_path() {
        let task = crate::Task::new(
            "linux",
            include_bytes!("../../../../assets/test-kit/hello.orbimg").to_vec(),
            &[],
        )
        .unwrap();
        let mut h = Memory([0; 1024]);
        for nr in [2, 9, 11, 257, 0x4f52_00be] {
            let mut c = linux();
            c.bind_linux(&task).unwrap();
            assert_eq!(c.linux(&mut h, nr, [0; 6]), Action::Exit(126));
            assert_eq!(
                c.finish_reviewed(126),
                Err(crate::Error::LinuxService(
                    nr.try_into().unwrap_or(u16::MAX)
                ))
            );
        }
        task.cancellation().cancel();
        assert_eq!(linux().bind_linux(&task), Err(crate::Error::Cancelled));
        let bad = crate::Task::new("bad", b"\x7fELF".to_vec(), &[]).unwrap();
        assert!(matches!(bad.native_image(), Some(Err(_))));
    }

    #[test]
    fn relocation_above_the_stack_can_seal_but_never_turn_stack_pages_read_only() {
        let mut p = Program::parse(include_bytes!("../../../../assets/test-kit/hello.orbimg")).unwrap();
        // Exercise the fixed and relocated layouts through the real map
        // builder. The last range by address belongs to the PIE here.
        let data = crate::native::PIE_LOAD + 0x318b000;
        p.regions.push(crate::native::Region {
            #[cfg(feature = "source-plan")]
            prefix: 0,
            address: data, length: 0x8c000, rights: 3, data: alloc::borrow::Cow::Borrowed(&[]),
        });
        let mut map = p.address_space();
        assert!(map.seal(data, 0x8a000));
        assert!(map.allows(data, 0x8c000, false));
        assert!(!map.allows(data, 1, true));
        assert!(map.allows(data + 0x8a000, 4096, true));
        assert!(!map.seal(data, 4096));
        assert!(!map.seal(STACK_BASE, 4096));
        assert!(!map.seal(STACK_BASE + STACK_SIZE - 4096, 4096));
        assert!(map.allows(STACK_BASE, STACK_SIZE as usize, true));
    }

    #[test]
    fn pe32_stack_remains_writable_after_splitting_an_image_mapping() {
        let stack = crate::native::ia32::STACK;
        let mut map = AddressSpace {
            areas: vec![(0x400000, 0x403000, 3), (stack, stack + STACK_SIZE, 3)],
            stack,
        };
        assert!(map.seal(0x401000, 4096));
        assert!(!map.seal(stack, 4096));
        assert!(!map.seal(stack + 4096, 4096));
        assert!(map.allows(stack, STACK_SIZE as usize, true));
    }

    #[test]
    fn read_only_relocation_pages_keep_neighboring_data_writable() {
        let mut m = AddressSpace {
            areas: vec![(0x1000, 0x6000, 3), (STACK_BASE, STACK_BASE + STACK_SIZE, 3)],
            stack: STACK_BASE,
        };
        assert!(!m.seal(0x1001, 0x1000));
        assert!(!m.seal(0x1000, u64::MAX));
        assert!(!m.seal(STACK_BASE, 4096));
        assert!(m.seal(0x2000, 0x2000));
        assert!(m.allows(0x1000, 0x5000, false));
        assert!(!m.allows(0x1fff, 2, true));
        assert!(m.allows(0x1fff, 1, true));
        assert!(m.allows(0x4000, 0x2000, true));
        assert!(!m.seal(0x3000, 0x2000));
        assert!(m.seal(0x4000, 4096));
    }

    #[test]
    fn address_checks_cross_boundaries_but_never_holes_or_overflow() {
        let map = AddressSpace {
            areas: vec![(10, 20, 3), (20, 30, 1), (31, 40, 3)],
            stack: STACK_BASE,
        };
        assert!(map.allows(10, 20, false));
        assert!(map.allows(10, 10, true));
        assert!(!map.allows(10, 11, true));
        assert!(!map.allows(9, 2, false));
        assert!(!map.allows(19, 13, false));
        assert!(!map.allows(31, usize::MAX, false));
        let p = Program::parse(include_bytes!("../../tests/examples/hello.elf")).unwrap();
        let actual = p.address_space();
        assert!(actual.allows(p.entry(), 1, false));
        assert!(!actual.allows(p.entry(), 1, true));
        assert!(!actual.allows(GATES, 1, false));
        assert!(actual.allows(STACK_BASE, STACK_SIZE as usize, true));
        assert!(!actual.allows(STACK_BASE + STACK_SIZE, 1, true));
    }

    #[test]
    fn linux_process_preserves_streams_across_partial_vectors_and_errors() {
        let mut c = linux();
        let mut h = Memory([0; 1024]);
        h.write(80, b"abc");
        for (i, n) in [80u64, 2, 82, 1, 1024, 2].iter().enumerate() {
            h.write(8 * i as u64, &n.to_le_bytes());
        }
        assert_eq!(c.linux(&mut h, 20, [1, 0, 3, 0, 0, 0]), Action::Resume(3));
        assert_eq!(c.linux(&mut h, 1, [2, 82, 1, 0, 0, 0]), Action::Resume(1));
        assert_eq!(
            c.linux(&mut h, 1, [3, 82, 1, 0, 0, 0]),
            Action::Resume(BAD_FD)
        );
        assert_eq!(
            c.linux(&mut h, 1, [1, u64::MAX, 1, 0, 0, 0]),
            Action::Resume(FAULT)
        );
        assert_eq!(c.linux(&mut h, 231, [0x117; 6]), Action::Exit(23));
        assert_eq!(c.into_streams(), (b"abc".to_vec(), b"c".to_vec()));
    }

    #[test]
    fn static_libc_timeval_and_stack_queries_use_real_limits_and_checked_output() {
        let mut c = linux();
        let mut h = Memory([0xff; 1024]);
        c.wall = Some((500, 987_654_321));
        assert_eq!(c.linux(&mut h, 96, [16, 40, 0, 0, 0, 0]), Action::Resume(0));
        assert_eq!(h.read(16, 8).unwrap(), 501u64.to_le_bytes());
        assert_eq!(h.read(24, 8).unwrap(), 12345u64.to_le_bytes());
        assert_eq!(h.read(40, 8).unwrap(), [0; 8]);
        assert_eq!(
            c.linux(&mut h, 96, [1016, 0, 0, 0, 0, 0]),
            Action::Resume(FAULT)
        );
        assert_eq!(c.linux(&mut h, 302, [0, 3, 0, 48, 0, 0]), Action::Resume(0));
        for start in [48, 56] {
            assert_eq!(h.read(start, 8).unwrap(), STACK_SIZE.to_le_bytes());
        }
        assert_eq!(c.linux(&mut h, 302, [42, 3, 0, 0, 0, 0]), Action::Resume(0));
        assert_eq!(
            c.linux(&mut h, 302, [1, 3, 0, 48, 0, 0]),
            Action::Resume(-3i64 as u64)
        );
        assert_eq!(
            c.linux(&mut h, 302, [0, 3, 48, 0, 0, 0]),
            Action::Resume(-1i64 as u64)
        );
        assert_eq!(
            c.linux(&mut h, 302, [0, 3, 0, 1020, 0, 0]),
            Action::Resume(FAULT)
        );
    }

    #[test]
    fn linux_identity_times_random_and_unknown_calls_use_only_their_abi() {
        let mut c = linux();
        let mut h = Memory([0; 1024]);
        for (nr, expected) in [
            (39, 42),
            (186, 42),
            (102, 1000),
            (108, 1001),
            (201, 54321),
            (999, NOSYS),
        ] {
            assert_eq!(c.linux(&mut h, nr, [0; 6]), Action::Resume(expected));
        }
        assert_eq!(c.linux(&mut h, 228, [1, 16, 0, 0, 0, 0]), Action::Resume(0));
        assert_eq!(h.read(16, 8).unwrap(), 2u64.to_le_bytes());
        assert_eq!(h.read(24, 8).unwrap(), 3u64.to_le_bytes());
        assert_eq!(
            c.linux(&mut h, 318, [32, 512, 0, 0, 0, 0]),
            Action::Resume(256)
        );
        assert_eq!(h.read(32, 256).unwrap(), [5; 256]);
        assert_eq!(c.linux(&mut h, 318, [32, 2, 4, 0, 0, 0]), Action::Resume(2));
        assert_eq!(
            c.linux(&mut h, 318, [32, 2, 6, 0, 0, 0]),
            Action::Resume(INVALID)
        );
        assert_eq!(c.linux(&mut h, 63, [1020; 6]), Action::Resume(FAULT));
        assert_eq!(c.linux(&mut h, 63, [16; 6]), Action::Resume(0));
        assert_eq!(h.read(16, 6).unwrap(), b"Linux\0");
    }

    #[test]
    fn win64_import_sites_are_bound_to_this_process_and_reject_invalid_outputs() {
        let mut c = windows();
        let mut h = Memory([0; 1024]);
        h.write(128, b"hello");
        assert_eq!(c.linux(&mut h, 60, [0; 6]), Action::Exit(126));
        assert_eq!(
            c.windows(&mut h, 1, GATES + 10, 0, [0; 4]),
            Action::Exit(126)
        );
        assert_eq!(
            c.windows(&mut h, 3, GATES + 58, 0, [0; 4]),
            Action::Exit(126)
        );
        assert_eq!(
            c.windows(&mut h, 1, GATES + 26, 0, [(-11i64) as u64, 0, 0, 0]),
            Action::Resume(STDOUT)
        );
        assert_eq!(
            c.windows(&mut h, 2, GATES + 42, 0, [STDOUT, 128, 5, 1021]),
            Action::Resume(0)
        );
        assert_eq!(
            c.windows(&mut h, 2, GATES + 42, 0, [STDOUT, 128, 5, 80]),
            Action::Resume(1)
        );
        assert_eq!(h.read(80, 4).unwrap(), 5u32.to_le_bytes());
        assert_eq!(
            c.windows(&mut h, 0, GATES + 10, 0, [27, 0, 0, 0]),
            Action::Exit(27)
        );
        assert_eq!(c.into_streams(), (b"hello".to_vec(), vec![]));
    }

    #[test]
    fn win64_wide_console_counts_utf16_units_and_detects_overlapped_io() {
        let mut c = windows();
        c.imports = vec![WinCall::WideConsole, WinCall::LastError];
        let mut h = Memory([0; 1024]);
        let text = "Я🌍";
        let buf: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        h.write(128, &buf);
        h.write(40, &[1]);
        assert_eq!(
            c.windows(&mut h, 0, GATES + 10, 0, [STDERR, 128, 3, 80]),
            Action::Resume(0)
        );
        assert_eq!(
            c.windows(&mut h, 1, GATES + 26, 0, [0; 4]),
            Action::Resume(87)
        );
        h.write(40, &[0]);
        assert_eq!(
            c.windows(&mut h, 0, GATES + 10, 0, [STDERR, 128, 3, 80]),
            Action::Resume(1)
        );
        assert_eq!(h.read(80, 4).unwrap(), 3u32.to_le_bytes());
        assert_eq!(c.into_streams(), (vec![], text.as_bytes().to_vec()));
    }
}
