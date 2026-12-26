//! Run the same tile compositor as the Venus backend. Only a fixed shader
//! shipped with Orbita VM is compiled. The guest supplies data and, while
//! the virtual processor is stopped, validated ranges of its own memory.
use super::*;
use orbita_proto::vm::composite::*;

const SHADER: &str = include_str!("../../../../crates/orbita-virgl/src/renderer/desktop.wgsl");
const OUTPUT: usize = 10 << 20;
const _: () = assert!((orbita_proto::vm::MAX_DISPLAY_PIXELS + 2048 * 64 + 256 * 256) * 4 <= OUTPUT);

pub(crate) struct Renderer {
    pipeline: ComputePipeline,
    scene: Buffer,
    images: Buffer,
    output: Buffer,
    params: Buffer,
    layers: Vec<BindGroup>,
}

impl Renderer {
    pub(crate) fn new(gpu: &Scanout) -> Result<Self> {
        let device = &gpu.device;
        device.push_error_scope(ErrorFilter::Validation);
        device.push_error_scope(ErrorFilter::OutOfMemory);
        // wgpu 26 does not expose Vulkan immediate data on every adapter.
        // A prebound uniform per layer leaves the WGSL compositor portable.
        let source = SHADER.replace(
            "var<immediate> layer: u32;",
            "@group(0) @binding(4) var<uniform> layer: u32;",
        );
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Orbita desktop tile compositor"),
            source: ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Orbita UI"),
            layout: None,
            module: &shader,
            entry_point: Some("compose"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self::errors(device)?;
        device.push_error_scope(ErrorFilter::Validation);
        device.push_error_scope(ErrorFilter::OutOfMemory);
        let allocate = |label, size: usize, usage| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let scene = allocate("Scene", SCENE_BYTES, storage);
        let images = allocate("Wallpaper and sprite atlases", IMAGE_BYTES, storage);
        let output = allocate(
            "Composed pixels and glass",
            OUTPUT,
            BufferUsages::STORAGE | BufferUsages::COPY_SRC,
        );
        let uniforms = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        let params = allocate("Surface", 32, uniforms);
        let step = device.limits().min_uniform_buffer_offset_alignment as usize;
        let selectors = allocate("Layers", (LAYERS + 1) * step, uniforms);
        let mut data = vec![0; (LAYERS + 1) * step];
        for i in 0..=LAYERS {
            let value = if i == LAYERS { u32::MAX } else { i as u32 };
            data[i * step..i * step + 4].copy_from_slice(&value.to_le_bytes());
        }
        let layout = pipeline.get_bind_group_layout(0);
        let mut layers = Vec::with_capacity(LAYERS + 1);
        for i in 0..=LAYERS {
            let entries = [
                BindGroupEntry {
                    binding: 0,
                    resource: scene.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: images.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: output.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: params.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &selectors,
                        offset: (i * step) as u64,
                        size: BufferSize::new(4),
                    }),
                },
            ];
            layers.push(device.create_bind_group(&BindGroupDescriptor {
                label: Some("UI layer"),
                layout: &layout,
                entries: &entries,
            }));
        }
        Self::errors(device)?;
        gpu.queue.write_buffer(&selectors, 0, &data);
        Ok(Self {
            pipeline,
            scene,
            images,
            output,
            params,
            layers,
        })
    }

    fn errors(device: &Device) -> Result<()> {
        let oom = pollster::block_on(device.pop_error_scope());
        let invalid = pollster::block_on(device.pop_error_scope());
        match oom.or(invalid) {
            Some(error) => Err(format!("Vulkan UI unavailable: {error}").into()),
            None => Ok(()),
        }
    }

    pub(crate) fn submit<'a>(
        &self,
        gpu: &mut Scanout,
        header: Header,
        scene: &[u8],
        uploads: impl Iterator<Item = (usize, &'a [u8])>,
        readback: bool,
    ) -> Result<Option<Vec<u8>>> {
        let [w, h] = header.size;
        let stride = gpu.buffers.pitch;
        let params = [
            w,
            h,
            (GLYPHS / 4) as u32,
            (SPRITES / 4) as u32,
            header.clear,
            w.div_ceil(TILE),
            stride / 4 * h,
            header.tile_origin,
        ]
        .map(u32::to_le_bytes);
        gpu.queue
            .write_buffer(&self.params, 0, params.as_flattened());
        gpu.queue.write_buffer(&self.scene, 0, scene);
        for (offset, data) in uploads {
            gpu.queue.write_buffer(&self.images, offset as u64, data);
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut dispatch = |index: usize, groups: [u32; 2]| {
            // A pass boundary publishes the previous surface before
            // downsampling it for the next glass layer.
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.layers[index], &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        };
        for index in 0..header.layers as usize {
            if index > 0 {
                dispatch(LAYERS, header.groups.map(|n| n.div_ceil(TILE)));
            }
            dispatch(index, header.groups);
        }
        let [x, y, width, height] = header.update;
        encoder.copy_buffer_to_texture(
            TexelCopyBufferInfo {
                buffer: &self.output,
                layout: TexelCopyBufferLayout {
                    offset: u64::from(y * stride + x * 4),
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            TexelCopyTextureInfo {
                origin: Origin3d { x, y, z: 0 },
                ..gpu.buffers.target.as_image_copy()
            },
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        if readback {
            return gpu.capture(encoder, &gpu.buffers.target).map(Some);
        }
        gpu.submit_queued(encoder)?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a Vulkan adapter"]
    fn desktop_odd_pitch_and_partial_update_preserve_the_previous_frame() {
        let mut gpu = Scanout::new(false, 19, 15).unwrap();
        let renderer = Renderer::new(&gpu).unwrap();
        let mut scene = vec![0u32; LAYERS + 6 * 2];
        scene[0] = LAYERS as u32;
        scene[1] = LAYERS as u32 + 6;
        let mut header = Header {
            size: [19, 15],
            clear: 0xff_34_67_9a,
            tile_origin: 0,
            groups: [3, 2],
            update: [0, 0, 19, 15],
            layers: 2,
            address: 0,
            bytes: (scene.len() * 4) as u32,
            writes: 0,
        };
        let bytes: Vec<_> = scene.iter().map(|v| v.to_le_bytes()).collect();
        let initial = renderer
            .submit(
                &mut gpu,
                header,
                bytes.as_flattened(),
                std::iter::empty(),
                true,
            )
            .unwrap()
            .unwrap();
        assert_eq!(initial, header.clear.to_le_bytes().repeat(19 * 15));
        header.clear = 0xff_e3_b2_79;
        header.layers = 1;
        header.tile_origin = 1 << 16 | 1;
        header.groups = [2, 1];
        header.update = [8, 8, 11, 7];
        let changed = renderer
            .submit(
                &mut gpu,
                header,
                bytes.as_flattened(),
                std::iter::empty(),
                true,
            )
            .unwrap()
            .unwrap();
        for (i, px) in changed.chunks_exact(4).enumerate() {
            let expected = if i % 19 >= 8 && i / 19 >= 8 {
                header.clear
            } else {
                0xff_34_67_9a
            };
            assert_eq!(px, expected.to_le_bytes(), "{i}");
        }
    }
}
