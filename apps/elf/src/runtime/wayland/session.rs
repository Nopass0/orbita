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
    stats: bool,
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
        if stats {
            vm.metrics = Some(Box::default());
            display.frame.metrics = Some(Box::default());
        }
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
    let mut next_report = Duration::from_secs(20);
    let result = (|| loop {
        vm.slice_deadline = Some(Instant::now() + Duration::from_millis(16));
        let exit = vm.resume(&mut regs)?;
        let display = vm.display.as_mut().ok_or("display closed")?;
        let frame = display.frame.take();
        if let Some(status) = exit
            && frame.is_none()
        {
            return Ok(status);
        }
        let bytes = frame.as_ref().map(|image| image.rgb.len());
        if !present(display, frame)? {
            return Ok(exit.unwrap_or(0));
        }
        if let (Some(size), Some(total)) = (bytes, &mut vm.metrics) {
            total.presented += 1;
            total.rgb += size as u64;
            if total.presented == 1 {
                report(&vm, "first-frame");
            }
        }
        if let Some(status) = exit {
            return Ok(status);
        }
        if stats && vm.start.elapsed() >= next_report {
            next_report = vm.start.elapsed() + Duration::from_secs(20);
            report(&vm, "running");
        }
        // A pointer event must wake a client whose threads all sleep in
        // poll, before it has had an opportunity to issue another syscall.
        vm.service_display();
    })();
    report(&vm, "end");
    vm.locks.collect(&mut vm.fs, true);
    result
}

fn report(vm: &Machine<'_>, phase: &str) {
    if let Some(stats) = &vm.metrics
        && let Some(output) = vm.display.as_ref().and_then(|d| d.frame.metrics.as_deref())
    {
        let notices = vm.notices.as_ref().map_or(0, |bus| bus.accepted());
        stats.report(phase, output, notices, vm.start.elapsed().as_millis());
    }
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
        false,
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
    stats: bool,
    app: Option<&crate::ports::icons::App>,
) -> Result<i32, String> {
    use orbita_sdk::view::{FrameEvent, FrameView, media};
    let title = app.map_or("Wayland · Linux", |app| app.title);
    let view = FrameView::show(
        title,
        include_str!("../../../ui/display.html"),
        include_str!("../../../ui/display.css"),
    )
    .ok_or("the desktop could not open a Wayland view")?;
    if let Some(app) = app
        && let Some(icon) = args.first().and_then(|program| app.png(fs, program))
    {
        // One synchronous copy per window, no PNG processing on redraw.
        // Older shells keep the default icon.
        let _ = view.set_icon(icon);
    }
    let policy = if offline {
        ip::Policy::Offline
    } else {
        ip::Policy::Online
    };
    let mut shown = None;
    let mut click_pending = false;
    let mut noted = false;
    run(fs, args, trace, policy, None, stats, |display, frame| {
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
            // media::present copied the checked user bytes during this ABI call.
            display.frame.recycle(frame.rgb);
        }
        // A previously queued frame cannot acknowledge this turn's click.
        click_pending |= clicked && !noted;
        Ok(true)
    })
}
