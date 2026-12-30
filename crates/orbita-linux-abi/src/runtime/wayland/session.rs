//! Run a single private display cooperatively. Each caller chooses whether
//! to present frames in an Orbita window or stop on a test-only capture.
use super::{
    Display, Frame, Machine,
    geometry::{Constraints, Size, Visibility},
    pointer::Input,
};
use crate::{
    runtime::{Permit, environment, ip},
    store::Store,
};
use orbita_sdk::view::{Decorations, FrameEvent, FrameInput, FrameView, WindowAction, media};
use std::time::{Duration, Instant};

fn run(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    policy: ip::Policy,
    deadline: Option<Instant>,
    stats: bool,
    client_frame: bool,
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
        display.client_frame = display.interactive && client_frame;
        if stats {
            vm.metrics = Some(Box::default());
            display.frame.metrics = Some(Box::default());
        }
        if display.interactive {
            vm.notices = super::super::notifications::Bus::start(&mut vm.domain, &vm.fs, &mut env)
                .map(Box::new);
            if let Some(bus) = &mut vm.notices {
                bus.client_frame = client_frame;
            }
            // Telegram renders its own caption. Suppress generic QtWayland
            // chrome so a second title bar never wraps the application's.
            env.push("QT_WAYLAND_DISABLE_WINDOWDECORATION=1".into());
        }
    }
    vm.expires = deadline;
    let mut regs = vm.load(args, &env)?;
    let mut startup = stats.then(|| Startup {
        load_us: vm.start.elapsed().as_micros(),
        ..Startup::default()
    });
    let mut next_report = Duration::from_secs(20);
    let result = (|| loop {
        vm.slice_deadline = Some(Instant::now() + Duration::from_millis(16));
        let exit = vm.resume(&mut regs)?;
        let display = vm.display.as_mut().ok_or("display closed")?;
        if let Some(start) = &mut startup
            && start.connected_us.is_none()
            && display
                .frame
                .metrics
                .as_ref()
                .is_some_and(|m| m.connected != 0)
        {
            start.connected_us = Some(vm.start.elapsed().as_micros());
        }
        let before = startup.as_ref().map(|_| vm.start.elapsed().as_micros());
        let frame = display.take_preview()?;
        let size = frame.as_ref().map(|f| (f.width, f.height));
        let converted = size.and_then(|_| before.map(|_| vm.start.elapsed().as_micros()));
        if let Some(status) = exit
            && frame.is_none()
        {
            return Ok(status);
        }
        let bytes = frame.as_ref().map(|image| image.rgb.len());
        if !present(display, frame)? {
            return Ok(exit.unwrap_or(0));
        }
        if let (Some(start), Some((w, h)), Some(raw), Some(rgb)) =
            (&mut startup, size, before, converted)
        {
            let now = vm.start.elapsed().as_micros();
            let first = *start.first_us.get_or_insert(now);
            start.count += 1;
            println!(
                "elf: startup frame={} size={w}x{h} elapsed_us={now} load_us={} connected_us={} raw_us={raw} convert_us={} submit_us={} since_first_us={}",
                start.count,
                start.load_us,
                start.connected_us.unwrap_or(0),
                rgb.saturating_sub(raw),
                now.saturating_sub(rgb),
                now.saturating_sub(first)
            );
            if start.count >= 2 {
                startup = None;
            }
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

#[derive(Default)]
struct Startup {
    load_us: u128,
    connected_us: Option<u128>,
    first_us: Option<u128>,
    count: u8,
}

fn report(vm: &Machine<'_>, phase: &str) {
    if let Some(stats) = &vm.metrics
        && let Some(output) = vm.display.as_ref().and_then(|d| d.frame.metrics.as_deref())
    {
        let notices = vm.notices.as_ref().map_or(0, |bus| bus.accepted());
        stats.report(phase, output, notices, vm.start.elapsed().as_millis());
    }
}

/// Collect the first visible Telegram window from a prepared offline tree.
pub fn capture_telegram(fs: &mut Store, trace: bool) -> Result<Frame, String> {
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

/// Trusted window metadata supplied by the packaged profile.
pub trait WindowProfile {
    /// Display name chosen independently of process output.
    fn title(&self) -> &str;
    /// Return the verified asset embedded by the upstream author.
    fn png<'a>(&self, fs: &'a Store, program: &str) -> Option<&'a [u8]>;
}

/// Run an interactive window for one prepared application tree.
pub fn window<P: WindowProfile>(
    fs: &mut Store,
    args: &[String],
    trace: bool,
    offline: bool,
    stats: bool,
    app: Option<&P>,
    bundled_preview: bool,
) -> Result<i32, String> {
    let title = app.map_or("Wayland · Linux", WindowProfile::title);
    let view = FrameView::show(
        title,
        include_str!("../../../ui/display.html"),
        include_str!("../../../ui/display.css"),
    )
    .ok_or("the desktop could not open a Wayland view")?;
    let mut extended = false;
    if let Some(app) = app
        && let Some(icon) = args.first().and_then(|program| app.png(fs, program))
    {
        // One synchronous copy per window, no PNG processing on redraw.
        // Older shells keep the default icon.
        let _ = view.set_icon(icon);
        // Do not change the window of an unknown or overridden executable.
        // The role comes from the checked profile and its original resource.
        extended = args[0] == "/Telegram/Telegram" && view.enable_input().is_ok();
    }
    let client_frame = extended && view.set_decorations(Decorations::Client).is_ok();
    if client_frame {
        println!("elf: Wayland client decorations negotiated");
    }
    let policy = if offline {
        ip::Policy::Offline
    } else {
        ip::Policy::Online
    };
    let mut shown = None;
    let mut click_pending = false;
    let mut noted = false;
    let mut resizing = None;
    let mut applied = None;
    let mut closing = None;
    let mut visibility = Visibility::default();
    let mut preview_close = (bundled_preview && offline && client_frame)
        .then(super::preview::PreviewClose::default);
    let mut next_probe = Instant::now();
    let result = run(
        fs,
        args,
        trace,
        policy,
        None,
        stats,
        client_frame,
        |display, frame| {
            if let Some(until) = closing {
                return Ok(Instant::now() < until);
            }
            let mut clicked = false;
            // Before any visible pixels exist there cannot be a pointer target.
            // Avoid polling the desktop with every loader slice. Still honour
            // close and remember the most recent size during cold startup.
            if shown.is_some() || frame.is_some() || Instant::now() >= next_probe {
                if shown.is_none() {
                    next_probe = Instant::now() + Duration::from_millis(100);
                }
                if extended {
                    let pointer = match view.wait_input(1) {
                        FrameInput::Closed => {
                            if let Some(target) = &shown
                                && display.close(target)?
                            {
                                closing = Some(Instant::now() + Duration::from_millis(900));
                                return Ok(true);
                            }
                            return Ok(false);
                        }
                        FrameInput::Move { x, y } => Some((x, y, Input::Move)),
                        FrameInput::Press { x, y } => Some((x, y, Input::Press)),
                        FrameInput::Release { x, y } => Some((x, y, Input::Release)),
                        FrameInput::Resize {
                            width,
                            height,
                            maximized,
                        } => {
                            if let Some(close) = &mut preview_close {
                                close.cancel();
                            }
                            resizing = Some(Size {
                                width,
                                height,
                                maximized,
                            });
                            None
                        }
                        FrameInput::Idle => None,
                    };
                    if let (Some((x, y, event)), Some(target)) = (pointer, &shown) {
                        let delivered = display.pointer(target, x, y, event)?;
                        if let Some(metrics) = &mut display.frame.metrics {
                            // Count routing outcomes, never pointer locations or window contents.
                            metrics.motion += u64::from(event == Input::Move);
                            metrics.presses += u64::from(event == Input::Press);
                            metrics.releases += u64::from(event == Input::Release);
                            metrics.delivered += u64::from(delivered);
                        }
                        if let Some(close) = &mut preview_close {
                            if !delivered {
                                close.cancel();
                            } else if close.released(target, x, y, event) && display.close(target)? {
                                // As with a shell close, give the active toplevel
                                // a chance to process xdg_toplevel.close first.
                                closing = Some(Instant::now() + Duration::from_millis(900));
                            }
                        }
                        clicked = delivered && event == Input::Release;
                    }
                } else {
                    match view.wait(1) {
                        FrameEvent::Closed => return Ok(false),
                        FrameEvent::Click { x, y } => {
                            if let Some(target) = &shown {
                                clicked = display.click(target, x, y)?;
                            }
                        }
                        FrameEvent::Idle => {}
                    }
                }
            }
            if let Some(frame) = frame {
                let accepted = if extended {
                    view.present(&frame.rgb, frame.width, frame.height)
                } else {
                    media::present(&frame.rgb, frame.width, frame.height)
                };
                if !accepted {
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
            if client_frame && let Some(target) = &shown {
                if let Some(update) = display.update(target, resizing)? {
                    visibility = Visibility::Mapped;
                    resizing = None;
                    if applied != Some(update.constraints) {
                        let Constraints {
                            limits: [w, h, a, b],
                            caption: [bar, l, r],
                        } = update.constraints;
                        let _ = view.set_size_limits(w, h, a, b);
                        let _ = view.set_titlebar(bar, l, r);
                        applied = Some(update.constraints);
                    }
                    if let Some(command) = update.command {
                        if view.window_action(command).is_ok()
                            && let Some(metrics) = &mut display.frame.metrics
                        {
                            metrics.minimized += u64::from(command == WindowAction::Minimize);
                            metrics.maximized += u64::from(command == WindowAction::Maximize);
                            metrics.restored += u64::from(command == WindowAction::Restore);
                        }
                    }
                } else {
                    let was_mapped = matches!(&visibility, Visibility::Mapped);
                    if visibility.last_window_closed(display, Instant::now()) {
                        // Do not present the stale last buffer or synthesize a
                        // close click. The client has withdrawn the surface.
                        println!("elf: last Wayland window withdrawn, ending the view");
                        return Ok(false);
                    }
                    if was_mapped
                        && matches!(&visibility, Visibility::Withdrawn(_))
                        && let Some(metrics) = &mut display.frame.metrics
                    {
                        metrics.unmapped += 1;
                    }
                }
            }
            // A previously queued frame cannot acknowledge this turn's click.
            click_pending |= clicked && !noted;
            Ok(true)
        },
    );
    if client_frame {
        let _ = view.window_action(WindowAction::Close);
    }
    result
}
