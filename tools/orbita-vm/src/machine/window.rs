//! Host view of a live Orbita VM. Only the machine thread touches guest RAM.
//! The main thread composites the scanout texture directly into the native
//! Vulkan surface and never waits for a guest I/O operation to finish.
//!
//! The guest still receives F11, Esc, Ctrl+Alt+T and ordinary system keys.
//! Right Ctrl + Enter toggles fullscreen, + 1 restores native pixel size,
//! + G switches between smooth and pixel-perfect sampling, + U restores the host cursor, + H shows help.
mod chrome;
mod resize;
use resize::Exchange;
mod chrome_gpu;
use super::Error;
use crate::scanout::Scanout;
use chrome::{Action, Button, Frame};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, PhysicalKey},
    window::{Fullscreen, Icon, Window, WindowId},
};

use orbita_proto::vm::Sample as Event;

#[derive(Clone, Copy, Debug)]
enum Wake {
    Present,
    Detached,
}

type Batch = VecDeque<Event>;
type Exit = JoinHandle<Result<(), String>>;

/// Guest endpoint. Successive presents before a redraw require just one
/// host wakeup. Input is transferred in order without any blocking recv.
pub(super) struct Port {
    exchange: Arc<Exchange>,
    receiver: Receiver<Batch>,
    batch: Batch,
    proxy: EventLoopProxy<Wake>,
    dirty: Arc<AtomicBool>,
}

impl Port {
    pub(super) fn replace(&self, texture: wgpu::Texture) {
        self.exchange.replace(texture);
    }

    pub(super) fn presented(&self) {
        if !self.dirty.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(Wake::Present);
        }
    }

    pub(super) fn poll(&mut self) -> Option<Event> {
        next_event(&mut self.batch, &self.receiver, || self.exchange.take())
    }
}

/// Finish an ordered batch before advancing to the next guest mode. A
/// settled resize is a separate producer and can be the only input.
fn next_event(
    batch: &mut Batch,
    receiver: &Receiver<Batch>,
    resize: impl FnOnce() -> Option<orbita_proto::vm::DesktopMode>,
) -> Option<Event> {
    if batch.is_empty() {
        if let Some(mode) = resize() {
            return Some(Event::Resize(mode));
        }
        *batch = receiver.try_recv().ok()?;
    }
    batch.pop_front()
}

impl Drop for Port {
    fn drop(&mut self) {
        let _ = self.proxy.send_event(Wake::Detached);
    }
}

// One batch in transit, one at each end. At most LIMIT ordinary transitions
// per batch, plus one reserved release per held key/button and the shutdown
// request. A stalled VM cannot make a host allocate unbounded input or
// strand a modifier in its down state. Reject NEW presses if over budget.
const LIMIT: usize = 1024;
const SLOTS: usize = 256;
const LEFT: u8 = 1;

#[derive(Default)]
struct Input {
    pending: Batch,
    moving: bool,
    held: [u64; 4],
    pos: (u16, u16),
    inside: bool,
    buttons: u8,
    fractional: f64,
    finger: Option<u64>,
    closing: bool,
}

impl Input {
    fn flush(&mut self, tx: &SyncSender<Batch>) {
        if self.pending.is_empty() {
            return;
        }
        match tx.try_send(std::mem::take(&mut self.pending)) {
            Err(TrySendError::Full(batch)) => self.pending = batch,
            Ok(()) | Err(TrySendError::Disconnected(_)) => self.moving = false,
        }
    }

    fn push(&mut self, event: Event, moving: bool) {
        if moving && self.moving {
            if let Some(last) = self.pending.back_mut() {
                *last = event;
                return;
            }
        }
        self.pending.push_back(event);
        self.moving = moving;
        debug_assert!(self.pending.len() <= LIMIT + SLOTS + 4);
    }

    fn key(&mut self, code: u8, down: bool, repeat: bool) {
        let slot = &mut self.held[usize::from(code >> 6)];
        let mask = 1u64 << (code & 63);
        let pressed = *slot & mask != 0;
        if self.closing
            || (down && self.pending.len() >= LIMIT)
            || (down == pressed && !(down && repeat))
            || (repeat && !pressed)
        {
            return;
        }
        if down {
            *slot |= mask;
        } else {
            *slot &= !mask;
        }
        self.push(
            Event::Key {
                scan: code & 127,
                extended: code & 128 != 0,
                down,
            },
            false,
        );
    }

    fn pointer(&mut self, buttons: u8, wheel: i8, moving: bool) {
        if self.closing || (self.pending.len() >= LIMIT && self.buttons & !buttons == 0) {
            return;
        }
        self.buttons = buttons;
        let (x, y) = self.pos;
        self.push(
            Event::Pointer {
                x,
                y,
                buttons,
                wheel,
            },
            moving,
        );
    }

    fn button(&mut self, mask: u8, down: bool) {
        if down && !self.inside {
            return;
        }
        let next = if down {
            self.buttons | mask
        } else {
            self.buttons & !mask
        };
        if next != self.buttons {
            self.pointer(next, 0, false);
        }
    }

    fn motion(&mut self, viewport: Viewport, pos: PhysicalPosition<f64>) {
        let Some((x, y, inside)) = viewport.map(pos) else {
            self.inside = false;
            return;
        };
        let show = inside && !self.inside;
        self.inside = inside;
        if !inside && self.buttons == 0 {
            return;
        }
        if self.pos != (x, y) || show {
            self.pos = (x, y);
            self.pointer(self.buttons, 0, true);
        }
    }

    fn wheel(&mut self, delta: f64) {
        if !self.inside || !delta.is_finite() {
            return;
        }
        self.fractional += delta.clamp(-127., 127.);
        let ticks = self.fractional as i8;
        self.fractional -= f64::from(ticks);
        if ticks != 0 {
            self.pointer(self.buttons, ticks, false);
        }
    }

    fn release(&mut self) {
        for block in 0..self.held.len() {
            while self.held[block] != 0 {
                let code = 64 * block + self.held[block].trailing_zeros() as usize;
                self.key(code as u8, false, false);
            }
        }
        if self.buttons != 0 {
            self.pointer(0, 0, false);
        }
        self.finger = None;
        self.fractional = 0.;
        self.inside = false;
    }

    fn close(&mut self) {
        if !self.closing {
            self.release();
            self.push(Event::Close, false);
            self.closing = true;
        }
    }
}

/// Set-1 make codes. A table index is the code sent to the guest. Keep
/// this independent of the host's text layout and of Linux evdev numbering.
/// The high bit is *internal* shorthand for an E0 prefix, never a break bit.
fn scan(key: KeyCode) -> Option<u8> {
    use KeyCode::*;
    const BASE: &[KeyCode] = &[
        Escape,
        Digit1,
        Digit2,
        Digit3,
        Digit4,
        Digit5,
        Digit6,
        Digit7,
        Digit8,
        Digit9,
        Digit0,
        Minus,
        Equal,
        Backspace,
        Tab,
        KeyQ,
        KeyW,
        KeyE,
        KeyR,
        KeyT,
        KeyY,
        KeyU,
        KeyI,
        KeyO,
        KeyP,
        BracketLeft,
        BracketRight,
        Enter,
        ControlLeft,
        KeyA,
        KeyS,
        KeyD,
        KeyF,
        KeyG,
        KeyH,
        KeyJ,
        KeyK,
        KeyL,
        Semicolon,
        Quote,
        Backquote,
        ShiftLeft,
        Backslash,
        KeyZ,
        KeyX,
        KeyC,
        KeyV,
        KeyB,
        KeyN,
        KeyM,
        Comma,
        Period,
        Slash,
        ShiftRight,
        NumpadMultiply,
        AltLeft,
        Space,
        CapsLock,
        F1,
        F2,
        F3,
        F4,
        F5,
        F6,
        F7,
        F8,
        F9,
        F10,
        NumLock,
        ScrollLock,
        Numpad7,
        Numpad8,
        Numpad9,
        NumpadSubtract,
        Numpad4,
        Numpad5,
        Numpad6,
        NumpadAdd,
        Numpad1,
        Numpad2,
        Numpad3,
        Numpad0,
        NumpadDecimal,
    ];
    if let Some(index) = BASE.iter().position(|&k| k == key) {
        return Some(index as u8 + 1);
    }
    Some(match key {
        IntlBackslash => 0x56,
        F11 => 0x57,
        F12 => 0x58,
        NumpadEnter => 0x9c,
        ControlRight => 0x9d,
        AudioVolumeMute => 0xa0,
        MediaPlayPause => 0xa2,
        MediaStop => 0xa4,
        AudioVolumeDown => 0xae,
        AudioVolumeUp => 0xb0,
        NumpadDivide => 0xb5,
        PrintScreen => 0xb7,
        AltRight => 0xb8,
        Home => 0xc7,
        ArrowUp => 0xc8,
        PageUp => 0xc9,
        ArrowLeft => 0xcb,
        ArrowRight => 0xcd,
        End => 0xcf,
        ArrowDown => 0xd0,
        PageDown => 0xd1,
        Insert => 0xd2,
        Delete => 0xd3,
        SuperLeft => 0xdb,
        SuperRight => 0xdc,
        ContextMenu => 0xdd,
        MediaTrackNext => 0x99,
        MediaTrackPrevious => 0x90,
        BrowserBack => 0xea,
        BrowserForward => 0xe9,
        _ => return None,
    })
}

/// All coordinates here are physical pixels. The same rectangle defines
/// both the drawing viewport and the inverse transform for mouse and touch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Viewport {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    guest: (u32, u32),
}
impl Viewport {
    fn fit(size: PhysicalSize<u32>, guest: (u32, u32)) -> Self {
        if size.width == 0 || size.height == 0 || guest.0 == 0 || guest.1 == 0 {
            return Self::default();
        }
        let w = u64::from(size.width);
        let h = u64::from(size.height);
        let x = u64::from(guest.0);
        let y = u64::from(guest.1);
        let width = w.min((h * x + y / 2) / y).max(1) as u32;
        let height = h.min((w * y + x / 2) / x).max(1) as u32;
        Self {
            left: (size.width - width) / 2,
            top: (size.height - height) / 2,
            width,
            height,
            guest,
        }
    }

    fn map(self, pos: PhysicalPosition<f64>) -> Option<(u16, u16, bool)> {
        if self.width == 0 || self.height == 0 || !pos.x.is_finite() || !pos.y.is_finite() {
            return None;
        }
        let x = (pos.x - f64::from(self.left)) / f64::from(self.width);
        let y = (pos.y - f64::from(self.top)) / f64::from(self.height);
        let inside = (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y);
        let pixel = |v: f64, span: u32| (v * f64::from(span)).clamp(0., f64::from(span - 1)) as u16;
        Some((pixel(x, self.guest.0), pixel(y, self.guest.1), inside))
    }
}

const SHADER: &str = r#"
struct Vertex {
    @builtin(position) point: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
@group(0) @binding(0) var screen: texture_2d<f32>;
@group(0) @binding(1) var scale_filter: sampler;
@vertex fn fullscreen(@builtin(vertex_index) i:u32) -> Vertex {
    let uv = array(vec2(0.,0.), vec2(2.,0.), vec2(0.,2.))[i];
    return Vertex(vec4(uv.x*2.-1., 1.-2.*uv.y, 0., 1.), uv);
}
fn color(uv: vec2<f32>) -> vec3<f32> {
    return textureSample(screen, scale_filter, uv).rgb;
}
// The guest BGRA channels already carry display-ready values. Unorm
// targets take those values directly. An sRGB-only surface performs its
// own output encoding, so undo the curve before writing to that target.
@fragment fn output_linear(v: Vertex) -> @location(0) vec4<f32> {
    return vec4(color(v.uv), 1.);
}
@fragment fn output_srgb(v: Vertex) -> @location(0) vec4<f32> {
    let c = color(v.uv);
    let linear = select(pow((c+.055)/1.055, vec3(2.4)), c/12.92, c <= vec3(.04045));
    return vec4(linear, 1.);
}
"#;

struct Graphics {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    texture: wgpu::Texture,
}

impl Graphics {
    fn new(gpu: &Scanout, guest: (u32, u32)) -> Result<Self, Error> {
        let (instance, adapter, device, queue, texture) = gpu.screen();
        if guest.0 == 0
            || guest.1 == 0
            || guest.0 > 65536
            || guest.1 > 65536
            || (texture.width(), texture.height()) != guest
            || texture.format() != wgpu::TextureFormat::Bgra8Unorm
            || texture.sample_count() != 1
            || !texture
                .usage()
                .contains(wgpu::TextureUsages::TEXTURE_BINDING)
        {
            return Err("invalid or non-sampleable VM scanout".into());
        }
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            texture,
        })
    }
}

struct Output {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pipe: wgpu::RenderPipeline,
    samples: [wgpu::BindGroup; 2],
    caption: chrome_gpu::Painter,
    area: Viewport,
    client: PhysicalSize<u32>,
    suspended: bool,
}

impl Output {
    fn samples(gpu: &Graphics, pipe: &wgpu::RenderPipeline) -> [wgpu::BindGroup; 2] {
        use wgpu::*;
        let device = &gpu.device;
        let view = gpu.texture.create_view(&Default::default());
        let layout = pipe.get_bind_group_layout(0);
        [FilterMode::Linear, FilterMode::Nearest].map(|filter| {
            let sampler = device.create_sampler(&SamplerDescriptor {
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            });
            device.create_bind_group(&BindGroupDescriptor {
                label: Some("Orbita VM direct scanout"),
                layout: &layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::TextureView(&view),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Sampler(&sampler),
                    },
                ],
            })
        })
    }

    fn new(gpu: &Graphics, window: &Arc<Window>) -> Result<Self, Error> {
        use wgpu::*;
        let device = &gpu.device;
        let surface = gpu.instance.create_surface(window.clone())?;
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = [
            TextureFormat::Bgra8Unorm,
            TextureFormat::Rgba8Unorm,
            TextureFormat::Bgra8UnormSrgb,
            TextureFormat::Rgba8UnormSrgb,
        ]
        .into_iter()
        .find(|f| caps.formats.contains(f))
        .ok_or("the selected Vulkan adapter cannot present a BGRA/RGBA window")?;
        let alpha_mode = if caps.alpha_modes.contains(&CompositeAlphaMode::Opaque) {
            CompositeAlphaMode::Opaque
        } else {
            *caps
                .alpha_modes
                .first()
                .ok_or("missing Vulkan surface alpha mode")?
        };
        let config = SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT,
            format,
            width: 1,
            height: 1,
            present_mode: PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: Vec::new(),
        };
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Orbita VM viewport"),
            source: ShaderSource::Wgsl(SHADER.into()),
        });
        let pipe = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Orbita VM host composite"),
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some(if format.is_srgb() {
                    "output_srgb"
                } else {
                    "output_linear"
                }),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let samples = Self::samples(gpu, &pipe);
        let mut out = Self {
            surface,
            config,
            pipe,
            samples,
            caption: chrome_gpu::Painter::new(device, format),
            area: Viewport::default(),
            client: PhysicalSize::new(0, 0),
            suspended: true,
        };
        out.resize(gpu, Frame::for_window(window, window.inner_size()));
        Ok(out)
    }

    fn resize(&mut self, gpu: &Graphics, frame: Frame) {
        let size = frame.size;
        let guest = (gpu.texture.width(), gpu.texture.height());
        self.client = size;
        self.area = frame.viewport(guest);
        if size.width == 0 || size.height == 0 {
            self.suspended = true;
            return;
        }
        let max = gpu.device.limits().max_texture_dimension_2d;
        let w = size.width.min(max);
        let h = size.height.min(max);
        if self.suspended || (self.config.width, self.config.height) != (w, h) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&gpu.device, &self.config);
            self.suspended = false;
        }
    }

    fn present(
        &mut self,
        gpu: &Graphics,
        window: &Window,
        frame: Frame,
        status: chrome_gpu::Status,
        animation: [f32; 6],
    ) -> Result<bool, wgpu::SurfaceError> {
        use wgpu::*;
        if self.suspended {
            return Ok(false);
        }
        let image = self.surface.get_current_texture()?;
        let suboptimal = image.suboptimal;
        let view = image.texture.create_view(&Default::default());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("Orbita VM window"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(if frame.header == 0 {
                            Color::BLACK
                        } else {
                            // The resize gutters and any letterboxing use a quiet neutral.
                            let level = if self.config.format.is_srgb() {
                                0.004
                            } else {
                                0.05
                            };
                            Color {
                                r: level,
                                g: level * 1.18,
                                b: level * 1.5,
                                a: 1.,
                            }
                        }),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if status.started && self.area.width > 0 && self.area.height > 0 {
                let a = self.area;
                // Very large walls may exceed max_texture_dimension_2d.
                // The compositor performs the final stretch in that case.
                let sx = self.config.width as f32 / self.client.width as f32;
                let sy = self.config.height as f32 / self.client.height as f32;
                pass.set_viewport(
                    a.left as f32 * sx,
                    a.top as f32 * sy,
                    a.width as f32 * sx,
                    a.height as f32 * sy,
                    0.,
                    1.,
                );
                pass.set_pipeline(&self.pipe);
                pass.set_bind_group(0, &self.samples[usize::from(status.sharp)], &[]);
                pass.draw(0..3, 0..1);
            }
            self.caption
                .draw(&mut pass, gpu, &self.config, frame, status, animation);
        }
        gpu.queue.submit([encoder.finish()]);
        window.pre_present_notify();
        image.present();
        Ok(suboptimal)
    }
}

struct Host<F> {
    start: Option<F>,
    worker: Option<Exit>,
    port: Option<Port>,
    queue: Input,
    sender: SyncSender<Batch>,
    exchange: Arc<Exchange>,
    dirty: Arc<AtomicBool>,
    gpu: Graphics,
    guest: (u32, u32),
    phone: bool,
    window: Option<Arc<Window>>,
    output: Option<Output>,
    error: Option<Error>,
    hidden: bool,
    started: bool,
    sharp: bool,
    ctrl: bool,
    help: bool,
    focused: bool,
    chrome: chrome::Controls,
    cursor_visible: bool,
    mouse: Option<PhysicalPosition<f64>>,
    force_cursor: bool,
    retry: Option<Instant>,
    faults: u8,
}

impl<F> Host<F> {
    fn close(&mut self) {
        self.queue.close();
        self.queue.flush(&self.sender);
        self.title();
    }

    fn failed(&mut self, event_loop: &ActiveEventLoop, error: Error) {
        if self.error.is_none() {
            self.error = Some(error);
        }
        self.close();
        if self.worker.is_none() {
            event_loop.exit();
        }
    }

    fn title(&self) {
        let Some(window) = &self.window else {
            return;
        };
        let profile = if self.phone {
            "Телефон"
        } else {
            "Рабочий стол"
        };
        let hint = if self.queue.closing {
            "Завершение работы…"
        } else if self.help {
            "Правый Ctrl + Enter · полный экран   1 · 1:1   G · фильтр   U · курсор   H · скрыть"
        } else if !self.started {
            "Запуск…"
        } else if self.sharp {
            "Чёткие пиксели   ·   Правый Ctrl + H"
        } else {
            "Правый Ctrl + H"
        };
        window.set_title(&format!(
            "Orbita VM   ·   {profile}   ·   {}×{}   ·   {hint}",
            self.guest.0, self.guest.1
        ));
    }

    fn cursor(&mut self) {
        let cursor = self.chrome.desired_cursor();
        if cursor != self.chrome.cursor
            && let Some(window) = &self.window
        {
            window.set_cursor(cursor);
            self.chrome.cursor = cursor;
        }
        let visible = self.phone
            || !self.started
            || !self.focused
            || self.force_cursor
            || !self.queue.inside
            || self.queue.closing
            || self.hidden;
        if self.cursor_visible != visible
            && let Some(w) = &self.window
        {
            w.set_cursor_visible(visible);
            self.cursor_visible = visible;
        }
    }

    fn redraw(&self) {
        if !self.hidden
            && let Some(w) = &self.window
        {
            w.request_redraw();
        }
    }

    fn shortcut(&mut self, key: KeyCode, repeat: bool) -> bool {
        use KeyCode::*;
        let Some(w) = &self.window else {
            return false;
        };
        if !self.ctrl || !matches!(key, Enter | Digit1 | KeyG | KeyH | KeyU) {
            return false;
        }
        if !repeat {
            // Finish a forwarded modifier before consuming a host-only chord.
            self.queue.key(0x9d, false, false);
            match key {
                Enter => {
                    let next = w
                        .fullscreen()
                        .is_none()
                        .then(|| Fullscreen::Borderless(w.current_monitor()));
                    w.set_fullscreen(next);
                }
                Digit1 => {
                    w.set_fullscreen(None);
                    w.set_maximized(false);
                    let profile = if self.phone {
                        orbita_proto::vm::PHONE
                    } else {
                        orbita_proto::vm::DESKTOP
                    };
                    let (width, height) = orbita_proto::vm::dimensions(profile);
                    let content = PhysicalSize::new(width as u32, height as u32);
                    let _ = w.request_inner_size(Frame::outer(content, w.scale_factor()));
                }
                KeyG => self.sharp = !self.sharp,
                KeyH => self.help = !self.help,
                KeyU => self.force_cursor = !self.force_cursor,
                _ => {}
            }
            if matches!(key, Enter | Digit1) {
                self.geometry(Frame::for_window(w, w.inner_size()));
            }
            self.title();
            self.redraw();
        }
        true
    }

    fn resize_requested(&self, content: PhysicalSize<u32>) {
        if !self.phone {
            self.exchange.propose(content);
        }
    }

    fn sync_guest_size(&mut self) {
        if let Some(texture) = self.exchange.current() {
            self.guest = (texture.width(), texture.height());
            self.gpu.texture = texture;
            if let Some(out) = &mut self.output {
                out.samples = Output::samples(&self.gpu, &out.pipe);
            }
            self.remap();
            self.title();
        }
    }

    fn geometry(&mut self, frame: Frame) {
        if self.chrome.frame == frame {
            return;
        }
        self.chrome.frame = frame;
        let content = frame.content();
        if content.width == 0 || content.height == 0 {
            self.release();
            return;
        }
        self.resize_requested(content);
        // Update input immediately. The Vulkan swapchain follows at most
        // once per redraw, even during a burst of interactive resize events.
        self.remap();
        self.redraw();
    }

    fn pointer_area(&self) -> Viewport {
        self.chrome.frame.viewport(self.guest)
    }

    fn control(&mut self, action: Option<Action>) {
        if self.chrome.transition(Instant::now()) {
            self.redraw();
        }
        let (Some(window), Some(action)) = (&self.window, action) else {
            return;
        };
        match action {
            Action::Move => {
                let _ = window.drag_window();
            }
            Action::Resize(edge) => {
                let _ = window.drag_resize_window(edge);
            }
            Action::Activate(Button::Minimize) => window.set_minimized(true),
            Action::Activate(Button::Maximize) => window.set_maximized(!window.is_maximized()),
            Action::Activate(Button::Close) => self.close(),
        }
    }

    fn remap(&mut self) {
        if self.hidden || self.queue.finger.is_some() || self.chrome.finger.is_some() {
            return;
        }
        // Guest drags keep their button capture across every host edge.
        let at = if self.queue.buttons == 0 {
            self.mouse
        } else {
            None
        };
        let action = self.chrome.motion(at);
        self.control(action);
        if self.chrome.captured() || self.mouse.is_none() {
            self.queue.inside = false;
        } else if self.focused
            && let Some(position) = self.mouse
        {
            self.queue.motion(self.pointer_area(), position);
        }
    }

    fn release(&mut self) {
        self.chrome.reset();
        self.queue.release();
        self.ctrl = false;
    }

    fn paint(&mut self) -> Result<(), Error> {
        if self.hidden || self.queue.closing {
            return Ok(());
        }
        // Wake events can be coalesced while another frame is waiting for paint.
        self.sync_guest_size();
        let (Some(window), Some(out)) = (&self.window, &mut self.output) else {
            return Ok(());
        };
        let frame = self.chrome.frame;
        out.resize(&self.gpu, frame);
        if out.suspended {
            return Ok(());
        }
        let first = self.dirty.swap(false, Ordering::AcqRel) && !self.started;
        self.started |= first;
        self.retry = None;
        let status = chrome_gpu::Status {
            guest: self.guest,
            started: self.started,
            phone: self.phone,
            sharp: self.sharp,
            focused: self.focused,
            help: self.help,
        };
        let animation = self.chrome.animate(Instant::now());
        match out.present(&self.gpu, window, frame, status, animation) {
            Ok(suboptimal) => {
                self.faults = 0;
                if suboptimal {
                    out.suspended = true;
                }
            }
            Err(wgpu::SurfaceError::Timeout) => {
                self.retry = Some(Instant::now() + Duration::from_millis(12));
            }
            Err(wgpu::SurfaceError::OutOfMemory) => {
                return Err("Vulkan window ran out of memory".into());
            }
            Err(error) => {
                self.faults += 1;
                if self.faults >= 6 {
                    return Err(error.into());
                }
                if matches!(error, wgpu::SurfaceError::Lost) {
                    // Drop the old native surface before creating another one
                    // on the same HWND or X11 window.
                    self.output = None;
                    self.output = Some(Output::new(&self.gpu, window)?);
                } else {
                    out.suspended = true;
                }
                self.retry = Some(Instant::now() + Duration::from_millis(30));
            }
        }
        if first {
            self.title();
        }
        Ok(())
    }
}

impl<F: FnOnce(Port) -> Exit> Host<F> {
    fn initialize(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Error> {
        if self.window.is_none() {
            let display = event_loop.primary_monitor();
            let scale = display.as_ref().map_or(1., |m| m.scale_factor());
            let mut initial = Frame::outer(self.guest.into(), scale);
            if let Some(display) = display {
                let max = display.size();
                let budget =
                    PhysicalSize::new((max.width / 10 * 9).max(1), (max.height / 10 * 8).max(1));
                if initial.width > budget.width || initial.height > budget.height {
                    let fit = Frame::new(budget, scale, false, false).viewport(self.guest);
                    initial = Frame::outer(PhysicalSize::new(fit.width, fit.height), scale);
                }
            }
            let min = if self.phone {
                winit::dpi::LogicalSize::new(178., 340.)
            } else {
                winit::dpi::LogicalSize::new(328., 220.)
            };
            let attrs = Window::default_attributes()
                .with_title("Orbita VM")
                .with_window_icon(icon())
                .with_decorations(false)
                .with_inner_size(initial)
                .with_min_inner_size(min)
                .with_resizable(true);
            self.window = Some(Arc::new(event_loop.create_window(attrs)?));
            self.title();
        }
        if self.output.is_none()
            && let Some(w) = &self.window
        {
            self.output = Some(Output::new(&self.gpu, w)?);
        }
        if let Some(window) = &self.window {
            self.geometry(Frame::for_window(window, window.inner_size()));
        }
        if let (Some(start), Some(port)) = (self.start.take(), self.port.take()) {
            self.worker = Some(start(port));
        }
        self.hidden = false;
        self.redraw();
        Ok(())
    }
}

impl<F: FnOnce(Port) -> Exit> ApplicationHandler<Wake> for Host<F> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.queue.closing
            && let Err(e) = self.initialize(event_loop)
        {
            self.failed(event_loop, e);
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.output = None;
        self.hidden = true;
        self.release();
    }

    fn user_event(&mut self, events: &ActiveEventLoop, wake: Wake) {
        match wake {
            Wake::Present => {
                self.sync_guest_size();
                self.redraw();
            }
            Wake::Detached => {
                if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
                    events.exit()
                }
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.window.as_ref().is_none_or(|w| w.id() != id) || self.queue.closing {
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => self.close(),
            WindowEvent::Focused(yes) => {
                self.focused = yes;
                if yes {
                    self.remap();
                } else {
                    self.release();
                }
                self.redraw();
            }
            WindowEvent::Occluded(hidden) => {
                self.hidden = hidden;
                if hidden {
                    self.release()
                } else {
                    self.remap();
                    self.redraw()
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(window) = &self.window {
                    self.geometry(Frame::for_window(window, size));
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(window) = &self.window {
                    self.geometry(Frame::new(
                        window.inner_size(),
                        scale_factor,
                        window.fullscreen().is_some(),
                        window.is_maximized(),
                    ));
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.paint() {
                    self.failed(events, e);
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                let down = event.state == ElementState::Pressed;
                // Synthetic presses generated on focus regain cannot
                // activate a command. Synthetic releases are harmless.
                if is_synthetic && down {
                    return;
                }
                if key == KeyCode::ControlRight {
                    self.ctrl = down;
                }
                if down && self.shortcut(key, event.repeat) {
                    return;
                }
                if let Some(code) = scan(key) {
                    self.queue.key(code, down, event.repeat);
                }
            }
            WindowEvent::CursorMoved { position, .. }
                if self.queue.finger.is_none() && self.chrome.finger.is_none() =>
            {
                self.mouse = Some(position);
                self.remap();
            }
            WindowEvent::CursorLeft { .. }
                if self.queue.finger.is_none() && self.chrome.finger.is_none() =>
            {
                self.mouse = None;
                self.remap();
            }
            WindowEvent::MouseInput { state, button, .. }
                if self.queue.finger.is_none() && self.chrome.finger.is_none() =>
            {
                let mask = match button {
                    MouseButton::Left => LEFT,
                    MouseButton::Right => 2,
                    MouseButton::Middle => 4,
                    _ => return,
                };
                let down = state == ElementState::Pressed;
                if self.queue.buttons == 0 && (self.chrome.captured() || self.chrome.over_frame()) {
                    if mask == LEFT {
                        let action = self.chrome.button(down, self.mouse, Instant::now());
                        self.control(action);
                        if !down {
                            self.remap();
                        }
                    }
                    return;
                }
                self.queue.button(mask, down);
                if !down {
                    self.remap();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let amount = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => {
                        let scale = self.window.as_ref().map_or(1., |w| w.scale_factor());
                        p.y / (40. * scale)
                    }
                };
                self.queue.wheel(amount);
            }
            WindowEvent::Touch(touch) => {
                if touch.phase == TouchPhase::Started
                    && self.queue.buttons == 0
                    && self.queue.finger.is_none()
                    && self.chrome.finger.is_none()
                    && self.chrome.frame.on_caption(touch.location)
                {
                    self.chrome.finger = Some(touch.id);
                }
                if let Some(finger) = self.chrome.finger {
                    if finger == touch.id {
                        let pos = (touch.phase != TouchPhase::Cancelled).then_some(touch.location);
                        let motion = self.chrome.motion(pos);
                        self.control(motion);
                        if touch.phase != TouchPhase::Moved {
                            let down = touch.phase == TouchPhase::Started;
                            let action = self.chrome.button(down, pos, Instant::now());
                            self.control(action);
                            if !down {
                                self.chrome.finger = None;
                                self.remap();
                            }
                        }
                    }
                    return;
                }
                let area = self.pointer_area();
                if touch.phase == TouchPhase::Started
                    && self.queue.finger.is_none()
                    && self.queue.buttons == 0
                    && area
                        .map(touch.location)
                        .is_some_and(|(_, _, inside)| inside)
                {
                    self.queue.finger = Some(touch.id);
                }
                if self.queue.finger != Some(touch.id) {
                    return;
                }
                if touch.phase != TouchPhase::Cancelled {
                    self.queue.motion(area, touch.location);
                }
                match touch.phase {
                    TouchPhase::Started => self.queue.button(LEFT, true),
                    TouchPhase::Moved => {}
                    TouchPhase::Cancelled | TouchPhase::Ended => {
                        self.queue.button(LEFT, false);
                        self.queue.finger = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            events.exit();
            return;
        }
        self.cursor();
        self.queue.flush(&self.sender);
        let now = Instant::now();
        if self.retry.is_some_and(|at| at <= now) {
            self.retry = None;
            self.redraw();
        }
        if self.chrome.next.is_some_and(|at| at <= now) {
            self.chrome.next = None;
            self.redraw();
        }
        let interval = if self.queue.pending.is_empty() { 80 } else { 4 };
        let deadline = now + Duration::from_millis(interval);
        events.set_control_flow(ControlFlow::WaitUntil(
            self.retry
                .unwrap_or(deadline)
                .min(deadline)
                .min(self.chrome.next.unwrap_or(deadline)),
        ));
    }
}

/// Small native taskbar mark. Smooth the edge and the orbit once,
/// without embedding a second image codec in the VM.
fn icon() -> Option<Icon> {
    const N: u32 = 48;
    let mut pixels = Vec::with_capacity((N * N * 4) as usize);
    for i in 0..N * N {
        let x = (i % N) as f32 + 0.5 - 24.;
        let y = (i / N) as f32 + 0.5 - 24.;
        let t = (23. - x.hypot(y)).clamp(0., 1.);
        let ring = (((x * 0.866 - y * 0.5) / 17.).hypot((x * 0.5 + y * 0.866) / 8.) - 1.).abs();
        let ink = ((0.155 - ring) * 9.)
            .clamp(0., 1.)
            .max((6. - x.hypot(y)).clamp(0., 1.));
        for base in [52. + y, 117. - y * 2., 237. - y * 0.45] {
            pixels.push((base + (255. - base) * ink) as u8);
        }
        pixels.push((255. * t) as u8);
    }
    Icon::from_rgba(pixels, N, N).ok()
}

pub(super) fn run<F>(
    gpu: &Scanout,
    width: u32,
    height: u32,
    phone: bool,
    start: F,
) -> Result<(), Error>
where
    F: FnOnce(Port) -> JoinHandle<Result<(), String>>,
{
    let guest = (width, height);
    let gpu = Graphics::new(gpu, guest)?;
    let events = EventLoop::<Wake>::with_user_event().build()?;
    let (sender, receiver) = sync_channel(1);
    let dirty = Arc::new(AtomicBool::new(false));
    let exchange = Arc::new(Exchange::default());
    let port = Port {
        exchange: exchange.clone(),
        receiver,
        batch: Batch::new(),
        proxy: events.create_proxy(),
        dirty: dirty.clone(),
    };
    let mut app = Host {
        start: Some(start),
        worker: None,
        port: Some(port),
        queue: Input::default(),
        sender,
        exchange,
        dirty,
        gpu,
        guest,
        phone,
        window: None,
        output: None,
        error: None,
        hidden: false,
        started: false,
        sharp: false,
        ctrl: false,
        help: false,
        retry: None,
        faults: 0,
        focused: false,
        chrome: chrome::Controls::default(),
        cursor_visible: true,
        mouse: None,
        force_cursor: false,
    };
    let result = events.run_app(&mut app);
    let guest_result = if let Some(thread) = app.worker.take() {
        if !thread.is_finished() {
            // A platform shutdown can end the event loop without a
            // CloseRequested event. It is now safe to wait for the guest.
            app.queue.close();
            if !app.queue.pending.is_empty() {
                let _ = app.sender.send(std::mem::take(&mut app.queue.pending));
            }
        }
        thread.join().map_err(|_| "Orbita VM worker panicked")?
    } else {
        Ok(())
    };
    result?;
    if let Some(error) = app.error {
        return Err(error);
    }
    guest_result.map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_without_mouse_input_reaches_guest_and_does_not_split_batches() {
        let (tx, rx) = sync_channel(1);
        let mut batch = Batch::new();
        let mode = orbita_proto::vm::DesktopMode::new(1920, 1044).unwrap();
        let ready = || Some(mode);
        assert_eq!(
            next_event(&mut batch, &rx, ready),
            Some(Event::Resize(mode))
        );
        assert_eq!(next_event(&mut batch, &rx, || None), None);
        let key = |down| Event::Key {
            scan: 23,
            extended: false,
            down,
        };
        tx.send(Batch::from([key(true), key(false)])).unwrap();
        assert_eq!(next_event(&mut batch, &rx, || None), Some(key(true)));
        tx.send(Batch::from([Event::Close])).unwrap();
        assert_eq!(next_event(&mut batch, &rx, ready), Some(key(false)));
        assert_eq!(
            next_event(&mut batch, &rx, ready),
            Some(Event::Resize(mode))
        );
        assert_eq!(next_event(&mut batch, &rx, || None), Some(Event::Close));
    }

    #[test]
    fn guest_port_moves_to_worker_and_host_does_not_wait_for_a_reader() {
        fn movable<T: Send + 'static>() {}
        movable::<Port>();
        let (tx, rx) = sync_channel(1);
        let mut q = Input::default();
        let key = scan(KeyCode::ControlRight).unwrap();
        q.key(key, true, false);
        q.flush(&tx);
        q.key(key, false, false);
        q.close();
        q.close();
        q.flush(&tx);
        assert_eq!(q.pending.len(), 2);
        assert_eq!(
            rx.try_recv().unwrap(),
            [Event::Key {
                scan: 0x1d,
                extended: true,
                down: true
            }]
        );
        q.flush(&tx);
        assert_eq!(
            rx.try_recv().unwrap(),
            [
                Event::Key {
                    scan: 0x1d,
                    extended: true,
                    down: false
                },
                Event::Close
            ]
        );
        assert!(q.pending.is_empty());
    }

    #[test]
    fn scaled_inverse_is_identical_to_the_viewport_and_bars_do_not_click() {
        let actual = Viewport::fit(PhysicalSize::new(1920, 1080), (800, 600));
        assert_eq!(
            (actual.left, actual.top, actual.width, actual.height),
            (240, 0, 1440, 1080)
        );
        assert_eq!(
            actual.map(PhysicalPosition::new(240., 0.)),
            Some((0, 0, true))
        );
        assert_eq!(
            actual.map(PhysicalPosition::new(960., 540.)),
            Some((400, 300, true))
        );
        assert_eq!(
            actual.map(PhysicalPosition::new(1679.9, 1079.9)),
            Some((799, 599, true))
        );
        assert_eq!(
            actual.map(PhysicalPosition::new(1680., 1080.)),
            Some((799, 599, false))
        );
        assert!(actual.map(PhysicalPosition::new(f64::NAN, 50.)).is_none());
        let mut q = Input::default();
        q.motion(actual, PhysicalPosition::new(120., 550.));
        q.button(LEFT, true);
        assert_eq!(q.buttons, 0);
        assert!(q.pending.is_empty());
        q.motion(actual, PhysicalPosition::new(960., 540.));
        q.button(LEFT, true);
        q.motion(actual, PhysicalPosition::new(120., 540.));
        q.button(LEFT, false);
        assert_eq!(
            q.pending.back(),
            Some(&Event::Pointer {
                x: 0,
                y: 300,
                buttons: 0,
                wheel: 0
            })
        );
        let phone = Viewport::fit(PhysicalSize::new(366, 700), (480, 1040));
        assert_eq!(
            phone.map(PhysicalPosition::new(183., 350.)),
            Some((240, 520, true))
        );
        for size in [(0, 0), (0, 740), (1800, 0)] {
            let v = Viewport::fit(size.into(), (480, 1040));
            assert!(v.map(PhysicalPosition::new(70., 100.)).is_none());
        }
    }

    #[test]
    fn input_pressure_keeps_earlier_clicks_and_all_key_releases() {
        let mut q = Input {
            inside: true,
            ..Default::default()
        };
        q.button(LEFT, true);
        q.button(LEFT, false);
        q.button(2, true);
        for code in [0x1d, 0x1e, 0x2a, 0xcb] {
            q.key(code, true, false);
        }
        for _ in 0..(LIMIT * 7) {
            q.key(0x1e, true, true);
            q.wheel(2.);
        }
        q.key(0x2f, true, false);
        q.key(0x2f, false, false);
        assert_eq!(q.pending.len(), LIMIT);
        q.release();
        q.close();
        assert_eq!(q.held, [0; 4]);
        assert_eq!(q.buttons, 0);
        assert_eq!(q.pending.len(), LIMIT + 6);
        assert!(matches!(q.pending[0], Event::Pointer { buttons: 1, .. }));
        assert!(matches!(q.pending[1], Event::Pointer { buttons: 0, .. }));
        assert_eq!(
            q.pending
                .iter()
                .filter(|e| matches!(e, Event::Key { down: false, .. }))
                .count(),
            4
        );
        assert_eq!(q.pending.pop_back(), Some(Event::Close));
        assert!(matches!(
            q.pending.pop_back(),
            Some(Event::Pointer { buttons: 0, .. })
        ));
    }

    #[test]
    fn motion_compacts_only_between_state_edges_and_wheels_accumulate() {
        let mut q = Input::default();
        let area = Viewport::fit(PhysicalSize::new(1600, 1200), (800, 600));
        for n in 0..300 {
            q.motion(area, PhysicalPosition::new(n as f64, 120.));
        }
        q.button(LEFT, true);
        for n in 300..1300 {
            q.motion(area, PhysicalPosition::new(n as f64, 120.));
        }
        q.wheel(0.25);
        q.wheel(0.75);
        q.wheel(-0.5);
        q.wheel(-0.5);
        q.button(LEFT, false);
        assert_eq!(q.pending.len(), 6);
        assert_eq!(
            q.pending[1],
            Event::Pointer {
                x: 149,
                y: 60,
                buttons: 1,
                wheel: 0
            }
        );
        assert_eq!(
            q.pending[2],
            Event::Pointer {
                x: 649,
                y: 60,
                buttons: 1,
                wheel: 0
            }
        );
        assert!(matches!(q.pending[3], Event::Pointer { wheel: 1, .. }));
        assert!(matches!(q.pending[4], Event::Pointer { wheel: -1, .. }));
        assert!(matches!(q.pending[5], Event::Pointer { buttons: 0, .. }));
    }

    #[test]
    fn set_one_physical_positions_include_numbers_arrows_and_editor_keys() {
        use KeyCode::*;
        for (key, code) in [
            (Escape, 1),
            (Backspace, 0xe),
            (Tab, 0xf),
            (KeyQ, 0x10),
            (KeyA, 0x1e),
            (Enter, 0x1c),
            (KeyZ, 0x2c),
            (KeyT, 0x14),
            (KeyM, 0x32),
            (Space, 0x39),
            (Numpad1, 0x4f),
            (NumpadDecimal, 0x53),
            (Delete, 0xd3),
            (NumpadEnter, 0x9c),
            (ArrowUp, 0xc8),
            (ControlRight, 0x9d),
            (SuperLeft, 0xdb),
            (ShiftRight, 0x36),
            (F1, 0x3b),
            (F10, 0x44),
            (F11, 0x57),
            (F12, 0x58),
        ] {
            assert_eq!(scan(key), Some(code), "{key:?}")
        }
        assert_eq!(scan(Pause), None);
    }
}
