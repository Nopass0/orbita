//! Own a reader result until the BSP binds the window's actual page tables.
//! No user address, borrowed input, volume or mutable descriptor survives
//! admission. The payload itself is never copied into the queued plan.
use super::*;
use crate::{context::Registers, image::command::delivery_name, runtime::Machine, store::Store};
use core::ops::Range;
#[cfg(feature = "source-resources")]
use alloc::boxed::Box;

#[cfg(feature = "source-tcp-reuse")]
use crate::store::desktop::file::{DesktopFile, reuse::Startup};

const WAYLAND_CLIENT: u16 = 1 << 13;
const INVALID: &str = "invalid source window";

struct Span {
    offset: u64,
    size: u64,
    rights: u32,
    skip: u64,
    data: Range<usize>,
}

enum Version {
    Resident(Arc<Vec<u8>>),
    #[cfg(feature = "source-desktop-disk")]
    File(Arc<dyn orbita_fs::FileSource>),
}

impl Version {
    fn resident(&self) -> Result<&Arc<Vec<u8>>, &'static str> {
        match self {
            Self::Resident(version) => Ok(version),
            #[cfg(feature = "source-desktop-disk")]
            Self::File(_) => Err(INVALID),
        }
    }
}

pub(crate) struct Main {
    version: Version,
    spans: Vec<Span>,
    size: u64,
    origin: u64,
    entry: u64,
    auxiliary: (u64, u64),
    #[cfg(feature = "source-desktop-pages")]
    deferred: bool,
    #[cfg(feature = "source-tcp-reuse")]
    startup: Option<alloc::sync::Weak<Startup>>,
}

impl Main {
    #[cfg(feature = "source-desktop-disk")]
    pub(crate) fn from_disk(image: &orbita_compat::native::image::source::DiskImage) -> Result<Self, &'static str> {
        let mut spans = Vec::new();
        spans.try_reserve_exact(image.spans().len()).map_err(|_| INVALID)?;
        for (offset, size, rights, skip, data) in image.spans() {
            spans.push(Span { offset, size, rights, skip, data });
        }
        let last = spans.last().ok_or(INVALID)?;
        let size = last.offset.checked_add(last.size).ok_or(INVALID)?;
        Ok(Self {
            #[cfg(feature = "source-tcp-reuse")]
            startup: None,
            version: Version::File(image.source().clone()), spans, size,
            origin: image.origin(), entry: image.entry(), auxiliary: image.auxiliary(), deferred: true,
        })
    }

    #[cfg(any(feature = "source-tools", feature = "source-reexec"))]
    pub(crate) fn disk_source(&self) -> Option<&Arc<dyn orbita_fs::FileSource>> {
        match &self.version {
            Version::File(source) if self.deferred => Some(source),
            _ => None,
        }
    }

    #[cfg(any(feature = "source-tools", feature = "source-reexec"))]
    pub(in crate::runtime) fn exec(
        &self, machine: &mut Machine<'_>, path: &str, args: &[String], env: &[String],
    ) -> Result<Registers, String> {
        self.disk_source().ok_or(INVALID)?;
        machine.local.set_name(path.rsplit('/').next().ok_or(INVALID)?.as_bytes());
        // Check the durable descriptor even on failed mappings. The
        // temporary mapping alone cannot remember a lost stopped root.
        let image = self.install(&mut machine.vm);
        #[cfg(feature = "source-reexec")]
        if let Some(selected) = &machine.fs.pending.selected
            && core::ptr::eq(&selected.main, self)
            && !selected.activate(&machine.fs, &mut machine.vm, path)
        {
            return Err(INVALID.into());
        }
        // An arbitrary argv[0] is not the executable's identity.
        machine.start_loaded(path, args, env, Some(INTERPRETER), image?)
    }

    fn own(image: LinkedImage<'_>) -> Result<Self, &'static str> {
        Self::from_program(image.version(), image.program(), image.origin(), image.auxiliary())
    }

    fn from_program(
        version: Arc<Vec<u8>>, program: &orbita_compat::native::Program<'_>,
        origin: u64, auxiliary: (u64, u64),
    ) -> Result<Self, &'static str> {
        let last = program.regions().last().ok_or(INVALID)?;
        let size = last.address() - origin + last.length();
        let mut spans = Vec::new();
        spans.try_reserve_exact(program.regions().len()).map_err(|_| INVALID)?;
        for region in program.regions() {
            let (skip, bytes) = region.initial();
            // Validate provenance by exact slice identity, including the
            // leading 64-byte exclusion and potentially empty initial data.
            let begin = bytes.as_ptr().addr().checked_sub(version.as_ptr().addr()).ok_or(INVALID)?;
            let data = begin..begin.checked_add(bytes.len()).ok_or(INVALID)?;
            if !core::ptr::eq(version.get(data.clone()).ok_or(INVALID)?, bytes) {
                return Err(INVALID);
            }
            spans.push(Span {
                offset: region.address() - origin, size: region.length(),
                rights: region.rights(), skip, data,
            });
        }
        Ok(Self {
            #[cfg(feature = "source-tcp-reuse")]
            startup: None,
            version: Version::Resident(version), spans, size, origin, entry: program.entry(), auxiliary,
            #[cfg(feature = "source-desktop-pages")]
            deferred: false,
        })
    }

    fn install(&self, vm: &mut Memory) -> Result<Loaded, &'static str> {
        #[cfg(feature = "source-desktop-pages")]
        if self.deferred {
            let spans = self.spans.iter().map(|s| {
                (s.offset, s.size, s.rights, s.skip, s.data.clone())
            });
            let base = match &self.version {
                Version::Resident(version) => vm.map_desktop(self.size, version.clone(), spans),
                #[cfg(feature = "source-tcp-reuse")]
                Version::File(file) if self.startup.is_some() => {
                    let mut input = DesktopFile::open(file.clone()).map_err(|_| INVALID)?;
                    input.startup = self.startup.clone();
                    vm.map_open_desktop_file(self.size, input, spans)
                }
                #[cfg(feature = "source-desktop-disk")]
                Version::File(file) => vm.map_desktop_file(self.size, file.clone(), spans),
            }.map_err(|_| "desktop mapping failed")?;
            let (phdr, phnum) = self.auxiliary;
            return Ok(Loaded {
                base, entry: base + (self.entry - self.origin),
                // start_loaded reserves brk from this boundary. Keep the
                // final PROT_NONE guard outside the writable break range.
                end: base + self.size + PAGE,
                phdr: base + (phdr - self.origin), phnum,
            });
        }
        map(vm, self.size, self.origin, self.entry, self.auxiliary, |vm, base| {
            let mut scratch = Vec::new();
            for span in &self.spans {
                let bytes = self.version.resident()?.get(span.data.clone()).ok_or(INVALID)?;
                commit(vm, base + span.offset, span.size, span.rights, span.skip, bytes, &mut scratch)?;
            }
            Ok(())
        })
    }

    pub(in crate::runtime) fn enter(
        self, machine: &mut Machine<'_>, args: &[String], env: &[String],
    ) -> Result<Registers, String> {
        let path = args.first().ok_or(INVALID)?;
        machine.local.set_name(path.rsplit('/').next().unwrap_or(path).as_bytes());
        let image = self.install(&mut machine.vm)?;
        let regs = machine.start_loaded(path, args, env, Some(INTERPRETER), image)?;
        #[cfg(feature = "source-reexec")]
        if self.disk_source().is_some() {
            machine.fs.retain_selected_main(path, self, &mut machine.vm);
        }
        Ok(regs)
    }
}

// Keep only validated versions and offsets in the scheduler. Per-process
// file nodes and Rc references are created on the destination thread.
enum Libraries {
    Client(System),
    #[cfg(feature = "source-desktop")]
    Desktop(crate::DesktopSystem),
}

/// Owned, single-use window admission. No raw bytes or launch addresses
/// can be supplied independently of a validated, pinned reader result.
pub struct SourceWindow {
    name: String,
    main: Main,
    system: Libraries,
    #[cfg(feature = "source-resources")]
    resources: Option<Box<crate::store::desktop::file::resources::Plan>>,
    #[cfg(feature = "source-tools")]
    tool: Option<Box<crate::store::desktop::file::resources::tools::Queued>>,
}

impl SourceWindow {
    /// Attach one independently admitted, range-backed child to an
    /// authenticated compact program with already installed libraries.
    /// The plan remains private to this launch and its descendants.
    #[cfg(feature = "source-tools")]
    pub fn with_source_tool(
        mut self, fs: &orbita_fs::MemoryVolume, uid: u32, path: &str, name: &str,
        image: orbita_compat::native::image::source::DiskImage, files: &SourceSystem,
    ) -> Result<Self, &'static str> {
        use crate::store::desktop::file::resources::tools::Queued;
        let Libraries::Client(system) = &mut self.system else { return Err(INVALID) };
        if self.tool.is_some() || self.resources.is_some() || !matches!(&self.main.version, Version::Resident(_))
            || path.strip_prefix("/programs/") != Some(self.name.as_str())
            || !system.admits_source_tool(image.imports(), files)
        {
            return Err(INVALID);
        }
        #[cfg(feature = "source-desktop-extra")]
        if image.supplement().is_some() { return Err(INVALID); }
        let main = Main::from_disk(&image)?;
        self.tool = Some(Box::new(Queued::new(fs, uid, &self.name, name, main).map_err(|_| INVALID)?));
        Ok(self)
    }

    /// Bind a page-verified browser and handler to the same mounted system.
    #[cfg(feature = "source-crashpad")]
    pub fn with_crashpad(
        mut self, fs: &orbita_fs::MemoryVolume, uid: u32, path: &str, name: &str,
        child: orbita_compat::native::image::source::crashpad::Handler,
    ) -> Result<Self, &'static str> {
        use crate::store::desktop::file::resources::tools::Queued;
        use orbita_compat::native::image::source::crashpad::{OWNER, HANDLER, BROWSER_BYTES};
        let Libraries::Desktop(system) = &self.system else { return Err(INVALID) };
        let parent = self.main.disk_source().ok_or(INVALID)?;
        let image = child.image();
        let child_extra = image.supplement().ok_or(INVALID)?;
        let extra = system.supplement().ok_or(INVALID)?;
        if self.tool.is_some() || self.resources.is_some()
            || self.name != OWNER || path.strip_prefix("/programs/") != Some(OWNER) || name != HANDLER
            || parent.range_failed() || parent.range_len() != Some(BROWSER_BYTES)
            || !Arc::ptr_eq(parent, &fs.file_source(path).map_err(|_| INVALID)?)
            || Arc::ptr_eq(parent, image.source()) || image.source().range_failed()
            || system.archive().is_none_or(|base| base.range_failed() || Arc::ptr_eq(base, image.source()))
            || extra.archive().range_failed() || !Arc::ptr_eq(child_extra.archive(), extra.archive())
            || !Arc::ptr_eq(child_extra.index(), extra.index())
        {
            return Err(INVALID);
        }
        let main = Main::from_disk(image)?;
        let tool = Queued::new(fs, uid, OWNER, HANDLER, main).map_err(|_| INVALID)?;
        #[cfg(feature = "source-widget")]
        let tool = tool.with_widget(fs).map_err(|_| INVALID)?;
        self.tool = Some(Box::new(tool));
        Ok(self)
    }

    /// Keep the private distribution and its original reporting child on
    /// exactly the same system archive. The ordinary tool path stays closed.
    #[cfg(feature = "source-origin-reporter")]
    pub fn with_origin_reporter(
        mut self, fs: &orbita_fs::MemoryVolume, uid: u32, path: &str,
        child: orbita_compat::native::image::source::origin::reporter::Reporter,
    ) -> Result<Self, &'static str> {
        use crate::store::desktop::file::resources::tools::Queued;
        use orbita_compat::native::image::source::origin::{OWNER, OWNER_PATH, OWNER_BYTES};
        let Libraries::Desktop(system) = &self.system else { return Err(INVALID) };
        let parent = self.main.disk_source().ok_or(INVALID)?;
        let image = child.image();
        let child_extra = image.supplement().ok_or(INVALID)?;
        let extra = system.supplement().ok_or(INVALID)?;
        if self.tool.is_some() || self.resources.is_some()
            || self.name != OWNER || path != OWNER_PATH
            || self.origin_library().is_none_or(|f| f.range_failed())
            || self.origin_addon().is_none_or(|f| f.range_failed())
            || parent.range_failed() || parent.range_len() != Some(OWNER_BYTES)
            || !Arc::ptr_eq(parent, child.owner())
            || !Arc::ptr_eq(parent, &fs.file_source(path).map_err(|_| INVALID)?)
            || Arc::ptr_eq(parent, image.source()) || image.source().range_failed()
            || system.archive().is_none_or(|base| base.range_failed() || Arc::ptr_eq(base, image.source()))
            || extra.archive().range_failed() || !Arc::ptr_eq(child_extra.archive(), extra.archive())
            || !Arc::ptr_eq(child_extra.index(), extra.index())
        {
            return Err(INVALID);
        }
        self.tool = Some(Box::new(Queued::origin_reporter(fs, uid, child).map_err(|_| INVALID)?));
        Ok(self)
    }

    /// A selected helper still needs the private namespace even without data.
    #[cfg(feature = "source-tools")]
    pub fn has_source_tool(&self) -> bool { self.tool.is_some() }

    /// Check the command and every required system module before queueing.
    /// Only an exact direct Wayland import enables the private display path.
    pub fn open<D: SectorDevice>(
        image: LinkedImage<'_>, path: &str, fs: &OrbitaDiskFs, device: &mut D,
    ) -> Result<Self, &'static str> {
        Self::admit(image, path, false, |imports| System::open(fs, device, imports))
    }

    /// Require a direct client or the explicitly installed late-loading runtime.
    #[cfg(feature = "source-system")]
    pub fn desktop(
        image: LinkedImage<'_>, path: &str, files: &SourceSystem,
    ) -> Result<Self, &'static str> {
        let late = files.late_client(image.imports());
        Self::admit(image, path, late, |imports| System::desktop_window(files, imports))
    }

    fn admit(
        image: LinkedImage<'_>, path: &str, late: bool,
        open: impl FnOnce(u16) -> Result<System, &'static str>,
    ) -> Result<Self, &'static str> {
        let name = path.rsplit('/').next().ok_or(INVALID)?;
        if !delivery_name(name) || name.eq_ignore_ascii_case("telegram")
            || (!late && image.imports() & WAYLAND_CLIENT == 0)
        {
            return Err(INVALID);
        }
        let imports = image.imports();
        let main = Main::own(image)?;
        let system = Libraries::Client(open(imports)?);
        Ok(Self {
            name: name.into(), main, system,
            #[cfg(feature = "source-resources")]
            resources: None,
            #[cfg(feature = "source-tools")]
            tool: None,
        })
    }

    /// Consume the separately verified large PIE profile. This never selects
    /// a registered application, even for a file with the same basename.
    #[cfg(feature = "source-desktop")]
    pub fn application(
        image: orbita_compat::native::image::source::DesktopImage<'_>,
        path: &str, system: impl Into<crate::DesktopSystem>,
    ) -> Result<Self, &'static str> {
        let name = path.rsplit('/').next().ok_or(INVALID)?;
        if !delivery_name(name) || name.to_ascii_lowercase().ends_with(".orbimg") {
            return Err(INVALID);
        }
        let main = Main::from_program(
            image.version(), image.program(), image.origin(), image.auxiliary(),
        )?;
        #[cfg(feature = "source-desktop-pages")]
        let main = Main { deferred: true, ..main };
        Ok(Self {
            name: name.into(), main, system: Libraries::Desktop(system.into()),
            #[cfg(feature = "source-resources")]
            resources: None,
            #[cfg(feature = "source-tools")]
            tool: None,
        })
    }

    /// Accept only a sealed owner and private dependency from the same launch.
    /// The actual module is bound to the frozen directory at dispatch.
    #[cfg(feature = "source-origin")]
    pub fn application_origin(
        program: orbita_compat::native::image::source::origin::Program,
        path: &str, system: impl Into<crate::DesktopSystem>,
    ) -> Result<Self, &'static str> {
        use orbita_compat::native::image::source::origin::{OWNER, LIBRARY_BYTES};
        let image = program.image();
        if path.strip_prefix("/programs/") != Some(OWNER) || image.supplement().is_none()
            || image.source().range_failed() || program.library().range_failed()
            || program.library().range_len() != Some(LIBRARY_BYTES)
        {
            return Err(INVALID);
        }
        let mut system = system.into().for_disk(image)?;
        if system.origin.is_some() { return Err(INVALID); }
        system.origin = Some(program.library().clone());
        #[cfg(feature = "source-origin-addon")]
        {
            use orbita_compat::native::image::source::origin::ADDON_BYTES;
            if system.addon.is_some() || program.addon().is_some_and(|f|
                f.range_failed() || f.range_len() != Some(ADDON_BYTES))
            {
                return Err(INVALID);
            }
            system.addon = program.addon().cloned();
        }
        Ok(Self {
            name: OWNER.into(), main: Main::from_disk(image)?, system: Libraries::Desktop(system),
            resources: None,
            #[cfg(feature = "source-tools")]
            tool: None,
        })
    }

    /// Optional original sibling. Recheck the exact handle before mounting.
    #[cfg(feature = "source-origin-addon")]
    pub fn origin_addon(&self) -> Option<&Arc<dyn orbita_fs::FileSource>> {
        match &self.system {
            Libraries::Desktop(system) => system.addon.as_ref(),
            Libraries::Client(_) => None,
        }
    }

    /// The original private handle is reauthorized with the main before mounting.
    #[cfg(feature = "source-origin")]
    pub fn origin_library(&self) -> Option<&Arc<dyn orbita_fs::FileSource>> {
        match &self.system {
            Libraries::Desktop(system) => system.origin.as_ref(),
            Libraries::Client(_) => None,
        }
    }

    /// Consume a checked reader reply tied to an immutable disk handle.
    /// Only the initialized offsets, handle and system volume cross the queue.
    #[cfg(feature = "source-desktop-disk")]
    pub fn application_file(
        image: orbita_compat::native::image::source::DiskImage,
        path: &str, system: impl Into<crate::DesktopSystem>,
    ) -> Result<Self, &'static str> {
        let name = path.rsplit('/').next().ok_or(INVALID)?;
        if !delivery_name(name) || name.to_ascii_lowercase().ends_with(".orbimg") {
            return Err(INVALID);
        }
        let system = system.into();
        #[cfg(feature = "source-desktop-extra")]
        let system = system.for_disk(&image)?;
        let main = Main::from_disk(&image)?;
        Ok(Self {
            name: name.into(), main, system: Libraries::Desktop(system),
            #[cfg(feature = "source-resources")]
            resources: None,
            #[cfg(feature = "source-tools")]
            tool: None,
        })
    }

    #[cfg(feature = "source-tcp-reuse")]
    pub(in crate::runtime) fn initial_ranges(&self) -> Option<(Range<usize>, Range<usize>)> {
        let span = |rights| self.main.spans.iter().find(|s| s.rights == rights).map(|s| s.data.clone());
        Some((span(1)?, span(3)?))
    }

    #[cfg(feature = "source-tcp-reuse")]
    pub(in crate::runtime) fn retain_initial(&mut self, data: &Arc<Startup>) {
        self.main.startup = Some(Arc::downgrade(data));
    }

    /// Check the queued disk identity without materializing the file.
    #[cfg(feature = "source-desktop-disk")]
    pub fn disk_source(&self) -> Option<&Arc<dyn orbita_fs::FileSource>> {
        match &self.main.version {
            Version::File(file) => Some(file),
            Version::Resident(_) => None,
        }
    }

    /// For indexed systems this is the immutable index. The caller must
    /// also reauthorize `application_archive` in the indexed profile.
    #[cfg(feature = "source-desktop")]
    pub fn application_system(&self) -> Option<&Arc<Vec<u8>>> {
        match &self.system {
            Libraries::Desktop(system) => Some(system.version()),
            Libraries::Client(_) => None,
        }
    }

    /// Original indexed tar. The same handle must still be authorized at dispatch.
    #[cfg(feature = "source-desktop-index")]
    pub fn application_archive(&self) -> Option<&Arc<dyn orbita_fs::FileSource>> {
        match &self.system {
            Libraries::Desktop(system) => system.archive(),
            Libraries::Client(_) => None,
        }
    }

    /// Verify the optional system pair again before dispatch.
    #[cfg(feature = "source-desktop-extra")]
    pub fn application_supplement(
        &self,
    ) -> Option<&orbita_compat::native::image::source::DesktopSupplement> {
        match &self.system {
            Libraries::Desktop(system) => system.supplement(),
            Libraries::Client(_) => None,
        }
    }

    /// Bind the selected boot program's literal, data-only siblings after
    /// dispatch has rechecked the original main. No payload reads here.
    #[cfg(feature = "source-resources")]
    pub fn with_resources(
        mut self, fs: &mut orbita_fs::MemoryVolume, uid: u32, path: &str,
        compact: Option<&orbita_compat::native::image::source::CompactFile>,
        data: Vec<(String, Arc<dyn orbita_fs::FileSource>)>,
    ) -> Result<Self, &'static str> {
        use crate::store::desktop::file::resources::Plan;
        if self.resources.is_some() || path.strip_prefix("/programs/") != Some(&self.name) {
            return Err(INVALID);
        }
        match (&self.system, &self.main.version) {
            (Libraries::Client(_), Version::Resident(bytes)) => {
                let source = fs.file_source(path).map_err(|_| INVALID)?;
                compact.ok_or(INVALID)?.authorize(fs, uid, path, bytes, &source).map_err(|_| INVALID)?;
            }
            (Libraries::Desktop(_), Version::File(original))
                if compact.is_none() && fs.file_source(path).is_ok_and(|f| Arc::ptr_eq(&f, original)) => {}
            _ => return Err(INVALID),
        }
        #[cfg(feature = "source-origin")]
        if let Some(module) = self.origin_library() {
            #[cfg(all(feature = "source-tools", not(feature = "source-origin-reporter")))]
            if self.tool.is_some() { return Err(INVALID); }
            let plan = Plan::for_origin(fs, uid, path, data, module.clone()).map_err(|_| INVALID)?;
            #[cfg(feature = "source-origin-addon")]
            let plan = match self.origin_addon() {
                Some(file) => plan.with_addon(fs, file.clone()).map_err(|_| INVALID)?,
                None => plan,
            };
            #[cfg(feature = "source-origin-reporter")]
            let plan = match self.tool.take() {
                Some(tool) => plan.with_origin_reporter(fs, tool).map_err(|_| INVALID)?,
                None => plan,
            };
            self.resources = Some(Box::new(plan));
            return Ok(self);
        }
        #[cfg(feature = "source-tools")]
        let plan = if let Some(tool) = self.tool.take() {
            Plan::with_tool(fs, uid, path, data, tool)
        } else { Plan::new(fs, uid, path, data) };
        #[cfg(not(feature = "source-tools"))]
        let plan = Plan::new(fs, uid, path, data);
        self.resources = Some(Box::new(plan.map_err(|_| INVALID)?));
        Ok(self)
    }

    /// Safe ASCII basename for the desktop caption.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Reauthorize this exact immutable file when the desktop job starts.
    #[cfg(not(feature = "source-desktop-disk"))]
    pub fn version(&self) -> Arc<Vec<u8>> {
        let Version::Resident(bytes) = &self.main.version;
        bytes.clone()
    }

    /// The original buffer if the source is resident. This cannot read a disk.
    pub fn resident_version(&self) -> Result<&Arc<Vec<u8>>, &'static str> {
        self.main.version.resident()
    }

    /// Logical size of the system volume, including transitive dependencies.
    /// The indexed profile authenticates payload pages as they are read.
    pub fn system_bytes(&self) -> usize {
        match &self.system {
            Libraries::Client(system) => system.bytes(),
            #[cfg(feature = "source-desktop")]
            Libraries::Desktop(system) => system.bytes(),
        }
    }

    /// Verified system file reads for this launch only.
    #[cfg(feature = "source-disk")]
    pub fn disk_counts(&self) -> orbita_fs::diskfs::ScanCounts {
        match &self.system {
            Libraries::Client(system) => system.counts,
            #[cfg(feature = "source-desktop")]
            Libraries::Desktop(_) => Default::default(),
        }
    }

    pub(in crate::runtime) fn into_parts(self) -> Result<(Store, String, Main), &'static str> {
        #[cfg(feature = "source-resources")]
        let path = self.resources.as_ref().map(|plan| String::from(plan.path()))
            .unwrap_or_else(|| format!("/usr/bin/{}", self.name));
        #[cfg(not(feature = "source-resources"))]
        let path = format!("/usr/bin/{}", self.name);
        #[cfg(feature = "source-tools")]
        if self.tool.is_some() { return Err(INVALID); }
        #[cfg(feature = "source-origin")]
        if self.origin_library().is_some() && self.resources.is_none() { return Err(INVALID); }
        let fs = match self.system {
            Libraries::Client(system) => system.mount(&path, self.main.version.resident()?.clone()),
            #[cfg(feature = "source-desktop")]
            Libraries::Desktop(system) => match &self.main.version {
                Version::Resident(bytes) => system.mount(&path, bytes.clone())?,
                #[cfg(feature = "source-desktop-disk")]
                Version::File(source) => system.mount_file(&path, source.clone())?,
            },
        };
        #[cfg(feature = "source-resources")]
        let fs = if let Some(plan) = self.resources {
            let mut fs = fs;
            plan.install(&mut fs)?;
            fs
        } else { fs };
        Ok((fs, path, self.main))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::consume;
    use orbita_fs::diskfs::SECTOR;

    struct Disk(Vec<[u8; SECTOR]>, bool);
    impl SectorDevice for Disk {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            assert!(!self.1, "unapproved profile touched the volume");
            *out = self.0[lba as usize];
            true
        }

        fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
            assert!(!self.1);
            self.0[lba as usize] = *data;
            true
        }
    }

    fn submit(version: Arc<Vec<u8>>, mask: u32, run: impl FnOnce(LinkedImage<'_>)) {
        let mut reply = Vec::from(*b"ORBRNG\x01\x01");
        for word in [
            0x2011u32, 7, 3, 3 | mask << 8,
            0, 0, 0xa00, 0xb00, 4,
            0x2011, 0x1011, 0x1111, 0x1111, 5,
            0x51d0, 0x31d0, 0x1e21, 0x30f0, 6,
        ] {
            reply.extend_from_slice(&word.to_le_bytes());
        }
        consume(version, &reply, [(32, 0x3200), (28, 480), (256, 516)], run);
    }

    #[test]
    fn window_requires_a_direct_display_import_and_an_ordinary_basename() {
        let mut disk = Disk(vec![[0; SECTOR]; 4096], false);
        OrbitaDiskFs::format(&mut disk, 4096).unwrap();
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        disk.1 = true;
        let version = Arc::new(vec![0x48; 0x4ff1]);
        for (mask, path) in [
            (0x011, "old"), (0x1001, "old"), (0x2001, "TeLeGram"),
            (0x2001, "elf"), (0x2001, "v8-engine"), (0x2001, "missing/"),
        ] {
            submit(version.clone(), mask, |main| {
                assert!(matches!(SourceWindow::open(main, path, &fs, &mut disk), Err(INVALID)));
            });
        }
    }

    #[test]
    #[cfg(feature = "source-desktop-pages")]
    fn large_desktop_break_starts_outside_both_guard_pages() {
        let version = Arc::new(vec![0x41; 1 << 20]);
        let p = PAGE as usize;
        let spans = vec![
            Span { offset: 0, size: 2 * PAGE, rights: 5, skip: 64, data: 64..p * 2 },
            Span { offset: 2 * PAGE, size: PAGE, rights: 1, skip: 0, data: p * 2..p * 3 },
            Span { offset: 4 * PAGE, size: PAGE, rights: 3, skip: 0, data: p * 3..p * 4 },
        ];
        let main = Main {
            version: Version::Resident(version), size: 5 * PAGE, origin: 0, entry: 0x200, auxiliary: (64, 7),
            #[cfg(feature = "source-tcp-reuse")]
            startup: None,
            spans, deferred: true,
        };
        let mut vm = Memory::default();
        let loaded = main.install(&mut vm).unwrap();
        assert_eq!(loaded.entry, loaded.base + 0x200);
        assert_eq!(loaded.phdr, loaded.base + 64);
        assert_eq!(loaded.end, loaded.base + main.size + PAGE);
        // Use the real reservation size and first brk growth policy.
        vm.map(loaded.end, crate::runtime::BREAK_SIZE, 0).unwrap();
        vm.protect(loaded.end, PAGE, 3).unwrap();
        vm.write(loaded.end, &[0x42]).unwrap();
        for guard in [loaded.base - PAGE, loaded.end - PAGE] {
            assert!(vm.map(guard, PAGE, 3).is_err());
            assert!(vm.read(guard, 1).is_err());
            assert!(vm.write(guard, &[0x43]).is_err());
        }
    }

    #[test]
    fn queued_spans_keep_the_original_and_map_on_the_new_root_only() {
        let mut original = Arc::new(vec![0x48; 0x4ff1]);
        let mut queued = None;
        submit(original.clone(), 0x2001, |main| queued = Some(Main::own(main).unwrap()));
        let mut main = queued.unwrap();
        assert!(Arc::ptr_eq(main.version.resident().unwrap(), &original));
        Arc::make_mut(&mut original).fill(0xc3);
        assert_eq!(main.version.resident().unwrap()[0x1011], 0x48);
        let mut m = Memory::default();
        let expected = m.allocate(main.size, 2 << 20, 0).unwrap();
        m.release(expected, main.size).unwrap();
        let valid = main.spans[2].data.clone();
        main.spans[2].data = 0..main.version.resident().unwrap().len() + 1;
        assert!(main.install(&mut m).is_err());
        assert!(m.read(expected, 1).is_err());
        main.spans[2].data = valid;
        let loaded = main.install(&mut m).unwrap();
        assert_eq!(loaded.base, expected);
        assert_eq!(loaded.entry, expected + 0x2011);
        assert_eq!(loaded.phdr, expected + 64);
        assert_eq!(m.read(expected, 64).unwrap(), [0; 64]);
        assert_eq!(m.read(expected + 64, 64).unwrap(), [0x48; 64]);
        assert_eq!(m.read(expected + 0x2000, 17).unwrap(), [0; 17]);
        assert_eq!(m.read(loaded.entry, 128).unwrap(), [0x48; 128]);
        assert!(m.executable_at(loaded.entry));
        assert!(m.write(loaded.entry, &[0]).is_err());
        assert!(m.read(expected + 0x4000, 1).is_err());
        let data = expected + 0x51d0;
        assert!(!m.executable_at(data));
        m.write(data, &[0]).unwrap();
        assert_eq!(main.version.resident().unwrap()[0x31d0], 0x48);
        assert_eq!(m.read(expected + 0x6ff1, 128).unwrap(), [0; 128]);
        m.release(expected, main.size).unwrap();
        assert!(m.read(loaded.entry, 1).is_err());
    }
}
