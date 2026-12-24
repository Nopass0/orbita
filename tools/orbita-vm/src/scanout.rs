//! Persistent Vulkan graphics queue for guest scanout and triangle commands.
pub(crate) mod desktop;
#[cfg(test)]
use orbita_proto::vm::{HEIGHT, WIDTH};
use std::error::Error;
use wgpu::*;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;
#[cfg_attr(feature = "window", derive(Clone))]
pub(super) struct Scanout {
    #[cfg(feature = "window")]
    instance: Instance,
    #[cfg(feature = "window")]
    physical: Adapter,
    device: Device,
    buffers: Buffers,
    queue: Queue,
    pub(super) adapter: String,
    previous: Option<SubmissionIndex>,
    triangle: RenderPipeline,
    vertices: Buffer,
}

#[cfg_attr(feature = "window", derive(Clone))]
struct Buffers {
    pitch: u32,
    scratch: Texture,
    target: Texture,
    view: TextureView,
    readback: Buffer,
    extent: Extent3d,
}

impl Buffers {
    fn new(device: &Device, width: u32, height: u32) -> Self {
        let pitch = (width * 4).next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
        let extent = Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = |label, usage| {
            device.create_texture(&TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: FORMAT,
                usage,
                view_formats: &[],
            })
        };
        // The readback test is never bound to a window. On the desktop path
        // BGRA already matches the Vulkan texture so no fullscreen pass is needed.
        let scratch = texture(
            "Guest geometry test",
            TextureUsages::COPY_DST | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT,
        );
        let target = texture(
            "Vulkan scanout",
            TextureUsages::COPY_DST | TextureUsages::COPY_SRC | TextureUsages::TEXTURE_BINDING,
        );
        let view = scratch.create_view(&Default::default());
        let readback = device.create_buffer(&BufferDescriptor {
            label: None,
            size: u64::from(pitch) * height as u64,
            mapped_at_creation: false,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        });
        Self {
            pitch,
            scratch,
            target,
            view,
            readback,
            extent,
        }
    }
}

impl Scanout {
    pub(super) fn size(&self) -> (usize, usize) {
        (
            self.buffers.extent.width as usize,
            self.buffers.extent.height as usize,
        )
    }

    #[cfg(feature = "window")]
    pub(super) fn surface_texture(&self) -> Texture {
        self.buffers.target.clone()
    }

    /// Keep the device, queue, pipeline and vertex buffer. The host view
    /// retains the old sampled texture until we deliver the first new frame.
    #[cfg(feature = "window")]
    pub(super) fn resize(&mut self, mode: orbita_proto::vm::DesktopMode) {
        let (width, height) = mode.size();
        if (width, height) != self.size() {
            self.buffers = Buffers::new(&self.device, width as u32, height as u32);
        }
    }

    #[cfg(feature = "window")]
    pub(crate) fn screen(&self) -> (Instance, Adapter, Device, Queue, Texture) {
        (
            self.instance.clone(),
            self.physical.clone(),
            self.device.clone(),
            self.queue.clone(),
            self.buffers.target.clone(),
        )
    }
    pub(super) fn new(require_gpu: bool, width: u32, height: u32) -> Result<Self> {
        let instance = Instance::new(&InstanceDescriptor {
            backends: Backends::VULKAN,
            ..Default::default()
        });
        let adapter = instance
            .enumerate_adapters(Backends::VULKAN)
            .into_iter()
            .filter(|a| {
                !require_gpu
                    || matches!(
                        a.get_info().device_type,
                        DeviceType::DiscreteGpu | DeviceType::IntegratedGpu
                    )
            })
            .min_by_key(|a| match a.get_info().device_type {
                DeviceType::DiscreteGpu => 0,
                DeviceType::IntegratedGpu => 1,
                DeviceType::VirtualGpu => 2,
                DeviceType::Other => 3,
                DeviceType::Cpu => 4,
            })
            .ok_or(if require_gpu {
                "no discrete or integrated Vulkan GPU available"
            } else {
                "no Vulkan adapter available"
            })?;
        let info = adapter.get_info();
        let name = format!(
            "{} ({:?}, {:04x}:{:04x})",
            info.name, info.device_type, info.vendor, info.device
        );
        let (device, queue) =
            pollster::block_on(adapter.request_device(&DeviceDescriptor::default()))?;
        let buffers = Buffers::new(&device, width, height);
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Orbita VM display"),
            source: ShaderSource::Wgsl(include_str!("scanout.wgsl").into()),
        });
        let pipeline = |vertex, fragment, buffers: &[VertexBufferLayout]| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(vertex),
                layout: None,
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    buffers,
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    targets: &[Some(FORMAT.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let layout = VertexBufferLayout {
            array_stride: 12,
            step_mode: VertexStepMode::Vertex,
            attributes: &vertex_attr_array![0 => Float32x2, 1 => Unorm8x4],
        };
        let triangle = pipeline("triangle", "color", &[layout]);
        let vertices = device.create_buffer(&BufferDescriptor {
            label: None,
            size: 36,
            mapped_at_creation: false,
            usage: BufferUsages::COPY_DST | BufferUsages::VERTEX,
        });
        Ok(Self {
            #[cfg(feature = "window")]
            instance,
            #[cfg(feature = "window")]
            physical: adapter,
            device,
            buffers,
            queue,
            adapter: name,
            previous: None,
            triangle,
            vertices,
        })
    }

    pub(super) fn draw(
        &mut self,
        pixels: &[u8],
        triangle: Option<&[u8; 36]>,
        readback: bool,
    ) -> Result<Option<Vec<u8>>> {
        if pixels.len() != (self.buffers.extent.width * self.buffers.extent.height * 4) as usize {
            return Err("incorrect guest framebuffer length".into());
        }
        let output = if triangle.is_some() {
            &self.buffers.scratch
        } else {
            &self.buffers.target
        };
        self.queue.write_texture(
            output.as_image_copy(),
            pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.buffers.extent.width * 4),
                rows_per_image: None,
            },
            self.buffers.extent,
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        if let Some(vertices) = triangle {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &self.buffers.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Load,
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.queue.write_buffer(&self.vertices, 0, vertices);
            pass.set_pipeline(&self.triangle);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..3, 0..1);
        }
        if readback {
            return self.capture(encoder, output).map(Some);
        }
        self.submit_queued(encoder)?;
        Ok(None)
    }

    fn submit_queued(&mut self, encoder: CommandEncoder) -> Result<()> {
        // Leave one submission in flight. Waiting on the *previous* frame
        // bounds staging memory without serializing CPU and GPU every frame.
        let submitted = self.queue.submit([encoder.finish()]);
        if let Some(previous) = self.previous.replace(submitted) {
            self.device
                .poll(PollType::WaitForSubmissionIndex(previous))?;
        }
        Ok(())
    }

    fn capture(&self, mut encoder: CommandEncoder, output: &Texture) -> Result<Vec<u8>> {
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &self.buffers.readback,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.buffers.pitch),
                    rows_per_image: None,
                },
            },
            self.buffers.extent,
        );
        self.queue.submit([encoder.finish()]);
        let slice = self.buffers.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(PollType::Wait)?;
        rx.recv()??;
        let mut out = Vec::with_capacity(
            (self.buffers.extent.width * self.buffers.extent.height * 4) as usize,
        );
        for row in slice
            .get_mapped_range()
            .chunks_exact(self.buffers.pitch as usize)
        {
            out.extend_from_slice(&row[..self.buffers.extent.width as usize * 4]);
        }
        self.buffers.readback.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "needs a Vulkan ICD"]
    fn guest_vertices_change_only_covered_pixels() {
        let mut scanout = Scanout::new(false, WIDTH as u32, HEIGHT as u32).unwrap();
        let bg = [31, 42, 71, 255].repeat(WIDTH * HEIGHT);
        let original = scanout.draw(&bg, None, true).unwrap().unwrap();
        assert_eq!(original, bg);
        let mut triangle = [0u8; 36];
        for (v, (x, y)) in
            triangle
                .chunks_exact_mut(12)
                .zip([(-0.5f32, -0.5f32), (0.5, -0.5), (0., 0.5)])
        {
            v[..4].copy_from_slice(&x.to_le_bytes());
            v[4..8].copy_from_slice(&y.to_le_bytes());
            v[8..].copy_from_slice(&[8, 90, 143, 255]);
        }
        let out = scanout.draw(&bg, Some(&triangle), true).unwrap().unwrap();
        let center = (HEIGHT / 2 * WIDTH + WIDTH / 2) * 4;
        assert_eq!(&out[center..center + 4], &[143, 90, 8, 255]);
        assert_eq!(&out[..4], &bg[..4]);
        let live = scanout
            .capture(
                scanout.device.create_command_encoder(&Default::default()),
                &scanout.buffers.target,
            )
            .unwrap();
        assert_eq!(
            live, bg,
            "a test triangle must not change the visible desktop"
        );
        scanout.draw(&bg, None, false).unwrap();
        scanout.draw(&bg, None, false).unwrap();
    }
}
