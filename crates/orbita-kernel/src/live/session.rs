//! The only writable attachment available to Live. Never scan SATA/NVMe or
//! open an arbitrary FAT volume when the firmware identity is unavailable.
use crate::usb;
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_fs::{
    MemoryVolume, Profile,
    portable::{self, Device, Store},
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

fn boot_device() -> Result<Identity> {
    use uefi::boot::{self, OpenProtocolAttributes as Attr, OpenProtocolParams};
    use uefi::proto::{
        device_path::DevicePath,
        loaded_image::LoadedImage,
        media::{
            block::BlockIO,
            file::{File, FileAttribute, FileMode},
            fs::SimpleFileSystem,
        },
    };
    let agent = boot::image_handle();
    let image = boot::open_protocol_exclusive::<LoadedImage>(agent).map_err(|_| "loaded image")?;
    let handle = image.device().ok_or("no boot device")?;
    let params = || OpenProtocolParams {
        handle,
        agent,
        controller: None,
    };
    // SAFETY: boot-time BSP only, references used synchronously. GetProtocol
    // leaves the firmware FAT driver attached to the logical partition.
    let dp = unsafe { boot::open_protocol::<DevicePath>(params(), Attr::GetProtocol) }
        .map_err(|_| "no boot path")?;
    let path = dp.as_bytes();
    let boot = BootDevice::parse(path).ok_or("not a direct USB EFI partition")?;
    // SAFETY: read-only block metadata on the same verified device handle.
    let io = unsafe { boot::open_protocol::<BlockIO>(params(), Attr::GetProtocol) }
        .map_err(|_| "no partition IO")?;
    let m = io.media();
    if !m.is_media_present()
        || !m.is_logical_partition()
        || m.is_read_only()
        || m.block_size() != 512
        || m.last_block() != u64::from(boot.sectors) - 1
    {
        return Err("read-only or unsupported boot volume");
    }
    // SAFETY: the application is the only caller while opening this file.
    let mut fs = unsafe { boot::open_protocol::<SimpleFileSystem>(params(), Attr::GetProtocol) }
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
        usb::bulk_in(self.0, b)
    }
    fn poll_status(&mut self, b: &mut [u8; 13]) -> Result<bool> {
        usb::poll_status(self.0, b)
    }
}
struct Stick(Disk<Endpoints>);
impl Device for Stick {
    fn sectors(&self) -> u32 {
        self.0.capacity()
    }
    fn read(&mut self, lba: u32, dst: &mut [u8]) -> Result<()> {
        self.0.read(lba, dst)
    }
    fn write(&mut self, lba: u32, src: &[u8]) -> Result<()> {
        self.0.start_write(lba, src)
    }
    fn flush(&mut self) -> Result<()> {
        self.0.start_flush()
    }
    fn poll_complete(&mut self) -> Result<bool> {
        self.0.poll_complete()
    }
}

/// Report portable storage state to the shell, optionally request a commit.
pub(crate) fn command(operation: &str) -> Result<String> {
    if operation == "devices" {
        return Ok(usb::devices());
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
}

impl Session {
    fn open(fs: &mut MemoryVolume, desktop: &mut Desktop) -> Result<Self> {
        let id = ID.lock().take().ok_or("missing firmware identity")?;
        // Never guess between two storage devices, even if both are Orbita clones.
        if usb::disks() != 1
            || usb::location(0) != Some(id.boot.pci)
            || usb::port(0).and_then(|port| port.checked_sub(1)) != Some(id.boot.port)
        {
            return Err("ambiguous USB storage");
        }
        println!("usb: opening boot disk root_port={:?}", usb::port(0));
        let disk = Stick(Disk::open(Endpoints(0))?);
        let mut store = Store::mount(disk, id.boot.first, id.boot.sectors, id.header)?;
        let profile = Profile::capture(fs);
        let mut bytes = 0;
        if let Some((settings, len)) = store.load_checked(|data| {
            match profile.restore(fs, &data, Settings::from_portable) {
                Ok(settings) => Some((settings, data.len())),
                Err(reason) => {
                    println!("usb: rejected profile ({reason})");
                    None
                }
            }
        })? {
            bytes = len;
            desktop.settings = settings;
            crate::appearance::publish(desktop.settings.appearance());
        }
        state(format!(
            "persistent generation={} capacity={} theme={} wallpaper={} cursor={} layout={}",
            store.revision(),
            store.limit(),
            desktop.settings.appearance().theme.key(),
            desktop.settings.wallpaper.key(),
            desktop.settings.cursor_size,
            desktop.settings.keyboard_layout.label()
        ));
        WRITABLE.store(true, Ordering::Release);
        Ok(Self {
            store,
            profile,
            saved: (fs.revision(), desktop.settings),
            pending: None,
            due: None,
            manual: false,
            blocked: None,
            bytes,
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
            let bytes = self
                .profile
                .encode(fs, &settings.portable_bytes(), self.store.limit())?;
            self.bytes = bytes.len();
            self.store.begin(bytes)?;
            self.pending = Some(current);
            state(format!("saving generation={}", self.store.revision() + 1));
        }
        if self.store.step()? {
            self.saved = self.pending.take().ok_or("missing commit")?;
            if current == self.saved {
                self.clean();
                return Ok(core::mem::take(&mut self.manual));
            }
        }
        Ok(false)
    }

    fn clean(&self) {
        state(format!(
            "saved generation={} clean used={} capacity={}",
            self.store.revision(),
            self.bytes,
            self.store.limit()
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
        match session.save(fs, settings, now) {
            Ok(true) if EJECT.swap(false, Ordering::AcqRel) => {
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
                state(format!("unsaved: {e}. Free space and retry usb sync"));
                desktop.notify(Notice::new(
                    "Orbita USB",
                    "Не хватает места. Удалите лишнее и повторите usb sync",
                    Status::Warning,
                ));
            }
            Err(e) => {
                WRITABLE.store(false, Ordering::Release);
                state(format!("USB save failed: {e}. RAM only"));
                desktop.notify(Notice::new(
                    "Orbita USB",
                    "Ошибка записи. Изменения остались в памяти",
                    Status::Danger,
                ));
                *slot = None;
            }
        }
    }
}
