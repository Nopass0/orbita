//! One explicit, read-only transfer to a registered listener. The
//! interpreter receives owned bytes and a MIME type, never a path, file
//! descriptor, directory, callback into the filesystem or reusable token.
use super::*;
use crate::dex::{DropOp, FileOp};
mod query;

/// Maximum number of bytes in a single confirmed Android drop.
pub const MAX_DROP_BYTES: usize = 4 * 1024 * 1024;
const START: i32 = 1;
const ENTER: i32 = 5;
const DROP: i32 = 3;
const END: i32 = 4;
const STREAMS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Ref {
    Event,
    Description,
    Clip,
    Item,
    Uri,
    Stream(u8),
    Asset(u8),
    Cursor(u8),
}

pub(super) struct Grant {
    action: i32,
    pub(super) mime: &'static str,
    bytes: Arc<Vec<u8>>,
    positions: [Option<usize>; STREAMS],
    opened: usize,
    assets: [bool; STREAMS],
    asset_streams: [Option<u8>; STREAMS],
    issued_assets: usize,
    document: Option<query::Document>,
}

impl Grant {
    pub(super) fn archive_bytes(&self) -> Option<&[u8]> {
        (self.action == DROP && self.mime == APK_MIME).then_some(self.bytes.as_slice())
    }

    pub(super) fn selection(mime: &'static str, bytes: Vec<u8>) -> Result<Self> {
        let mut grant = Self::new(mime, bytes)?;
        grant.action = DROP;
        Ok(grant)
    }

    pub(super) fn archive(bytes: Arc<Vec<u8>>) -> Result<Self> {
        if bytes.len() > MAX_DROP_BYTES {
            return Err(Error::Budget);
        }
        Ok(Self {
            action: DROP,
            mime: APK_MIME,
            bytes,
            positions: [None; STREAMS],
            opened: 0,
            assets: [false; STREAMS],
            asset_streams: [None; STREAMS],
            issued_assets: 0,
            document: None,
        })
    }

    fn new(mime: &'static str, bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_DROP_BYTES {
            return Err(Error::Budget);
        }
        if !matches!(
            mime,
            "text/plain"
                | "text/markdown"
                | "text/csv"
                | "image/png"
                | "image/jpeg"
                | "image/webp"
                | "video/mp4"
                | "video/x-msvideo"
                | "application/pdf"
        ) {
            return Err(Bad);
        }
        Ok(Self {
            action: START,
            mime,
            bytes: Arc::new(bytes),
            positions: [None; STREAMS],
            opened: 0,
            assets: [false; STREAMS],
            asset_streams: [None; STREAMS],
            issued_assets: 0,
            document: None,
        })
    }

    /// A real, previously opened stream may have been closed by Java.
    /// Invalid or revoked grants and exhausted budgets remain hard errors.
    pub(super) fn fault(&self, op: DropOp, args: &[Value]) -> Option<crate::dex::Fault> {
        let [Value::Transfer(Ref::Stream(slot)), ..] = args else {
            return None;
        };
        let pos = usize::from(*slot);
        (self.action == DROP
            && matches!(op, DropOp::Read | DropOp::ReadBlock | DropOp::Available)
            && pos < self.opened
            && self.positions.get(pos) == Some(&None))
        .then_some(crate::dex::Fault::Io)
    }

    // The worker predecodes one complete, immutable source. A stream
    // advanced by earlier reads cannot silently obtain a different image.
    pub(super) fn consume_picture(&mut self, id: u8) -> Result<bool> {
        let cursor = self
            .positions
            .get_mut(usize::from(id))
            .and_then(Option::as_mut)
            .ok_or(Bad)?;
        let whole = *cursor == 0 && self.action == DROP && self.mime.starts_with("image/");
        *cursor = self.bytes.len();
        Ok(whole)
    }

    // Both entry points spend the same event budget. Never recycle an ID
    // while an earlier Java reference could still be reachable.
    fn open_stream(&mut self) -> Result<u8> {
        let id = self.opened;
        *self.positions.get_mut(id).ok_or(Error::Budget)? = Some(0);
        self.opened += 1;
        Ok(id as u8)
    }

    // FileInputStream is the declared return class of createInputStream.
    // Only that specific receiver can use the concrete stream methods.
    pub(super) fn asset_op(&self, id: u8, op: FileOp) -> Result<DropOp> {
        if self.action != DROP || !self.asset_streams.contains(&Some(id)) {
            return Err(Bad);
        }
        Ok(match op {
            FileOp::Read => DropOp::Read,
            FileOp::ReadBlock => DropOp::ReadBlock,
            FileOp::Available => DropOp::Available,
            FileOp::CloseInput => DropOp::Close,
            _ => return Err(Bad),
        })
    }

    fn read_op(&mut self, id: u8, op: DropOp) -> Result<Option<Value>> {
        if self.action != DROP {
            return Err(Bad);
        }
        let slot = self.positions.get_mut(usize::from(id)).ok_or(Bad)?;
        if op == DropOp::Close && usize::from(id) < self.opened {
            // Closeable.close() is idempotent for an issued stream.
            *slot = None;
            // The stream returned by createInputStream owns the same
            // descriptor. Closing either side also closes its peer.
            if let Some(asset) = self.asset_streams.iter().position(|peer| *peer == Some(id)) {
                self.assets[asset] = false;
            }
            return Ok(None);
        }
        let cursor = slot.as_mut().ok_or(Bad)?;
        match op {
            DropOp::Read => {
                let item = self.bytes.get(*cursor).map_or(-1, |b| i32::from(*b));
                if item >= 0 {
                    *cursor += 1;
                }
                Ok(Some(Value::Int(item)))
            }
            DropOp::Available => Ok(Some(Value::Int((self.bytes.len() - *cursor) as i32))),
            _ => Err(Bad),
        }
    }
}

fn includes(mime: &str, requested: &str) -> bool {
    mime == requested
        || requested == "*/*"
        || requested
            .strip_suffix("/*")
            .is_some_and(|prefix| mime.split_once('/').is_some_and(|(kind, _)| kind == prefix))
}

impl Activity {
    // There is no positional ambiguity for a window-level drop. If two
    // widgets want the same drop, decline until an exact target is known.
    fn receiver(&self) -> Option<usize> {
        if self.closed
            || self.state.screen.drag.is_none()
            || self.camera_request().is_some()
            || self.media_request().is_some()
        {
            return None;
        }
        let mut targets = self.views.iter().filter_map(|view| {
            let control = self.state.objects.get(view.object)?;
            (control.enabled && control.drag_listener).then_some(view.object)
        });
        let first = targets.next()?;
        targets.next().is_none().then_some(first)
    }

    /// True for an active Activity with exactly one registered, enabled
    /// receiver. No application code is invoked during hover or review.
    pub fn accepts_drop(&self) -> bool {
        self.receiver().is_some()
    }

    /// Deliver one confirmed snapshot. A listener can decline the MIME type
    /// before gaining access to the data. All phases share one event budget.
    /// Rejecting, failing or exceeding it leaves the old Activity untouched.
    pub fn drop_file(&mut self, mime: &'static str, bytes: Vec<u8>) -> Result<bool> {
        let id = self.receiver().ok_or(Bad)?;
        let mut next = self.state.clone();
        let handler = next.screen.drag.ok_or(Bad)?;
        let mut b = Budget::new(&next)?;
        b.transfer = Some(Grant::new(mime, bytes)?);
        let args = [Value::This, Value::Object(id), Value::Transfer(Ref::Event)];
        for action in [START, ENTER, DROP, END] {
            b.transfer.as_mut().ok_or(Bad)?.action = action;
            let frame = Frame::new(&self.program, handler, &args)?;
            let result = next.run(&self.program, frame, &mut b)?.ok_or(Bad)?.int()?;
            if !matches!(result, 0 | 1) {
                return Err(Bad);
            }
            if result == 0 && matches!(action, START | DROP) {
                return Ok(false);
            }
        }
        drop(b);
        self.publish(next)?;
        Ok(true)
    }
}

impl State {
    pub(super) fn drop_call(
        &mut self,
        p: &Program,
        op: DropOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use DropOp::*;
        use Value::{Int, Transfer as Obj};
        if b.transfer.is_none() {
            // Application-private ClipData can never be reinterpreted as a
            // file drop or acquire a URI. Only its single text item exists.
            return Ok(Some(match (op, args) {
                (Count, [Value::Clip(i)]) if usize::from(*i) < b.clips.len() => Int(1),
                (ItemAt, [Value::Clip(i), Int(0)]) if usize::from(*i) < b.clips.len() => {
                    Value::ClipItem(*i)
                }
                (Text, [Value::ClipItem(i)])
                | (Coerce, [Value::ClipItem(i), Value::This | Value::Application]) => {
                    *b.clips.get(usize::from(*i)).ok_or(Bad)?
                }
                (Uri, [Value::ClipItem(i)]) if usize::from(*i) < b.clips.len() => Int(0),
                _ => return Err(Bad),
            }));
        }
        match op {
            Projection => {
                let array = b.projection(args.len() as i32)?;
                for (i, cell) in args.iter().enumerate() {
                    b.store(array, i as i32, *cell)?;
                }
                return Ok(Some(array));
            }
            Cursor(kind) => return self.cursor_call(p, kind, args, b),
            _ => {}
        }
        if let (ReadBlock, [Obj(Ref::Stream(id)), tail @ ..]) = (op, args) {
            let (array, range) = b.input_block(tail)?;
            let grant = b
                .transfer
                .as_mut()
                .filter(|g| g.action == DROP)
                .ok_or(Bad)?;
            let position = grant
                .positions
                .get_mut(usize::from(*id))
                .and_then(Option::as_mut)
                .ok_or(Bad)?;
            return Ok(Some(bytes::read(
                &mut b.bytes[array][range],
                &grant.bytes,
                position,
            )?));
        }
        let grant = b.transfer.as_mut().ok_or(Bad)?;
        let mime = grant.mime;
        let out = match (op, args) {
            (Action, [Obj(Ref::Event)]) => Int(grant.action),
            (Local, [Obj(Ref::Event)]) => Int(0),
            (Result, [Obj(Ref::Event)]) => Int(i32::from(grant.action == END)),
            (Description, [Obj(Ref::Event | Ref::Clip)]) => Obj(Ref::Description),
            (Data, [Obj(Ref::Event)]) if grant.action == DROP => Obj(Ref::Clip),
            (Data, [Obj(Ref::Event)]) => Int(0),
            (MimeCount, [Obj(Ref::Description)]) => Int(1),
            (MimeAt, [Obj(Ref::Description), Int(0)]) => Value::Platform(mime),
            (HasMime, [Obj(Ref::Description), kind]) => {
                let wanted = kind.string_ref(p, self)?;
                b.charge(wanted.len())?;
                Int(i32::from(includes(mime, &wanted)))
            }
            _ if grant.action != DROP => return Err(Bad),
            (Count, [Obj(Ref::Clip)]) => Int(1),
            (ItemAt, [Obj(Ref::Clip), Int(0)]) => Obj(Ref::Item),
            (Uri, [Obj(Ref::Item)]) => Obj(Ref::Uri),
            (Scheme, [Value::ArchiveUri]) if mime == APK_MIME => Value::Platform("content"),
            (Path, [Value::ArchiveUri]) if mime == APK_MIME => Value::ArchivePath,
            (String, [Value::ArchiveUri]) if mime == APK_MIME => {
                Value::Platform("content://orbita.local/selection.apk")
            }
            (Type, [Value::Resolver, Value::ArchiveUri]) if mime == APK_MIME => {
                Value::Platform(APK_MIME)
            }
            (Scheme, [Obj(Ref::Uri)]) => Value::Platform("content"),
            // The string cannot be turned back into a Ref::Uri.
            (String, [Obj(Ref::Uri)]) => Value::Platform("content://orbita.local/selection"),
            (Type, [Value::Resolver, Obj(Ref::Uri)]) => Value::Platform(mime),
            (Text, [Obj(Ref::Item)]) => Int(0),
            (Coerce, [Obj(Ref::Item), Value::This | Value::Application])
                if mime.starts_with("text/") =>
            {
                let n = grant.bytes.len();
                if n > 1024 {
                    return Err(Error::Budget);
                }
                b.charge(n)?;
                let raw = &b.transfer.as_ref().ok_or(Bad)?.bytes;
                let s = core::str::from_utf8(raw).map_err(|_| Bad)?;
                if s.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')
                    || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
                    return Err(Bad);
                }
                self.keep_text(s, &mut b.live)?
            }
            (OpenAsset, [Value::Resolver, Obj(Ref::Uri), mode]) => {
                // Only the current grant can create this opaque read handle.
                // No path, native descriptor, write access or persisted grant.
                if mode.string_ref(p, self)?.as_ref() != "r" {
                    return Err(Error::Framework);
                }
                let id = grant.issued_assets;
                *grant.assets.get_mut(id).ok_or(Error::Budget)? = true;
                grant.issued_assets += 1;
                Obj(Ref::Asset(id as u8))
            }
            (AssetLength, [Obj(Ref::Asset(id))])
                if grant.assets.get(usize::from(*id)) == Some(&true) =>
            {
                Value::Long(grant.bytes.len() as i64)
            }
            (AssetInput, [Obj(Ref::Asset(id))]) => {
                let asset = usize::from(*id);
                if grant.assets.get(asset) != Some(&true) || grant.asset_streams[asset].is_some() {
                    return Err(Bad);
                }
                let stream = grant.open_stream()?;
                grant.asset_streams[asset] = Some(stream);
                Obj(Ref::Stream(stream))
            }
            (CloseAsset, [Obj(Ref::Asset(id))]) if usize::from(*id) < grant.issued_assets => {
                let asset = usize::from(*id);
                grant.assets[asset] = false;
                if let Some(stream) = grant.asset_streams[asset] {
                    grant.positions[usize::from(stream)] = None;
                }
                return Ok(None);
            }
            (Open, [Value::Resolver, key])
                if matches!(key, Obj(Ref::Uri))
                    || (*key == Value::ArchiveUri && mime == APK_MIME) =>
            {
                Obj(Ref::Stream(grant.open_stream()?))
            }
            (Read | Close | Available, [Obj(Ref::Stream(id))]) => {
                return grant.read_op(*id, op);
            }
            _ => return Err(Bad),
        };
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader() -> Activity {
        let package =
            crate::Package::inspect(include_bytes!("../../tests/reader/Reader.apk").to_vec())
                .unwrap();
        assert_eq!(package.compatible(), Ok(()));
        assert!(package.info().permissions.is_empty());
        package.launch().unwrap()
    }

    fn inspector() -> Activity {
        let package =
            crate::Package::inspect(include_bytes!("../../tests/inspector/Inspector.apk").to_vec())
                .unwrap();
        assert_eq!(package.compatible(), Ok(()));
        assert!(package.info().permissions.is_empty());
        package.launch().unwrap()
    }

    #[test]
    fn stream_inspector_reads_only_the_granted_descriptor_inside_its_drag_callback() {
        let mut app = inspector();
        assert!(app.accepts_drop());
        for (mime, bytes, kind) in [
            ("image/png", &b"\x89PNG\x0d\x0a\x1a\x0a"[..], "PNG prefix"),
            ("image/jpeg", &b"\xff\xd8\xff\xe0"[..], "JPEG prefix"),
            ("application/pdf", &b"%PDF-1.5"[..], "PDF prefix"),
            ("text/plain", &b"sample"[..], "Other prefix"),
            ("text/plain", &b""[..], "Empty file"),
        ] {
            assert_eq!(app.drop_file(mime, bytes.to_vec()), Ok(true));
            assert_eq!(app.views()[0].text, kind);
            assert_eq!(app.views()[1].text, bytes.len().to_string());
            assert_eq!(app.views()[2].text, mime);
        }
    }

    #[test]
    fn stream_inspector_reads_the_prefix_of_a_maximum_size_file() {
        let mut app = inspector();
        let mut image = vec![0; MAX_DROP_BYTES];
        image[..4].copy_from_slice(&[137, 80, 78, 71]);
        assert_eq!(app.drop_file("image/png", image), Ok(true));
        assert_eq!(app.views()[0].text, "PNG prefix");
        assert_eq!(app.views()[1].text, MAX_DROP_BYTES.to_string());
        assert_eq!(app.views()[2].text, "image/png");
        assert_eq!(
            app.drop_file("image/png", vec![0; MAX_DROP_BYTES + 1]),
            Err(Error::Budget)
        );
        assert_eq!(app.views()[0].text, "PNG prefix");
    }

    #[test]
    fn closed_stream_dispatches_only_to_a_matching_decline_handler() {
        let mut app = inspector();
        let id = app.state.screen.drag.unwrap();
        let handler = app.program.methods[id].as_mut().unwrap();
        // Simulate Java closing its own valid stream before the first read.
        // The D8 exception table and all its handler code are unchanged.
        let pos = handler
            .ops
            .iter()
            .position(|op| {
                matches!(
                    op,
                    Op::Invoke {
                        target: Call::Drop(DropOp::Available),
                        ..
                    }
                )
            })
            .unwrap();
        let Op::Invoke { target, .. } = &mut handler.ops[pos] else {
            panic!()
        };
        *target = Call::Drop(DropOp::Close);
        assert!(matches!(handler.ops[pos + 1], Op::Result(_)));
        handler.ops[pos + 1] = Op::Nop;
        assert_eq!(app.drop_file("image/png", vec![137, 80, 78, 71]), Ok(false));
        assert_eq!(app.views()[1].text, "Waiting for one file");
        let handler = app.program.methods[id].as_mut().unwrap();
        handler.guard.as_mut().unwrap().kind = crate::dex::Fault::Missing;
        assert_eq!(app.drop_file("image/png", vec![137, 80, 78, 71]), Err(Bad));
        assert_eq!(app.views()[1].text, "Waiting for one file");
    }

    #[test]
    fn android_drop_invokes_registered_d8_listener_with_one_uri_then_ends() {
        let mut app = reader();
        assert!(app.accepts_drop());
        assert_eq!(
            app.drop_file("text/plain", "Тестовая строка".as_bytes().to_vec()),
            Ok(true)
        );
        assert_eq!(app.views()[0].text, "Received once");
        assert_eq!(app.views()[1].text, "Тестовая строка");
        assert_eq!(app.views()[2].text, "text/plain");
        assert_eq!(app.drop_file("image/png", vec![0, 1]), Ok(false));
        assert_eq!(app.drop_file("text/plain", vec![0xff]), Err(Bad));
        assert_eq!(
            app.drop_file("text/plain", vec![b'a'; 1025]),
            Err(Error::Budget)
        );
        assert_eq!(
            app.drop_file("text/plain", vec![0; MAX_DROP_BYTES + 1]),
            Err(Error::Budget)
        );
        assert_eq!(app.views()[1].text, "Тестовая строка");
        let object = app.receiver().unwrap();
        app.state.objects[object].enabled = false;
        assert!(!app.accepts_drop());
        assert_eq!(app.drop_file("text/plain", vec![]), Err(Bad));
    }

    #[test]
    fn a_drag_listener_keeps_its_scoped_uri_methods_and_cannot_inspect_a_path() {
        use crate::dex::{Navigation, UriPart};
        let mut app = reader();
        let id = app.state.screen.drag.unwrap();
        let scheme = Call::Navigate(Navigation::ReadUri(UriPart::Scheme));
        let slot = app.program.methods[id]
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .position(|op| matches!(op, Op::Invoke { target, .. } if *target == scheme))
            .unwrap();
        // Reader accepts the exact scheme "content". Its textual URI is
        // longer and must be declined normally. Path and host are unavailable.
        for (accessor, expected) in [
            (Navigation::UriText, Ok(false)),
            (Navigation::ReadUri(UriPart::Path), Err(Bad)),
            (Navigation::ReadUri(UriPart::Host), Err(Error::Framework)),
            (Navigation::ReadUri(UriPart::Scheme), Ok(true)),
        ] {
            let Op::Invoke { target, .. } =
                &mut app.program.methods[id].as_mut().unwrap().ops[slot]
            else {
                unreachable!()
            };
            *target = Call::Navigate(accessor);
            assert_eq!(app.drop_file("text/plain", b"sample".to_vec()), expected);
        }
        assert_eq!(app.views()[1].text, "sample");
    }

    #[test]
    fn only_a_confirmed_read_only_asset_exposes_its_length_during_the_event() {
        use DropOp::*;
        use Value::{Platform as S, Resolver, Transfer as Obj};
        let mut app = reader();
        let mut b = Budget::new(&app.state).unwrap();
        let open = [Resolver, Obj(Ref::Uri), S("r")];
        let mut call =
            |b: &mut Budget, op, args: &[Value]| app.state.drop_call(&app.program, op, args, b);
        assert_eq!(call(&mut b, OpenAsset, &open), Err(Bad));
        b.transfer = Some(Grant::new("text/plain", vec![7]).unwrap());
        assert_eq!(call(&mut b, OpenAsset, &open), Err(Bad));
        b.transfer = Some(Grant::selection("image/png", vec![9, 10, 11]).unwrap());
        assert_eq!(call(&mut b, AssetLength, &[Obj(Ref::Asset(0))]), Err(Bad));
        for mode in ["w", "rw", "rt", "R", "r "] {
            assert_eq!(
                call(&mut b, OpenAsset, &[Resolver, Obj(Ref::Uri), S(mode)]),
                Err(Error::Framework)
            );
        }
        for key in [Value::ArchiveUri, Obj(Ref::Item), Obj(Ref::Stream(0))] {
            assert_eq!(call(&mut b, OpenAsset, &[Resolver, key, S("r")]), Err(Bad));
        }
        for id in 0..STREAMS {
            let handle = Obj(Ref::Asset(id as u8));
            assert_eq!(call(&mut b, OpenAsset, &open), Ok(Some(handle)));
            assert_eq!(
                call(&mut b, AssetLength, &[handle]),
                Ok(Some(Value::Long(3)))
            );
            assert_eq!(call(&mut b, Read, &[handle]), Err(Bad));
            assert_eq!(call(&mut b, CloseAsset, &[handle]), Ok(None));
            assert_eq!(call(&mut b, CloseAsset, &[handle]), Ok(None));
            assert_eq!(call(&mut b, AssetLength, &[handle]), Err(Bad));
        }
        assert_eq!(call(&mut b, OpenAsset, &open), Err(Error::Budget));
        b.transfer = None;
        assert_eq!(call(&mut b, OpenAsset, &open), Err(Bad));
        assert_eq!(call(&mut b, AssetLength, &[Obj(Ref::Asset(0))]), Err(Bad));
    }

    #[test]
    fn asset_and_input_share_one_lifetime_and_the_existing_stream_budget() {
        use DropOp::*;
        use Value::{Int, Platform as S, Resolver, Transfer as Obj};
        let mut app = reader();
        let mut b = Budget::new(&app.state).unwrap();
        let open = [Resolver, Obj(Ref::Uri), S("r")];
        let mut call =
            |b: &mut Budget, op, args: &[Value]| app.state.drop_call(&app.program, op, args, b);
        let a = Obj(Ref::Asset(0));
        let s = Obj(Ref::Stream(0));
        assert_eq!(call(&mut b, AssetInput, &[a]), Err(Bad));
        b.transfer = Some(Grant::selection("image/png", vec![90, 91]).unwrap());
        assert_eq!(call(&mut b, AssetInput, &[a]), Err(Bad));
        assert_eq!(call(&mut b, OpenAsset, &open), Ok(Some(a)));
        for wrong in [Obj(Ref::Uri), s, Value::ArchiveUri, Obj(Ref::Asset(255))] {
            assert_eq!(call(&mut b, AssetInput, &[wrong]), Err(Bad));
        }
        assert_eq!(call(&mut b, AssetInput, &[a]), Ok(Some(s)));
        let grant = b.transfer.as_ref().unwrap();
        for op in [Read, ReadBlock, Available, Close] {
            assert_eq!(grant.asset_op(0, FileOp::input(op).unwrap()), Ok(op));
        }
        for op in [
            FileOp::StartInput,
            FileOp::Write,
            FileOp::CloseOutput,
            FileOp::Length,
        ] {
            assert_eq!(grant.asset_op(0, op), Err(Bad));
        }
        assert_eq!(call(&mut b, Read, &[s]), Ok(Some(Int(90))));
        assert_eq!(call(&mut b, AssetInput, &[a]), Err(Bad));
        let second = call(&mut b, OpenAsset, &open).unwrap().unwrap();
        let stream = call(&mut b, AssetInput, &[second]).unwrap().unwrap();
        assert_ne!(stream, s);
        assert_eq!(call(&mut b, Read, &[stream]), Ok(Some(Int(90))));
        assert_eq!(call(&mut b, CloseAsset, &[a]), Ok(None));
        assert_eq!(call(&mut b, Read, &[s]), Err(Bad));
        assert_eq!(call(&mut b, Close, &[s]), Ok(None));
        assert_eq!(call(&mut b, AssetInput, &[a]), Err(Bad));
        assert_eq!(call(&mut b, Read, &[stream]), Ok(Some(Int(91))));
        assert_eq!(call(&mut b, Read, &[stream]), Ok(Some(Int(-1))));
        assert_eq!(call(&mut b, Close, &[stream]), Ok(None));
        assert_eq!(call(&mut b, AssetLength, &[second]), Err(Bad));
        assert_eq!(call(&mut b, AssetInput, &[second]), Err(Bad));
        assert_eq!(call(&mut b, CloseAsset, &[second]), Ok(None));
        for _ in 2..STREAMS {
            let bare = call(&mut b, Open, &open[..2]).unwrap().unwrap();
            let Obj(Ref::Stream(id)) = bare else {
                unreachable!()
            };
            assert_eq!(
                b.transfer.as_ref().unwrap().asset_op(id, FileOp::Read),
                Err(Bad)
            );
            assert_eq!(call(&mut b, Close, &[bare]), Ok(None));
        }
        let third = call(&mut b, OpenAsset, &open).unwrap().unwrap();
        assert_eq!(call(&mut b, AssetInput, &[third]), Err(Error::Budget));
        assert_eq!(call(&mut b, Open, &open[..2]), Err(Error::Budget));
        b.transfer = None;
        assert_eq!(call(&mut b, AssetInput, &[third]), Err(Bad));
        assert_eq!(call(&mut b, Read, &[s]), Err(Bad));
    }

    #[test]
    fn a_parsed_copy_of_a_picker_uri_cannot_read_the_grant() {
        use crate::dex::{Navigation, UriPart};
        let mut app = reader();
        let p = &app.program;
        let s = &mut app.state;
        for (grant, token) in [
            (
                Grant::selection("image/png", vec![1, 2, 3]).unwrap(),
                Value::Transfer(Ref::Uri),
            ),
            (
                Grant::archive(Arc::new(vec![4, 5, 6])).unwrap(),
                Value::ArchiveUri,
            ),
        ] {
            let mut b = Budget::new(s).unwrap();
            b.transfer = Some(grant);
            let display = s
                .drop_call(p, DropOp::String, &[token], &mut b)
                .unwrap()
                .unwrap();
            let grant = b.transfer.take();
            let parsed = s
                .navigate(p, Navigation::ParseUri, &[display], &mut b)
                .unwrap()
                .unwrap();
            assert_eq!(b.uri(token), Err(Bad));
            assert_eq!(s.drop_call(p, DropOp::String, &[token], &mut b), Err(Bad));
            let path = s
                .navigate(p, Navigation::ReadUri(UriPart::Path), &[parsed], &mut b)
                .unwrap()
                .unwrap();
            assert_ne!(path, Value::ArchivePath);
            b.transfer = grant;
            for value in [
                parsed,
                display,
                path,
                Value::Document(documents::Folder::Root),
            ] {
                assert_eq!(
                    s.drop_call(
                        p,
                        DropOp::OpenAsset,
                        &[Value::Resolver, value, Value::Platform("r")],
                        &mut b
                    ),
                    Err(Bad)
                );
                for op in [DropOp::Open, DropOp::Type] {
                    assert_eq!(
                        s.drop_call(p, op, &[Value::Resolver, value], &mut b),
                        Err(Bad)
                    );
                }
            }
            assert_eq!(
                s.drop_call(p, DropOp::Open, &[Value::Resolver, token], &mut b),
                Ok(Some(Value::Transfer(Ref::Stream(0))))
            );
        }
    }

    #[test]
    fn android_drop_uri_is_unforgeable_and_stream_cursors_cannot_escape() {
        use Value::{Int, Transfer as Obj};
        let mut a = reader();
        let p = &a.program;
        let s = &mut a.state;
        let mut b = Budget::new(s).unwrap();
        let resolver = [Value::Resolver, Obj(Ref::Uri)];
        assert_eq!(s.drop_call(p, DropOp::Open, &resolver, &mut b), Err(Bad));
        b.transfer = Some(Grant::new("image/png", vec![0, 255]).unwrap());
        assert_eq!(s.drop_call(p, DropOp::Open, &resolver, &mut b), Err(Bad));
        b.transfer.as_mut().unwrap().action = DROP;
        assert_eq!(
            s.drop_call(
                p,
                DropOp::Open,
                &[
                    Value::Resolver,
                    Value::Platform("content://orbita.local/selection")
                ],
                &mut b
            ),
            Err(Bad)
        );
        let stream = s
            .drop_call(p, DropOp::Open, &resolver, &mut b)
            .unwrap()
            .unwrap();
        assert_eq!(
            s.drop_call(p, DropOp::Available, &[stream], &mut b),
            Ok(Some(Int(2)))
        );
        for expected in [0, 255, -1, -1] {
            assert_eq!(
                s.drop_call(p, DropOp::Read, &[stream], &mut b),
                Ok(Some(Int(expected)))
            );
        }
        assert_eq!(s.drop_call(p, DropOp::Close, &[stream], &mut b), Ok(None));
        assert_eq!(s.drop_call(p, DropOp::Close, &[stream], &mut b), Ok(None));
        assert_eq!(s.drop_call(p, DropOp::Read, &[stream], &mut b), Err(Bad));
        let second = s
            .drop_call(p, DropOp::Open, &resolver, &mut b)
            .unwrap()
            .unwrap();
        assert_ne!(stream, second);
        let buffer = b.new_bytes(Int(4)).unwrap();
        assert_eq!(
            s.drop_call(
                p,
                DropOp::ReadBlock,
                &[second, buffer, Int(2), Int(3)],
                &mut b
            ),
            Err(Bad)
        );
        assert_eq!(
            s.drop_call(
                p,
                DropOp::ReadBlock,
                &[second, buffer, Int(1), Int(3)],
                &mut b
            ),
            Ok(Some(Int(2)))
        );
        assert_eq!(b.bytes[0], [0, 0, 255, 0]);
        assert_eq!(
            s.drop_call(p, DropOp::ReadBlock, &[second, buffer], &mut b),
            Ok(Some(Int(-1)))
        );
        assert_eq!(
            s.drop_call(p, DropOp::ReadBlock, &[stream, buffer], &mut b),
            Err(Bad)
        );
        b.transfer.as_mut().unwrap().action = END;
        assert_eq!(
            s.drop_call(p, DropOp::ReadBlock, &[second, buffer], &mut b),
            Err(Bad)
        );
        assert_eq!(s.drop_call(p, DropOp::Read, &[second], &mut b), Err(Bad));
        assert_eq!(
            s.drop_call(p, DropOp::Data, &[Obj(Ref::Event)], &mut b),
            Ok(Some(Int(0)))
        );
        assert!(includes("image/png", "image/*"));
        assert!(!includes("image/png", "text/*"));
    }
}
