//! One V8 process per document. Only the browser initiates script execution.
//! The script never receives a socket or path. Requests for resources still
//! arrive in the regular, fully validated DOM reply and use the web broker.
mod inspect;
#[cfg(feature = "web-timing")]
mod kinds;
mod modules;
#[cfg(feature = "web-timing")]
mod timing;

use super::{Batch, CallStep, Change, Engine, Fault, Mode, State};
use crate::apps::browser::{css, resources::canvas, worker::Work};
use crate::system::{SystemPort, V8_LARGE_REQUEST_LIMIT, V8_REPLY_LIMIT, V8_REQUEST_LIMIT, V8Port};
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::{str, task::Poll};
use orbita_js::{BUNDLE_BYTES, CanvasFrame, MESSAGE_BYTES, StyleQuery};
use orbita_web::{Address, URL_LIMIT};

const DONE: u8 = 0;
const BATCH: u8 = 1;
const INVALID: u8 = 2;
const CAPACITY: u8 = 3;
const URL: u8 = 16;
const CSS: u8 = 17;
const ENTROPY: u8 = 18;
const CANVAS: u8 = 19;
const RESOLVE: u8 = 20;
const LOAD: u8 = 21;
const PAUSE: u8 = 22;
const INLINE_MODULE: u8 = 6;
const ANSWER: u8 = 128;
const HEADER: usize = 9;
const MAX_STEPS: usize = 1024;
const MAX_CALLS: usize = 256;

fn header(dest: &mut Vec<u8>, sequence: u32, kind: u8) {
    dest.extend_from_slice(b"OBV1");
    dest.extend_from_slice(&sequence.to_le_bytes());
    dest.push(kind);
}

fn word(data: &[u8], offset: usize) -> Option<u32> {
    let value = data.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(value))
}

#[cfg(test)]
fn frame(sequence: u32, batch: &mut Batch, limit: usize) -> Result<(Vec<u8>, u32), Fault> {
    encode(sequence, batch, limit, None, None)
}

fn encode(
    sequence: u32,
    batch: &mut Batch,
    limit: usize,
    mut inspector: Option<&mut inspect::Inspector>,
    mut modules: Option<&mut modules::Modules>,
) -> Result<(Vec<u8>, u32), Fault> {
    let options = inspector.as_ref().map(|debug| debug.options());
    let prefix = if options.is_some() { 7 } else { 5 };
    let capacity = limit.min(V8_LARGE_REQUEST_LIMIT);
    let (mut size, mut count, mut scripts) = (12 + options.as_ref().map_or(0, Vec::len), 0, 0);
    for step in batch.queue.iter().take(MAX_STEPS) {
        let limit = match step.mode {
            Mode::Browser => 0,
            Mode::Message => MESSAGE_BYTES,
            Mode::Base => URL_LIMIT,
            Mode::Script if step.bundle && limit == V8_LARGE_REQUEST_LIMIT => {
                orbita_web::LARGE_CLASSIC_SCRIPT_BYTES
            }
            Mode::Script if step.bundle && limit == V8_REQUEST_LIMIT => {
                orbita_web::WIDE_CLASSIC_SCRIPT_BYTES
            }
            Mode::Script if step.bundle => BUNDLE_BYTES,
            Mode::Script => MESSAGE_BYTES,
            Mode::Module => MESSAGE_BYTES,
            Mode::Value => return Err(Fault::Message),
        };
        if step.code.len() > limit {
            return Err(Fault::Capacity);
        }
        if size + prefix + step.code.len() > capacity {
            if count == 0 {
                return Err(Fault::Capacity);
            }
            break;
        }
        size += prefix + step.code.len();
        count += 1;
        scripts += u32::from(step.page);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(size).map_err(|_| Fault::Capacity)?;
    header(&mut data, sequence, BATCH);
    data.push(u8::from(batch.queue.len() == count) | (u8::from(options.is_some()) << 7));
    data.extend_from_slice(&(count as u16).to_le_bytes());
    if let Some(opts) = options {
        data.extend_from_slice(&opts);
    }
    for step in batch.queue.drain(..count) {
        // A late script can introduce a new referrer. Only register bases
        // included in this frame, even when a batch spans several frames.
        if matches!(step.mode, Mode::Base)
            && let Some(graph) = modules.as_deref_mut()
        {
            graph.base(&step.code);
        }
        data.push(if step.inline_module {
            INLINE_MODULE
        } else {
            step.mode as u8
        });
        data.extend_from_slice(&(step.code.len() as u32).to_le_bytes());
        if let Some(debug) = inspector.as_mut() {
            if step.source != 0 {
                debug.register(step.source, &step.code)?;
            }
            data.extend_from_slice(&step.source.to_le_bytes());
        }
        data.extend_from_slice(step.code.as_bytes());
    }
    Ok((data, scripts))
}

fn url(payload: &[u8]) -> Option<Vec<u8>> {
    let n = word(payload, 0)? as usize;
    let (input, base) = payload.get(4..)?.split_at_checked(n)?;
    if input.len() > URL_LIMIT || base.len() > URL_LIMIT {
        return None;
    }
    let name = str::from_utf8(input).ok()?;
    let address = if base.is_empty() {
        Address::parse(name)?
    } else {
        Address::parse(str::from_utf8(base).ok()?)?.resolve(name)?
    };
    Some(address.into_string().into_bytes())
}

fn style(payload: &[u8]) -> Option<Vec<u8>> {
    let query = str::from_utf8(payload.get(16..)?).ok()?;
    if query.is_empty() || query.len() > 1024 {
        return None;
    }
    let flags = word(payload, 0)?;
    let test = match flags {
        8 => StyleQuery::Supports,
        0..=7 => StyleQuery::Media {
            width: word(payload, 4)?.try_into().ok()?,
            height: word(payload, 8)?.try_into().ok()?,
            density: word(payload, 12)?.try_into().ok()?,
            dark: flags & 1 != 0,
            coarse: flags & 2 != 0,
            reduced_motion: flags & 4 != 0,
        },
        _ => return None,
    };
    Some(vec![u8::from(css::probe(query, test))])
}

#[derive(Default)]
struct Surfaces {
    frames: Vec<CanvasFrame>,
    pixels: usize,
    exports: usize,
}
impl Surfaces {
    fn update(&mut self, payload: &[u8]) -> Option<Vec<u8>> {
        let (key, w, h) = (word(payload, 0)?, word(payload, 4)?, word(payload, 8)?);
        let bytes = payload.get(12..)?;
        if key == u32::MAX && w == 0 && h == 0 && (1..=128).contains(&bytes.len()) {
            let [r, g, b, a] = (canvas::CODEC.color)(str::from_utf8(bytes).ok()?)?;
            return Some(format!("{r:02x}{g:02x}{b:02x}{a:02x}").into_bytes());
        }
        if key > i32::MAX as u32 || !(1..=2048).contains(&w) || !(1..=2048).contains(&h) {
            return None;
        }
        let pixels = (w * h) as usize;
        if pixels > 65536 || bytes.len() != pixels * 4 {
            return None;
        }
        if key == 0 {
            let cost = pixels.max(4096);
            if self.exports + cost > 131072 {
                return None;
            }
            self.exports += cost;
            return (canvas::CODEC.png)(w, h, bytes).map(|s| s.into_bytes());
        }
        if self.frames.len() >= 8 || self.pixels + pixels > 131072 {
            return None;
        }
        self.pixels += pixels;
        self.frames.push(CanvasFrame {
            key,
            width: w,
            height: h,
            rgba: bytes.to_vec(),
        });
        Some(Vec::new())
    }
}

pub(super) struct Remote {
    port: Box<dyn V8Port>,
    #[cfg(feature = "web-timing")]
    exception_kinds: bool,
    #[cfg(feature = "web-timing")]
    late_kinds: bool,
    #[cfg(feature = "web-timing")]
    timing: Option<timing::Plan>,
    sequence: u32,
    scripts: u32,
    calls: usize,
    random: usize,
    surfaces: Surfaces,
    modules: modules::Modules,
    inspector: Option<inspect::Inspector>,
}

impl Remote {
    pub(super) fn new(port: Box<dyn V8Port>) -> Self {
        Self {
            #[cfg(feature = "web-timing")]
            exception_kinds: port.exception_kinds(),
            #[cfg(feature = "web-timing")]
            late_kinds: cfg!(feature = "web-request-profile")
                && port.exception_kinds() && port.reference_globals() && port.api_clues()
                && port.late_exception_kinds(),
            #[cfg(feature = "web-timing")]
            timing: None,
            port,
            sequence: 0,
            scripts: 0,
            calls: 0,
            random: 0,
            surfaces: Surfaces::default(),
            modules: modules::Modules::default(),
            inspector: None,
        }
    }
    fn send(&mut self, bytes: Vec<u8>) -> Result<(), Fault> {
        if bytes.len() > self.port.request_limit().min(V8_LARGE_REQUEST_LIMIT) {
            return Err(Fault::Capacity);
        }
        if !self.port.send(bytes) {
            return Err(Fault::Engine);
        }
        Ok(())
    }
    pub(super) fn deliver(&mut self, url: String, text: String) -> Result<(), Fault> {
        self.modules.deliver(url, text)
    }

    pub(super) fn can_step_call(&self, action: CallStep) -> bool {
        self.port.stack_stepping()
            && self.inspector.as_ref().is_some_and(|d| d.can_step_call(action))
    }

    pub(super) fn step_call(&mut self, action: CallStep) -> bool {
        self.port.stack_stepping()
            && self.inspector.as_mut().is_some_and(|d| d.step_call(action))
    }

    pub(super) fn trace(&self) -> Option<&orbita_js::Trace> {
        self.inspector.as_ref()?.trace()
    }

    fn submit(&mut self, batch: &mut Batch) -> Result<(), Fault> {
        if let Some(reply) = self.inspector.as_mut().and_then(|d| d.resume(self.sequence)) {
            return self.send(reply);
        }
        if self.sequence == 0 && let Some(controls) = batch.debugger.take() {
            if !self.port.inspector() {
                return Err(Fault::Message);
            }
            self.inspector = Some(inspect::Inspector::new(controls));
        }
        if let Some(reply) = self.modules.reply(self.sequence) {
            return self.send(reply);
        }
        let supports_modules = self.port.modules();
        if self.sequence == 0 && supports_modules {
            self.modules.imports = core::mem::take(&mut batch.maps).compile();
        }
        #[cfg(feature = "web-timing")]
        if self.sequence == 0 && batch.cost.clock.is_some() && self.port.startup_timing() {
            self.timing = Some(timing::Plan::initial(batch)?);
        }
        self.sequence = self.sequence.checked_add(1).ok_or(Fault::Capacity)?;
        let (packet, scripts) = encode(
            self.sequence,
            batch,
            self.port.request_limit(),
            self.inspector.as_mut(),
            supports_modules.then_some(&mut self.modules),
        )?;
        self.scripts = scripts;
        self.calls = 0;
        self.random = 0;
        #[cfg(feature = "web-timing")]
        let packet = {
            let mut data = packet;
            if self.late_kinds {
                data[HEADER + 2] |= crate::system::V8_LATE_KINDS;
                if self.port.late_throw() {
                    data[HEADER + 2] |= crate::system::V8_LATE_THROW;
                }
            }
            if self.exception_kinds || self.late_kinds {
                data[HEADER] |= crate::system::V8_EXCEPTION_KINDS;
                if self.port.reference_globals() {
                    data[HEADER] |= crate::system::V8_REFERENCE_GLOBALS;
                    if self.port.api_clues() {
                        data[HEADER] |= crate::system::V8_API_CLUES;
                        if self.exception_kinds && self.port.api_receiver() {
                            data[HEADER] |= crate::system::V8_API_RECEIVER;
                            if self.port.api_misses() {
                                data[HEADER] |= crate::system::V8_API_MISSES;
                                // Bits 15 to 13 of the command count are
                                // negotiated independently. At most 1024 steps.
                                if self.port.prototype_site() {
                                    data[HEADER + 2] |= 0x80;
                                    if self.port.prototype_read() {
                                        data[HEADER + 2] |= 0x40;
                                        if self.port.prototype_filter() {
                                            data[HEADER + 2] |= 0x20;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if self.timing.is_some() {
                data[HEADER] |= crate::system::V8_STARTUP_TIMING;
            }
            data
        };
        self.send(packet)
    }
    fn poll(&mut self, sys: &mut dyn SystemPort) -> Result<Option<Incoming>, Fault> {
        let Poll::Ready(result) = self.port.receive() else {
            return Ok(None);
        };
        let bytes = result.map_err(|_| Fault::Engine)?;
        if !(HEADER..=V8_REPLY_LIMIT).contains(&bytes.len())
            || &bytes[..4] != b"OBV1"
            || word(&bytes, 4) != Some(self.sequence)
        {
            return Err(Fault::Message);
        }
        let kind = bytes[8];
        if kind >= URL {
            self.calls += 1;
            if self.calls > MAX_CALLS {
                return Err(Fault::Capacity);
            }
        }
        let random = if kind == ENTROPY {
            let n = word(&bytes, HEADER).ok_or(Fault::Message)? as usize;
            if bytes.len() != HEADER + 4 || !(1..=65536).contains(&n) {
                return Err(Fault::Message);
            }
            self.random += n;
            if self.random > 1024 * 1024 {
                None
            } else {
                let mut data = vec![0; n];
                sys.random_bytes(&mut data).then_some(data)
            }
        } else {
            None
        };
        Ok(Some(Incoming { bytes, random }))
    }

    fn handle(&mut self, input: Incoming, batch: &mut Batch) -> Result<Action, Fault> {
        let kind = input.bytes[8];
        let data = &input.bytes[HEADER..];
        let response = match kind {
            DONE => {
                self.modules.finish_batch();
                let errors = word(data, 0).ok_or(Fault::Message)?;
                if errors > self.scripts {
                    return Err(Fault::Message);
                }
                // Count each author step once at its matching DONE. Browser
                // callbacks and continued imports can share that sequence.
                #[cfg(feature = "web-timing")]
                {
                    batch.cost.errors.submitted += self.scripts;
                }
                batch.exceptions = batch.exceptions.saturating_add(errors);
                if !batch.queue.is_empty() {
                    if data.len() != 4 {
                        return Err(Fault::Message);
                    }
                    self.submit(batch)?;
                    return Ok(Action::Waiting);
                }
                let body = &data[4..];
                #[cfg(feature = "web-request-profile")]
                let expect_throw = self.late_kinds && !self.exception_kinds && self.port.late_throw();
                #[cfg(feature = "web-request-profile")]
                let (body, thrown) = if expect_throw {
                    kinds::thrown(body)?
                } else {
                    (body, None)
                };
                #[cfg(feature = "web-timing")]
                let expect_globals = (self.exception_kinds || self.late_kinds) && self.port.reference_globals();
                #[cfg(feature = "web-timing")]
                let expect_clues = expect_globals && self.port.api_clues();
                #[cfg(feature = "web-timing")]
                let expect_receiver = self.exception_kinds && expect_clues && self.port.api_receiver();
                #[cfg(feature = "web-timing")]
                let expect_misses = expect_receiver && self.port.api_misses();
                #[cfg(feature = "web-timing")]
                let (body, site) = if expect_misses && self.port.prototype_site() {
                    kinds::site(body, self.port.prototype_read(), self.port.prototype_filter())?
                } else {
                    (body, None)
                };
                #[cfg(feature = "web-timing")]
                let (body, misses) = if expect_misses {
                    kinds::misses(body)?
                } else {
                    (body, None)
                };
                #[cfg(feature = "web-timing")]
                let (body, receiver) = if expect_receiver {
                    kinds::receiver(body)?
                } else {
                    (body, None)
                };
                #[cfg(feature = "web-timing")]
                let (body, clues) = if expect_clues {
                    kinds::clues(body)?
                } else {
                    (body, None)
                };
                #[cfg(feature = "web-timing")]
                let (body, globals) = if expect_globals {
                    kinds::globals(body, self.timing.is_some())?
                } else {
                    (body, None)
                };
                #[cfg(feature = "web-timing")]
                let body = if let Some(plan) = self.timing.take() {
                    plan.extract(body, batch)?
                } else {
                    body
                };
                #[cfg(feature = "web-timing")]
                let body = if core::mem::take(&mut self.exception_kinds) || self.late_kinds {
                    kinds::extract(body, batch)?
                } else {
                    body
                };
                #[cfg(feature = "web-timing")]
                if let Some(mask) = globals {
                    kinds::save_globals(batch, mask)?;
                }
                #[cfg(feature = "web-timing")]
                if let Some(codes) = clues {
                    kinds::save_clues(batch, codes)?;
                }
                #[cfg(feature = "web-request-profile")]
                if expect_throw {
                    kinds::save_thrown(batch, thrown, data.len() - 4)?;
                }
                #[cfg(feature = "web-timing")]
                if let Some(code) = receiver {
                    kinds::save_receiver(batch, code)?;
                }
                #[cfg(feature = "web-timing")]
                if let Some(ids) = misses {
                    kinds::save_misses(batch, ids)?;
                }
                #[cfg(feature = "web-timing")]
                if let Some(site) = site {
                    kinds::save_site(batch, site)?;
                }
                #[cfg(feature = "web-timing")]
                let began = batch.cost.begin();
                let mut change = Change::decode(str::from_utf8(body).map_err(|_| Fault::Message)?)?;
                #[cfg(feature = "web-timing")]
                {
                    if batch.cost.calls[0] != 0 {
                        batch.cost.end(7, began);
                    }
                    batch.cost.errors.dom_errors = change.errors;
                    batch.cost.errors.v8_exceptions = batch.exceptions;
                    change.cost = batch.cost;
                }
                change.errors = change.errors.saturating_add(batch.exceptions);
                change.canvases = core::mem::take(&mut self.surfaces)
                    .frames
                    .into_iter()
                    .filter_map(canvas::convert)
                    .collect();
                *batch = Batch::default();
                return Ok(Action::Complete(Box::new(change)));
            }
            PAUSE => {
                let inspector = self.inspector.as_mut().ok_or(Fault::Message)?;
                return Ok(Action::Statement(inspector.pause(data)?));
            }
            INVALID => return Err(Fault::Engine),
            CAPACITY => return Err(Fault::Capacity),
            URL => url(data),
            CSS => style(data),
            ENTROPY => input.random,
            CANVAS => self.surfaces.update(data),
            RESOLVE if self.port.modules() => self.modules.normalize(data),
            LOAD if self.port.modules() => return Ok(Action::Module(self.modules.request(data)?)),
            _ => return Err(Fault::Message),
        };
        let mut answer = Vec::new();
        header(&mut answer, self.sequence, kind | ANSWER);
        answer.push(u8::from(response.is_some()));
        if let Some(body) = response {
            answer.extend_from_slice(&body)
        }
        self.send(answer)?;
        Ok(Action::Waiting)
    }
}

enum Action {
    Waiting,
    Statement(orbita_js::Point),
    Module(String),
    Complete(Box<Change>),
}
pub(in crate::apps::browser::script) struct Incoming {
    bytes: Vec<u8>,
    random: Option<Vec<u8>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::NullSystem;
    use alloc::{collections::VecDeque, string::String};

    #[derive(Default)]
    struct Replies(VecDeque<Vec<u8>>);
    impl V8Port for Replies {
        fn modules(&self) -> bool {
            true
        }
        fn send(&mut self, _: Vec<u8>) -> bool {
            true
        }
        fn receive(&mut self) -> Poll<Result<Vec<u8>, ()>> {
            self.0
                .pop_front()
                .map_or(Poll::Pending, |v| Poll::Ready(Ok(v)))
        }
    }
    fn packet(sequence: u32, kind: u8, body: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        header(&mut data, sequence, kind);
        data.extend_from_slice(body);
        data
    }

    #[test]
    fn inspector_frames_use_registered_ordinals_and_normal_frames_are_unchanged() {
        use alloc::sync::Arc;
        use orbita_js::Debugger;
        let mut batch = Batch::default();
        let controls = Arc::new(Debugger::default());
        let mut debug = inspect::Inspector::new(controls.clone());
        controls.pause_next();
        batch.boot();
        batch.script("u".into(), "x".into(), false, true, None);
        batch.queue.back_mut().unwrap().source = 1;
        let (bytes, count) = encode(1, &mut batch, 31, Some(&mut debug), None).unwrap();
        assert_eq!(count, 0);
        assert_eq!(&bytes[9..14], &[128, 2, 0, 3, 0]);
        assert_eq!(&bytes[14..21], &[3, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&bytes[21..], &[5, 1, 0, 0, 0, 0, 0, b'u']);
        let (bytes, count) = encode(2, &mut batch, 31, Some(&mut debug), None).unwrap();
        assert_eq!(count, 1);
        assert_eq!(&bytes[9..], &[129, 1, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, b'x']);
        let mut plain = Batch::default();
        plain.boot();
        let (bytes, _) = encode(1, &mut plain, 17, None, None).unwrap();
        assert_eq!(&bytes[9..], &[1, 1, 0, 3, 0, 0, 0, 0]);
    }

    #[test]
    fn recording_requires_explicit_inspector_support_and_no_unsolicited_pauses() {
        let mut batch = Batch::default();
        batch.debugger = Some(alloc::sync::Arc::default());
        let mut remote = Remote::new(Box::new(Replies::default()));
        assert_eq!(remote.submit(&mut batch), Err(Fault::Message));
        let input = Incoming { bytes: packet(0, PAUSE, b""), random: None };
        assert!(matches!(remote.handle(input, &mut batch), Err(Fault::Message)));
    }

    #[test]
    fn large_classic_scripts_require_a_capable_worker_before_dispatch() {
        let mut batch = Batch::default();
        batch.boot();
        assert_eq!(batch.largest_source(), 0);
        batch.script(
            "https://example.org/bundle.js".into(),
            " ".repeat(3_465_823),
            false,
            true,
            None,
        );
        assert_eq!(batch.largest_source(), 3_465_823);
        let (_, scripts) = frame(1, &mut batch, 2_621_440).unwrap();
        assert_eq!(scripts, 0);
        assert!(matches!(
            frame(2, &mut batch, 2_621_440),
            Err(Fault::Capacity)
        ));
        let (data, scripts) = frame(2, &mut batch, V8_REQUEST_LIMIT).unwrap();
        assert_eq!(scripts, 1);
        assert_eq!(data.len(), 3_465_823 + 17);
        assert!(batch.queue.is_empty());
    }

    #[test]
    fn wide_source_does_not_use_legacy_framing_slack() {
        let mut batch = Batch::default();
        batch.script(
            String::new(),
            " ".repeat(BUNDLE_BYTES + 1),
            false,
            true,
            None,
        );
        assert!(matches!(
            frame(1, &mut batch, orbita_abi::nr::SCRIPT_REQUEST_LIMIT),
            Err(Fault::Capacity)
        ));
        let (_, count) = frame(1, &mut batch, V8_REQUEST_LIMIT).unwrap();
        assert_eq!(count, 1);
        batch.script(
            String::new(),
            " ".repeat(orbita_web::WIDE_CLASSIC_SCRIPT_BYTES + 1),
            false,
            true,
            None,
        );
        assert!(matches!(
            frame(2, &mut batch, V8_REQUEST_LIMIT),
            Err(Fault::Capacity)
        ));
    }

    #[test]
    fn only_an_explicit_large_frame_carries_one_twelve_mib_classic() {
        let mut batch = Batch::default();
        let cap = orbita_web::LARGE_CLASSIC_SCRIPT_BYTES;
        batch.script(String::new(), " ".repeat(cap), false, true, None);
        for limit in [V8_REQUEST_LIMIT, V8_LARGE_REQUEST_LIMIT - 1, usize::MAX] {
            assert!(matches!(frame(1, &mut batch, limit), Err(Fault::Capacity)));
        }
        let (data, count) = frame(1, &mut batch, V8_LARGE_REQUEST_LIMIT).unwrap();
        // The base URL is a separate command even when it is empty.
        assert_eq!((data.len(), count), (HEADER + 3 + 2 * 5 + cap, 1));
        assert_eq!(&data[10..12], &2u16.to_le_bytes());
        for (len, module, bundle) in [(cap + 1, false, true), (MESSAGE_BYTES + 1, true, false),
                                       (MESSAGE_BYTES + 1, false, false)] {
            let mut batch = Batch::default();
            batch.script(String::new(), " ".repeat(len), module, bundle, None);
            assert!(matches!(frame(1, &mut batch, V8_LARGE_REQUEST_LIMIT), Err(Fault::Capacity)));
        }
    }

    #[test]
    fn batch_has_one_install_and_flush_and_keeps_external_source_limits() {
        let mut batch = Batch::default();
        batch.boot();
        let (hello, count) = frame(1, &mut batch, V8_REQUEST_LIMIT).unwrap();
        assert_eq!(count, 0);
        assert_eq!(hello, b"OBV1\x01\0\0\0\x01\x01\x01\0\x03\0\0\0\0");
        for _ in 0..2 {
            batch.script(
                "https://example.test/app.js".into(),
                "a".repeat(orbita_web::WIDE_CLASSIC_SCRIPT_BYTES),
                false,
                true,
                None,
            );
        }
        let (first, count) = frame(2, &mut batch, V8_REQUEST_LIMIT).unwrap();
        assert_eq!((count, first[9]), (1, 0));
        assert!(first.len() <= V8_REQUEST_LIMIT);
        let (last, count) = frame(3, &mut batch, V8_REQUEST_LIMIT).unwrap();
        assert_eq!((count, last[9]), (1, 1));
        assert!(batch.queue.is_empty());
        batch.script(
            String::new(),
            "x".repeat(MESSAGE_BYTES + 1),
            false,
            false,
            None,
        );
        assert!(matches!(
            frame(4, &mut batch, V8_REQUEST_LIMIT),
            Err(Fault::Capacity)
        ));
    }

    #[test]
    fn parser_classic_uses_one_source_step_and_keeps_its_inline_identity() {
        use crate::apps::browser::script::{Recording, SCRIPT_BYTES};

        let url = "https://example.test/page";
        let mut batch = Batch::default();
        let mut log = Recording::reload(url, None, false);
        let body = format!("/*{}*/start()", " ".repeat(MESSAGE_BYTES));
        batch.parser_classic(url.into(), body.clone(), Some(&mut log));
        assert_eq!(batch.largest_source(), body.len());
        assert_eq!(log.programs.len(), 1);
        assert!(!log.programs[0].external && !log.programs[0].module);
        assert_eq!(log.programs[0].url, url);
        let (packet, scripts) = frame(1, &mut batch, V8_REQUEST_LIMIT).unwrap();
        assert_eq!(scripts, 1);
        assert!(packet.ends_with(body.as_bytes()));
        assert!(batch.queue.is_empty());
        batch.parser_classic(url.into(), "x".repeat(SCRIPT_BYTES + 1), None);
        assert!(matches!(frame(2, &mut batch, V8_REQUEST_LIMIT), Err(Fault::Capacity)));
    }

    #[test]
    fn inline_and_external_modules_keep_their_distinct_identities() {
        let mut batch = Batch::default();
        for external in [true, false] {
            batch.script(
                "https://example.test/".into(),
                "export {}".into(),
                true,
                external,
                None,
            );
        }
        assert_eq!(batch.largest_source(), 9);
        let (packet, count) = frame(8, &mut batch, V8_REQUEST_LIMIT).unwrap();
        assert_eq!(count, 2);
        let mut offset = 12;
        for kind in [5, 2, 5, INLINE_MODULE] {
            assert_eq!(packet[offset], kind);
            offset += 5 + word(&packet, offset + 1).unwrap() as usize;
        }
        assert_eq!(offset, packet.len());
    }

    #[test]
    fn stale_oversize_and_incomplete_messages_are_terminal() {
        let mut sys = NullSystem;
        for reply in [
            packet(0, DONE, &[0; 4]),
            vec![0; V8_REPLY_LIMIT + 1],
            vec![0; 8],
            packet(1, ENTROPY, &u32::MAX.to_le_bytes()),
        ] {
            let mut remote = Remote::new(Box::new(Replies([reply].into())));
            let mut batch = Batch::default();
            remote.submit(&mut batch).unwrap();
            assert!(matches!(remote.poll(&mut sys), Err(Fault::Message)));
        }
        for (kind, body) in [(DONE, &[0u8; 3][..]), (DONE, &[1, 0, 0, 0]), (99, &[])] {
            let mut remote = Remote::new(Box::new(Replies([packet(1, kind, body)].into())));
            let mut batch = Batch::default();
            remote.submit(&mut batch).unwrap();
            let response = remote.poll(&mut sys).unwrap().unwrap();
            assert!(matches!(
                remote.handle(response, &mut batch),
                Err(Fault::Message)
            ));
        }
    }

    fn resolution(name: &str, base: &str) -> Vec<u8> {
        let mut body = (name.len() as u32).to_le_bytes().to_vec();
        body.extend_from_slice(name.as_bytes());
        body.extend_from_slice(base.as_bytes());
        body
    }

    #[cfg(feature = "web-timing")]
    #[test]
    fn initial_v8_errors_distinguish_admission_from_missing_external_bodies() {
        use super::super::SourceKind;
        use crate::apps::browser::script::{Document, MAX_SCRIPTS, Page, Recording, Resources, Session};

        let url = "https://example.test/";
        let html = format!(
            "<script nomodule src='skip.js'></script><script> </script>\
             <script src='missing.js'></script><script type=module>{}</script>{}\
             <script src='empty.js'></script><script src='late-missing.js'></script>",
            "0".repeat(MESSAGE_BYTES + 1),
            "<script type=module>0</script>".repeat(MAX_SCRIPTS + 1),
        );
        let doc = Document::html(&html, false).unwrap();
        let empty = doc.tree.nodes.iter().find(|n| n.get("src") == "empty.js").unwrap();
        let mut resources = Resources::default();
        resources.scripts.insert(empty.key, (url.into(), String::new()));
        let page = Page {
            stores: &mut Default::default(),
            doc: &doc,
            layout: &Default::default(),
            url,
            lang: Default::default(),
            region: "US",
            scroll: 0.,
            zoom: 100,
        };
        let mut batch = Batch::default();
        batch.boot();
        let mut log = Recording::reload(url, None, false);
        let (errors, count, _, _) = page.scripts(&mut resources, &mut batch, url, Some(&mut log));
        // Both missing scripts dispatch errors without taking a module slot.
        // The empty classic script still runs in a dedicated slot.
        assert_eq!((errors, count), (2, MAX_SCRIPTS));
        // The classic moves ahead of every module. Neither error events
        // nor the interactive transition consume an author ordinal.
        let mut kinds = batch.source_kinds.iter();
        assert!(matches!(kinds.next(), Some(SourceKind::ExternalClassic)));
        assert_eq!(kinds.len(), MAX_SCRIPTS);
        assert!(kinds.all(|kind| matches!(kind, SourceKind::InlineModule)));
        assert_eq!(log.programs.len(), MAX_SCRIPTS + 1);
        assert!(log.programs[0].external && !log.programs[0].module);
        assert!(log.programs[0].text.is_empty());
        assert!(log.programs[1..].iter().all(|p| p.module && !p.external));
        let reply = packet(1, DONE, b"\x03\0\0\0[null,[],[],null,false,null,null,4]");
        let mut remote = Remote::new(Box::new(Replies([reply].into())));
        remote.submit(&mut batch).unwrap();
        let response = remote.poll(&mut NullSystem).unwrap().unwrap();
        let Action::Complete(change) = remote.handle(response, &mut batch).unwrap() else {
            panic!("expected initial publication");
        };
        assert_eq!(errors + change.errors, 9);
        let mut session = Session::default();
        session.initial_cost = change.cost;
        assert_eq!(session.initial_v8_errors(), None);
        session.native = true;
        session.initial = true;
        assert_eq!(session.initial_v8_errors(), None);
        session.initial = false;
        assert_eq!(
            session.initial_v8_errors(),
            Some([1, 1, 2, MAX_SCRIPTS as u32 + 1, 4, 3])
        );
        session.fault = Some(Fault::Engine);
        assert_eq!(session.initial_v8_errors(), None);
    }

    #[cfg(feature = "web-timing")]
    #[test]
    fn v8_error_counts_span_fragments_without_counting_callbacks_or_later_batches() {
        let url = "https://example.test/";
        let mut batch = Batch::default();
        batch.boot();
        batch.script(url.into(), "a".into(), false, false, None);
        // Force a packet boundary without allocating a large script.
        for _ in batch.queue.len()..MAX_STEPS {
            batch.setup("[2]");
        }
        batch.script(url.into(), "b".into(), true, false, None);
        batch.script(url.into(), "c".into(), false, true, None);
        let replies = [
            packet(1, URL, &resolution("asset", url)),
            packet(1, DONE, &1u32.to_le_bytes()),
            packet(2, DONE, b"\x01\0\0\0[null,[],[],null,false,null,null,5]"),
            packet(3, DONE, b"\0\0\0\0[null,[],[],null,false,null,null,0]"),
        ];
        let mut remote = Remote::new(Box::new(Replies(replies.into())));
        remote.submit(&mut batch).unwrap();
        for _ in 0..2 {
            let response = remote.poll(&mut NullSystem).unwrap().unwrap();
            assert!(matches!(remote.handle(response, &mut batch), Ok(Action::Waiting)));
        }
        let response = remote.poll(&mut NullSystem).unwrap().unwrap();
        let Action::Complete(change) = remote.handle(response, &mut batch).unwrap() else {
            panic!("expected final fragment");
        };
        let e = change.cost.errors;
        assert_eq!((e.submitted, e.dom_errors, e.v8_exceptions, change.errors), (3, 5, 2, 7));
        batch.setup("[2]");
        remote.submit(&mut batch).unwrap();
        let response = remote.poll(&mut NullSystem).unwrap().unwrap();
        let Action::Complete(change) = remote.handle(response, &mut batch).unwrap() else {
            panic!("expected later batch");
        };
        let e = change.cost.errors;
        assert_eq!((e.submitted, e.dom_errors, e.v8_exceptions, change.errors), (0, 0, 0, 0));
    }

    #[test]
    fn late_scripts_resolve_imports_from_their_own_registered_url() {
        use crate::apps::browser::Document;

        let doc = Document::html(
            r#"<script type=importmap>{"imports":{"lib":"./lib.js"}}</script>"#,
            false,
        )
        .unwrap();
        let base = "https://example.test/chunks/late.js";
        let child = "https://example.test/chunks/child.js";
        let relative = resolution("./child.js", base);
        for module in [false, true] {
            let replies = [
                packet(1, DONE, b"\0\0\0\0[null,[],[],null,false,null,null,0]"),
                packet(2, RESOLVE, &relative),
                packet(2, LOAD, &[]),
            ];
            let mut remote = Remote::new(Box::new(Replies(replies.into())));
            let mut batch = Batch::default();
            batch.maps.collect(&doc.tree, "https://example.test/");
            batch.boot();
            remote.submit(&mut batch).unwrap();
            let done = remote.poll(&mut NullSystem).unwrap().unwrap();
            assert!(matches!(
                remote.handle(done, &mut batch),
                Ok(Action::Complete(_))
            ));
            assert!(remote.modules.normalize(&relative).is_none());

            let source = if module {
                "import './child.js'"
            } else {
                "import('./child.js')"
            };
            batch.script(base.into(), source.into(), module, true, None);
            remote.submit(&mut batch).unwrap();
            let unknown = resolution("./child.js", "https://example.test/chunks/other.js");
            assert!(remote.modules.normalize(&unknown).is_none());
            assert_eq!(
                remote.modules.normalize(&resolution("lib", base)).unwrap(),
                b"https://example.test/lib.js"
            );
            let resolve = remote.poll(&mut NullSystem).unwrap().unwrap();
            assert!(matches!(
                remote.handle(resolve, &mut batch),
                Ok(Action::Waiting)
            ));
            let load = remote.poll(&mut NullSystem).unwrap().unwrap();
            assert!(matches!(
                remote.handle(load, &mut batch),
                Ok(Action::Module(name)) if name == child
            ));
            assert_eq!(
                remote.deliver("https://other.test/child.js".into(), String::new()),
                Err(Fault::Message)
            );
            remote.deliver(child.into(), "export {}".into()).unwrap();
            remote.submit(&mut batch).unwrap();
            assert_eq!(remote.sequence, 2);
        }
    }

    #[test]
    fn queued_bases_become_referrers_only_in_their_own_frame() {
        let mut batch = Batch::default();
        let base = "https://example.test/sub/app.mjs";
        let request = resolution("./lib.mjs", base);
        let mut modules = modules::Modules::default();
        batch.boot();
        batch.script(base.into(), "export {}".into(), true, true, None);
        encode(1, &mut batch, 17, None, Some(&mut modules)).unwrap();
        assert!(modules.normalize(&request).is_none());
        encode(2, &mut batch, 17 + base.len(), None, Some(&mut modules)).unwrap();
        assert_eq!(
            modules.normalize(&request).unwrap(),
            b"https://example.test/sub/lib.mjs"
        );
        assert_eq!(batch.queue.len(), 1);
    }

    #[test]
    fn host_resolution_is_pure_and_respects_web_address_rules() {
        let input = |name: &str, base: &str| url(&resolution(name, base));
        assert_eq!(
            input("../title", "https://example.test/path/leaf").unwrap(),
            b"https://example.test/title"
        );
        assert!(input("file:///home/private", "").is_none());
        assert!(input("app:settings", "").is_none());
        assert!(url(&u32::MAX.to_le_bytes()).is_none());
        assert!(style(&[0xff; 1024]).is_none());
    }

    #[test]
    fn only_bounded_canvas_pixels_leave_the_worker() {
        let mut state = Surfaces::default();
        let mut input = Vec::new();
        for n in [22_u32, 2, 1] {
            input.extend_from_slice(&n.to_le_bytes());
        }
        assert!(state.update(&input).is_none());
        input.extend_from_slice(&[25; 8]);
        for _ in 0..8 {
            assert!(state.update(&input).is_some());
        }
        assert!(state.update(&input).is_none());
        assert_eq!(state.frames[0].key, 22);
        assert_eq!(state.frames[0].rgba, &[25; 8]);
    }
}

#[cfg(feature = "v8-callbacks")]
impl Incoming {
    #[cfg(feature = "v8-inline-url")]
    pub(in crate::apps::browser::script) fn short_url(&self) -> bool {
        self.short_callback() && self.bytes.get(8) == Some(&URL)
    }

    pub(in crate::apps::browser::script) fn short_callback(&self) -> bool {
        self.bytes.len() <= HEADER + 1024 && matches!(self.bytes.get(8), Some(&URL | &CSS))
    }
}

impl Engine {
    pub(super) fn request(mut self: Box<Self>) -> State {
        let Some(remote) = Self::remote(&mut self.realm) else {
            return State::Failed(Fault::Engine);
        };
        match remote.submit(&mut self.batch) {
            Ok(()) => State::Waiting(self),
            Err(fault) => State::Failed(fault),
        }
    }
    // Only canonicalize a bounded URL. Do not interpret the result as
    // permission to navigate or fetch. Keep the ordinary response encoder.
    #[cfg(feature = "v8-inline-url")]
    pub(in crate::apps::browser::script) fn answer_url(
        &mut self,
        input: Incoming,
    ) -> Result<(), Fault> {
        if !input.short_url() {
            return Err(Fault::Message);
        }
        let remote = Self::remote(&mut self.realm).ok_or(Fault::Engine)?;
        match remote.handle(input, &mut self.batch)? {
            Action::Waiting => Ok(()),
            _ => Err(Fault::Engine),
        }
    }

    #[cfg(feature = "v8-callbacks")]
    pub(in crate::apps::browser::script) fn pending_short_callback(&mut self) -> bool {
        Self::remote(&mut self.realm)
            .is_some_and(|remote| remote.port.pending_short_callback(remote.sequence))
    }

    #[cfg(feature = "web-v8-wait")]
    pub(in crate::apps::browser::script) fn callback_waits(&mut self) -> Option<[u64; 8]> {
        Self::remote(&mut self.realm)?.port.callback_waits()
    }

    pub(in crate::apps::browser::script) fn receive(
        &mut self,
        sys: &mut dyn SystemPort,
    ) -> Result<Option<Incoming>, Fault> {
        let Some(remote) = Self::remote(&mut self.realm) else {
            return Err(Fault::Engine);
        };
        remote.poll(sys)
    }
    pub(in crate::apps::browser::script) fn answer(
        mut self: Box<Self>,
        input: Incoming,
    ) -> Work<State> {
        Work::script(move |_| {
            let Some(remote) = Self::remote(&mut self.realm) else {
                return State::Failed(Fault::Engine);
            };
            match remote.handle(input, &mut self.batch) {
                Ok(Action::Waiting) => State::Waiting(self),
                Ok(Action::Statement(point)) => State::Statement(self, point),
                Ok(Action::Module(name)) => State::Module(self, name),
                Ok(Action::Complete(change)) => State::Complete(self, *change),
                Err(err) => State::Failed(err),
            }
        })
    }
}
