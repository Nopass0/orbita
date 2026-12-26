//! Run a single private display cooperatively. Each caller chooses whether
//! to present frames in an Orbita window or stop on a test-only capture.
use super::{Frame, Machine};
use crate::{
    runtime::{Permit, environment, ip},
    store::Store,
};
use std::time::{Duration, Instant};

fn run(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    policy: ip::Policy,
    deadline: Option<Instant>,
    mut present: impl FnMut(Option<Frame>) -> Result<bool, String>,
) -> Result<i32, String> {
    let _permit = Permit::enter()?;
    let mut env = environment(fs);
    if policy == ip::Policy::Offline {
        env.push("CARGO_NET_OFFLINE=true".into());
    }
    let mut vm = Machine::new(fs, trace);
    vm.ip = policy;
    vm.start_display(&mut env)?;
    if let Some(display) = &mut vm.display {
        // Keep bounded protocol diagnostics independent of syscall tracing.
        display.diagnostic = deadline.is_some();
    }
    vm.expires = deadline;
    let mut regs = vm.load(args, &env)?;
    let result = (|| loop {
        vm.slice_deadline = Some(Instant::now() + Duration::from_millis(16));
        let exit = vm.resume(&mut regs)?;
        let frame = vm.display.as_mut().and_then(|d| d.frame.take());
        if let Some(status) = exit {
            if frame.is_some() {
                present(frame)?;
            }
            return Ok(status);
        }
        if !present(frame)? {
            return Ok(0);
        }
    })();
    vm.locks.collect(&mut vm.fs, true);
    result
}

pub(crate) fn capture_telegram(fs: &mut Store, trace: bool) -> Result<Frame, String> {
    // A boot diagnostic with one program, no network and no user profile.
    // A successful return certifies presentation, not application exit.
    let mut snapshot = None;
    let status = run(
        fs,
        &["/Telegram/Telegram".into()],
        trace,
        ip::Policy::Offline,
        Some(Instant::now() + Duration::from_secs(180)),
        |frame| {
            if let Some(frame) = frame
                && frame.width >= 240
                && frame.height >= 160
                && frame.rgb.chunks_exact(3).any(|p| p != &frame.rgb[..3])
            {
                snapshot = Some(frame);
                return Ok(false);
            }
            Ok(true)
        },
    )?;
    snapshot
        .ok_or_else(|| format!("Telegram exited with status {status} before presenting a frame"))
}

pub(crate) fn window(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    offline: bool,
) -> Result<i32, String> {
    use orbita_sdk::view::{View, WaitEvent, media};
    let title = if args.first().is_some_and(|v| v == "/Telegram/Telegram") {
        "Telegram Desktop · Linux"
    } else {
        "Wayland · Linux"
    };
    let view = View::show(
        title,
        include_str!("../../../ui/display.html"),
        include_str!("../../../ui/display.css"),
        &[],
        &[],
    )
    .ok_or("the desktop could not open a Wayland view")?;
    let policy = if offline {
        ip::Policy::Offline
    } else {
        ip::Policy::Online
    };
    run(fs, args, trace, policy, None, |frame| {
        if matches!(view.wait(1), WaitEvent::Closed) {
            return Ok(false);
        }
        if let Some(frame) = frame
            && !media::present(&frame.rgb, frame.width, frame.height)
        {
            return Err("the window rejected the shared-memory frame".into());
        }
        Ok(true)
    })
}
