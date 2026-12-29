//! A user-driven, one-file choice. GET_CONTENT and a read-only subset of
//! OPEN_DOCUMENT share the same confirmation and event scope. The return value
//! is an ephemeral content URI. It never names a file in the guest filesystem.
use super::*;

pub(super) const ACTION: &str = "android.intent.action.GET_CONTENT";
pub(super) use crate::dex::{OPEN_DOCUMENT, OPENABLE};

/// A foreground request to select one document, image, video or APK. No data
/// has reached the application at this point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaRequest {
    pub(super) code: u16,
    pub(super) recipient: Option<fragments::Recipient>,
    pub(super) mime: &'static str,
}

pub(super) fn requested(mime: &str) -> Result<&'static str> {
    [
        APK_MIME,
        "*/*",
        "text/*",
        "text/plain",
        "text/markdown",
        "text/csv",
        "application/pdf",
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
                // The package-review flow always requires an exact APK
                // request. A general document choice never supplies it.
                || self.mime == "*/*" && mime != APK_MIME
                || self
                    .mime
                    .strip_suffix('*')
                    .is_some_and(|prefix| mime.starts_with(prefix)))
    }

    // The name is the basename displayed during review. It never resolves
    // a path. A grant owns only the confirmed bytes of one item.
    pub(super) fn confirmed(
        self,
        mime: &'static str,
        bytes: Vec<u8>,
        name: Option<&str>,
    ) -> Result<drops::Grant> {
        if bytes.len() > MAX_DROP_BYTES {
            return Err(Error::Budget);
        }
        if !self.matches_file(mime, &bytes) {
            return Err(Bad);
        }
        let mut grant = drops::Grant::selection(mime, bytes)?;
        if let Some(name) = name {
            grant.bind_document(name)?;
        }
        Ok(grant)
    }

    // Sniff file signatures as a guard against accidental type mismatches.
    // Format-specific decoders still need to validate the complete stream.
    fn matches_file(self, mime: &str, bytes: &[u8]) -> bool {
        self.accepts(mime)
            && match mime {
                "text/plain" | "text/markdown" | "text/csv" => {
                    !bytes.is_empty()
                        && core::str::from_utf8(bytes).is_ok_and(|s| {
                            s.chars()
                                .all(|ch| !ch.is_control() || matches!(ch, '\t' | '\n' | '\r'))
                        })
                }
                "application/pdf" => {
                    matches!(
                        bytes,
                        [
                            b'%',
                            b'P',
                            b'D',
                            b'F',
                            b'-',
                            b'1' | b'2',
                            b'.',
                            b'0'..=b'9',
                            ..
                        ]
                    ) && bytes.trim_ascii_end().ends_with(b"%%EOF")
                }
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
        self.deliver_media(item, picture, None)
    }

    /// Attach the exact basename displayed at the final confirmation. No path
    /// or reusable URI is accepted. Only this event can query its metadata.
    pub fn media_document(
        &mut self,
        name: &str,
        mime: &'static str,
        bytes: Vec<u8>,
        picture: Option<MediaBitmap>,
    ) -> Result<()> {
        self.deliver_media(Some((mime, bytes)), picture, Some(name))
    }

    fn deliver_media(
        &mut self,
        item: Option<(&'static str, Vec<u8>)>,
        picture: Option<MediaBitmap>,
        name: Option<&str>,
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
            let grant = request.confirmed(mime, bytes, name)?;
            budget.transfer = Some(grant);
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
        let frame = if request.recipient.is_some() {
            state.document_frame(&self.program, request, result, data)?
        } else {
            let callback = state.screen.activity_result.ok_or(Bad)?;
            let args = [
                Value::This,
                Value::Int(i32::from(request.code)),
                Value::Int(result),
                data,
            ];
            Frame::new(&self.program, callback, &args)?
        };
        state.run(&self.program, frame, &mut budget)?;
        // Revoke open streams, cursors and the opaque URI before publication.
        drop(budget);
        if let Some(recipient) = request.recipient {
            state.end_document(&self.program, recipient)?;
        }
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
        match b.launch_target(i)? {
            intents::Draft::Capture if !p.camera_declared || self.camera.granted => {
                self.camera_prompt(b, CameraRequest::Capture(code))
            }
            intents::Draft::Media(Some(mime))
            | intents::Draft::TextDocument {
                mime: Some(mime),
                openable: true,
            } => {
                self.revoke_archive();
                self.media = Some(MediaRequest {
                    mime,
                    code,
                    recipient: None,
                });
                self.media_view = None;
                b.gesture = false;
                Ok(())
            }
            _ => Err(Error::Framework),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(mime: &str) -> MediaRequest {
        MediaRequest {
            code: 105,
            recipient: None,
            mime: requested(mime).unwrap(),
        }
    }

    #[test]
    fn document_filters_never_convert_archives_or_wildcards_into_grants() {
        let text = request("text/*");
        let all = request("*/*");
        for mime in [
            "text/plain",
            "text/markdown",
            "text/csv",
            "application/pdf",
            "video/mp4",
            "image/png",
        ] {
            assert!(all.accepts(mime));
            assert_eq!(text.accepts(mime), mime.starts_with("text/"));
            assert_eq!(request("text/plain").accepts(mime), mime == "text/plain");
            assert_eq!(
                request("application/pdf").accepts(mime),
                mime == "application/pdf"
            );
        }
        for mime in [
            APK_MIME,
            "*/*",
            "image/*",
            "text/*",
            "text/html",
            "",
            "application/zip",
        ] {
            assert!(!text.accepts(mime) && !all.accepts(mime));
        }
        for mime in [
            "application/*",
            "text/html",
            "*",
            "text/plain ",
            "text/*;q=1",
        ] {
            assert!(requested(mime).is_err());
        }
        let apk = request(APK_MIME);
        assert!(apk.accepts(APK_MIME) && !apk.accepts("text/plain"));
    }

    #[test]
    fn confirmed_document_content_is_checked_before_granting_a_uri() {
        let req = request("*/*");
        for mime in ["text/plain", "text/markdown", "text/csv"] {
            assert!(req.matches_file(mime, "Коридор,1\nОтдел\tБ\r\n".as_bytes()));
            for bad in [
                b"".as_slice(),
                b"a\x00b",
                b"\xc2\x81",
                b"\xff",
                b"\x89PNG\r\n\x1a\n",
            ] {
                assert!(!req.matches_file(mime, bad));
            }
        }
        let pdf = "application/pdf";
        for version in ["1.7", "2.0"] {
            let sample = alloc::format!("%PDF-{version}\n...\n%%EOF\r\n");
            assert!(req.matches_file(pdf, sample.as_bytes()));
        }
        for bad in [
            b"%PDF".as_slice(),
            b"%PDF-1.7\n",
            b"%PDF-X.0\n%%EOF",
            b"%PDF-1.7\n%%EOFzero",
        ] {
            assert!(!req.matches_file(pdf, bad));
        }
    }
}
