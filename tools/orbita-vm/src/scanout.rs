//! Persistent Vulkan graphics queue for guest scanout and triangle commands.
use orbita_proto::vm::{HEIGHT, WIDTH};
use std::error::Error;
use wgpu::*;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;
const PITCH: u32 = (WIDTH as u32 * 4).next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);

pub(super) struct Scanout {
    device: Device,
    queue: Queue,
    pub(super) adapter: String,
    input: Texture,
    target: Texture,
    view: TextureView,
    texture_binding: BindGroup,
    desktop: RenderPipeline,
    triangle: RenderPipeline,
    vertices: Buffer,
    readback: Buffer,
    extent: Extent3d,
}

impl Scanout {
    pub(super) fn new(require_gpu: bool) -> Result<Self> {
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
        let extent = Extent3d {
            width: WIDTH as u32,
            height: HEIGHT as u32,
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
        let input = texture(
            "Guest framebuffer",
            TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
        );
        let target = texture(
            "Vulkan scanout",
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        let view = target.create_view(&Default::default());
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
        let desktop = pipeline("screen", "pixel", &[]);
        let layout = VertexBufferLayout {
            array_stride: 12,
            step_mode: VertexStepMode::Vertex,
            attributes: &vertex_attr_array![0 => Float32x2, 1 => Unorm8x4],
        };
        let triangle = pipeline("triangle", "color", &[layout]);
        let texture_binding = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &desktop.get_bind_group_layout(0),
            entries: &[BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&input.create_view(&Default::default())),
            }],
        });
        let vertices = device.create_buffer(&BufferDescriptor {
            label: None,
            size: 36,
            mapped_at_creation: false,
            usage: BufferUsages::COPY_DST | BufferUsages::VERTEX,
        });
        let readback = device.create_buffer(&BufferDescriptor {
            label: None,
            size: u64::from(PITCH) * HEIGHT as u64,
            mapped_at_creation: false,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        });
        Ok(Self {
            device,
            queue,
            adapter: name,
            input,
            target,
            view,
            texture_binding,
            desktop,
            triangle,
            vertices,
            readback,
            extent,
        })
    }

    pub(super) fn draw(
        &self,
        pixels: &[u8],
        triangle: Option<&[u8; 36]>,
        readback: bool,
    ) -> Result<Option<Vec<u8>>> {
        if pixels.len() != WIDTH * HEIGHT * 4 {
            return Err("incorrect guest framebuffer length".into());
        }
        self.queue.write_texture(
            self.input.as_image_copy(),
            pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH as u32 * 4),
                rows_per_image: None,
            },
            self.extent,
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &self.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.desktop);
            pass.set_bind_group(0, &self.texture_binding, &[]);
            pass.draw(0..3, 0..1);
            if let Some(vertices) = triangle {
                self.queue.write_buffer(&self.vertices, 0, vertices);
                pass.set_pipeline(&self.triangle);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.draw(0..3, 0..1);
            }
        }
        if readback {
            encoder.copy_texture_to_buffer(
                self.target.as_image_copy(),
                TexelCopyBufferInfo {
                    buffer: &self.readback,
                    layout: TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(PITCH),
                        rows_per_image: None,
                    },
                },
                self.extent,
            );
        }
        let submission = self.queue.submit([encoder.finish()]);
        if !readback {
            self.device
                .poll(PollType::WaitForSubmissionIndex(submission))?;
            return Ok(None);
        }
        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(PollType::Wait)?;
        rx.recv()??;
        let mut out = Vec::with_capacity(pixels.len());
        for row in slice.get_mapped_range().chunks_exact(PITCH as usize) {
            out.extend_from_slice(&row[..WIDTH * 4]);
        }
        self.readback.unmap();
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "needs a Vulkan ICD"]
    fn guest_vertices_change_only_covered_pixels() {
        let scanout = Scanout::new(false).unwrap();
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
    }
}
