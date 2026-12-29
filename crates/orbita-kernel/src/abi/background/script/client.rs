//! The SDK client can start a private, unprivileged peer. It cannot
//! obtain the executable, attach to another tab or choose a PID. There
//! is no nested user entry from a syscall or callback.
use super::*;

pub(in crate::abi::background) struct Peer(Channel);
pub(in crate::abi::background) type Client = orbita_process::worker::Client<Peer>;

impl Drop for Peer {
    fn drop(&mut self) {
        self.0.lock().close();
    }
}

pub(in crate::abi::background) fn readable(client: &Client, now: u64) -> bool {
    client
        .outstanding()
        .is_none_or(|p| p.0.lock().readable(now))
}

pub(in crate::abi) fn request(op: u64, r: orbita_abi::SyscallReq) -> u64 {
    const FAILED: u64 = u64::MAX;
    if !RING3_EXEC.load(Ordering::Relaxed)
        || !syscall::ring3_active()
        || executing()
        || !crate::scheduler::owns_context(syscall::captured_frame().cr3)
        || syscall::switch_pending()
    {
        return FAILED;
    }
    let mut slot = BRIDGE.lock();
    let Some(b) = slot
        .as_mut()
        .filter(|b| b.owner == live_pid() && b.script.is_none())
    else {
        return FAILED;
    };
    // This restricts the feature to the browser's SDK surface, and grants
    // no authority over an existing document, filesystem, network or window.
    if b.workspace_name != Some("browser") || b.inbox.closed() || r.a4 != 0 {
        return FAILED;
    }
    let client = &mut b.client;
    let now = monotonic_ms();
    if op == nr::REALM_OPEN {
        if r.a1 | r.a2 | r.a3 != 0 || !RUNTIME.lock().as_ref().is_some_and(|r| r.protocols.client) {
            return FAILED;
        }
        // The private SDK peer never belongs to a tab or wakes one.
        let channel = make_channel(Exchange::new(now), 0);
        return client.open(Peer(channel)).unwrap_or(FAILED);
    }
    if !client.owns(r.a1) {
        return FAILED;
    }
    match op {
        nr::REALM_CLOSE if r.a2 | r.a3 == 0 => {
            client.close(r.a1);
            nr::SCRIPT_ACK
        }
        nr::REALM_SEND
            if (9..=nr::SCRIPT_REQUEST_LIMIT as u64).contains(&r.a3)
                && mapped_user_buffer(r.a2, r.a3) =>
        {
            let mut input = Vec::new();
            if input.try_reserve_exact(r.a3 as usize).is_err() {
                return FAILED;
            }
            // SAFETY: the stopped process owns the checked user buffer.
            input.extend_from_slice(unsafe {
                core::slice::from_raw_parts(r.a2 as *const u8, r.a3 as usize)
            });
            if !input.starts_with(b"OBV1") {
                return FAILED;
            }
            if client.send(r.a1, |peer| peer.0.lock().send(input, now)) {
                nr::SCRIPT_ACK
            } else {
                FAILED
            }
        }
        nr::REALM_RECV
            if (9..=nr::SCRIPT_REPLY_LIMIT as u64).contains(&r.a3)
                && mapped_user_buffer(r.a2, r.a3) =>
        {
            let Some(peer) = client.outstanding() else {
                return FAILED;
            };
            let data = peer.0.lock().receive(now);
            match data {
                Poll::Ready(Some(bytes)) if bytes.len() <= r.a3 as usize && client.received() => {
                    // SAFETY: a fresh destination in the current root was
                    // checked after every wakeup. No prior pointer is reused.
                    unsafe {
                        ptr::copy_nonoverlapping(bytes.as_ptr(), r.a2 as *mut u8, bytes.len())
                    };
                    bytes.len() as u64
                }
                Poll::Pending if client.park() => {
                    b.parked = Some(syscall::captured_frame());
                    syscall::finish_ring3(0);
                    0
                }
                _ => {
                    client.close(r.a1);
                    FAILED
                }
            }
        }
        _ => FAILED,
    }
}

/// Called only on the BSP after the client root has been restored to the
/// kernel, under the same execution reservation as the preceding slice.
pub(in crate::abi::background) fn spawn(parent: &mut Job) -> Option<Box<Job>> {
    let b = parent.bridge.as_mut()?;
    let channel = b.client.pending()?.0.clone();
    if channel.lock().closed(monotonic_ms()) {
        return None;
    }
    let result = (|| {
        if JOBS.lock().len() >= MAX_JOBS - 1 {
            return None;
        }
        let (bundle, memory) = {
            let guard = RUNTIME.lock();
            let runtime = guard.as_ref().filter(|r| r.protocols.client)?;
            (runtime.bundle.clone(), runtime.memory)
        };
        let source = crate::scheduler::ScriptSource::new(bundle);
        let quota = memory.admit_shared(
            crate::scheduler::available_frames(),
            crate::ALLOCATOR.stats().free_bytes,
            source.shared_pages(),
        )?;
        let startup = unprivileged(["--sdk-client"]).ok()?;
        let pid = startup.pid;
        let worker = Worker {
            channel: channel.clone(),
            source,
            quota,
            reported: false,
            #[cfg(feature = "web-online-trace")]
            trace: None,
        };
        let job = prepare(NAME, String::new(), &[], startup, None, None, Some(worker)).ok()?;
        // A successful prepare owns this unique pending generation.
        let registered = b.client.started(pid);
        debug_assert!(registered);
        if cfg!(feature = "test-kit") {
            orbita_platform::log_line_fmt(format_args!(
                "desktop: v8 sdk client={} worker={pid} transport=private",
                b.owner
            ));
        }
        Some(job)
    })();
    if result.is_none() {
        channel.lock().close();
    }
    result
}

/// Release a local worker on all return paths, including a failed client,
/// an interrupted script and navigation before the next request.
fn retire(slot: &mut Option<Box<Job>>, fs: &mut MemoryVolume) {
    if let Some(mut job) = slot.take() {
        let status = job.run_slice(fs, monotonic_ms(), None, true);
        debug_assert!(status.is_some());
        job.tables.release();
    }
}

/// Synchronous shell commands use the same private jobs as a window. Only
/// this client and its own peer run while the foreground command owns the
/// slot. Each enters from the kernel root and returns before its peer runs.
pub(crate) fn foreground(
    fs: &mut MemoryVolume,
    net: String,
    payload: &[u8],
    startup: Startup,
) -> Result<NativeRun, String> {
    let _reservation = NATIVE_EXECUTIONS
        .begin()
        .map_err(|_| "browser: execution busy")?;
    let mut app = prepare("browser", net, payload, startup, None, None, None)?;
    app.local = true;
    app.bridge.as_mut().unwrap().command = true;
    let mut worker: Option<Box<Job>> = None;
    let deadline = monotonic_ms().saturating_add(180_000);
    let status = loop {
        let now = monotonic_ms();
        let abort = now >= deadline;
        if abort || app.ready(now) {
            if let Some(code) = app.run_slice(fs, now, None, abort) {
                break code;
            }
            let client = &app.bridge.as_ref().unwrap().client;
            if client.pid().is_none() {
                retire(&mut worker, fs);
                worker = spawn(&mut app);
            }
        } else if let Some(task) = worker.as_mut() {
            if task.ready(now) && task.run_slice(fs, now, None, false).is_some() {
                worker.take().unwrap().tables.release();
            }
        } else {
            // A closed channel must wake the client on the next slice.
            let client = &app.bridge.as_ref().unwrap().client;
            if let Some(peer) = client.outstanding() {
                peer.0.lock().close();
            }
        }
    };
    retire(&mut worker, fs);
    app.tables.release();
    Ok(NativeRun {
        code: status as i32,
        stdout: app.output,
    })
}
