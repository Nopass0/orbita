//! One extra Vulkan draw confined to the caption strip. No readback or
//! staging of guest pixels. Text is a cached coverage mask, separate from
//! the procedural logo, button shapes and their animated shader parameters.
use super::{Graphics, chrome::Frame};
use ab_glyph::{Font, FontRef, ScaleFont, VariableFont, point};
use wgpu::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Status {
    pub guest: (u32, u32),
    pub phone: bool,
    pub started: bool,
    pub sharp: bool,
    pub help: bool,
    pub focused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Labels {
    scale: f32,
    height: u32,
    room: u32,
    status: Status,
}

impl Labels {
    fn new(frame: Frame, mut status: Status) -> Self {
        // Focus only changes colour. A resize inside one width class never
        // uploads another texture unless the actual guest resolution changes.
        status.focused = false;
        let dp = (frame.size.width as f32 - 3. * frame.button) / frame.scale;
        let room = [0, 106, 196, 232, 360, 680]
            .into_iter()
            .rev()
            .find(|&n| dp >= n as f32)
            .unwrap_or(0);
        Self {
            scale: frame.scale,
            height: frame.header,
            room,
            status,
        }
    }

    fn dot(self) -> f32 {
        match self.room {
            0 | 106 => 0.,
            196 => 87.,
            _ => 110.,
        }
    }

    fn text(self) -> (&'static str, String) {
        let status = self.status;
        let name = match self.room {
            0 => "",
            196 => "Orbita",
            _ => "Orbita VM",
        };
        let details = if self.dot() == 0. {
            String::new()
        } else if status.help {
            match self.room {
                680 => "Правый Ctrl    Enter  экран     1  масштаб 1:1     G  фильтр     U  курсор     H  скрыть",
                360 => "Правый Ctrl   +   Enter   1   G   U   H",
                232 => "Ctrl Enter 1 G U H",
                _ => "Правый Ctrl + H",
            }.into()
        } else if !status.started {
            "Запуск…".into()
        } else {
            let (w, h) = status.guest;
            let profile = if status.phone {
                "Телефон"
            } else {
                "Рабочий стол"
            };
            let filter = if status.sharp {
                "   ·   Чёткие пиксели"
            } else {
                ""
            };
            match self.room {
                680 => format!("{profile}   ·   {w} × {h}{filter}"),
                360 => format!("{profile}   ·   {w} × {h}"),
                _ => format!("{w}×{h}"),
            }
        };
        (name, details)
    }

    fn mask(self) -> (Extent3d, Vec<u8>) {
        let (name, details) = self.text();
        let width = (self.room as f32 * self.scale).ceil().max(1.) as u32;
        let extent = Extent3d {
            width,
            height: self.height,
            depth_or_array_layers: 1,
        };
        let mut pixels = vec![0; (width * self.height) as usize];
        let mut font = FontRef::try_from_slice(include_bytes!(
            "../../../../../assets/fonts/Onest-Variable.ttf"
        ))
        .expect("bundled Onest font");
        for (text, x, size, weight, level) in [
            (name, 36., 13., 610., 255.),
            (details.as_str(), self.dot() + 10., 12., 465., 184.),
        ] {
            if text.is_empty() {
                continue;
            }
            font.set_variation(b"wght", weight);
            let em = font.units_per_em().unwrap_or(1000.);
            let face = font.as_scaled(size * self.scale * font.height_unscaled() / em);
            let baseline = ((self.height as f32 + face.ascent() + face.descent()) * 0.5).round();
            let mut pen = (x * self.scale).round();
            let mut last = None;
            for ch in text.chars() {
                let id = face.glyph_id(ch);
                if let Some(prev) = last {
                    pen += face.kern(prev, id);
                }
                let glyph = id.with_scale_and_position(face.scale(), point(pen, baseline));
                if let Some(outline) = face.outline_glyph(glyph) {
                    let min = outline.px_bounds().min;
                    outline.draw(|gx, gy, coverage| {
                        let x = (min.x as i32 + gx as i32) as u32;
                        let y = (min.y as i32 + gy as i32) as u32;
                        if x < width && y < self.height {
                            let px = &mut pixels[(y * width + x) as usize];
                            *px = (*px).max((coverage * level).round() as u8);
                        }
                    });
                }
                pen += face.h_advance(id);
                last = Some(id);
            }
        }
        (extent, pixels)
    }
}

pub(super) struct Painter {
    pipeline: RenderPipeline,
    constants: Buffer,
    previous: Option<[f32; 16]>,
    labels: Option<(Labels, BindGroup)>,
}

impl Painter {
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Orbita VM caption"),
            source: ShaderSource::Wgsl(include_str!("chrome.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Orbita VM caption"),
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("strip"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some(if format.is_srgb() {
                    "caption_srgb"
                } else {
                    "caption_unorm"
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
        let constants = device.create_buffer(&BufferDescriptor {
            label: Some("Orbita VM caption state"),
            size: 64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            constants,
            previous: None,
            labels: None,
        }
    }

    fn upload(&self, gpu: &Graphics, labels: Labels) -> BindGroup {
        let (size, pixels) = labels.mask();
        let texture = gpu.device.create_texture(&TextureDescriptor {
            label: Some("Orbita VM caption text"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width),
                rows_per_image: None,
            },
            size,
        );
        gpu.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Orbita VM caption"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: self.constants.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
            ],
        })
    }

    pub fn draw(
        &mut self,
        pass: &mut RenderPass<'_>,
        gpu: &Graphics,
        config: &SurfaceConfiguration,
        frame: Frame,
        status: Status,
        values: [f32; 6],
    ) {
        if frame.header == 0 {
            return;
        }
        let labels = Labels::new(frame, status);
        if self.labels.as_ref().is_none_or(|(last, _)| *last != labels) {
            self.labels = Some((labels, self.upload(gpu, labels)));
        }
        let uniforms = [
            frame.size.width as f32,
            frame.header as f32,
            frame.scale,
            frame.button,
            f32::from(status.focused),
            f32::from(frame.maximized),
            f32::from(status.started),
            labels.dot(),
            values[0],
            values[1],
            values[2],
            0.,
            values[3],
            values[4],
            values[5],
            0.,
        ];
        if self.previous != Some(uniforms) {
            gpu.queue.write_buffer(
                &self.constants,
                0,
                uniforms.map(f32::to_ne_bytes).as_flattened(),
            );
            self.previous = Some(uniforms);
        }
        let height = config.height as f32 * frame.header as f32 / frame.size.height as f32;
        pass.set_viewport(0., 0., config.width as f32, height, 0., 1.);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.labels.as_ref().unwrap().1, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Status {
        Status {
            guest: (1280, 800),
            phone: false,
            started: true,
            sharp: false,
            help: false,
            focused: true,
        }
    }

    #[test]
    fn cache_tracks_resolution_mode_and_scale_but_not_focus_or_one_pixel_resizes() {
        let frame = Frame::new((1288, 840).into(), 1., false, false);
        let label = Labels::new(frame, status());
        assert!(label.text().1.contains("1280 × 800"));
        let mut next = frame;
        next.size.width -= 1;
        let mut info = status();
        info.focused = false;
        assert_eq!(label, Labels::new(next, info));
        info.guest = (1920, 1044);
        let resized = Labels::new(next, info);
        assert_ne!(label, resized);
        assert!(resized.text().1.contains("1920 × 1044"));
        info.started = false;
        assert!(Labels::new(next, info).text().1.contains("Запуск"));
        info.help = true;
        assert!(Labels::new(next, info).text().1.contains("Enter"));
        assert_ne!(
            label,
            Labels::new(Frame::new(frame.size, 1.25, false, false), status())
        );
    }

    #[test]
    fn coverage_masks_fit_without_truncating_text_or_overlapping_buttons() {
        for scale in [1., 1.25, 2.] {
            for room in [106, 196, 232, 360, 680] {
                for help in [false, true] {
                    let labels = Labels {
                        height: (36_f32 * scale).round() as u32,
                        scale,
                        room,
                        status: Status {
                            guest: (65536, 65536),
                            help,
                            sharp: true,
                            ..status()
                        },
                    };
                    let (size, bytes) = labels.mask();
                    let mut xmax = 0;
                    for (i, ink) in bytes.iter().enumerate() {
                        if *ink != 0 {
                            xmax = xmax.max(i as u32 % size.width);
                        }
                    }
                    assert!(xmax > (70. * scale) as u32, "missing title {labels:?}");
                    assert!(
                        xmax + ((3. * scale) as u32) < size.width,
                        "{labels:?} {xmax}"
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a Vulkan ICD"]
    fn caption_compiles_for_linear_and_srgb_windows() {
        let scanout = crate::scanout::Scanout::new(false, 320, 240).unwrap();
        let gpu = Graphics::new(&scanout, (320, 240)).unwrap();
        for format in [TextureFormat::Bgra8Unorm, TextureFormat::Rgba8UnormSrgb] {
            let _ = Painter::new(&gpu.device, format);
        }
    }
}
