//! Venus wire format v1 over the virtio GPU control queue. Reply memory is
//! a host-visible SHM blob owned by a separate capset 4 context. This module
//! never accepts packets or object identifiers from user applications.
//!
//! Transport definitions follow virtio 1.3 §5.7 and Mesa's Venus protocol
//! (VK_EXT_command_serialization 1, VK_MESA_venus_protocol 2).

use super::{
    GpuError, VIRTIO_GPU_CAPSET_VENUS, VIRTIO_GPU_F_CONTEXT_INIT, VIRTIO_GPU_F_RESOURCE_BLOB,
    VirtioGpu, hdr, put,
};
use alloc::vec::Vec;
use core::sync::atomic::{Ordering, fence};

mod display;
pub(crate) use display::Resident;
use display::Storage;
pub use display::{
    Dispatch, DisplayProgram, MAX_SHARED_BYTES, Render, RenderStatus, Write, shared_window,
};

const GET_CAPSET: u32 = 0x109;
const CREATE_BLOB: u32 = 0x10c;
const MAP_BLOB: u32 = 0x208;
const UNMAP_BLOB: u32 = 0x209;
const DESTROY: u32 = 0x201;
const MAP_INFO: u32 = 0x1106;
const CAPSET: u32 = 0x1103;
const HOST_3D: u32 = 2;
const MAPPABLE: u32 = 1;
const CTX: u32 = 2;
const REPLY_BYTES: u32 = 4096;
const SET_REPLY: u32 = 178;
// VK_EXT_command_serialization wire opcodes. These are independent
// of VkStructureType discriminants passed to Cmd::info.
#[derive(Clone, Copy)]
#[repr(u32)]
enum Op {
    CreateInstance = 0,
    DestroyInstance = 1,
    EnumeratePhysicalDevices = 2,
    GetPhysicalDeviceProperties = 6,
    GetPhysicalDeviceQueueFamilyProperties = 7,
    GetPhysicalDeviceMemoryProperties = 8,
    CreateDevice = 11,
    DestroyDevice = 12,
    QueueSubmit = 18,
    AllocateMemory = 21,
    FreeMemory = 22,
    BindBufferMemory = 28,
    GetBufferMemoryRequirements = 30,
    CreateFence = 35,
    DestroyFence = 36,
    ResetFences = 37,
    WaitForFences = 39,
    CreateBuffer = 50,
    DestroyBuffer = 51,
    CreateShaderModule = 59,
    DestroyShaderModule = 60,
    CreateComputePipelines = 66,
    DestroyPipeline = 67,
    CreatePipelineLayout = 68,
    DestroyPipelineLayout = 69,
    CreateDescriptorSetLayout = 72,
    DestroyDescriptorSetLayout = 73,
    CreateDescriptorPool = 74,
    DestroyDescriptorPool = 75,
    AllocateDescriptorSets = 77,
    UpdateDescriptorSets = 79,
    CreateCommandPool = 85,
    DestroyCommandPool = 86,
    AllocateCommandBuffers = 88,
    BeginCommandBuffer = 90,
    EndCommandBuffer = 91,
    CmdBindPipeline = 93,
    CmdBindDescriptorSets = 103,
    CmdDispatch = 110,
    CmdDispatchIndirect = 111,
    CmdPipelineBarrier = 126,
    CmdPushConstants = 132,
    EnumerateInstanceVersion = 137,
    GetDeviceQueue2 = 155,
}
const ENUM_INSTANCE_VERSION: u32 = Op::EnumerateInstanceVersion as u32;

/// Failure phase of a validated, kernel-owned Venus transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Required features or reply protocol were not negotiated.
    Unsupported,
    /// The adapter cannot supply a mapped reply page.
    Aperture,
    /// The control queue failed or rejected a command.
    Queue(GpuError),
    /// An unexpected or truncated response was returned.
    Protocol,
    /// A Vulkan command returned a non-success result.
    Vulkan(i32),
    /// No matching reply was received for this serialization command.
    MissingReply(u32),
    /// Device output at this word did not match the reference.
    Readback(u32, u32),
}

impl From<GpuError> for Error {
    fn from(error: GpuError) -> Self {
        Self::Queue(error)
    }
}

impl Error {
    /// A transport timeout can leave the device owning a descriptor.
    pub fn lost_queue(self) -> bool {
        matches!(self, Self::Queue(GpuError::Transport(_)))
    }
}

fn request(cmd: u32, ctx: u32, fields: &[u32]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(24 + fields.len() * 4);
    hdr(&mut packet, cmd, 0, 0, ctx);
    put(&mut packet, fields);
    packet
}

fn decode_capset(bytes: &[u8]) -> Result<(), Error> {
    let mut fields = bytes
        .chunks_exact(4)
        .map(|p| u32::from_le_bytes(p.try_into().unwrap()));
    let mut next = || fields.next().ok_or(Error::Protocol);
    let wire = next()?;
    let api = next()?;
    let serialization = next()?;
    let venus = next()?;
    let shm = next()?;
    if wire != 1 || api >> 22 != 1 || serialization != 1 || venus < 2 || shm != 1 {
        return Err(Error::Unsupported);
    }
    if bytes.len() >= 160 && bytes[156..160] != [0; 4] {
        return Err(Error::Unsupported);
    }
    Ok(())
}

fn set_reply(blob: u32) -> [u32; 9] {
    // All optional pointer markers and size_t values are 64 bit in Venus.
    [SET_REPLY, 0, 1, 0, blob, 0, 0, REPLY_BYTES, 0]
}

fn instance_version(reply: &[u32]) -> Result<u32, Error> {
    let &[ENUM_INSTANCE_VERSION, result, 1, 0, version] = reply else {
        return Err(Error::Protocol);
    };
    if result != 0 {
        return Err(Error::Vulkan(result as i32));
    }
    if version >> 22 != 1 {
        return Err(Error::Protocol);
    }
    Ok(version)
}

/// A Vulkan physical device reported by the renderer, including CPU devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Vulkan instance loader version in Vulkan's packed representation.
    pub loader: u32,
    /// Maximum API version of this physical device.
    pub api: u32,
    /// Vulkan vendor ID. This may be a non-PCI software vendor.
    pub vendor: u32,
    /// Device identifier from the host Vulkan driver.
    pub device: u32,
    /// VkPhysicalDeviceType. Value 4 denotes a CPU implementation.
    pub kind: u32,
    /// Validated name without embedded terminal control sequences.
    pub name: alloc::string::String,
    /// Selected queue with graphics and compute support.
    pub family: u32,
}

const INSTANCE: u32 = 1;
const PHYSICAL: u32 = 2;
const DEVICE: u32 = 3;
const QUEUE: u32 = 4;
const FAMILIES: u32 = 16;

// Fixed-width encodings shared by the commands below. Handles are guest
// identifiers, never host pointers. Only kernel-generated streams are valid.
struct Cmd(Vec<u32>);

impl Cmd {
    fn new(op: Op) -> Self {
        Self(alloc::vec![op as u32, 1])
    }

    fn words(&mut self, words: &[u32]) -> &mut Self {
        self.0.extend_from_slice(words);
        self
    }

    fn wide(&mut self, low: u32) -> &mut Self {
        self.words(&[low, 0])
    }

    fn info(&mut self, stype: u32) -> &mut Self {
        self.words(&[stype, 0, 0]) // sType, NULL pNext
    }

    fn object(&mut self, id: u32) -> &mut Self {
        self.wide(0).wide(1).wide(id) // NULL allocator, output, id
    }
}

struct Session<'a> {
    gpu: &'a mut VirtioGpu,
    blob: u32,
    start: u64,
    shader: &'static [u8],
    storage: Storage,
    display: Option<DisplayProgram>,
}

fn properties(reply: &[u32], loader: u32) -> Result<Report, Error> {
    let &[6, 1, 0, api, _, vendor, device, kind, 256, 0, ref tail @ ..] = reply else {
        return Err(Error::Protocol);
    };
    if api >> 22 != 1 || kind > 4 || tail.len() < 64 {
        return Err(Error::Protocol);
    }
    let mut name = alloc::vec::Vec::with_capacity(64);
    for byte in tail[..64].iter().copied().flat_map(u32::to_le_bytes) {
        if byte == 0 {
            break;
        }
        name.push(byte);
    }
    let name = alloc::string::String::from_utf8(name).map_err(|_| Error::Protocol)?;
    if name.is_empty() || name.len() == 256 || name.chars().any(char::is_control) {
        return Err(Error::Protocol);
    }
    Ok(Report {
        loader,
        api,
        vendor,
        device,
        kind,
        name,
        family: 0,
    })
}

fn graphics_queue(reply: &[u32]) -> Result<u32, Error> {
    let &[7, 1, 0, count, len, 0, ref tail @ ..] = reply else {
        return Err(Error::Protocol);
    };
    if count != len || count > FAMILIES || tail.len() < count as usize * 6 {
        return Err(Error::Protocol);
    }
    tail.chunks_exact(6)
        .take(count as usize)
        .position(|q| q[0] & 3 == 3 && q[1] != 0)
        .map(|i| i as u32)
        .ok_or(Error::Unsupported)
}

impl Session<'_> {
    fn call(&mut self, cmd: &Cmd, count: usize) -> Result<Vec<u32>, Error> {
        self.synchronized(cmd, count, 0)
    }

    fn synchronized(&mut self, cmd: &Cmd, count: usize, ring: u8) -> Result<Vec<u32>, Error> {
        if count == 0 || count > (REPLY_BYTES / 4) as usize {
            return Err(Error::Protocol);
        }
        let mut words = Vec::from(set_reply(self.blob));
        words.extend_from_slice(&cmd.0);
        let page = self.start as *mut u32;
        for i in 0..count {
            // SAFETY: the mapped reply page belongs exclusively to this
            // session until the following command and has room for count.
            unsafe { core::ptr::write_volatile(page.add(i), u32::MAX) };
        }
        fence(Ordering::SeqCst);
        self.gpu.venus_fence(&words, ring)?;
        fence(Ordering::SeqCst);
        let mut reply = Vec::with_capacity(count);
        for i in 0..count {
            // SAFETY: MAP_BLOB and page tables were validated. Read only the
            // bounded prefix after the matching control fence has retired.
            reply.push(unsafe { core::ptr::read_volatile(page.add(i)) });
        }
        if reply[0] != cmd.0[0] {
            return Err(Error::MissingReply(cmd.0[0]));
        }
        Ok(reply)
    }

    fn success(&mut self, cmd: &Cmd, output: &[u32]) -> Result<(), Error> {
        let reply = self.call(cmd, 2 + output.len())?;
        if reply[1] != 0 {
            return Err(Error::Vulkan(reply[1] as i32));
        }
        if reply[2..] != *output {
            return Err(Error::Protocol);
        }
        Ok(())
    }

    fn create(&mut self, cmd: &mut Cmd, id: u32) -> Result<(), Error> {
        self.success(cmd.object(id), &[1, 0, id, 0])
    }

    fn probe(&mut self) -> Result<Report, Error> {
        let loader =
            instance_version(&self.call(Cmd::new(Op::EnumerateInstanceVersion).wide(1), 5)?)?;
        self.create(
            Cmd::new(Op::CreateInstance)
                .wide(1)
                .info(1)
                .words(&[0])
                .wide(0)
                .words(&[0, 0, 0, 0, 0, 0]),
            INSTANCE,
        )?;
        let result = self.adapter(loader);
        if self.gpu.compositor.is_none() && !result.as_ref().is_err_and(|e| e.lost_queue()) {
            self.call(Cmd::new(Op::DestroyInstance).wide(INSTANCE).wide(0), 1)?;
        }
        result
    }

    fn adapter(&mut self, loader: u32) -> Result<Report, Error> {
        let devices = self.call(
            Cmd::new(Op::EnumeratePhysicalDevices)
                .wide(INSTANCE)
                .wide(1)
                .words(&[1])
                .wide(1)
                .wide(PHYSICAL),
            9,
        )?;
        match devices.as_slice() {
            [2, 0 | 5, 1, 0, 1, 1, 0, PHYSICAL, 0] => {}
            [2, 0, 1, 0, 0, ..] => return Err(Error::Unsupported),
            [2, result, ..] if (*result as i32) < 0 => return Err(Error::Vulkan(*result as i32)),
            _ => return Err(Error::Protocol),
        }
        let mut report = properties(
            &self.call(
                Cmd::new(Op::GetPhysicalDeviceProperties)
                    .wide(PHYSICAL)
                    .wide(1),
                74,
            )?,
            loader,
        )?;
        report.family = graphics_queue(
            &self.call(
                Cmd::new(Op::GetPhysicalDeviceQueueFamilyProperties)
                    .wide(PHYSICAL)
                    .wide(1)
                    .words(&[FAMILIES])
                    .wide(FAMILIES),
                6 + 6 * FAMILIES as usize,
            )?,
        )?;
        self.create(
            Cmd::new(Op::CreateDevice)
                .wide(PHYSICAL)
                .wide(1)
                .info(3)
                .words(&[0, 1])
                .wide(1)
                .info(2)
                .words(&[0, report.family, 1])
                .wide(1)
                .words(&[1.0f32.to_bits()])
                .words(&[0, 0, 0, 0, 0, 0])
                .wide(0),
            DEVICE,
        )?;
        let result = self.device(report);
        if self.gpu.compositor.is_none() && !result.as_ref().is_err_and(|e| e.lost_queue()) {
            self.call(Cmd::new(Op::DestroyDevice).wide(DEVICE).wide(0), 1)?;
        }
        result
    }

    fn device(&mut self, report: Report) -> Result<Report, Error> {
        let queue = self.call(
            // vkGetDeviceQueue2 with mandatory VkDeviceQueueTimelineInfoMESA.
            // Ring 1 is reserved for this queue, ring 0 retires control writes.
            Cmd::new(Op::GetDeviceQueue2)
                .wide(DEVICE)
                .wide(1)
                .words(&[1_000_145_003])
                .wide(1)
                .info(1_000_384_005)
                .words(&[1, 0, report.family, 0])
                .wide(1)
                .wide(QUEUE),
            5,
        )?;
        if queue != [155, 1, 0, QUEUE, 0] {
            return Err(Error::Protocol);
        }
        self.verify_composition(report.family)?;
        Ok(report)
    }
}

const BUFFER: u32 = 5;
const MEMORY: u32 = 6;
const POOL: u32 = 7;
const CB: u32 = 8;
const FENCE: u32 = 9;
const SHADER: u32 = 10;
const SET_LAYOUT: u32 = 11;
const DESCRIPTORS: u32 = 12;
const SET: u32 = 13;
const LAYOUT: u32 = 14;
const PIPELINE: u32 = 15;
const COMPUTE: u32 = 32;
const UNIFORM: u32 = 6;
const STORAGE: u32 = 7;
const PIXELS: u32 = 256 * 256;
const PLANE: u32 = PIXELS * 4;
const STORAGE_BYTES: u32 = PLANE * 3 + 4096;

// One pure blue background and one pure red foreground per opacity pair.
// This is independent of the SDK reference implementation.
fn reference(i: u32) -> u32 {
    let base = i >> 8;
    let top = i & 255;
    let red = top * 255;
    let blue = base * (255 - top);
    let a = red + blue;
    if a == 0 {
        return 0;
    }
    let channel = |w: u32| (w * 255 + a / 2) / a;
    ((a + 127) / 255) << 24 | channel(blue) << 16 | channel(red)
}

impl Session<'_> {
    fn bindings(&mut self) -> Result<(), Error> {
        let mut layout = Cmd::new(Op::CreateDescriptorSetLayout);
        layout.wide(DEVICE).wide(1).info(32).words(&[0, 4]).wide(4);
        let mut writes = Cmd::new(Op::UpdateDescriptorSets);
        writes.wide(DEVICE).words(&[4]).wide(4);
        for i in 0..4 {
            let (ty, bytes) = if i == 3 {
                (UNIFORM, 32)
            } else {
                (STORAGE, self.storage.size(i as usize))
            };
            layout.words(&[i, ty, 1, COMPUTE]).wide(0);
            writes
                .info(35)
                .wide(SET)
                .words(&[i, 0, 1, ty])
                .wide(0)
                .wide(1)
                .wide(BUFFER)
                .wide(self.storage.offset(i as usize))
                .wide(bytes)
                .wide(0);
        }
        self.create(&mut layout, SET_LAYOUT)?;
        self.create(
            Cmd::new(Op::CreateDescriptorPool)
                .wide(DEVICE)
                .wide(1)
                .info(33)
                .words(&[0, 1, 2])
                .wide(2)
                .words(&[STORAGE, 3, UNIFORM, 1]),
            DESCRIPTORS,
        )?;
        self.success(
            Cmd::new(Op::AllocateDescriptorSets)
                .wide(DEVICE)
                .wide(1)
                .info(34)
                .wide(DESCRIPTORS)
                .words(&[1])
                .wide(1)
                .wide(SET_LAYOUT)
                .wide(1)
                .wide(SET),
            &[1, 0, SET, 0],
        )?;
        self.call(writes.words(&[0, 0, 0]), 1)?;
        self.create(
            Cmd::new(Op::CreatePipelineLayout)
                .wide(DEVICE)
                .wide(1)
                .info(30)
                .words(&[0, 1])
                .wide(1)
                .wide(SET_LAYOUT)
                .words(&[1, 1, 0, COMPUTE, 0, 4]),
            LAYOUT,
        )?;
        Ok(())
    }

    fn pipeline(&mut self) -> Result<(), Error> {
        let mut shader = Cmd::new(Op::CreateShaderModule);
        let size = self.shader.len() as u32;
        shader
            .wide(DEVICE)
            .wide(1)
            .info(16)
            .words(&[0])
            .wide(size)
            .wide(size / 4);
        shader.0.extend(
            self.shader
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap())),
        );
        self.create(&mut shader, SHADER)?;
        self.success(
            Cmd::new(Op::CreateComputePipelines)
                .wide(DEVICE)
                .wide(0)
                .words(&[1])
                .wide(1)
                .info(29)
                .words(&[0])
                .info(18)
                .words(&[0, COMPUTE])
                .wide(SHADER)
                .wide(8)
                .words(&[u32::from_le_bytes(*b"comp"), u32::from_le_bytes(*b"ose\0")])
                .wide(0)
                .wide(LAYOUT)
                .wide(0)
                .words(&[u32::MAX])
                .wide(0)
                .wide(1)
                .wide(PIPELINE),
            &[1, 0, PIPELINE, 0],
        )?;
        self.destroy(Op::DestroyShaderModule, SHADER)?;
        Ok(())
    }

    fn dispatch(&mut self, x: u32, y: u32) -> Result<(), Error> {
        self.success(
            Cmd::new(Op::BeginCommandBuffer)
                .wide(CB)
                .wide(1)
                .info(42)
                .words(&[1])
                .wide(0),
            &[],
        )?;
        self.call(
            Cmd::new(Op::CmdBindPipeline)
                .wide(CB)
                .words(&[1])
                .wide(PIPELINE),
            1,
        )?;
        self.call(
            Cmd::new(Op::CmdBindDescriptorSets)
                .wide(CB)
                .words(&[1])
                .wide(LAYOUT)
                .words(&[0, 1])
                .wide(1)
                .wide(SET)
                .words(&[0, 0, 0]),
            1,
        )?;
        self.call(Cmd::new(Op::CmdDispatch).wide(CB).words(&[x, y, 1]), 1)?;
        // COMPUTE_SHADER -> HOST, SHADER_WRITE -> HOST_READ.
        self.call(
            Cmd::new(Op::CmdPipelineBarrier)
                .wide(CB)
                .words(&[0x800, 0x4000, 0, 1])
                .wide(1)
                .info(46)
                .words(&[0x40, 0x2000, 0, 0, 0, 0, 0, 0]),
            1,
        )?;
        self.submit()
    }

    fn validate_shader(&mut self) -> Result<(), Error> {
        let ptr = (self.start + REPLY_BYTES as u64) as *mut u32;
        let pixels = PIXELS as usize;
        let offset = |plane| self.storage.offset(plane) as usize / 4;
        let (source, result, params) = (offset(1), offset(2), offset(3));
        for i in 0..pixels {
            // SAFETY: the exclusive coherent buffer contains three bounded
            // planes and a separate 4 KiB page for the uniform.
            unsafe {
                core::ptr::write_volatile(ptr.add(i), (i as u32 >> 8) << 24 | 0xff0000);
                core::ptr::write_volatile(ptr.add(source + i), (i as u32) << 24 | 0xff);
                core::ptr::write_volatile(ptr.add(result + i), 0x61234789);
            }
        }
        let uniform = [256, 256, 0, 0, 256, 256, 0, 0];
        for (i, word) in uniform.into_iter().enumerate() {
            // SAFETY: this writes 32 bytes of the uniform page.
            unsafe { core::ptr::write_volatile(ptr.add(params + i), word) };
        }
        fence(Ordering::SeqCst);
        self.dispatch(32, 32)?;
        fence(Ordering::SeqCst);
        for i in 0..pixels {
            // SAFETY: the output is host coherent and both the visibility
            // barrier and the queue fence completed.
            let actual = unsafe { core::ptr::read_volatile(ptr.add(result + i)) };
            if actual != reference(i as u32) {
                return Err(Error::Readback(i as u32, actual));
            }
        }
        Ok(())
    }
}

const WINDOW_BYTES: u64 = REPLY_BYTES as u64 + STORAGE_BYTES as u64;

fn submission(fence: u32) -> Cmd {
    let mut cmd = Cmd::new(Op::QueueSubmit);
    cmd.wide(QUEUE)
        .words(&[1])
        .wide(1)
        .info(4)
        .words(&[0, 0, 0, 0, 0, 1, 1, 0])
        .wide(CB)
        .words(&[0, 0, 0])
        .wide(fence);
    cmd
}

fn wait_for_submission(timeout_ns: u32) -> Cmd {
    let mut wait = Cmd::new(Op::WaitForFences);
    wait.wide(DEVICE)
        .words(&[1])
        .wide(1)
        .wide(FENCE)
        .words(&[1])
        .wide(timeout_ns);
    wait
}

fn coherent_type(reply: &[u32], allowed: u32) -> Result<u32, Error> {
    let &[8, 1, 0, n, 32, 0, ref types @ ..] = reply else {
        return Err(Error::Protocol);
    };
    if n > 32 || types.len() < n as usize * 2 {
        return Err(Error::Protocol);
    }
    // HOST_VISIBLE | HOST_COHERENT. Prefer HOST_CACHED for CPU readback.
    (0..n)
        .filter(|i| allowed & (1 << i) != 0 && types[*i as usize * 2] & 6 == 6)
        .max_by_key(|i| types[*i as usize * 2] & 8)
        .ok_or(Error::Unsupported)
}

impl Session<'_> {
    fn buffer(&mut self) -> Result<(), Error> {
        // INDIRECT_BUFFER | TRANSFER_DST | STORAGE_BUFFER | UNIFORM_BUFFER. Concurrent sharing
        // is unnecessary as all work belongs to one graphics queue.
        self.create(
            Cmd::new(Op::CreateBuffer)
                .wide(DEVICE)
                .wide(1)
                .info(12)
                .words(&[0])
                .wide(self.storage.bytes())
                .words(&[0x132, 0, 0, 0, 0]),
            BUFFER,
        )?;
        let req = self.call(
            Cmd::new(Op::GetBufferMemoryRequirements)
                .wide(DEVICE)
                .wide(BUFFER)
                .wide(1),
            8,
        )?;
        let &[30, 1, 0, size, 0, align, 0, bits] = req.as_slice() else {
            return Err(Error::Protocol);
        };
        if size != self.storage.bytes() || !align.is_power_of_two() {
            return Err(Error::Unsupported);
        }
        let props = self.call(
            Cmd::new(Op::GetPhysicalDeviceMemoryProperties)
                .wide(PHYSICAL)
                .wide(1)
                .wide(32)
                .wide(16),
            70,
        )?;
        let index = coherent_type(&props, bits)?;
        self.create(
            Cmd::new(Op::AllocateMemory)
                .wide(DEVICE)
                .wide(1)
                .info(5)
                .wide(size)
                .words(&[index]),
            MEMORY,
        )?;
        self.success(
            Cmd::new(Op::BindBufferMemory)
                .wide(DEVICE)
                .wide(BUFFER)
                .wide(MEMORY)
                .wide(0),
            &[],
        )?;
        Ok(())
    }

    fn control(&mut self, family: u32) -> Result<(), Error> {
        self.create(
            Cmd::new(Op::CreateFence)
                .wide(DEVICE)
                .wide(1)
                .info(8)
                .words(&[0]),
            FENCE,
        )?;
        self.create(
            Cmd::new(Op::CreateCommandPool)
                .wide(DEVICE)
                .wide(1)
                .info(39)
                .words(&[2, family]),
            POOL,
        )?;
        self.success(
            Cmd::new(Op::AllocateCommandBuffers)
                .wide(DEVICE)
                .wide(1)
                .info(40)
                .wide(POOL)
                .words(&[0, 1])
                .wide(1)
                .wide(CB),
            &[1, 0, CB, 0],
        )?;
        Ok(())
    }

    fn submit(&mut self) -> Result<(), Error> {
        self.success(Cmd::new(Op::EndCommandBuffer).wide(CB), &[])?;
        self.success(&submission(FENCE), &[])?;
        // Only the initial, tiny conformance probe must complete before
        // device selection. A desktop frame has a non-blocking path below.
        for _ in 0..2 {
            if self.completed(500_000_000)? {
                return Ok(());
            }
        }
        Err(Error::Vulkan(2))
    }

    fn completed(&mut self, timeout_ns: u32) -> Result<bool, Error> {
        match self.success(&wait_for_submission(timeout_ns), &[]) {
            Ok(()) => Ok(true),
            Err(Error::Vulkan(2)) => Ok(false), // VK_TIMEOUT on this wait only.
            Err(error) => Err(error),
        }
    }

    fn destroy(&mut self, op: Op, id: u32) -> Result<(), Error> {
        self.call(Cmd::new(op).wide(DEVICE).wide(id).wide(0), 1)?;
        Ok(())
    }

    fn release_layout(&mut self) -> Result<(), Error> {
        self.destroy(Op::DestroyCommandPool, POOL)?;
        self.destroy(Op::DestroyPipelineLayout, LAYOUT)?;
        self.destroy(Op::DestroyDescriptorPool, DESCRIPTORS)?;
        self.destroy(Op::DestroyDescriptorSetLayout, SET_LAYOUT)?;
        self.destroy(Op::DestroyFence, FENCE)
    }

    fn verify_composition(&mut self, family: u32) -> Result<(), Error> {
        self.buffer()?;
        let res = self.gpu.next_res;
        self.gpu.next_res += 1;
        self.gpu.expect_ok(request(
            CREATE_BLOB,
            CTX,
            &[
                res,
                HOST_3D,
                MAPPABLE,
                0,
                MEMORY,
                0,
                self.storage.bytes(),
                0,
            ],
        ))?;
        let mut mapped = false;
        let result = (|| {
            let reply = self
                .gpu
                .call(request(MAP_BLOB, 0, &[res, 0, REPLY_BYTES, 0]), 32)?;
            if VirtioGpu::resp_type(&reply) != MAP_INFO {
                return Err(Error::Aperture);
            }
            mapped = true;
            self.control(family)?;
            self.bindings()?;
            self.pipeline()?;
            self.validate_shader()?;
            self.destroy(Op::DestroyPipeline, PIPELINE)?;
            if let Some(display) = self.display {
                self.shader = display.shader;
                self.pipeline()?;
                self.gpu.compositor = Some(Resident {
                    start: self.start,
                    blob: self.blob,
                    memory_blob: res,
                    storage: self.storage,
                    recorded: Vec::new(),
                    pending: false,
                });
                return Ok(());
            }
            self.release_layout()
        })();
        if self.gpu.compositor.is_some() || result.is_err_and(Error::lost_queue) {
            return result;
        }
        if mapped {
            self.gpu.expect_ok(request(UNMAP_BLOB, 0, &[res, 0]))?;
        }
        self.gpu.resource_unref(res)?;
        if result.is_ok() {
            self.destroy(Op::DestroyBuffer, BUFFER)?;
            self.destroy(Op::FreeMemory, MEMORY)?;
        }
        result
    }
}

impl VirtioGpu {
    /// Create and validate a device and graphics queue in a separate Venus context,
    /// optionally retaining the device for the desktop after exact validation.
    ///
    /// # Safety
    /// Only trusted shaders compiled by the kernel build may be supplied.
    /// The caller must have exclusive device access. Its page verifier must
    /// accept only writable, identity-mapped PCI memory in the active kernel
    /// address space. With a display program the mapping must remain valid
    /// for the lifetime of the adapter, otherwise until the query returns.
    pub unsafe fn query_venus(
        &mut self,
        size: u32,
        shader: &'static [u8],
        display: Option<DisplayProgram>,
        mapped: impl Fn(u64, u64) -> bool,
    ) -> Result<Report, Error> {
        let valid = |s: &[u8]| {
            (20..=64 * 1024).contains(&s.len())
                && s.len() % 4 == 0
                && s.starts_with(&0x07230203u32.to_le_bytes())
        };
        if self.compositor.is_some() || !valid(shader) || display.is_some_and(|p| !valid(p.shader))
        {
            return Err(Error::Unsupported);
        }
        let required = VIRTIO_GPU_F_RESOURCE_BLOB | VIRTIO_GPU_F_CONTEXT_INIT;
        if self.accepted & required != required || !(20..=4096).contains(&size) || size % 4 != 0 {
            return Err(Error::Unsupported);
        }
        let region = self.pci.shared.ok_or(Error::Aperture)?;
        if region.id != 1
            || region.size < WINDOW_BYTES
            || region.start % 4096 != 0
            || !mapped(region.start, WINDOW_BYTES)
        {
            return Err(Error::Aperture);
        }
        let mut storage = Storage::SMALL;
        let display = if let Some(program) = display {
            let large = Storage::display(program.sizes)?;
            let bytes = u64::from(large.bytes()) + u64::from(REPLY_BYTES);
            if bytes <= region.size && mapped(region.start, bytes) {
                storage = large;
                Some(program)
            } else {
                None
            }
        } else {
            None
        };
        let response = self.call(
            request(GET_CAPSET, 0, &[VIRTIO_GPU_CAPSET_VENUS, 0]),
            24 + size as usize,
        )?;
        if Self::resp_type(&response) != CAPSET {
            return Err(Error::Protocol);
        }
        decode_capset(&response[24..])?;
        self.context(CTX, "orbita-venus", VIRTIO_GPU_CAPSET_VENUS)?;
        let res = self.next_res;
        self.next_res += 1;
        let mut created = false;
        let mut mapped_page = false;
        let result = (|| {
            self.expect_ok(request(
                CREATE_BLOB,
                CTX,
                &[res, HOST_3D, MAPPABLE, 0, 0, 0, REPLY_BYTES, 0],
            ))?;
            created = true;
            let info = self.call(request(MAP_BLOB, 0, &[res, 0, 0, 0]), 32)?;
            if Self::resp_type(&info) != MAP_INFO {
                return Err(Error::Aperture);
            }
            mapped_page = true;
            Session {
                gpu: self,
                blob: res,
                start: region.start,
                shader,
                storage,
                display,
            }
            .probe()
        })();
        if self.compositor.is_some() || result.as_ref().is_err_and(|e| e.lost_queue()) {
            return result;
        }
        if mapped_page {
            self.expect_ok(request(UNMAP_BLOB, 0, &[res, 0]))?;
        }
        self.expect_ok(request(DESTROY, CTX, &[]))?;
        if created {
            self.resource_unref(res)?;
        }
        result
    }

    fn venus_command(&mut self, words: &[u32]) -> Result<(), Error> {
        self.venus_fence(words, 0)
    }

    fn venus_fence(&mut self, words: &[u32], ring: u8) -> Result<(), Error> {
        let mut req = Vec::with_capacity(32 + words.len() * 4);
        let id = self.fence;
        self.fence += 1;
        // INFO_RING_IDX with ring 0 retires once the host has consumed
        // the stream. A GPU queue fence is a different operation.
        hdr(
            &mut req,
            super::CMD_SUBMIT_3D,
            super::FLAG_FENCE | 2,
            id,
            CTX,
        );
        req[20] = ring;
        put(&mut req, &[(words.len() * 4) as u32, 0]);
        put(&mut req, words);
        let response = self.call(req, 24)?;
        let status = Self::resp_type(&response);
        if status != super::RESP_OK_NODATA {
            return Err(Error::Queue(GpuError::Device(status)));
        }
        if response[4] & 1 == 0 || response[8..16] != id.to_le_bytes() {
            return Err(Error::Protocol);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialization_uses_wide_handles_and_structure_tags() {
        let mut cmd = Cmd::new(Op::GetDeviceQueue2);
        cmd.wide(3)
            .wide(1)
            .words(&[1_000_145_003])
            .wide(1)
            .info(1_000_384_005)
            .words(&[1, 0, 2, 0])
            .wide(1)
            .wide(4);
        assert_eq!(
            cmd.0,
            [
                155,
                1,
                3,
                0,
                1,
                0,
                1_000_145_003,
                1,
                0,
                1_000_384_005,
                0,
                0,
                1,
                0,
                2,
                0,
                1,
                0,
                4,
                0
            ]
        );
        let mut buf = Cmd::new(Op::CreateBuffer);
        buf.wide(3)
            .wide(1)
            .info(12)
            .words(&[0])
            .wide(4096)
            .words(&[0x132, 0, 0, 0, 0])
            .object(5);
        assert_eq!(
            buf.0,
            [
                50, 1, 3, 0, 1, 0, 12, 0, 0, 0, 4096, 0, 0x132, 0, 0, 0, 0, 0, 0, 1, 0, 5, 0
            ]
        );
    }

    #[test]
    fn device_name_and_version_are_bounded_and_safe_for_logs() {
        let mut reply = [0; 74];
        reply[..10].copy_from_slice(&[6, 1, 0, 0x403131, 1, 0x10005, 0, 4, 256, 0]);
        reply[10] = u32::from_le_bytes(*b"cpu\0");
        let device = properties(&reply, 0x403135).unwrap();
        assert_eq!(device.name, "cpu");
        assert_eq!(device.kind, 4);
        assert_eq!(device.api, 0x403131);
        for n in 0..reply.len() {
            assert!(properties(&reply[..n], 0).is_err());
        }
        for word in [0, 0xff, 0x1b, 10] {
            reply[10] = word;
            assert_eq!(properties(&reply, 0), Err(Error::Protocol));
        }
        reply[10..].fill(0x61616161);
        assert_eq!(properties(&reply, 0), Err(Error::Protocol));
    }

    #[test]
    fn queue_and_memory_selection_respect_capacity_and_binding_mask() {
        let mut reply = [7, 1, 0, 2, 2, 0, 1, 2, 0, 1, 1, 1, 3, 1, 0, 1, 1, 1];
        assert_eq!(graphics_queue(&reply), Ok(1));
        reply[13] = 0;
        assert_eq!(graphics_queue(&reply), Err(Error::Unsupported));
        reply[4] = 1;
        assert_eq!(graphics_queue(&reply), Err(Error::Protocol));
        let mut memory = [8, 1, 0, 3, 32, 0, 2, 0, 6, 0, 14, 0];
        assert_eq!(coherent_type(&memory, 7), Ok(2));
        assert_eq!(coherent_type(&memory, 3), Ok(1));
        assert_eq!(coherent_type(&memory, 1), Err(Error::Unsupported));
        assert_eq!(coherent_type(&memory[..10], 7), Err(Error::Protocol));
        memory[3] = u32::MAX;
        assert_eq!(coherent_type(&memory, 7), Err(Error::Protocol));
    }

    #[test]
    fn reference_covers_transparent_and_premultiplied_cases() {
        assert_eq!(reference(0), 0);
        assert_eq!(reference(0x00ff), 0xff0000ff);
        assert_eq!(reference(0xff00), 0xffff0000);
        assert_eq!(reference(0x8080), 0xc05500aa);
        assert_eq!(PLANE % 256, 0);
        assert!(PLANE * 3 + 32 <= STORAGE_BYTES);
    }

    #[test]
    fn validates_venus_capabilities_independently_from_virtio_features() {
        let mut payload = [0u8; 160];
        let words = [1u32, 0x40310d, 1, 2, 1];
        for (dst, word) in payload.chunks_exact_mut(4).zip(words) {
            dst.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(decode_capset(&payload), Ok(()));
        for i in 0..20 {
            assert!(decode_capset(&payload[..i]).is_err());
        }
        for i in [0, 6, 8, 12, 16, 156] {
            let mut invalid = payload;
            invalid[i] = if i == 156 { 1 } else { 0 };
            assert!(decode_capset(&invalid).is_err());
        }
    }

    #[test]
    fn blob_and_reply_fields_are_word_aligned() {
        let req = request(
            CREATE_BLOB,
            CTX,
            &[3, HOST_3D, MAPPABLE, 0, 0, 0, REPLY_BYTES, 0],
        );
        assert_eq!(req.len(), 56);
        assert_eq!(&req[16..20], &2u32.to_le_bytes());
        assert_eq!(&req[48..], &4096u64.to_le_bytes());
        assert_eq!(set_reply(3), [178, 0, 1, 0, 3, 0, 0, 4096, 0]);
        let reply = [137, 0, 1, 0, 0x40310d];
        assert_eq!(instance_version(&reply), Ok(0x40310d));
        for n in 0..5 {
            assert_eq!(instance_version(&reply[..n]), Err(Error::Protocol));
        }
        assert_eq!(instance_version(&[137, 0, 0, 0, 0]), Err(Error::Protocol));
        assert_eq!(
            instance_version(&[137, u32::MAX, 1, 0, 0]),
            Err(Error::Vulkan(-1))
        );
    }
}
