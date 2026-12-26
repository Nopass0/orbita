//! Run a single private display cooperatively. Each caller chooses whether
//! to present frames in an Orbita window or stop on a test-only capture.
use super::{Display, Frame, Machine};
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
    mut present: impl FnMut(&mut Display, Option<Frame>) -> Result<bool, String>,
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
        display.interactive = deadline.is_none();
        if display.interactive {
            vm.notices = super::super::notifications::Bus::start(&mut vm.domain, &vm.fs, &mut env)
                .map(Box::new);
            // The Orbita window manager already supplies the close button
            // and title bar. Ask Qt to omit redundant client decorations.
            env.push("QT_WAYLAND_DISABLE_WINDOWDECORATION=1".into());
        }
    }
    vm.expires = deadline;
    let mut regs = vm.load(args, &env)?;
    let result = (|| loop {
        vm.slice_deadline = Some(Instant::now() + Duration::from_millis(16));
        let exit = vm.resume(&mut regs)?;
        let display = vm.display.as_mut().ok_or("display closed")?;
        let frame = display.frame.take();
        if let Some(status) = exit {
            if frame.is_some() {
                present(display, frame)?;
            }
            return Ok(status);
        }
        if !present(display, frame)? {
            return Ok(0);
        }
        // A pointer event must wake a client whose threads all sleep in
        // poll, before it has had an opportunity to issue another syscall.
        vm.service_display();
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
        |_, frame| {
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
    use orbita_sdk::view::{FrameEvent, FrameView, media};
    let title = if args.first().is_some_and(|v| v == "/Telegram/Telegram") {
        "Telegram Desktop · Linux"
    } else {
        "Wayland · Linux"
    };
    let view = FrameView::show(
        title,
        include_str!("../../../ui/display.html"),
        include_str!("../../../ui/display.css"),
    )
    .ok_or("the desktop could not open a Wayland view")?;
    let policy = if offline {
        ip::Policy::Offline
    } else {
        ip::Policy::Online
    };
    let mut shown = None;
    let mut click_pending = false;
    let mut noted = false;
    run(fs, args, trace, policy, None, |display, frame| {
        let mut clicked = false;
        match view.wait(1) {
            FrameEvent::Closed => return Ok(false),
            FrameEvent::Click { x, y } => {
                if let Some(target) = &shown {
                    clicked = display.click(target, x, y)?;
                }
            }
            FrameEvent::Idle => {}
        }
        if let Some(frame) = frame {
            if !media::present(&frame.rgb, frame.width, frame.height) {
                return Err("the window rejected the shared-memory frame".into());
            }
            if shown.is_none() {
                println!(
                    "elf: Wayland view presented {}x{}",
                    frame.width, frame.height
                );
            }
            if click_pending {
                // Record only the repaint, never coordinates or client data.
                println!("elf: Wayland view updated after pointer input");
                click_pending = false;
                noted = true;
            }
            shown = frame.owner;
        }
        // A previously queued frame cannot acknowledge this turn's click.
        click_pending |= clicked && !noted;
        Ok(true)
    })
}
