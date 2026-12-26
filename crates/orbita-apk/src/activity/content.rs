//! ACTION_GET_CONTENT with a user-driven, one-file choice. The return value
//! is an ephemeral content URI. It never names a file in the guest filesystem.
use super::*;

pub(super) const ACTION: &str = "android.intent.action.GET_CONTENT";
pub(super) const OPENABLE: &str = "android.intent.category.OPENABLE";

/// A foreground request to select one image, video or APK. No private data
/// has reached the application at this point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaRequest {
    pub(super) code: u16,
    pub(super) mime: &'static str,
}

pub(super) fn requested(mime: &str) -> Result<&'static str> {
    [
        APK_MIME,
        "image/*",
        "video/*",
        "image/jpeg",
        "image/png",
        "image/webp",
        "video/mp4",
        "video/x-msvideo",
    ]
    .into_iter()
    .find(|kind| *kind == mime)
    .ok_or(Error::Framework)
}

impl MediaRequest {
    /// Declared type of the one requested item.
    pub fn mime(self) -> &'static str {
        self.mime
    }

    /// Used by the trusted chooser to filter entries, and checked again at
    /// return. Neither a wildcard response nor an unrelated MIME is valid.
    pub fn accepts(self, mime: &str) -> bool {
        !mime.contains('*')
            && requested(mime).is_ok()
            && (self.mime == mime
                || self
                    .mime
                    .strip_suffix('*')
                    .is_some_and(|prefix| mime.starts_with(prefix)))
    }

    // Sniff file signatures as a guard against accidental type mismatches.
    // Format-specific decoders still need to validate the complete stream.
    fn matches_file(self, mime: &str, bytes: &[u8]) -> bool {
        self.accepts(mime)
            && match mime {
                "image/jpeg" => {
                    bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9])
                }
                "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
                "video/x-msvideo" => {
                    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"AVI ")
                }
                "video/mp4" => bytes.len() >= 16 && bytes.get(4..8) == Some(b"ftyp"),
                _ => false,
            }
    }
}

impl Activity {
    /// Pending attachment picker for this Activity, if any.
    pub fn media_request(&self) -> Option<MediaRequest> {
        self.state.media
    }

    /// Forget a picker in a backgrounded, locked or replaced window. This
    /// method cannot run a callback and cannot issue a data grant.
    pub fn revoke_media(&mut self) {
        self.state.revoke_archive();
        self.state.media = None;
        self.state.media_view = None;
    }

    /// Deliver a freshly confirmed file snapshot or RESULT_CANCELED. Data is
    /// read-only and all streams are revoked when onActivityResult returns.
    pub fn media_result(&mut self, item: Option<(&'static str, Vec<u8>)>) -> Result<()> {
        self.media_result_with_bitmap(item, None)
    }

    /// Deliver the original bytes and, only when requested, the immutable
    /// pixel buffer that the trusted shell decoded from this very snapshot.
    /// An unavailable or rejected decode behaves like BitmapFactory returning null.
    pub fn media_result_with_bitmap(
        &mut self,
        item: Option<(&'static str, Vec<u8>)>,
        picture: Option<MediaBitmap>,
    ) -> Result<()> {
        let request = self.state.media.take().ok_or(Bad)?;
        if picture.is_some()
            && !item
                .as_ref()
                .is_some_and(|(mime, _)| mime.starts_with("image/"))
        {
            return Err(Bad);
        }
        let mut budget = Budget::new(&self.state)?;
        let (result, data) = if let Some((mime, bytes)) = item {
            if bytes.len() > MAX_DROP_BYTES {
                return Err(Error::Budget);
            }
            if !request.matches_file(mime, &bytes) {
                return Err(Bad);
            }
            budget.transfer = Some(drops::Grant::selection(mime, bytes)?);
            budget.selected = true;
            budget.picture = picture;
            (-1, Value::Selection)
        } else {
            (0, Value::Int(0))
        };
        self.selection_event(request, budget, result, data)
    }

    pub(super) fn selection_event(
        &mut self,
        request: MediaRequest,
        mut budget: Budget,
        result: i32,
        data: Value,
    ) -> Result<()> {
        let mut state = self.state.clone();
        let callback = state.screen.activity_result.ok_or(Bad)?;
        let args = [
            Value::This,
            Value::Int(i32::from(request.code)),
            Value::Int(result),
            data,
        ];
        let frame = Frame::new(&self.program, callback, &args)?;
        state.run(&self.program, frame, &mut budget)?;
        if state.pending.is_some() || state.media.is_some() || state.camera.pending.is_some() {
            return Err(Bad);
        }
        self.publish(state)
    }
}

impl State {
    pub(super) fn start_for_result(
        &mut self,
        p: &Program,
        b: &mut Budget,
        intent: Value,
        code: Value,
    ) -> Result<()> {
        let Value::Intent(i) = intent else {
            return Err(Bad);
        };
        let code = u16::try_from(code.int()?).map_err(|_| Bad)?;
        if !b.gesture
            || self.media.is_some()
            || self.camera.pending.is_some()
            || self.pending.is_some()
            || self.screen.activity_result.is_none()
            || self.intent.incoming_text
            || !self.created
            || !self.web.request.url.is_empty()
        {
            return Err(Bad);
        }
        match b
            .intents
            .get(usize::from(i))
            .and_then(Option::as_ref)
            .ok_or(Bad)?
        {
            intents::Draft::Capture if !p.camera_declared || self.camera.granted => {
                self.camera_prompt(b, CameraRequest::Capture(code))
            }
            intents::Draft::Media(Some(mime)) => {
                self.revoke_archive();
                self.media = Some(MediaRequest { mime, code });
                self.media_view = None;
                b.gesture = false;
                Ok(())
            }
            _ => Err(Error::Framework),
        }
    }
}
