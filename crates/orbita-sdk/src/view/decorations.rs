//! Application-owned title bars for both ordinary and RGB windows.
use super::{
    CanvasInput, CanvasSample, Decorations, FrameInput, FrameView, Ui, View, WindowAction, call, media, nr,
    wait_raw,
};
use orbita_abi::window::{ACCEPTED, Command};

fn send(command: Command) -> Result<(), i64> {
    let [a, b, c, d] = command.encode().ok_or(-1i64)?;
    let reply = call(nr::VIEW_WINDOW, a, b, c, d);
    if reply == ACCEPTED {
        Ok(())
    } else {
        Err(if reply == 0 { -1 } else { reply as i64 })
    }
}

macro_rules! controls {
    () => {
        /// Choose system or client decoration for this window. A failed
        /// request leaves the system's own title bar available as a fallback.
        pub fn set_decorations(&self, mode: Decorations) -> Result<(), i64> {
            send(Command::Decorations(mode))
        }

        /// Reserve a strip at the top of the client for instant move and
        /// double-click maximization. Insets leave room for your own buttons.
        /// Units are source pixels for RGB surfaces, physical client pixels
        /// for markup. Height zero removes the strip.
        pub fn set_titlebar(
            &self,
            height: u16,
            left_inset: u16,
            right_inset: u16,
        ) -> Result<(), i64> {
            send(Command::Titlebar(height, left_inset, right_inset))
        }

        /// Request bounds for the physical client area. Zero removes a
        /// constraint. The current monitor still limits the attainable size.
        pub fn set_size_limits(
            &self,
            min_w: u16,
            min_h: u16,
            max_w: u16,
            max_h: u16,
        ) -> Result<(), i64> {
            send(Command::Limits(min_w, min_h, max_w, max_h))
        }

        /// Request an operation on this window. The compositor checks
        /// focus and held pointer ownership before accepting a move or resize.
        pub fn window_action(&self, action: WindowAction) -> Result<(), i64> {
            send(Command::Action(action))
        }
    };
}

impl View<'_> {
    controls!();
}
impl Ui {
    controls!();
}
impl FrameView {
    controls!();

    /// Opt in once before presenting the first frame. Use [Self::wait_input]
    /// thereafter. Older kernels reject this without changing [Self::wait].
    pub fn enable_input(&self) -> Result<(), i64> {
        send(Command::EnableInput)
    }

    /// Wait for pointer phases or a client-size change after [Self::enable_input].
    pub fn wait_input(&self, timeout_ms: u32) -> FrameInput {
        FrameInput::decode(wait_raw(timeout_ms)).unwrap_or(FrameInput::Closed)
    }

    /// After [Self::enable_input], opt in to text and editing commands only
    /// while this window is focused. Switch to [Self::wait_canvas] on success.
    /// Older desktops reject the request and keep pointer input unchanged.
    pub fn enable_keyboard(&self) -> Result<(), i64> {
        send(Command::EnableKeyboard)
    }

    /// Wait for one pointer, size, text or editing event. A timeout of zero
    /// waits indefinitely. Input outside this window never enters the queue.
    pub fn wait_canvas(&self, timeout_ms: u32) -> CanvasInput {
        CanvasInput::decode(wait_raw(timeout_ms)).unwrap_or(CanvasInput::Frame(FrameInput::Closed))
    }

    /// After [Self::enable_input], request tip pressure on presses and
    /// captured motion. Switch to [Self::wait_sample] on success. Older
    /// kernels reject the request and retain ordinary canvas input.
    pub fn enable_pressure(&self) -> Result<(), i64> {
        send(Command::EnablePressure)
    }

    /// Wait for one canvas event with optional tip pressure. This also
    /// accepts a legacy pointer or keyboard stream if opt-in was rejected.
    pub fn wait_sample(&self, timeout_ms: u32) -> CanvasSample {
        CanvasSample::decode(wait_raw(timeout_ms))
            .unwrap_or_else(|| CanvasInput::Frame(FrameInput::Closed).into())
    }

    /// Publish a tightly packed RGB24 frame. A window with extended input
    /// accepts up to 1920×1080. Legacy clients keep the original limits.
    pub fn present(&self, rgb: &[u8], width: u32, height: u32) -> bool {
        media::submit_frame(rgb, width, height, nr::window_frame_len, call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_options_return_without_a_syscall() {
        let frame = FrameView { _private: () };
        assert_eq!(frame.set_titlebar(257, 0, 0), Err(-1));
        assert_eq!(frame.set_size_limits(300, 500, 0, 480), Err(-1));
        assert_eq!(frame.window_action(WindowAction::Resize(15)), Err(-1));
        assert!(!frame.present(&[], 1, 1));
        assert_eq!(nr::window_frame_len(1920, 1080), Some(6_220_800));
        assert_eq!(nr::window_frame_len(1921, 1080), None);
        assert_eq!(nr::frame_len(1920, 1080), None);
    }
}
