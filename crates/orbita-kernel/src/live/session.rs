//! The only writable attachment available to Live. Never scan SATA/NVMe or
//! open an arbitrary FAT volume when the firmware identity is unavailable.
#[cfg(feature = "live-telegram")]
pub(crate) mod source;
#[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
pub(crate) mod readonly;

use crate::usb;
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_fs::{
    MemoryVolume, Profile,
    portable::{Device, Store},
};
use orbita_hw::usb_storage::{BootDevice, Bulk, Disk};
use orbita_std::{String, format, println};
use orbita_ui::shell::{Desktop, Notice, Settings, Status};
use spin::Mutex;

type Result<T> = core::result::Result<T, &'static str>;
struct Identity {
    boot: BootDevice,
    header: [u8; 512],
}
static ID: Mutex<Option<Identity>> = Mutex::new(None);
static STATE: Mutex<Option<String>> = Mutex::new(None);
static WRITABLE: AtomicBool = AtomicBool::new(false);
static SYNC: AtomicBool = AtomicBool::new(false);
static EJECT: AtomicBool = AtomicBool::new(false);

/// Copy the firmware path and deployment marker before ExitBootServices.
/// No firmware handles, file allocations, or runtime callbacks survive.
pub(crate) fn identify() {
    // Strict mode must not even read the portable profile marker.
    if cfg!(feature = "live-usb-ram-only") {
        println!("usb: RAM-only build, portable profile disabled");
        return;
    }
    // This separate source profile admits only protected boot media.
    // Never obtain a writable identity, even if the read-only probe fails.
    #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
    {
        readonly::identify();
        return;
    }
    #[cfg(not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files")))]
    match boot_device() {
        Ok(id) => {
            println!(
                "usb: UEFI PCI {}.{} port={} partition={} sectors={}",
                id.boot.pci.0, id.boot.pci.1, id.boot.port, id.boot.first, id.boot.sectors
            );
            *ID.lock() = Some(id);
        }
        Err(e) => println!("usb: RAM fallback ({e})"),
    }
}

// Boot-time only. The optional application also works on write-protected
// media. Only the persistent profile needs a writable filesystem and marker.
fn boot_partition(writable: bool) -> Result<(BootDevice, uefi::boot::OpenProtocolParams)> {
    use uefi::boot::{self, OpenProtocolAttributes as Attr, OpenProtocolParams};
    use uefi::proto::{device_path::DevicePath, loaded_image::LoadedImage, media::block::BlockIO};
    let agent = boot::image_handle();
    let image = boot::open_protocol_exclusive::<LoadedImage>(agent).map_err(|_| "loaded image")?;
    let handle = image.device().ok_or("no boot device")?;
    let params = OpenProtocolParams {
        handle,
        agent,
        controller: None,
    };
    // SAFETY: boot-time BSP only, references used synchronously. GetProtocol
    // leaves the firmware FAT driver attached to the logical partition.
    let dp = unsafe { boot::open_protocol::<DevicePath>(params, Attr::GetProtocol) }
        .map_err(|_| "no boot path")?;
    let path = dp.as_bytes();
    let boot = BootDevice::parse(path).ok_or("not a direct USB EFI partition")?;
    // SAFETY: read-only block metadata on the same verified device handle.
    let io = unsafe { boot::open_protocol::<BlockIO>(params, Attr::GetProtocol) }
        .map_err(|_| "no partition IO")?;
    let m = io.media();
    #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
    if !m.is_read_only() || m.is_removable_media() {
        return Err("USB requires fixed read-only UEFI media");
    }
    if !m.is_media_present()
        || !m.is_logical_partition()
        || (writable && m.is_read_only())
        || m.block_size() != 512
        || m.last_block() != u64::from(boot.sectors) - 1
    {
        return Err("read-only or unsupported boot volume");
    }
    Ok((boot, params))
}

#[cfg(not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files")))]
fn boot_device() -> Result<Identity> {
    use orbita_fs::portable;
    use uefi::boot::{self, OpenProtocolAttributes as Attr};
    use uefi::proto::media::{
        file::{File, FileAttribute, FileMode},
        fs::SimpleFileSystem,
    };
    let (boot, params) = boot_partition(true)?;
    // SAFETY: the application is the only caller while opening this file.
    let mut fs = unsafe { boot::open_protocol::<SimpleFileSystem>(params, Attr::GetProtocol) }
        .map_err(|_| "no boot filesystem")?;
    let mut root = fs.open_volume().map_err(|_| "cannot open boot volume")?;
    let mut file = root
        .open(
            uefi::cstr16!("ORBITA.DAT"),
            FileMode::Read,
            FileAttribute::empty(),
        )
        .map_err(|_| "no ORBITA.DAT")?
        .into_regular_file()
        .ok_or("not a regular file")?;
    let mut header = [0; 512];
    if file.read(&mut header).ok() != Some(512) || !portable::valid_marker(&header) {
        return Err("invalid USB marker");
    }
    Ok(Identity { boot, header })
}

struct Endpoints(usize);
impl Bulk for Endpoints {
    fn send(&mut self, b: &[u8]) -> Result<usize> {
        usb::bulk_out(self.0, b)
    }
    fn recv(&mut self, b: &mut [u8]) -> Result<usize> {
        usb::bulk_in(self.0, b, None)
    }
    fn recv_with_work(&mut self, b: &mut [u8], work: &mut dyn FnMut()) -> Result<usize> {
        usb::bulk_in(self.0, b, Some(work))
    }
    fn start_out(&mut self, cbw: &[u8; 31], data: &[u8]) -> Result<()> {
        usb::start_out(self.0, cbw, data)
    }
    fn poll_status(&mut self, b: &mut [u8; 13]) -> Result<bool> {
        usb::poll_status(self.0, b)
    }
}

#[cfg(feature = "live-telegram")]
impl orbita_hw::usb_storage::ReadBulk for Endpoints {
    fn recv_read<T>(
        &mut self,
        size: usize,
        work: &mut dyn FnMut(),
        finish: impl FnOnce(&[u8], &[u8]) -> T,
    ) -> Result<T> {
        usb::bulk_read(self.0, size, work, finish)
    }
}

struct Stick(
    #[cfg(not(feature = "live-telegram"))] Disk<Endpoints>,
    #[cfg(feature = "live-telegram")] &'static Mutex<Disk<Endpoints>>,
);

impl Stick {
    fn open(boot: BootDevice) -> Result<Self> {
        // Never guess between two storage devices, even if both are Orbita clones.
        if usb::disks() != 1 {
            return Err("ambiguous USB storage");
        }
        // Resolve every firmware bridge from the root. The final slot and
        // function alone can identify an endpoint on an unrelated PCI bus.
        let controller = boot
            .controller(orbita_hw::read_config_u32)
            .ok_or("unverified PCI path")?;
        let (actual, port, interface) = usb::location(0).ok_or("no direct USB storage")?;
        if !boot.matches_storage(controller, actual, port, interface) {
            return Err("boot USB path mismatch");
        }
        println!(
            "usb: opening boot disk root_port={} interface={} bridges={} bdf={:02x}:{:02x}.{}",
            port,
            interface,
            boot.bridge_count(),
            controller.bus,
            controller.device,
            controller.function
        );
        #[cfg(not(feature = "live-telegram"))]
        let disk = Disk::open(Endpoints(0))?;
        #[cfg(feature = "live-telegram")]
        let disk = source::attach(boot)?;
        Ok(Self(disk))
    }

    #[cfg(not(feature = "live-telegram"))]
    fn disk(&mut self) -> &mut Disk<Endpoints> {
        &mut self.0
    }

    #[cfg(feature = "live-telegram")]
    fn disk(&mut self) -> spin::MutexGuard<'_, Disk<Endpoints>> {
        self.0.lock()
    }
}

impl Device for Stick {
    fn sectors(&self) -> u32 {
        #[cfg(not(feature = "live-telegram"))]
        let disk = &self.0;
        #[cfg(feature = "live-telegram")]
        let disk = self.0.lock();
        disk.capacity()
    }
    fn read(&mut self, lba: u32, dst: &mut [u8]) -> Result<()> {
        self.disk().read(lba, dst)
    }
    fn write(&mut self, lba: u32, src: &[u8]) -> Result<()> {
        self.disk().start_write(lba, src)
    }
    fn flush(&mut self) -> Result<()> {
        self.disk().start_flush()
    }
    fn poll_complete(&mut self) -> Result<bool> {
        self.disk().poll_complete()
    }
}

/// Report portable storage state to the shell, optionally request a commit.
pub(crate) fn command(operation: &str) -> Result<String> {
    if operation == "devices" {
        return Ok(usb::devices());
    }
    #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
    if operation == "eject" {
        readonly::eject()?;
        state("USB source retired. RAM only".into());
        return Ok("USB source retired. Reads disabled.".into());
    }
    if operation == "sync" || operation == "eject" {
        if !WRITABLE.load(Ordering::Acquire) {
            return Err("USB profile unavailable, RAM only");
        }
        if operation == "eject" {
            EJECT.store(true, Ordering::Release);
        }
        SYNC.store(true, Ordering::Release);
        *STATE.lock() = Some(format!("USB {operation} pending"));
        if operation == "eject" {
            return Ok("Wait for USB ejected before removing the stick.".into());
        }
        Ok("USB sync requested. Wait for the saved notification or use usb status.".into())
    } else {
        Ok(STATE.lock().clone().unwrap_or_else(|| "RAM only".into()))
    }
}

fn state(s: String) {
    println!("usb: {s}");
    *STATE.lock() = Some(s);
}

pub(crate) struct Session {
    store: Store<Stick>,
    profile: Profile,
    saved: (u64, Settings),
    pending: Option<(u64, Settings)>,
    due: Option<f64>,
    manual: bool,
    blocked: Option<(u64, Settings)>,
    bytes: usize,
    commit_started: f64,
    last_save_ms: f64,
}

impl Session {
    fn open(fs: &mut MemoryVolume, desktop: &mut Desktop) -> Result<Self> {
        // Independent guard: even an unexpected cached identity cannot open
        // a disk or construct a writable Store in the strict profile.
        if cfg!(feature = "live-usb-ram-only") {
            return Err("strict RAM-only build");
        }
        if cfg!(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files")) {
            return Err("protected USB source");
        }
        let id = ID.lock().take().ok_or("missing firmware identity")?;
        let disk = Stick::open(id.boot)?;
        let mut store = Store::mount(disk, id.boot.first, id.boot.sectors, id.header)?;
        let profile = Profile::capture(fs);
        let mut bytes = 0;
        // Keep room for the desktop, allocator fragmentation and the restored
        // namespace. A resource failure must never silently select an older
        // generation that could later overwrite the intact latest state.
        let budget = crate::ALLOCATOR
            .stats()
            .free_bytes
            .saturating_sub(64 * 1024 * 1024);
        let start = crate::gui::now_s();
        if let Some((settings, len)) = store.load_stream(|source| {
            let len = source.remaining();
            if len > budget {
                println!("usb: profile needs {len} bytes, restore budget={budget}");
                return Err("USB state out of memory");
            }
            let settings = profile.restore_bank(fs, source, Settings::from_portable, |reason| {
                println!("usb: rejected profile ({reason})");
            })?;
            Ok(settings.map(|s| (s, len)))
        })? {
            bytes = len;
            desktop.settings = settings;
            crate::appearance::publish(desktop.settings.appearance());
        }
        println!(
            "usb: profile restored bytes={} budget={} load_ms={:.1}",
            bytes,
            budget,
            (crate::gui::now_s() - start) * 1000.
        );
        state(format!(
            "persistent generation={} capacity={} theme={} wallpaper={} cursor={} layout={}",
            store.revision(),
            store.limit(),
            desktop.settings.appearance().theme.key(),
            desktop.settings.wallpaper.key(),
            desktop.settings.cursor_size,
            desktop.settings.keyboard_layout.label()
        ));
        // Record the restored revision before applying any lab upgrade so
        // the ordinary two-bank save also persists the new version marker.
        let saved = (fs.revision(), desktop.settings);
        #[cfg(feature = "test-kit")]
        if store.revision() != 0 {
            // Startup seeding supplied factory files for decoding. Restore
            // replaced the home tree, including its actual lab version.
            match orbita_ui::shell::resources::samples::install(fs) {
                Ok(0) => {}
                Ok(n) => println!("Orbita OS: test-kit updated, new files={n}"),
                Err(err) => println!("Orbita OS: test-kit unavailable {err:?}"),
            }
        }
        WRITABLE.store(true, Ordering::Release);
        Ok(Self {
            store,
            profile,
            saved,
            pending: None,
            due: None,
            manual: false,
            blocked: None,
            bytes,
            commit_started: 0.,
            last_save_ms: 0.,
        })
    }

    pub(crate) fn mount(fs: &mut MemoryVolume, desktop: &mut Desktop) -> Option<Self> {
        match Self::open(fs, desktop) {
            Ok(session) => {
                desktop.notify(Notice::new(
                    "Orbita USB",
                    "Файлы и настройки сохраняются на флешку",
                    Status::Success,
                ));
                Some(session)
            }
            Err(reason) => {
                state(format!("RAM only: {reason}"));
                desktop.notify(Notice::new(
                    "Orbita Live",
                    "Только память. Изменения исчезнут при перезагрузке",
                    Status::Warning,
                ));
                None
            }
        }
    }

    fn save(&mut self, fs: &MemoryVolume, settings: Settings, now: f64) -> Result<bool> {
        if SYNC.swap(false, Ordering::AcqRel) {
            self.manual = true;
        }
        let current = (fs.revision(), settings);
        if !self.manual && self.blocked == Some(current) {
            return Ok(false);
        }
        self.blocked = None;
        if !self.store.busy() {
            if current == self.saved {
                let reverted = self.due.take().is_some();
                if core::mem::take(&mut self.manual) {
                    self.clean();
                    return Ok(true);
                }
                if reverted {
                    self.clean();
                }
                return Ok(false);
            }
            if self.due.is_none() {
                state(format!(
                    "dirty generation={} save pending",
                    self.store.revision()
                ));
            }
            if !self.manual && now < *self.due.get_or_insert(now + 0.45) {
                return Ok(false);
            }
            self.due = None;
            if crate::ALLOCATOR.stats().free_bytes < 8 * 1024 * 1024 {
                return Err("USB profile out of memory");
            }
            self.commit_started = crate::gui::now_s();
            let snapshot =
                self.profile
                    .snapshot(fs, &settings.portable_bytes(), self.store.limit())?;
            self.bytes = snapshot.len();
            self.store.begin_snapshot(snapshot)?;
            self.pending = Some(current);
            state(format!("saving generation={}", self.store.revision() + 1));
        }
        // Allow several ready completions per GUI update. USB write commands,
        // data, flush and status all advance only on a matching xHCI event.
        let deadline = crate::gui::now_s() + 0.001;
        for _ in 0..32 {
            if self.store.step()? {
                self.saved = self.pending.take().ok_or("missing commit")?;
                self.last_save_ms = (crate::gui::now_s() - self.commit_started) * 1000.;
                if current == self.saved {
                    self.clean();
                    return Ok(core::mem::take(&mut self.manual));
                }
                break;
            }
            if crate::gui::now_s() >= deadline {
                break;
            }
        }
        Ok(false)
    }

    fn clean(&self) {
        state(format!(
            "saved generation={} clean used={} capacity={} reused={} save_ms={:.1}",
            self.store.revision(),
            self.bytes,
            self.store.limit(),
            self.store.reused_bytes(),
            self.last_save_ms
        ));
    }

    pub(crate) fn poll(
        slot: &mut Option<Self>,
        fs: &MemoryVolume,
        desktop: &mut Desktop,
        now: f64,
    ) {
        let Some(session) = slot.as_mut() else { return };
        let mut settings = desktop.settings;
        // Let a requested wallpaper commit before acknowledging sync/eject.
        // Rendering can finish on a later tick even if the user typed fast.
        if settings.wallpaper != desktop.committed_wallpaper() {
            return;
        }
        settings.wallpaper = desktop.committed_wallpaper();
        let outcome = session.save(fs, settings, now);
        // Both readers and save() run on the BSP. Preserve exclusive access
        // across GUI turns until the entire commit, including its CSW, ends.
        #[cfg(feature = "live-telegram")]
        source::saving(session.store.busy() || session.pending.is_some());
        match outcome {
            Ok(true) if EJECT.swap(false, Ordering::AcqRel) => {
                #[cfg(feature = "live-telegram")]
                source::retire();
                #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
                readonly::retire();
                WRITABLE.store(false, Ordering::Release);
                state(format!(
                    "ejected generation={} RAM only",
                    session.store.revision()
                ));
                desktop.notify(Notice::new(
                    "Orbita USB",
                    "Сохранено. Флешку можно извлечь",
                    Status::Success,
                ));
                *slot = None;
            }
            Ok(true) => desktop.notify(Notice::new(
                "Orbita USB",
                "Файлы и настройки сохранены",
                Status::Success,
            )),
            Ok(false) => {}
            Err(
                e @ ("USB profile full"
                | "USB profile out of memory"
                | "USB snapshot allocation"
                | "Live tree too large"),
            ) => {
                EJECT.store(false, Ordering::Release);
                session.manual = false;
                session.blocked = Some((fs.revision(), settings));
                session.due = None;
                state(format!(
                    "unsaved: {e}. capacity={} free_heap={}. Free space and retry usb sync",
                    session.store.limit(),
                    crate::ALLOCATOR.stats().free_bytes
                ));
                desktop.notify(Notice::new(
                    "Orbita USB",
                    "Не хватает места. Удалите лишнее и повторите usb sync",
                    Status::Warning,
                ));
            }
            Err(e) => {
                #[cfg(feature = "live-telegram")]
                source::retire();
                #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
                readonly::retire();
                WRITABLE.store(false, Ordering::Release);
                state(format!(
                    "USB save failed: {e}. RAM only. Unverified changes remain unsaved"
                ));
                desktop.notify(Notice::new(
                    "Orbita USB",
                    "Запись на USB не подтверждена. Изменения остались в памяти",
                    Status::Danger,
                ));
                *slot = None;
            }
        }
    }
}
