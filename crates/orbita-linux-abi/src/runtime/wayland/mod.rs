//! Private display for a single application tree. Local sockets remain
//! inside the process family. No host display or device handles are used.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{
    Machine,
    domain::{Named, Namespace},
    events::{HUP, IN, Passed},
    unix::Local,
};
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::Rc;
use crate::time::Instant;

#[cfg(not(feature = "tools"))]
mod native;
#[cfg(not(feature = "tools"))]
pub use native::{Desktop, ParkedDesktop, Statistics, Step, WindowFailure};
#[cfg(not(feature = "tools"))]
pub use shm::WindowFrame;
#[cfg(all(feature = "source-desktop-disk", not(any(feature = "tools", target_os = "orbita"))))]
pub use native::SourceTcp;
#[cfg(all(feature = "source-tcp-reopen", not(any(feature = "tools", target_os = "orbita"))))]
pub use native::{ReadBlocks, RecentProgram};
mod geometry;
#[cfg(all(any(feature = "syscall-tail", feature = "input-profile"), not(feature = "tools")))]
mod gesture;
#[cfg(not(feature = "tools"))]
mod refresh;
#[cfg(not(feature = "tools"))]
mod keyboard;
#[cfg(not(feature = "tools"))]
mod keymap;
#[cfg(all(feature = "source-origin", not(feature = "tools")))]
mod selection;
mod objects;
#[cfg(feature = "source-child-proof")]
mod rejection;
mod outputs;
#[cfg(all(feature = "initial-paint", not(feature = "tools")))]
mod paint;
mod pointer;
mod popup;
mod positioner;
mod preview;
#[cfg(feature = "tools")]
mod session;
mod shm;
#[cfg(feature = "tools")]
pub use session::{WindowProfile, capture_telegram, window};
mod surface;
mod wire;

use shm::{Buffer, Pixels, Pool, Queue};
use surface::Surface;
use wire::{Arg::*, Request, event};

type Result<T> = core::result::Result<T, &'static str>;
pub(in crate::runtime) const MAX_CLIENTS: usize = 4;
const MAX_OBJECTS: usize = 512;
const MAX_RIGHTS: usize = 32;
const MAX_STREAM: usize = 128 << 10;
const REFRESH_HZ: u32 = 60;

/// Maximum completed worker handoffs for an interactive display before configure.
#[cfg(not(feature = "tools"))]
pub const WORKER_HANDOFF_LIMIT: u16 = if cfg!(feature = "extended-batch") { 256 } else { 128 };

/// Active policy, not merely the build request. Other scheduler experiments
/// keep their original behaviour if features are unified.
#[cfg(all(any(feature = "repeat-profile", feature = "worker-budget"), not(feature = "tools")))]
pub const REPEAT_HANDOFF: bool = (cfg!(feature = "repeat-handoff")
    || cfg!(all(feature = "worker-budget", not(feature = "repeat-profile")))) && !cfg!(any(
    feature = "parallel-quantum", feature = "baseline-rotation", feature = "baseline-batch",
    feature = "extended-batch", feature = "batch-turn",
));

// An existing repeat-profile pair must keep the combined limit.
#[cfg(all(feature = "worker-budget", not(feature = "tools")))]
pub(super) const SPLIT_BUDGET: bool = REPEAT_HANDOFF && !cfg!(feature = "repeat-profile");

// A single number earns one return. Only alternating pairs may
// continue the same offer. An interruption always ends the series.
#[cfg(all(feature = "worker-budget", not(feature = "tools")))]
pub(super) const EXTRA_RETURNS: u8 = if cfg!(feature = "worker-balance") {
    6
} else if cfg!(feature = "worker-series") {
    2
} else {
    0
};

/// A packed RGB display buffer for the command-line tools.
#[cfg(any(test, feature = "tools"))]
pub struct Frame {
    /// Tightly packed RGB pixels in row-major order.
    pub rgb: Vec<u8>,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Lifetime and identity of the source surface, if still available.
    pub owner: Option<Rc<(u32, u32)>>,
}

pub(super) struct Display {
    socket: Named,
    #[cfg(not(feature = "tools"))]
    keymap: Option<keyboard::Map>,
    #[cfg(all(feature = "source-origin", not(feature = "tools")))]
    selection: Option<selection::Shared>,
    clients: Vec<Client>,
    start: Instant,
    diagnostic: bool,
    interactive: bool,
    client_frame: bool,
    frame: Queue,
}

impl Display {
    pub(super) fn new(namespace: &mut Namespace) -> Result<Self> {
        Ok(Self {
            socket: namespace
                .service_listener("/run/user/1000/wayland-0", MAX_CLIENTS)
                .map_err(|_| "Wayland socket in use")?,
            #[cfg(all(feature = "source-origin", not(feature = "tools")))]
            selection: None,
            clients: Vec::new(),
            #[cfg(not(feature = "tools"))]
            keymap: None,
            start: Instant::now(),
            diagnostic: false,
            interactive: false,
            client_frame: false,
            frame: Queue::default(),
        })
    }

    /// Give an interactive client's leader a bounded chance to build its
    /// first top-level. Never restart this budget on reconnect or unmap.
    pub(super) fn take_startup_turn(&mut self, _after_batch: bool) -> bool {
        if !self.interactive || self.clients.is_empty() {
            return false;
        }
        let Some(stats) = self.frame.metrics.as_deref_mut() else { return false };
        if stats.commits != 0 || stats.leader_turns >= 512 {
            return false;
        }
        if stats.initial_configure {
            #[cfg(all(feature = "initial-paint", not(feature = "tools")))]
            let painting = !_after_batch && self.clients.iter_mut().any(Client::take_paint_turn);
            #[cfg(not(all(feature = "initial-paint", not(feature = "tools"))))]
            let painting = false;
            if !painting {
                return false;
            }
        }
        stats.leader_turns += 1;
        #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
        if _after_batch {
            stats.batch_turns += 1;
        }
        true
    }

    #[cfg(not(feature = "tools"))]
    pub(super) fn allow_batch_handoff(&self, #[cfg(feature = "worker-budget")] short: bool) -> bool {
        self.interactive && !self.clients.is_empty()
            && self.frame.metrics.as_deref().is_some_and(|stats| {
                if stats.initial_configure || stats.commits != 0 {
                    return false;
                }
                // Redistribute at most the original 128 + 384 turns.
                // The full-batch limit still bounds interrupted series.
                #[cfg(feature = "worker-balance")]
                if SPLIT_BUDGET && stats.batch_handoffs.saturating_add(stats.short_handoffs) >= 512 {
                    return false;
                }
                // The last full handoff can still earn its short returns.
                // Missed offers do not replenish the full budget.
                #[cfg(feature = "worker-budget")]
                if SPLIT_BUDGET && short {
                    let limit = stats.batch_handoffs.min(WORKER_HANDOFF_LIMIT);
                    return stats.short_handoffs < limit * (1 + u16::from(EXTRA_RETURNS));
                }
                stats.batch_handoffs < WORKER_HANDOFF_LIMIT
            })
    }

    #[cfg(not(feature = "tools"))]
    pub(super) fn record_batch_handoff(&mut self, #[cfg(feature = "worker-budget")] short: bool) {
        if let Some(stats) = self.frame.metrics.as_deref_mut() {
            #[cfg(feature = "worker-budget")]
            if SPLIT_BUDGET && short {
                stats.short_handoffs += 1;
                return;
            }
            stats.batch_handoffs += 1;
        }
    }

    fn accept_clients(&mut self, trace: bool) {
        while let Ok((_, stream)) = self.socket.accept(|_| Ok(())) {
            if self.clients.len() < MAX_CLIENTS {
                if let Some(stats) = &mut self.frame.metrics {
                    stats.connected += 1;
                }
                if trace {
                    println!("elf: Wayland client connected");
                }
                let mut client = Client::new(stream);
                client.interactive = self.interactive;
                #[cfg(not(feature = "tools"))]
                {
                    client.keymap = self.keymap.clone();
                    #[cfg(feature = "source-origin")]
                    if self.interactive && self.keymap.is_some() {
                        let hub = self.selection.get_or_insert_with(Default::default);
                        client.selection = Some(selection::Link::new(hub.clone()));
                    }
                }
                client.client_frame = self.client_frame;
                self.clients.push(client);
            }
        }
    }

    fn pump(&mut self, cx: &mut Pixels<'_>, trace: bool) {
        let start = self.start;
        self.pump_with(cx, trace, || start.elapsed().as_millis() as u64);
    }

    fn pump_with(&mut self, cx: &mut Pixels<'_>, trace: bool, elapsed_ms: impl Fn() -> u64) {
        let previous = self.clients.len();
        if self.socket.ready() & IN != 0 {
            self.accept_clients(trace);
        }
        // A blocked reply or committed frame callback can outlive its
        // request. Read one clock sample for all clients needing service.
        let mut timestamp = None;
        self.clients.retain_mut(|client| {
            let ready = client.socket.ready();
            if ready & (IN | HUP) == 0 && !client.has_pending_output() {
                return true;
            }
            let ms = *timestamp.get_or_insert_with(&elapsed_ms);
            match client.pump(cx, &mut self.frame, ms, trace, ready) {
                Ok(open) => open,
                Err(why) => {
                    if let Some(stats) = &mut self.frame.metrics {
                        #[cfg(feature = "source-child-proof")]
                        stats.rejection.get_or_insert_with(|| rejection::transport(why));
                        stats.errors += 1;
                        stats.last = Some(why);
                    }
                    if trace {
                        println!("elf: Wayland client disconnected: {why}");
                    }
                    false
                }
            }
        });
        // A data offer can need work on a different, otherwise idle connection.
        #[cfg(all(feature = "source-origin", not(feature = "tools")))]
        if self.selection.as_ref().is_some_and(selection::changed) {
            self.clients.retain_mut(|client| {
                if let Err(why) = client.selection_events().and_then(|()| client.flush()) {
                    if let Some(stats) = &mut self.frame.metrics {
                        #[cfg(feature = "source-child-proof")]
                        stats.rejection.get_or_insert_with(|| rejection::transport(why));
                        stats.errors += 1;
                        stats.last = Some(why);
                    }
                    return false;
                }
                true
            });
        }
        if self.clients.len() != previous {
            self.socket
                .set_service_slots(MAX_CLIENTS - self.clients.len());
        }
    }
}

impl Machine<'_> {
    pub(super) fn start_display(&mut self, env: &mut Vec<String>) -> Result<()> {
        let key = "/run/user/1000/wayland-0";
        if self.fs.links.contains_key(key)
            || self.fs.files.contains_key(key)
            || self.fs.dirs.contains(key)
        {
            return Err("Wayland socket in use");
        }
        self.display = Some(Box::new(Display::new(&mut self.domain)?));
        if self
            .fs
            .files
            .contains_key("/usr/lib/locale/C.utf8/LC_CTYPE")
        {
            env.retain(|var| !var.starts_with("LANG="));
            env.push("LANG=C.UTF-8".into());
        }
        env.extend(
            [
                "WAYLAND_DISPLAY=wayland-0",
                "XDG_SESSION_TYPE=wayland",
                "QT_QPA_PLATFORM=wayland",
                "QT_QUICK_BACKEND=software",
            ]
            .map(String::from),
        );
        Ok(())
    }

    #[cfg(all(feature = "source-outcome", not(feature = "tools")))]
    pub(super) fn outcome_phase(&self) -> u8 {
        match self.display.as_ref().and_then(|d| d.frame.metrics.as_ref()) {
            Some(f) if f.commits != 0 => 4,
            Some(f) if f.initial_configure => 3,
            Some(f) if f.connected != 0 => 2,
            Some(_) => 1,
            None => 0,
        }
    }

    // Only the interactive desktop can consume a snapshot. Do not cut
    // a turn short for a detached surface or a recycled object number.
    #[cfg(all(feature = "frame-turn", not(feature = "tools")))]
    pub(super) fn frame_ready(&self) -> bool {
        self.slice_deadline.is_some() && self.display.as_ref().is_some_and(|display| {
            display.interactive && display.frame.ready_owner().is_some_and(|owner| {
                display.clients.iter().any(|client| client.surface_id(owner).is_some())
            })
        })
    }

    pub(super) fn service_display(&mut self) {
        if let Some(display) = &mut self.display {
            let mut cx = Pixels {
                fs: &self.fs,
                locks: &mut self.locks,
                memory: &self.vm,
                family: &self.family,
            };
            display.pump(&mut cx, self.trace || display.diagnostic);
            #[cfg(all(feature = "launch-profile", not(feature = "tools")))]
            if let Some(frames) = &display.frame.metrics {
                self.launch.wayland(frames);
            }
        }
    }
}

enum Object {
    Display,
    Registry,
    Compositor,
    Output(u32),
    XdgOutputManager(u32),
    XdgOutput,
    Seat(u32),
    Pointer(pointer::Pointer),
    #[cfg(not(feature = "tools"))]
    Keyboard(keyboard::Keyboard),
    #[cfg(all(feature = "source-origin", not(feature = "tools")))]
    Data(selection::Data),
    Shm,
    Pool(Pool),
    Buffer(Rc<Buffer>),
    Region,
    Callback,
    Surface(Surface),
    Shell,
    ShellSurface(u32),
    Toplevel(u32),
    Positioner(positioner::Positioner),
    Popup(u32),
    DecorationManager,
    Decoration(u32),
}

struct Client {
    socket: Local,
    objects: BTreeMap<u32, Object>,
    bytes: Vec<u8>,
    rights: VecDeque<Passed>,
    output: Vec<u8>,
    outgoing: VecDeque<(usize, Passed)>,
    #[cfg(not(feature = "tools"))]
    refresh: refresh::Refresh,
    #[cfg(not(feature = "tools"))]
    keymap: Option<keyboard::Map>,
    #[cfg(all(feature = "source-origin", not(feature = "tools")))]
    selection: Option<selection::Link>,
    serial: u32,
    trace_budget: u32,
    interactive: bool,
    client_frame: bool,
    current: u32,
    #[cfg(all(feature = "initial-paint", not(feature = "tools")))]
    paint: Option<paint::Paint>,
    grab: Option<pointer::Grab>,
    popups: Vec<popup::Layer>,
    swallow_release: bool,
}

impl Client {
    fn new(socket: Local) -> Self {
        Self {
            socket,
            objects: BTreeMap::from([(1, Object::Display)]),
            bytes: Vec::new(),
            rights: VecDeque::new(),
            output: Vec::new(),
            outgoing: VecDeque::new(),
            #[cfg(not(feature = "tools"))]
            refresh: refresh::Refresh::default(),
            #[cfg(not(feature = "tools"))]
            keymap: None,
            #[cfg(all(feature = "source-origin", not(feature = "tools")))]
            selection: None,
            serial: 0,
            trace_budget: 128,
            interactive: false,
            client_frame: false,
            current: 0,
            #[cfg(all(feature = "initial-paint", not(feature = "tools")))]
            paint: None,
            grab: None,
            popups: Vec::new(),
            swallow_release: false,
        }
    }

    fn advance_serial(serial: &mut u32) -> u32 {
        *serial = serial.wrapping_add(1).max(1);
        *serial
    }

    fn next_serial(&mut self) -> u32 {
        Self::advance_serial(&mut self.serial)
    }

    fn has_pending_output(&self) -> bool {
        #[cfg(not(feature = "tools"))]
        if self.refresh.pending() {
            return true;
        }
        !self.output.is_empty()
    }

    fn create(&mut self, id: u32, obj: Object) -> Result<()> {
        if !(2..0xff00_0000).contains(&id)
            || self.current == id
            || self.objects.contains_key(&id)
            || self.objects.len() >= MAX_OBJECTS - 1
        {
            return Err("duplicate, reserved, or excessive object ID");
        }
        self.objects.insert(id, obj);
        Ok(())
    }

    fn callback(&mut self, id: u32, value: u32) -> Result<()> {
        if !matches!(self.objects.remove(&id), Some(Object::Callback)) {
            return Err("missing callback");
        }
        event(&mut self.output, id, 0, &[Word(value)])?;
        event(&mut self.output, 1, 1, &[Word(id)])
    }

    fn process(
        &mut self,
        cx: &mut Pixels<'_>,
        view: &mut Queue,
        ms: u32,
        trace: bool,
    ) -> Result<()> {
        let input = core::mem::take(&mut self.bytes);
        let mut at = 0;
        while let Some((r, n)) = Request::read(&input[at..])? {
            let id = r.id;
            let mut object = self.objects.remove(&id).ok_or("unknown object ID")?;
            self.current = id;
            if let Some(stats) = &mut view.metrics {
                stats.requests += 1;
            }
            if trace && self.trace_budget != 0 {
                println!(
                    "elf: Wayland {}@{id} opcode={} bytes={n}",
                    object.name(),
                    r.opcode
                );
                self.trace_budget -= 1;
            }
            #[cfg(feature = "source-child-proof")]
            let opcode = r.opcode;
            let dispatched = self.dispatch(r, &mut object, cx, view, ms);
            #[cfg(feature = "source-child-proof")]
            if let Err(why) = dispatched
                && let Some(stats) = &mut view.metrics
            {
                stats.rejection.get_or_insert_with(|| rejection::request(&object, opcode, why));
            }
            if dispatched? {
                self.objects.insert(id, object);
            } else if id < 0xff00_0000 {
                // Only client-allocated IDs wait for wl_display.delete_id.
                event(&mut self.output, 1, 1, &[Word(id)])?;
            }
            self.current = 0;
            at += n;
        }
        self.bytes = input;
        self.bytes.drain(..at);
        Ok(())
    }

    fn pump(
        &mut self,
        cx: &mut Pixels<'_>,
        frame: &mut Queue,
        ms: u64,
        trace: bool,
        mut ready: u32,
    ) -> Result<bool> {
        // Deliver only earlier commits. New requests in this batch are
        // eligible starting with the next output refresh.
        #[cfg(not(feature = "tools"))]
        self.refresh_frames(ms)?;
        // A bounded amount of work between guest turns. Leave partial packets
        // and response backpressure in the private socket until the next call.
        for _ in 0..8 {
            if ready & IN == 0 {
                break;
            }
            let mut scratch = [0; 8192];
            let (n, rights) = match self.socket.receive_service(&mut scratch) {
                Ok((0, _)) => return Ok(false),
                Ok(data) => data,
                Err(11) => break,
                Err(_) => return Err("stream receive failed"),
            };
            if self.bytes.len() + n > MAX_STREAM || self.rights.len() + rights.len() > MAX_RIGHTS {
                return Err("Wayland stream limit");
            }
            self.bytes.extend_from_slice(&scratch[..n]);
            self.rights.extend(rights);
            self.process(cx, frame, ms as u32, trace)?;
            ready = self.socket.ready();
        }
        self.flush()?;
        Ok(ready & HUP == 0)
    }

    /// Keep each descriptor on the first byte of its own event. Short
    /// writes after that byte must not duplicate the file, and EAGAIN
    /// must keep the original file alive until the socket accepts it.
    fn flush(&mut self) -> Result<()> {
        // Keep offsets relative to the original buffer for this whole burst.
        // A successful enqueue owns a copy, so only the unsent suffix needs
        // moving, once, even if several replies carry separate files.
        let mut sent = 0;
        let mut result = Ok(());
        for _ in 0..=MAX_RIGHTS {
            if sent == self.output.len() {
                break;
            }
            let mut attached = Vec::new();
            if let Some((at, file)) = self.outgoing.front()
                && *at == sent
            {
                attached.push(file.clone());
            }
            let index = attached.len();
            let limit = self.outgoing.get(index).map_or(self.output.len(), |item| item.0);
            let n = match self.socket.enqueue(&self.output[sent..limit], attached, 1) {
                Ok(0) | Err(11 | 109) => break,
                Ok(n) => n as usize,
                Err(_) => {
                    result = Err("stream send failed");
                    break;
                }
            };
            if index != 0 {
                self.outgoing.pop_front();
            }
            sent += n;
        }
        if sent != 0 {
            for (at, _) in &mut self.outgoing {
                *at -= sent;
            }
            self.output.drain(..sent);
        }
        result
    }
}

#[cfg(test)]
mod tests;
