//! Android camera requests are inert until a trusted, focused embedder
//! answers one specific request. The runtime cannot access a sensor, file,
//! device handle or live preview. A callback can receive one small photo.
use super::*;
use crate::dex::CameraOp;

pub(super) const PERMISSION: &str = "android.permission.CAMERA";

/// Parameter is the application's bounded requestCode. There can only be
/// one outstanding request on the foreground Activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraRequest {
    /// Ask for this Activity's temporary CAMERA permission.
    Permission(u16),
    /// Show the system camera and confirm which photo may be returned.
    Capture(u16),
}

/// One immutable Android Bitmap thumbnail in opaque ARGB format.
/// Pixels stay out of diagnostic dumps and persistent package storage.
#[derive(Clone)]
pub struct CameraThumbnail {
    width: usize,
    height: usize,
    pixels: Arc<Vec<u32>>,
}
impl CameraThumbnail {
    /// Long edge limit for this intent's in-memory thumbnail.
    pub const MAX_EDGE: usize = 256;

    /// Called only on the user's confirmed photo, after decoding outside DEX.
    pub fn new(width: usize, height: usize, pixels: Vec<u32>) -> Option<Self> {
        if !(1..=Self::MAX_EDGE).contains(&width)
            || !(1..=Self::MAX_EDGE).contains(&height)
            || pixels.len() != width * height
            || pixels.iter().any(|c| c >> 24 != 255)
        {
            return None;
        }
        Some(Self {
            width,
            height,
            pixels: Arc::new(pixels),
        })
    }

    /// Dimensions of the bounded bitmap, never of the original sensor.
    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Shared immutable data for the compositor. No DEX-visible pointer.
    pub fn pixels(&self) -> Arc<Vec<u32>> {
        Arc::clone(&self.pixels)
    }

    fn pixel(&self, x: i32, y: i32) -> Result<i32> {
        let x = usize::try_from(x).map_err(|_| Bad)?;
        let y = usize::try_from(y).map_err(|_| Bad)?;
        if x >= self.width || y >= self.height {
            return Err(Bad);
        }
        Ok(self.pixels[y * self.width + x] as i32)
    }
}

#[derive(Default, Clone)]
pub(super) struct CameraState {
    pub(super) pending: Option<CameraRequest>,
    pub(super) granted: bool,
    photo: Option<CameraThumbnail>,
    display: Option<usize>,
}

impl Activity {
    /// Return the pending trusted prompt. Calling this never grants access.
    pub fn camera_request(&self) -> Option<CameraRequest> {
        self.state.camera.pending
    }

    /// Forget all grants and frames without invoking application code. Call
    /// on blur, replacement, policy change, profile lock or cancelled work.
    pub fn revoke_camera(&mut self) {
        self.state.camera = Default::default();
    }

    /// Respond to a CAMERA permission prompt. A positive answer still does
    /// not deliver an image or imply the user has agreed to take one.
    pub fn camera_permission(&mut self, granted: bool) -> Result<()> {
        let Some(CameraRequest::Permission(code)) = self.camera_request() else {
            return Err(Bad);
        };
        self.revoke_camera();
        let mut state = self.state.clone();
        state.camera.granted = granted;
        let callback = state.screen.permission_result.ok_or(Bad)?;
        let args = [
            Value::This,
            Value::Int(i32::from(code)),
            Value::PermissionNames,
            Value::GrantResults(granted),
        ];
        let mut budget = Budget::new(&state)?;
        // The usual permission callback may immediately launch the system
        // camera. Denying a prompt cannot lead to another prompt.
        budget.gesture = granted;
        state.run(
            &self.program,
            Frame::new(&self.program, callback, &args)?,
            &mut budget,
        )?;
        drop(budget);
        self.publish(state)
    }

    /// Finish one IMAGE_CAPTURE intent. None means RESULT_CANCELED. The
    /// caller checks the grant and package identity before supplying a photo.
    pub fn camera_result(&mut self, photo: Option<CameraThumbnail>) -> Result<()> {
        let Some(CameraRequest::Capture(code)) = self.camera_request() else {
            return Err(Bad);
        };
        let granted = self.state.camera.granted;
        self.revoke_camera();
        let mut state = self.state.clone();
        let callback = state.screen.activity_result.ok_or(Bad)?;
        let (result, data) = if let Some(photo) = photo {
            if self.program.camera_declared && !granted {
                return Err(Bad);
            }
            state.camera.photo = Some(photo);
            (-1, Value::CameraIntent)
        } else {
            (0, Value::Int(0))
        };
        let args = [
            Value::This,
            Value::Int(i32::from(code)),
            Value::Int(result),
            data,
        ];
        state.event(&self.program, callback, &args)?;
        if state.camera.display.is_none() {
            state.camera.photo = None;
        }
        self.publish(state)
    }

    /// Only an ImageView populated by setImageBitmap can present a photo.
    /// The caller must validate the live grant again immediately before use.
    pub fn camera_image(&self, object: usize) -> Option<&CameraThumbnail> {
        if self.closed || self.state.camera.display != Some(object) {
            return None;
        }
        self.state.camera.photo.as_ref()
    }
}

impl State {
    pub(super) fn camera_call(
        &mut self,
        p: &Program,
        op: CameraOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use CameraOp::*;
        // Intent.getExtras is shared by ordinary intents and camera results.
        // Keep the opaque camera bundle on its own permission-checked path.
        if let (Extras, [receiver]) = (op, args)
            && *receiver != Value::CameraIntent
        {
            return self.intent_extras(*receiver, b).map(Some);
        }
        if let (Check, [Value::This | Value::Application, name]) = (op, args)
            && name.string_ref(p, self)? == haptics::PERMISSION
        {
            return Ok(Some(Value::Int(if p.vibration_declared { 0 } else { -1 })));
        }
        if let (Check, [Value::This | Value::Application, name]) = (op, args)
            && name.string_ref(p, self)? == network::PERMISSION
        {
            return Ok(Some(Value::Int(if p.network_access { 0 } else { -1 })));
        }
        if self.intent.incoming_text || self.web.confirming.is_some() {
            return Err(Bad);
        }
        let granted = self.camera.granted;
        let answer = match (op, args) {
            (Check, [Value::This | Value::Application, name])
                if name.string_ref(p, self)? == PERMISSION =>
            {
                Value::Int(if granted && p.camera_declared { 0 } else { -1 })
            }
            (Check, [Value::This | Value::Application, name])
                if name.string_ref(p, self)? == notifications::PERMISSION =>
            {
                Value::Int(if p.notices_declared && self.notices.granted { 0 } else { -1 })
            }
            (Names, [name]) if name.string_ref(p, self)? == notifications::PERMISSION => {
                Value::NoticeNames
            }
            (Request, [Value::This, Value::NoticeNames, Value::Int(code)]) => {
                self.notification_prompt(b, *code)?;
                return Ok(None);
            }
            (Names, [name]) if name.string_ref(p, self)? == PERMISSION => Value::PermissionNames,
            (Request, [Value::This, Value::PermissionNames, Value::Int(code)])
                if p.camera_declared && !granted && self.screen.permission_result.is_some() =>
            {
                self.camera_prompt(
                    b,
                    CameraRequest::Permission(u16::try_from(*code).map_err(|_| Bad)?),
                )?;
                return Ok(None);
            }
            (Extras, [Value::CameraIntent]) => Value::CameraExtras,
            (Get, [Value::CameraExtras, key]) | (Extra, [Value::CameraIntent, key]) => {
                if key.string_ref(p, self)? == "data" {
                    Value::CameraBitmap
                } else {
                    Value::Int(0)
                }
            }
            (Decode, [Value::Transfer(drops::Ref::Stream(id))]) if b.selected => {
                let whole = b.transfer.as_mut().ok_or(Bad)?.consume_picture(*id)?;
                if whole && b.picture.is_some() {
                    Value::MediaBitmap
                } else {
                    Value::Int(0)
                }
            }
            (Uri, [Value::Object(i), Value::Transfer(drops::Ref::Uri)])
                if b.selected && !self.custom_is(*i) && self.object(*i)?.kind == Node::Image =>
            {
                self.objects[*i].drawing = None;
                self.media_view = b.picture.as_ref().map(|_| *i);
                if self.camera.display == Some(*i) {
                    self.camera.display = None;
                }
                return Ok(None);
            }
            (Width, [Value::Graphic(crate::dex::Graphic::Bitmap, id)]) => {
                Value::Int(self.graphics.bitmap(*id)?.width as i32)
            }
            (Height, [Value::Graphic(crate::dex::Graphic::Bitmap, id)]) => {
                Value::Int(self.graphics.bitmap(*id)?.height as i32)
            }
            (Pixel, [Value::Graphic(crate::dex::Graphic::Bitmap, id), Value::Int(x), Value::Int(y)]) => {
                Value::Int(self.graphics.bitmap(*id)?.pixel(*x, *y)?)
            }
            (Width, [Value::MediaBitmap]) => {
                Value::Int(b.picture.as_ref().ok_or(Bad)?.width as i32)
            }
            (Height, [Value::MediaBitmap]) => {
                Value::Int(b.picture.as_ref().ok_or(Bad)?.height as i32)
            }
            (Pixel, [Value::MediaBitmap, Value::Int(x), Value::Int(y)]) => {
                Value::Int(b.picture.as_ref().ok_or(Bad)?.pixel(*x, *y)?)
            }
            (Width, [Value::CameraBitmap]) => {
                Value::Int(self.camera.photo.as_ref().ok_or(Bad)?.width as i32)
            }
            (Height, [Value::CameraBitmap]) => {
                Value::Int(self.camera.photo.as_ref().ok_or(Bad)?.height as i32)
            }
            (Pixel, [Value::CameraBitmap, Value::Int(x), Value::Int(y)]) => {
                Value::Int(self.camera.photo.as_ref().ok_or(Bad)?.pixel(*x, *y)?)
            }
            (Display, [Value::Object(i), photo]) if !self.custom_is(*i) && self.object(*i)?.kind == Node::Image => {
                if self.media_view == Some(*i) {
                    self.media_view = None;
                }
                self.objects[*i].drawing = None;
                if let Value::Graphic(crate::dex::Graphic::Bitmap, slot) = *photo {
                    self.graphics.bitmap(slot)?;
                    self.objects[*i].drawing = Some(slot);
                    if self.camera.display == Some(*i) {
                        self.camera.display = None;
                    }
                    return Ok(None);
                }
                self.camera.display = match photo {
                    Value::MediaBitmap if b.selected && b.picture.is_some() => {
                        self.media_view = Some(*i);
                        None
                    }
                    Value::CameraBitmap if self.camera.photo.is_some() => Some(*i),
                    Value::Int(0) => None,
                    _ => return Err(Bad),
                };
                return Ok(None);
            }
            _ => return Err(Error::Framework),
        };
        Ok(Some(answer))
    }

    pub(super) fn camera_prompt(
        &mut self,
        budget: &mut Budget,
        request: CameraRequest,
    ) -> Result<()> {
        if !budget.gesture
            || self.pending.is_some()
            || self.camera.pending.is_some()
            || self.media.is_some()
            || !self.created
            || !self.web.request.url.is_empty()
        {
            return Err(Bad);
        }
        budget.gesture = false;
        self.camera.photo = None;
        self.camera.display = None;
        self.camera.pending = Some(request);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_bitmap_pixels_are_argb_and_never_wrap_to_another_row() {
        let data = vec![0xff112233, 0xff334455, 0xffaabbcc, 0xffccddee];
        let photo = CameraThumbnail::new(2, 2, data).unwrap();
        assert_eq!(photo.pixel(1, 0).unwrap() as u32, 0xff334455);
        assert_eq!(photo.pixel(0, 1).unwrap() as u32, 0xffaabbcc);
        for (x, y) in [(-1, 0), (0, -1), (2, 0), (1, 2), (i32::MAX, i32::MAX)] {
            assert!(photo.pixel(x, y).is_err());
        }
    }
}
