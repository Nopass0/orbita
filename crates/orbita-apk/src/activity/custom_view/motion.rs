//! A checked View receives one foreground pointer in its own pixel space.
//! Nothing in a MotionEvent identifies the host window, device or pointer
//! outside that View. No frame or pointer callback is callable from DEX.
use super::*;
use crate::dex::MotionRead;

#[cfg(test)]
mod tests;

/// Primary-pointer phases. Integer values are the Android action constants.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchAction {
    Down = 0,
    Up = 1,
    Move = 2,
    Cancel = 3,
}

pub(super) fn read(member: MotionRead, args: &[Value]) -> Result<Value> {
    use MotionRead::*;
    let Some((Value::Motion(action, [x, y]), rest)) = args.split_first() else {
        return Err(Bad);
    };
    Ok(Value::Int(match (member, rest) {
        (Action, []) => *action as i32,
        (PointerCount, []) => 1,
        (Index, []) | (Id, [Value::Int(0)]) => 0,
        (X, []) | (IndexedX, [Value::Int(0)]) => *x as i32,
        (Y, []) | (IndexedY, [Value::Int(0)]) => *y as i32,
        _ => return Err(Bad),
    }))
}

impl State {
    pub(in crate::activity) fn release_pointer(&mut self) {
        if let Some(view) = self.custom_view.as_mut() {
            view.pointer = None;
        }
    }
}

impl Activity {
    fn drawable_ready(&self, identity: usize) -> bool {
        self.resumed()
            && self.is_custom_view(identity)
            && self.state.pending.is_none()
            && self.notification_request().is_none()
            && self.camera_request().is_none()
            && self.web_request().is_none()
            && self.media_request().is_none()
            && self.configuration_target().is_none()
    }

    /// Whether the visible widget is eligible to receive a primary pointer.
    /// The shell must still verify focus and the installation on dispatch.
    pub fn accepts_touch(&self, identity: usize) -> bool {
        self.program
            .custom_view
            .as_ref()
            .is_some_and(|v| v.touch.is_some())
            && self.drawable_ready(identity)
            && self.state.object(identity).is_ok_and(|o| o.enabled)
    }

    pub fn touch_captured(&self, identity: usize) -> bool {
        self.state
            .custom_view
            .is_some_and(|v| v.object == identity && v.pointer.is_some())
    }

    /// Drop a gesture on focus loss or replacement without running a callback.
    pub fn release_touch(&mut self) {
        self.state.release_pointer();
    }

    /// Dispatch a physical pointer transition. Coordinates are normalized to
    /// this widget's complete, unclipped bounds in [0, 1). CANCEL always uses
    /// the last known in-bounds point. The return value belongs to the APK.
    pub fn touch(&mut self, identity: usize, action: TouchAction, point: [f32; 2]) -> Result<bool> {
        use TouchAction::*;
        if !self.accepts_touch(identity) {
            if self.state.custom_is(identity) {
                self.release_touch();
            }
            return Ok(false);
        }
        let view = self.state.custom_view.ok_or(Bad)?;
        if (action == Down) != view.pointer.is_none() {
            return Ok(false);
        }
        let coords = if action == Cancel {
            view.pointer.ok_or(Bad)?
        } else {
            if !point.iter().all(|v| (0.0..1.0).contains(v)) {
                return Err(Bad);
            }
            let [w, h] = view.size;
            [
                (point[0] * w as f32).to_bits(),
                (point[1] * h as f32).to_bits(),
            ]
        };
        if action == Move && view.pointer == Some(coords) {
            return Ok(true);
        }
        let method = self
            .program
            .custom_view
            .as_ref()
            .and_then(|v| v.touch)
            .ok_or(Bad)?;
        let args = [Value::Object(identity), Value::Motion(action, coords)];
        let frame = Frame::new(&self.program, method, &args)?;
        let mut state = self.state.clone();
        let mut b = Budget::new(&state)?;
        let accepted = match state.run(&self.program, frame, &mut b)? {
            Some(Value::Int(0)) => false,
            Some(Value::Int(1)) => true,
            _ => return Err(Bad),
        };
        state.custom_view.as_mut().ok_or(Bad)?.pointer =
            (action == Move || action == Down && accepted).then_some(coords);
        self.publish(state)?;
        Ok(accepted)
    }

    /// One outstanding frame token per View, even after many postInvalidate
    /// requests. The actual foreground scheduler chooses the next paint time.
    pub fn posted_view(&self) -> Option<usize> {
        let view = self.state.custom_view?;
        (view.posted && self.drawable_ready(view.object)).then_some(view.object)
    }

    /// Consume at most one pending frame. Requests posted during onDraw
    /// survive for the next tick and never recurse on the current stack.
    pub fn draw_posted(&mut self, identity: usize) -> Result<bool> {
        if self.posted_view() != Some(identity) {
            return Ok(false);
        }
        let mut state = self.state.clone();
        state.custom_view.as_mut().ok_or(Bad)?.dirty = true;
        let mut b = Budget::new(&state)?;
        state.flush_view(&self.program, &mut b)?;
        self.publish(state)?;
        Ok(true)
    }
}
