//! Desktop views for native applications launched with `bg`.
use crate::abi::{call, nr};
use alloc::vec::Vec;

mod window;
mod decorations;
pub use orbita_abi::window::{CanvasInput, CanvasKey, CanvasSample, Decorations, FrameInput, WindowAction};
mod hosted;
/// Context menus and menu buttons in OV01 HTML.
pub mod menu;
/// Isolated script-engine channel.
pub mod script;
/// Streaming RGB frames for media windows.
pub mod media;
/// Process-side workspace requests and replies.
pub mod workspace;
pub use hosted::{HostedSurface, HostedWindow};
pub use window::{Event, Ui, ViewError, Window};

/// Create a [`Window`](crate::view::Window) with the package's `ui/layout.html`
/// and `ui/style.css` embedded as fallback resources.
#[macro_export]
macro_rules! window {
    ($title:expr $(,)?) => {
        $crate::view::Window::new(
            $title,
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/layout.html")),
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/style.css")),
        )
    };
}

/// Registered names are the only actions selectable from markup.
pub struct View<'a> {
    actions: &'a [&'a str],
}

fn field(packet: &mut Vec<u8>, bytes: &[u8]) {
    packet.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    packet.extend_from_slice(bytes);
}

/// Result of waiting for a view action with an optional timeout.
pub enum WaitEvent<'a> {
    /// A registered action was selected by the desktop.
    Action(&'a str),
    /// No action arrived before the timeout.
    Idle,
    /// The window was closed or the view is no longer valid.
    Closed,
}

/// A window containing one interactive video surface. By default it receives
/// completed left clicks. Use [FrameView::enable_input] to request pointer
/// phases and size changes, then consume them with [FrameView::wait_input].
pub struct FrameView { _private: () }

/// Input for a [`FrameView`]. Source coordinates are in the last image's
/// unscaled RGB pixel grid, with (0, 0) in its upper left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameEvent {
    /// A completed click on the displayed picture.
    Click { x: u16, y: u16 },
    /// No input arrived during the wait.
    Idle,
    /// The window was closed or the event was invalid.
    Closed,
}

fn decode_frame_event(raw: u64) -> FrameEvent {
    if raw == 0 { return FrameEvent::Idle; }
    match orbita_abi::view_action::decode_frame_click(raw) {
        Some((x, y)) => FrameEvent::Click { x, y },
        None => FrameEvent::Closed,
    }
}

fn send_icon(png: &[u8]) -> Result<(), i64> {
    let len = png.len() as u64;
    if !nr::view_icon_valid(len, 0, 0) {
        return Err(-1);
    }
    match call(nr::VIEW_ICON, png.as_ptr() as u64, len, 0, 0) {
        0 => Ok(()),
        status => Err(status as i64),
    }
}

impl FrameView {
    /// Request an edge-to-edge `<video>` with `object-fit: contain`, no
    /// padding, menus or actions. Older desktops reject this packet.
    /// Present pictures using [`media::present`].
    pub fn show(title: &str, layout: &str, css: &str) -> Option<Self> {
        let mut packet = Vec::from(*b"OV02\x02");
        for s in [title, layout, css] { field(&mut packet, s.as_bytes()); }
        packet.push(0);
        let ok = call(nr::VIEW_SHOW, packet.as_ptr() as u64, packet.len() as u64, 0, 0);
        (ok == 0).then_some(Self { _private: () })
    }

    /// Supply a PNG (8..=512 pixels per axis, at most 256 KiB) to identify
    /// this window in the shell. Send once after showing the view. A desktop
    /// without support keeps its default icon.
    pub fn set_icon(&self, png: &[u8]) -> Result<(), i64> {
        send_icon(png)
    }

    /// Wait for frame input. As for [`View::wait`], zero waits indefinitely.
    pub fn wait(&self, timeout_ms: u32) -> FrameEvent {
        decode_frame_event(wait_raw(timeout_ms))
    }
}

/// Decode the raw [`nr::VIEW_WAIT`] return value against the registered actions.
fn decode_wait<'a>(raw: u64, actions: &'a [&'a str]) -> WaitEvent<'a> {
    if raw == u64::MAX { return WaitEvent::Closed; }
    if raw == 0 { return WaitEvent::Idle; }
    match orbita_abi::view_action::decode(raw).and_then(|(slot, _)| actions.get(slot)).copied() {
        Some(action) => WaitEvent::Action(action),
        None => WaitEvent::Closed,
    }
}

impl<'a> View<'a> {
    /// Publish a layout, stylesheet and named RGB PNG resources as one update.
    /// Invalid updates leave the last accepted view intact.
    pub fn show(title: &str, layout: &str, css: &str, actions: &'a [&'a str],
                images: &[(&str, &[u8])]) -> Option<Self> {
        Self::show_with_options(title, layout, css, actions, images, false)
    }

    fn show_with_options(title: &str, layout: &str, css: &str, actions: &'a [&'a str],
                         images: &[(&str, &[u8])], fixed_size: bool) -> Option<Self> {
        let mut packet = if fixed_size { Vec::from(*b"OV02\x01") } else { Vec::from(*b"OV01") };
        for s in [title, layout, css] { field(&mut packet, s.as_bytes()); }
        packet.push(u8::try_from(actions.len()).ok()?);
        for name in actions { field(&mut packet, name.as_bytes()); }
        for (name, png) in images {
            field(&mut packet, name.as_bytes());
            field(&mut packet, png);
        }
        let ok = call(nr::VIEW_SHOW, packet.as_ptr() as u64, packet.len() as u64, 0, 0);
        (ok == 0).then_some(Self { actions })
    }

    /// Wait for a registered action or return None on window close.
    pub fn next_action(&self) -> Option<&'a str> {
        loop {
            let event = call(nr::VIEW_EVENT, 0, 0, 0, 0);
            if event != 0 {
                let (slot, _) = orbita_abi::view_action::decode(event)?;
                return self.actions.get(slot).copied();
            }
        }
    }

    /// Replace label content without parsing the design or decoding images.
    pub fn text(&self, id: &str, value: &str) -> bool {
        call(nr::VIEW_TEXT, id.as_ptr() as u64, id.len() as u64,
            value.as_ptr() as u64, value.len() as u64) == 0
    }

    /// Supply a PNG (8..=512 pixels per axis, at most 256 KiB) to identify
    /// this window in the shell. Send once after showing the view. A desktop
    /// without support keeps its default icon.
    pub fn set_icon(&self, png: &[u8]) -> Result<(), i64> {
        send_icon(png)
    }

    /// Wait up to `timeout_ms` milliseconds (0 waits indefinitely, capped at
    /// 60_000) for a registered action, an idle timeout, or window close.
    pub fn wait(&self, timeout_ms: u32) -> WaitEvent<'a> {
        decode_wait(wait_raw(timeout_ms), self.actions)
    }
}

fn wait_raw(timeout_ms: u32) -> u64 {
    call(nr::VIEW_WAIT, timeout_ms.min(60_000) as u64, 0, 0, 0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn frame_events_reject_ordinary_actions_and_reserved_values() {
        use super::{FrameEvent, decode_frame_event, decode_wait, WaitEvent};
        let raw = orbita_abi::view_action::frame_click(655, 158).unwrap();
        assert_eq!(decode_frame_event(raw), FrameEvent::Click { x: 655, y: 158 });
        assert!(matches!(decode_wait(raw, &["ok"]), WaitEvent::Closed));
        assert_eq!(decode_frame_event(0), FrameEvent::Idle);
        for word in [1, 2, orbita_abi::view_action::progress(2, 650).unwrap(), u64::MAX] {
            assert_eq!(decode_frame_event(word), FrameEvent::Closed);
        }
    }

    #[test]
    fn field_lengths_count_utf8_bytes() {
        let mut data = alloc::vec::Vec::new();
        super::field(&mut data, "Я".as_bytes());
        assert_eq!(data, [2, 0, 0, 0, 208, 175]);
    }

    #[test]
    fn decode_wait_maps_raw_values() {
        use super::{decode_wait, WaitEvent};
        let actions = ["ok", "cancel"];
        assert!(matches!(decode_wait(0, &actions), WaitEvent::Idle));
        assert!(matches!(decode_wait(u64::MAX, &actions), WaitEvent::Closed));
        assert!(matches!(decode_wait(1, &actions), WaitEvent::Action("ok")));
        assert!(matches!(decode_wait(2, &actions), WaitEvent::Action("cancel")));
        assert!(matches!(decode_wait(3, &actions), WaitEvent::Closed));
        assert!(matches!(decode_wait(1, &[]), WaitEvent::Closed));
    }
}


/// A stateful component. Buttons bind to registered function names or ids.
/// A render pass sends only changed labels.
pub struct Component<'a, S> {
    state: S,
    listeners: Vec<(&'a str, fn(&mut S))>,
}

impl<'a, S> Component<'a, S> {
    /// Own the initial application state.
    pub fn new(state: S) -> Self { Self { state, listeners: Vec::new() } }

    /// Bind a Rust listener by id or markup action name.
    pub fn on_click(mut self, id: &'a str, listener: fn(&mut S)) -> Self {
        if let Some(item) = self.listeners.iter_mut().find(|item| item.0 == id) {
            item.1 = listener;
        } else { self.listeners.push((id, listener)); }
        self
    }

    /// Mount the view and derive labels from state after each input event.
    pub fn run(mut self, title: &str, html: &str, css: &str, images: &[(&str, &[u8])],
        render: impl Fn(&S) -> Vec<(&'a str, alloc::string::String)>) -> bool {
        Window::new(title, html, css)
            .images(images)
            .bindings(&self.listeners)
            .run(|event, ui| {
                if let Event::Action(listener) = event {
                    listener(&mut self.state);
                }
                for (id, value) in render(&self.state) {
                    ui.text(id, value);
                }
            })
            .is_ok()
    }
}

/// Request one desktop appearance change in response to a user click.
/// The desktop accepts only a fixed set of preference values.
pub fn preference(setting: &str) -> bool {
    call(nr::VIEW_PREFERENCE, setting.as_ptr() as u64, setting.len() as u64, 0, 0) == 0
}

/// Queue a window in response to a user action. Returns whether the desktop
/// accepted the request. One action permits a single open or preference change.
///
/// Pass an absolute directory for `explorer` or `terminal`, or an absolute file
/// path for `editor`, `images` or `file` (choose a viewer by extension).
/// For `settings` pass the section key: `display`, `appearance`, `network`,
/// `notifications`, `security`, `account`, `about` or `language`.
pub fn open(target: &str, argument: &str) -> bool {
    call(nr::VIEW_OPEN, target.as_ptr() as u64, target.len() as u64,
        argument.as_ptr() as u64, argument.len() as u64) == 0
}

/// Copy text on a click or focused Ctrl+C or Ctrl+X. Each event
/// authorizes one operation, up to 4096 UTF-8 bytes. This grants no read access.
pub fn copy_text(value: &str) -> bool {
    copy_with(value, call)
}

/// Receive the UTF-8 text held at the instant a focused canvas received
/// Ctrl+V. Call while handling that key, before waiting for another event.
/// There is no background clipboard query. Passing a small buffer discards
/// the whole snapshot. Use a 4096-byte buffer for the full ABI limit.
///
/// Returns the pasted string, including an empty clipboard, or the kernel
/// error (-1 without a gesture, -2 for oversized text).
pub fn paste_text(out: &mut [u8]) -> Result<&str, i64> {
    paste_with(out,call)
}

/// Consume the screenshot behind the active factory Paint canvas's
/// Ctrl+Shift+V. Call before waiting for another event. The host may revoke
/// access between the length check and the atomic copy. No text is read.
///
/// Returns the encoded PNG (at most 6 MiB), -1 if unavailable, -2 if the
/// size changed or is invalid, or -3 if the allocation failed. No partial
/// result is returned. Other applications cannot inspect the image slot.
pub fn paste_png() -> Result<Vec<u8>, i64> {
    paste_png_with(call)
}

fn paste_png_with(mut send: impl FnMut(u64, u64, u64, u64, u64) -> u64) -> Result<Vec<u8>, i64> {
    let size = send(nr::VIEW_PASTE_PNG, 0, 0, 0, 0) as i64;
    if size < 0 {
        return Err(size);
    }
    let n = usize::try_from(size).map_err(|_| -2i64)?;
    if !(8..=nr::VIEW_PASTE_PNG_LIMIT).contains(&n) {
        return Err(-2);
    }
    let mut bytes = Vec::<u8>::new();
    bytes.try_reserve_exact(n).map_err(|_| -3i64)?;
    bytes.resize(n, 0);
    let count = send(nr::VIEW_PASTE_PNG, bytes.as_mut_ptr() as u64, n as u64, 0, 0) as i64;
    if count < 0 {
        return Err(count);
    }
    if count != size || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(-2);
    }
    Ok(bytes)
}

fn paste_with(out: &mut [u8], send: impl FnOnce(u64,u64,u64,u64,u64)->u64) -> Result<&str,i64> {
    let n=out.len().min(nr::VIEW_COPY_LIMIT);
    let status=send(nr::VIEW_PASTE,out.as_mut_ptr() as u64,n as u64,0,0) as i64;
    if status < 0 {return Err(status);}
    let bytes=out.get(..status as usize).filter(|b|b.len()<=n).ok_or(-1i64)?;
    core::str::from_utf8(bytes).map_err(|_|-1)
}

fn copy_with(value: &str, send: impl FnOnce(u64, u64, u64, u64, u64) -> u64) -> bool {
    value.len() <= nr::VIEW_COPY_LIMIT
        && send(nr::VIEW_COPY, value.as_ptr() as u64, value.len() as u64, 0, 0) == 0
}

#[cfg(test)]
mod component_tests {
    #[test]
    fn png_paste_reads_once_and_rejects_short_overlong_and_revoked_handoffs() {
        use super::{nr, paste_png_with};
        let payload = b"\x89PNG\r\n\x1a\n\x00A";
        for returned in [-1i64, -2, 0, 7, 11, 10] {
            let mut step = 0;
            let value = paste_png_with(|op, ptr, n, a, b| {
                assert_eq!((op, a, b), (nr::VIEW_PASTE_PNG, 0, 0));
                step += 1;
                if step == 1 {
                    assert_eq!((ptr, n), (0, 0));
                    return payload.len() as u64;
                }
                assert_eq!((step, n), (2, payload.len() as u64));
                // SAFETY: valid initialized output of the SDK call, alive for this closure.
                unsafe { core::ptr::copy_nonoverlapping(payload.as_ptr(), ptr as *mut u8, n as usize) };
                returned as u64
            });
            assert_eq!(step, 2);
            if returned == 10 {
                assert_eq!(value.unwrap(), payload);
            } else {
                assert_eq!(value.unwrap_err(), if returned < 0 { returned } else { -2 });
            }
        }
        for size in [0, 7, nr::VIEW_PASTE_PNG_LIMIT + 1, usize::MAX] {
            assert!(paste_png_with(|_, ptr, _, _, _| {
                assert_eq!(ptr, 0);
                size as u64
            }).is_err());
        }
        assert_eq!(paste_png_with(|_, _, _, _, _| 12), Err(-2));
    }

    #[test]
    fn paste_binds_an_exact_capacity_and_rejects_bad_lengths_and_invalid_utf8() {
        let mut bytes=[0u8;5000];
        bytes[..4].copy_from_slice("Яя".as_bytes());
        let ptr=bytes.as_ptr() as u64;
        let text=super::paste_with(&mut bytes,|op,p,n,c,d| {
            assert_eq!((op,p,n,c,d),(super::nr::VIEW_PASTE,ptr,4096,0,0));
            4
        });
        assert_eq!(text,Ok("Яя"));
        assert_eq!(super::paste_with(&mut bytes,|_,_,_,_,_|4097),Err(-1));
        assert_eq!(super::paste_with(&mut bytes,|_,_,_,_,_|1),Err(-1));
        assert_eq!(super::paste_with(&mut bytes,|_,_,_,_,_|(-2i64) as u64),Err(-2));
        assert_eq!(super::paste_with(&mut bytes,|_,_,_,_,_|0),Ok(""));
    }
    #[test]
    fn copy_checks_utf8_bytes_and_propagates_rejection() {
        let text = "я".repeat(2048);
        assert!(super::copy_with(&text, |op, ptr, len, a3, a4| {
            assert_eq!((op, ptr, len, a3, a4), (super::nr::VIEW_COPY, text.as_ptr() as u64, 4096, 0, 0));
            0
        }));
        assert!(!super::copy_with("42", |_, _, _, _, _| u64::MAX));
        assert!(!super::copy_with(&(text + "1"), |_, _, _, _, _| panic!("oversized clipboard write")));
    }

    #[test]
    fn rebinding_replaces_the_listener() {
        let mut c = super::Component::new(0).on_click("go", |s| *s += 1).on_click("go", |s| *s += 2);
        assert_eq!(c.listeners.len(), 1);
        (c.listeners[0].1)(&mut c.state);
        assert_eq!(c.state, 2);
    }
}
