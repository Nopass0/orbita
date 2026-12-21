use super::{View, call, field, nr, wait_raw};
use alloc::{string::String, vec::Vec};

/// A window starts with one mount event. Later events come from registered
/// controls and the optional timer. Closing the window returns from [`Window::run`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Event<A> {
    /// Publish initial state after the desktop accepts the resources.
    Mount,
    /// The Rust value bound to the selected button or shortcut.
    Action(A),
    /// The timer configured with [`Ui::timer`] elapsed.
    Timer,
}

/// A failed desktop operation.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ViewError {
    /// No desktop is attached or it rejected the initial resources.
    Unavailable,
    /// A label exceeds the protocol limits or has an invalid identifier.
    InvalidLabel,
    /// The desktop refused an update.
    Rejected,
}

/// A native window with an explicit list of actions visible to the markup.
/// For conventional resource paths use [`window!`](crate::window).
///
/// ```no_run
/// use orbita_sdk::view::{Event, Window};
/// let mut count = 0;
/// Window::new("Count", r#"<button id="more">+1</button>
/// <p id="count">0</p>"#, "button { height: 32px; }")
///     .bindings(&[("more", 1)])
///     .run(|event, ui| {
///         if let Event::Action(delta) = event {
///             count += delta;
///         }
///         ui.text("count", count.to_string());
///     })?;
/// # Ok::<(), orbita_sdk::view::ViewError>(())
/// ```
pub struct Window<'a, A = &'a str> {
    title: &'a str,
    html: &'a str,
    css: &'a str,
    images: &'a [(&'a str, &'a [u8])],
    fixed_size: bool,
    actions: Vec<(&'a str, A)>,
}

impl<'a> Window<'a> {
    /// Prepare a window from an explicit title, HTML and stylesheet.
    pub fn new(title: &'a str, html: &'a str, css: &'a str) -> Self {
        Self {
            title,
            html,
            css,
            images: &[],
            fixed_size: false,
            actions: Vec::new(),
        }
    }

    /// Set the complete list of actions, returning their names verbatim on input.
    pub fn actions(mut self, names: &[&'a str]) -> Self {
        self.actions = names.iter().map(|&id| (id, id)).collect();
        self
    }

    /// Bind each registered action to a typed Rust value. Only the action names
    /// cross the ABI. Values such as enum variants remain in this process.
    pub fn bindings<A: Copy>(self, actions: &[(&'a str, A)]) -> Window<'a, A> {
        Window {
            title: self.title,
            html: self.html,
            css: self.css,
            images: self.images,
            fixed_size: self.fixed_size,
            actions: actions.to_vec(),
        }
    }
}

impl<'a, A: Copy> Window<'a, A> {
    /// Keep the launch size and hide maximize and resize controls. The
    /// window can still be moved, minimized, restored and closed.
    pub fn fixed_size(mut self) -> Self {
        self.fixed_size = true;
        self
    }

    /// Supply named RGB PNG images for `<img src="…">` elements.
    pub fn images(mut self, images: &'a [(&'a str, &'a [u8])]) -> Self {
        self.images = images;
        self
    }

    /// Mount the window and sleep between events. One event publishes at most
    /// one batch of changed labels. Returns `Ok(())` on a normal close.
    pub fn run(self, handle: impl FnMut(Event<A>, &mut Ui)) -> Result<(), ViewError> {
        let names: Vec<_> = self.actions.iter().map(|(name, _)| *name).collect();
        View::show_with_options(self.title, self.html, self.css, &names, self.images, self.fixed_size)
            .ok_or(ViewError::Unavailable)?;
        dispatch(
            &self.actions,
            handle,
            wait_raw,
            crate::sys::time::now_ms,
            |bytes| {
                call(
                    nr::VIEW_PATCH,
                    bytes.as_ptr() as u64,
                    bytes.len() as u64,
                    0,
                    0,
                ) == 0
            },
        )
    }
}

struct Label {
    id: String,
    shown: Option<String>,
    pending: Option<String>,
}

/// The updates requested by a [`Window`] event handler. Label values and timer
/// configuration persist until changed. HTML and images are never resent here.
#[derive(Default)]
pub struct Ui {
    progress: Option<u16>,
    labels: Vec<Label>,
    packet: Vec<u8>,
    invalid: bool,
    interval: u32,
    started: Option<u64>,
    closing: bool,
}

impl Ui {
    /// Fraction selected on a progress bar in thousandths (0 through 1000).
    /// Only the current [`Event::Action`] from a progress click has a value.
    pub fn progress_value(&self) -> Option<u16> {
        self.progress
    }

    /// Replace text by stable element ID. The last write in an event wins.
    /// Up to 32 labels may be tracked, with 48-byte IDs and 256-byte UTF-8
    /// values. Invalid input rejects the entire event's label update.
    pub fn text(&mut self, id: &str, value: impl AsRef<str>) {
        let value = value.as_ref();
        if !(1..=48).contains(&id.len())
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || value.len() > 256
        {
            self.invalid = true;
            return;
        }
        if let Some(label) = self.labels.iter_mut().find(|label| label.id == id) {
            label.pending = (label.shown.as_deref() != Some(value)).then(|| value.into());
        } else if self.labels.len() < 32 {
            self.labels.push(Label {
                id: id.into(),
                shown: None,
                pending: Some(value.into()),
            });
        } else {
            self.invalid = true;
        }
    }

    /// Set a periodic timer (1–60,000 ms) or disable it with zero. Input does
    /// not postpone the next tick. Missed ticks collapse into one event.
    pub fn timer(&mut self, interval_ms: u32) {
        let interval = interval_ms.min(60_000);
        if interval != self.interval {
            self.interval = interval;
            self.started = None;
        }
    }

    /// End the event loop without sending further updates. Return from the
    /// application's entry point after [`Window::run`] to release its window.
    pub fn close(&mut self) {
        self.closing = true;
    }

    fn flush(&mut self, submit: &mut impl FnMut(&[u8]) -> bool) -> Result<(), ViewError> {
        if self.invalid {
            return Err(ViewError::InvalidLabel);
        }
        self.packet.clear();
        for label in &self.labels {
            if let Some(value) = &label.pending {
                if self.packet.is_empty() {
                    self.packet.extend_from_slice(b"OP01");
                }
                field(&mut self.packet, label.id.as_bytes());
                field(&mut self.packet, value.as_bytes());
            }
        }
        if self.packet.is_empty() {
            return Ok(());
        }
        if !submit(&self.packet) {
            return Err(ViewError::Rejected);
        }
        for label in &mut self.labels {
            if let Some(value) = label.pending.take() {
                label.shown = Some(value);
            }
        }
        Ok(())
    }
}

fn dispatch<A: Copy>(
    actions: &[(&str, A)],
    mut handle: impl FnMut(Event<A>, &mut Ui),
    mut wait: impl FnMut(u32) -> u64,
    mut now: impl FnMut() -> u64,
    mut submit: impl FnMut(&[u8]) -> bool,
) -> Result<(), ViewError> {
    let mut ui = Ui::default();
    let mut event = Event::Mount;
    loop {
        handle(event, &mut ui);
        if ui.closing {
            return Ok(());
        }
        ui.flush(&mut submit)?;
        ui.progress = None;
        event = loop {
            let mut timeout = 0;
            if ui.interval > 0 {
                let t = now();
                let elapsed = t.wrapping_sub(*ui.started.get_or_insert(t));
                if elapsed >= u64::from(ui.interval) {
                    ui.started = None;
                    break Event::Timer;
                }
                timeout = ui.interval - elapsed as u32;
            }
            let raw = wait(timeout);
            if raw == 0 { continue; }
            let Some((slot, value)) = orbita_abi::view_action::decode(raw) else { return Ok(()) };
            let Some(&(_, action)) = actions.get(slot) else { return Ok(()) };
            ui.progress = value;
            break Event::Action(action);
        };
    }
}

#[cfg(test)]
mod tests;
