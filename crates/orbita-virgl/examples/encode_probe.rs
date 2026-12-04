//! Measures warm CPU packing only, using a deterministic desktop and mock GPU.

use orbita_ui::{Desktop, FrameInput, apps::AppKind, system::DemoSystem};
use orbita_virgl::{GpuDevice, GpuRenderer, ResourceDesc};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

struct CountingAlloc;
static CALLS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: forward the global allocator contract unchanged.
        unsafe { System.alloc(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: forward the allocated block and requested size unchanged.
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: this is the same allocator that created the block.
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

#[derive(Default)]
struct ProbeGpu {
    next: u32,
    digest: Option<u64>,
    words: usize,
}

impl GpuDevice for ProbeGpu {
    fn create_resource(&mut self, _: ResourceDesc) -> Result<u32, String> {
        self.next += 1;
        Ok(self.next)
    }
    fn destroy_resource(&mut self, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn attach_backing(&mut self, _: u32, _: u64, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn upload(
        &mut self,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: u64,
        _: u32,
    ) -> Result<(), String> {
        Ok(())
    }
    fn submit(&mut self, words: &[u32]) -> Result<(), String> {
        self.words = words.len();
        if let Some(hash) = &mut self.digest {
            for &word in words {
                *hash = (*hash ^ u64::from(word)).wrapping_mul(0x100_0000_01b3);
            }
        }
        std::hint::black_box(words);
        Ok(())
    }
    fn set_scanout(&mut self, _: u32, _: u32, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn present(&mut self, _: u32, _: u32, _: u32) -> Result<(), String> {
        Ok(())
    }
    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// Reports warm p50/p95, allocation calls, batch geometry and a separate digest.
/// The digest is computed on another frame and excluded from the timing.
fn main() {
    const N: usize = 600;
    let mut desktop = Desktop::new(DemoSystem::boxed());
    desktop.open(AppKind::Terminal, None);
    desktop.open(AppKind::Files, None);
    let mut input = FrameInput {
        width: 1280,
        height: 720,
        scale: 1.0,
        time: 1.0,
        ..Default::default()
    };
    let mut gpu = ProbeGpu::default();
    let mut renderer = GpuRenderer::new(
        &mut gpu,
        input.width,
        input.height,
        &desktop.ui.p.fonts.atlas,
    )
    .unwrap();
    for t in [1.0, 4.0, 5.0] {
        input.time = t;
        desktop.frame(&input);
        let frame = desktop.ui.p.frame().clone();
        renderer
            .render(&mut gpu, &frame, &mut desktop.ui.p.fonts.atlas)
            .unwrap();
    }
    let frame = desktop.ui.p.frame().clone();
    let mut elapsed = [0u128; N];
    CALLS.store(0, Ordering::Relaxed);
    for sample in &mut elapsed {
        let start = Instant::now();
        renderer
            .render(&mut gpu, &frame, &mut desktop.ui.p.fonts.atlas)
            .unwrap();
        *sample = start.elapsed().as_nanos();
    }
    let calls = CALLS.load(Ordering::Relaxed);
    elapsed.sort_unstable();
    gpu.digest = Some(0xcbf2_9ce4_8422_2325);
    renderer
        .render(&mut gpu, &frame, &mut desktop.ui.p.fonts.atlas)
        .unwrap();
    println!(
        "frames={N} p50_ns={} p95_ns={} alloc_calls={calls} instances={} captures={} vertex_bytes={} words={} digest={:016x}",
        elapsed[(N - 1) / 2],
        elapsed[N * 95 / 100 - 1],
        renderer.stats.instances,
        renderer.stats.captures,
        renderer.stats.vertex_bytes,
        gpu.words,
        gpu.digest.unwrap()
    );
}
