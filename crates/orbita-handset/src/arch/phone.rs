use super::{
    HEAP, bus,
    input::Input,
    network::{self, Link},
    preferences::Preferences,
    radio::Radio,
    screen::Screen,
    services::Services,
    storage::Storage,
    time::{self, Clock, ticks},
};
use alloc::{boxed::Box, format, string::String, vec::Vec};
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
use orbita_handset::board::Board;
use orbita_shell::NoopShellHost;
use orbita_ui::{
    Desktop, FrameInput,
    shell::{APP_RESOURCES, SHELL_RESOURCES},
    system::{ShellPort, SysInfo},
};
use virtio_drivers::transport::{DeviceType, Transport};

fn shell(board: Board, storage: &mut Option<Storage>) -> ShellPort {
    let mut volume = MemoryVolume::new(
        VolumeId(0x0b17_a641),
        BlockSize(4096),
        storage.as_ref().map_or(8192, Storage::blocks).min(32_768),
        FsCapabilities {
            block_size: BlockSize(4096),
            features: &[],
        },
    );
    for path in [
        "/etc",
        "/system/apps",
        "/home/user/Проекты",
        "/home/user/Документы",
        "/home/user/Загрузки",
        "/home/user/Изображения",
        "/tmp",
        "/var/log",
    ] {
        volume.create_dir_all(path).expect("phone workspace");
    }
    for (path, content) in SHELL_RESOURCES
        .into_iter()
        .chain(APP_RESOURCES.iter().copied())
    {
        if let Some((dir, _)) = path.rsplit_once('/') {
            volume.create_dir_all(dir).expect("resource directory");
        }
        volume
            .create_file_path(path, content.as_bytes())
            .expect("packaged resource");
    }
    if let Some(d) = storage {
        d.restore(&mut volume);
    }
    let info = SysInfo {
        os: String::from("Orbita OS 0.1.0"),
        machine: String::from("ARM64 · QEMU virt"),
        cpus: 1,
        memory: format!("{} МиБ", board.ram >> 20),
        gpu: String::from("VirtIO GPU · MMIO"),
        renderer: String::from("CPU · ARM64"),
        hostname: String::from("orbita-phone"),
    };
    let mut port = ShellPort::new(volume, Box::new(NoopShellHost), info, None);
    if board.clock {
        port.set_clock(time::wall);
    }
    port.env.set_cwd("/home/user");
    port
}

pub fn start(board: Board) -> ! {
    let timer = Clock::init(board.timer);
    let mut screen = None;
    let mut storage = None;
    let mut net = None;
    let mut radio = None;
    let mut inputs = Vec::new();
    // SAFETY: The boot CPU is the only owner of every virtio-mmio slot.
    for port in unsafe { bus::probe(board) } {
        match port.device_type() {
            DeviceType::GPU if screen.is_none() => screen = Some(Screen::new(port).expect("GPU")),
            DeviceType::Input if inputs.len() < 4 => inputs.push(Input::new(port).expect("input")),
            DeviceType::Block if storage.is_none() => storage = Storage::mount(port),
            DeviceType::EntropySource => network::init_rng(port),
            DeviceType::Network if net.is_none() => net = Link::new(port, board.clock),
            DeviceType::Console if radio.is_none() => radio = Radio::new(port),
            other => log!("unused virtio {other:?}"),
        }
    }
    let mut screen = screen.expect("no virtio-gpu");
    let panel = screen.panel;
    let mut frame = FrameInput {
        width: panel.width,
        height: panel.height,
        scale: panel.scale(),
        ..Default::default()
    };
    let local = shell(board, &mut storage);
    let mut desktop = Desktop::new(Box::new(Services {
        local,
        storage,
        net,
        radio,
    }));
    Preferences::restore(&mut desktop);
    desktop.enable_phone();
    desktop.prepare_initial_background();
    log!("Orbita Phone ARM64 compositor");
    let mut prefs = Preferences::capture(&desktop);
    let mut next = 0;
    let mut active = 0;
    let mut samples = 0;
    let mut epoch = ticks();
    let mut start = None;
    let mut first = true;
    let mut center = false;
    loop {
        let mut event = false;
        for input in &mut inputs {
            event |= input.poll(&mut desktop, &mut frame);
        }
        let now = ticks();
        let uptime = timer.seconds(now - *start.get_or_insert(now));
        if !event && now < next {
            desktop.sys.devices((uptime * 1000.) as u64);
            timer.idle(next.min(now + timer.hz / 125));
            continue;
        }
        frame.time = uptime;
        desktop.frame_without_cursor(&frame);
        if frame.buttons.0 == 0 {
            prefs.save(&mut desktop);
        }
        let prepared = ticks();
        let damage = screen.draw(&desktop).expect("virtio-gpu transfer");
        let rendered = ticks();
        frame.cpu_ms = (timer.seconds(prepared - now) * 1000.) as f32;
        frame.gpu_ms = (timer.seconds(rendered - prepared) * 1000.) as f32;
        if damage > 0 {
            samples += 1;
        }
        if rendered - epoch >= timer.hz {
            frame.fps = samples as f32 / timer.seconds(rendered - epoch) as f32;
            epoch = rendered;
            samples = 0;
        }
        if first && damage > 0 {
            log!(
                "ARM64 first frame {}x{} free={} MiB",
                panel.width,
                panel.height,
                HEAP.stats().free_bytes >> 20
            );
            first = false;
        }
        if desktop.center_open != center {
            center = desktop.center_open;
            log!("ARM64 panel visible={center}");
        }
        if event || desktop.animating() || frame.buttons.0 != 0 {
            active = now + timer.hz / 2;
        }
        next = now + timer.hz / if now < active { 60 } else { 10 };
        if frame.buttons.0 == 0 {
            frame.mouse = None;
        }
        frame.text.clear();
        frame.keys.clear();
        frame.wheel = Default::default();
    }
}
