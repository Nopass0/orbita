//! Host-side, windowless display blit from a packed guest BGRA framebuffer.
use ash::{Device, Entry, Instance, vk};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Write};

type Error = Box<dyn std::error::Error>;

fn dimensions(s: &str) -> Result<(u32, u32), Error> {
    let (w, h) = s.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    let (w, h) = (w.parse()?, h.parse()?);
    if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
        return Err("dimensions must be between 1 and 4096".into());
    }
    Ok((w, h))
}

struct Session {
    instance: Instance,
    device: Option<Device>,
    pool: vk::CommandPool,
    buffer: vk::Buffer,
    staging: vk::DeviceMemory,
    images: [(vk::Image, vk::DeviceMemory); 2],
}

impl Drop for Session {
    fn drop(&mut self) {
        // Vulkan permits null handles for the destroy/free operations below.
        unsafe {
            if let Some(device) = &self.device {
                let _ = device.device_wait_idle();
                device.destroy_command_pool(self.pool, None);
                for (image, memory) in self.images {
                    device.destroy_image(image, None);
                    device.free_memory(memory, None);
                }
                device.destroy_buffer(self.buffer, None);
                device.free_memory(self.staging, None);
                device.destroy_device(None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

const FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;

fn byte_count((width, height): (u32, u32)) -> usize {
    width as usize * height as usize * 4
}

fn extent((width, height): (u32, u32)) -> vk::Extent3D {
    vk::Extent3D {
        width,
        height,
        depth: 1,
    }
}

fn end((width, height): (u32, u32)) -> vk::Offset3D {
    vk::Offset3D {
        x: width as i32,
        y: height as i32,
        z: 1,
    }
}

fn blit(src: (u32, u32), dst: (u32, u32), pixels: &[u8]) -> Result<Vec<u8>, Error> {
    let src_bytes = byte_count(src);
    let dst_bytes = byte_count(dst);
    let total = (src_bytes + dst_bytes) as u64;
    // Library, instance, device, and all source backing stay alive until the queue
    // finishes. The buffer uses coherent memory; the barriers order GPU accesses.
    unsafe {
        let entry = Entry::load()?;
        let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_1);
        let mut session = Session {
            instance: entry.create_instance(
                &vk::InstanceCreateInfo::default().application_info(&application),
                None,
            )?,
            device: None,
            pool: vk::CommandPool::null(),
            buffer: vk::Buffer::null(),
            staging: vk::DeviceMemory::null(),
            images: Default::default(),
        };
        let instance = &session.instance;
        let (physical, family) = instance
            .enumerate_physical_devices()?
            .into_iter()
            .find_map(|physical| {
                let features = instance
                    .get_physical_device_format_properties(physical, FORMAT)
                    .optimal_tiling_features;
                if !features
                    .contains(vk::FormatFeatureFlags::BLIT_SRC | vk::FormatFeatureFlags::BLIT_DST)
                {
                    return None;
                }
                let limits = instance.get_physical_device_properties(physical).limits;
                if src.0.max(src.1).max(dst.0).max(dst.1) > limits.max_image_dimension2_d {
                    return None;
                }
                instance
                    .get_physical_device_queue_family_properties(physical)
                    .iter()
                    .position(|q| {
                        q.queue_count > 0 && q.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                    })
                    .map(|index| (physical, index as u32))
            })
            .ok_or("no Vulkan device with a BGRA graphics blit queue")?;
        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&priorities)];
        session.device = Some(instance.create_device(
            physical,
            &vk::DeviceCreateInfo::default().queue_create_infos(&queues),
            None,
        )?);
        let device = session.device.as_ref().unwrap();
        let memory = instance.get_physical_device_memory_properties(physical);
        let allocate =
            |requirements: vk::MemoryRequirements, flags| -> Result<vk::DeviceMemory, Error> {
                let memory_type = (0..memory.memory_type_count)
                    .find(|&index| {
                        requirements.memory_type_bits & (1 << index) != 0
                            && memory.memory_types[index as usize]
                                .property_flags
                                .contains(flags)
                    })
                    .ok_or("required Vulkan memory type unavailable")?;
                Ok(device.allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(requirements.size)
                        .memory_type_index(memory_type),
                    None,
                )?)
            };
        session.buffer = device.create_buffer(
            &vk::BufferCreateInfo::default()
                .size(total)
                .usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST),
            None,
        )?;
        session.staging = allocate(
            device.get_buffer_memory_requirements(session.buffer),
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        device.bind_buffer_memory(session.buffer, session.staging, 0)?;
        let mapped = device.map_memory(session.staging, 0, total, vk::MemoryMapFlags::empty())?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), mapped.cast::<u8>(), src_bytes);
        device.unmap_memory(session.staging);

        for (target, size) in session.images.iter_mut().zip([src, dst]) {
            target.0 = device.create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(FORMAT)
                    .extent(extent(size))
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST),
                None,
            )?;
            target.1 = allocate(
                device.get_image_memory_requirements(target.0),
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )?;
            device.bind_image_memory(target.0, target.1, 0)?;
        }
        let input = session.images[0].0;
        let output = session.images[1].0;
        session.pool = device.create_command_pool(
            &vk::CommandPoolCreateInfo::default().queue_family_index(family),
            None,
        )?;
        let buffers = device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(session.pool)
                .command_buffer_count(1),
        )?;
        let cmd = buffers[0];
        device.begin_command_buffer(
            cmd,
            &vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
        )?;

        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .layer_count(1);
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let dst_layout = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        let src_layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
        let barrier = |image, old, new, access, next| {
            vk::ImageMemoryBarrier::default()
                .image(image)
                .old_layout(old)
                .new_layout(new)
                .subresource_range(range)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .src_access_mask(access)
                .dst_access_mask(next)
        };
        let transfer = vk::PipelineStageFlags::TRANSFER;
        let write = vk::AccessFlags::TRANSFER_WRITE;
        let read = vk::AccessFlags::TRANSFER_READ;
        let empty = vk::AccessFlags::empty();
        let initial = [input, output]
            .map(|image| barrier(image, vk::ImageLayout::UNDEFINED, dst_layout, empty, write));
        device.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            transfer,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &initial,
        );
        device.cmd_copy_buffer_to_image(
            cmd,
            session.buffer,
            input,
            dst_layout,
            &[vk::BufferImageCopy::default()
                .image_subresource(layers)
                .image_extent(extent(src))],
        );
        let make_readable = |image| {
            device.cmd_pipeline_barrier(
                cmd,
                transfer,
                transfer,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier(image, dst_layout, src_layout, write, read)],
            );
        };
        make_readable(input);
        device.cmd_blit_image(
            cmd,
            input,
            src_layout,
            output,
            dst_layout,
            &[vk::ImageBlit::default()
                .src_subresource(layers)
                .dst_subresource(layers)
                .src_offsets([vk::Offset3D::default(), end(src)])
                .dst_offsets([vk::Offset3D::default(), end(dst)])],
            vk::Filter::NEAREST,
        );
        make_readable(output);
        device.cmd_copy_image_to_buffer(
            cmd,
            output,
            src_layout,
            session.buffer,
            &[vk::BufferImageCopy::default()
                .buffer_offset(src_bytes as u64)
                .image_subresource(layers)
                .image_extent(extent(dst))],
        );
        let readback = vk::MemoryBarrier::default()
            .src_access_mask(write)
            .dst_access_mask(vk::AccessFlags::HOST_READ);
        device.cmd_pipeline_barrier(
            cmd,
            transfer,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &[readback],
            &[],
            &[],
        );
        device.end_command_buffer(cmd)?;
        let queue = device.get_device_queue(family, 0);
        device.queue_submit(
            queue,
            &[vk::SubmitInfo::default().command_buffers(&buffers)],
            vk::Fence::null(),
        )?;
        device.queue_wait_idle(queue)?;
        let mapped = device.map_memory(session.staging, 0, total, vk::MemoryMapFlags::empty())?;
        let out =
            std::slice::from_raw_parts(mapped.cast::<u8>().add(src_bytes), dst_bytes).to_vec();
        device.unmap_memory(session.staging);
        Ok(out)
    }
}

pub(super) fn render(src: &str, dst: &str, input: &str, output: &str) -> Result<(), Error> {
    let src = dimensions(src)?;
    let dst = dimensions(dst)?;
    let file = File::open(input)?;
    if !file.metadata()?.is_file() {
        return Err("framebuffer input must be a regular file".into());
    }
    let mut pixels = Vec::new();
    let expected = byte_count(src);
    file.take(expected as u64 + 1).read_to_end(&mut pixels)?;
    if pixels.len() != expected {
        return Err(format!("expected exactly {expected} packed BGRA bytes").into());
    }
    let result = blit(src, dst, &pixels)?;
    save_ppm(output.as_ref(), dst, &result)
}

pub(super) fn save_ppm(output: &std::path::Path, dst: (u32,u32), result: &[u8]) -> Result<(), Error> {
    let mut ppm = BufWriter::new(
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)?,
    );
    write!(ppm, "P6\n{} {}\n255\n", dst.0, dst.1)?;
    for bgra in result.chunks_exact(4) {
        ppm.write_all(&[bgra[2], bgra[1], bgra[0]])?;
    }
    ppm.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_dimensions_are_bounded() {
        assert_eq!(dimensions("1920x1080").unwrap(), (1920, 1080));
        for invalid in ["0x2", "2x4097", "-2x5", "1", "3x2x1"] {
            assert!(dimensions(invalid).is_err());
        }
    }

    #[test]
    #[ignore = "requires a Vulkan ICD"]
    fn scales_and_reads_back_distinct_input_pixels() {
        let src = [17, 42, 99, 255, 231, 111, 72, 255];
        let image = blit((2, 1), (4, 2), &src).unwrap();
        let expected = [src[..4].repeat(2), src[4..].repeat(2)].concat();
        assert_eq!(image, expected.repeat(2));
    }
}
