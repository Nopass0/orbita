//! Run the SDK composition shader on a physical Vulkan adapter.
use orbita_sdk::gpu::{COMPOSE_WGSL, Composition};
use std::time::Duration;
use wgpu::{BufferUsages as Usage, DeviceType};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    pollster::block_on(check())
}

async fn check() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = wgpu::InstanceDescriptor::new_without_display_handle();
    options.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(options);
    let adapter = instance
        .enumerate_adapters(wgpu::Backends::VULKAN)
        .await
        .into_iter()
        .filter(|a| {
            matches!(
                a.get_info().device_type,
                DeviceType::DiscreteGpu | DeviceType::IntegratedGpu
            )
        })
        .max_by_key(|a| a.get_info().device_type == DeviceType::DiscreteGpu)
        .ok_or("no physical Vulkan GPU found")?;
    let info = adapter.get_info();
    println!(
        "{} {:?} {:?} {}",
        info.name, info.device_type, info.backend, info.driver_info
    );
    let (device, queue) = adapter.request_device(&Default::default()).await?;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Orbita RGBA8 layers"),
        source: wgpu::ShaderSource::Wgsl(COMPOSE_WGSL.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("Orbita composition"),
        layout: None,
        module: &shader,
        entry_point: Some("compose"),
        compilation_options: Default::default(),
        cache: None,
    });
    let surface = [1920, 1080];
    let full = Composition::new(surface, [0, 0], surface).unwrap();
    let patch = Composition::new(surface, [1903, 1071], [17, 9]).unwrap();
    let bytes = full.layer_bytes();
    let buffer = |size, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let base = buffer(bytes, Usage::STORAGE | Usage::COPY_DST);
    let top = buffer(bytes, Usage::STORAGE | Usage::COPY_DST);
    let result = buffer(bytes, Usage::STORAGE | Usage::COPY_SRC);
    let region = buffer(32, Usage::UNIFORM | Usage::COPY_DST);
    let staging = buffer(bytes, Usage::COPY_DST | Usage::MAP_READ);
    let entries = [&base, &top, &result, &region]
        .into_iter()
        .enumerate()
        .map(|(index, b)| wgpu::BindGroupEntry {
            binding: index as u32,
            resource: b.as_entire_binding(),
        })
        .collect::<Vec<_>>();
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let dispatch = |job: Composition| {
        let uniform = job.uniform().map(u32::to_le_bytes);
        queue.write_buffer(&region, 0, uniform.as_flattened());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            let [x, y, z] = job.groups();
            pass.dispatch_workgroups(x, y, z);
        }
        queue.submit([encoder.finish()]);
    };
    let pixels = bytes as usize / 4;
    queue.write_buffer(&base, 0, &[0u8, 0, 255, 255].repeat(pixels));
    queue.write_buffer(&top, 0, &vec![0; bytes as usize]);
    dispatch(full);
    // Change the entire source but invalidate only a small rectangle. The
    // untouched result must survive the second submission on the GPU.
    queue.write_buffer(&top, 0, &[255u8, 0, 0, 128].repeat(pixels));
    dispatch(patch);
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(&result, 0, &staging, 0, bytes);
    let finished = queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    let view = staging.slice(..);
    view.map_async(wgpu::MapMode::Read, move |status| {
        let _ = tx.send(status);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(finished),
        timeout: Some(Duration::from_secs(15)),
    })?;
    rx.recv_timeout(Duration::from_secs(2))??;
    let raw = view.get_mapped_range()?;
    for (i, rgba) in raw.chunks_exact(4).enumerate() {
        let changed = i % 1920 >= 1903 && i / 1920 >= 1071;
        let expected = if changed {
            [128, 0, 127, 255]
        } else {
            [0, 0, 255, 255]
        };
        assert_eq!(rgba, expected, "mismatch at pixel {i}");
    }
    println!("GPU composition passed: {pixels} pixels, 153 updated, remaining pixels preserved");
    Ok(())
}
