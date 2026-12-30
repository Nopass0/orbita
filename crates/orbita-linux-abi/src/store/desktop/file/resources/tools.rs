//! A tool is an independently admitted executable, never a data member.
//! Before scheduling, retain the exact inode and its sealed disk plan.
//! Enter the checked plan only through the ordinary atomic execve switch.
use super::{Access, BAD, Bound, DENIED, DesktopFile, Input, Member, Plan, Reader, Result, Store, parent};
use crate::runtime::console::linked::SourceMain;
use alloc::{boxed::Box, format, rc::Rc, string::String, sync::Arc, vec::Vec};
use orbita_fs::{FileSource, InodeId, MemoryVolume};

#[cfg(feature = "source-widget")]
mod widget;

pub(crate) struct Queued {
    uid: u32,
    epoch: (usize, u64),
    folder: InodeId,
    input: Input,
    main: SourceMain,
    #[cfg(feature = "source-widget")]
    widget: Option<Input>,
}

pub(super) struct Installed {
    file: Rc<DesktopFile>,
    member: Rc<Member>,
    #[cfg(feature = "source-widget")]
    widget: Option<Rc<widget::Module>>,
    #[cfg(feature = "source-widget-file")]
    widget_file: Option<Rc<Member>>,
}

impl Queued {
    pub(crate) fn new(
        fs: &MemoryVolume, uid: u32, owner: &str, name: &str, main: SourceMain,
    ) -> Result<Self> {
        if !crate::image::command::delivery_name(owner)
            || !crate::image::command::helper_name(owner, name)
            || name.to_ascii_lowercase().ends_with(".orbimg")
        {
            return Err(DENIED);
        }
        let disk = format!("/programs/.{owner}.tools/{name}");
        let guest = format!("/opt/{owner}/{name}");
        let source = main.disk_source().ok_or(DENIED)?.clone();
        #[cfg(feature = "source-crashpad")]
        {
            use orbita_compat::native::image::source::crashpad::{OWNER, HANDLER, HANDLER_BYTES};
            if (owner.eq_ignore_ascii_case(OWNER) || name.eq_ignore_ascii_case(HANDLER))
                && (owner != OWNER || name != HANDLER || source.range_len() != Some(HANDLER_BYTES))
            {
                return Err(DENIED);
            }
        }
        let input = Input::bind(fs, uid, disk, guest, source, true)?;
        let folder = fs.stat_path_nofollow(parent(&input.disk)).map_err(|_| DENIED)?.inode;
        Ok(Self {
            uid, epoch: fs.desktop_epoch(), folder, input, main,
            #[cfg(feature = "source-widget")]
            widget: None,
        })
    }

    fn check(&self, fs: &MemoryVolume) -> Result<()> {
        if fs.desktop_epoch() != self.epoch
            || fs.stat_path_nofollow(parent(&self.input.disk)).map_err(|_| DENIED)?.inode != self.folder
        {
            return Err(DENIED);
        }
        #[cfg(feature = "source-widget")]
        if let Some(input) = &self.widget { input.check(fs, self.uid, false)?; }
        self.input.check(fs, self.uid, true)
    }

    pub(super) fn install(&self, store: &mut Store) -> core::result::Result<Installed, &'static str> {
        let path = &self.input.guest;
        if !self.input.current() || store.has_file(path) || store.dirs.contains(path)
            || store.links.contains_key(path) || store.hardlinks.contains_key(path)
            || store.command_images.contains_key(path)
        {
            return Err(BAD);
        }
        let file = Rc::new(DesktopFile::open(self.input.source.clone()).map_err(|_| BAD)?);
        let member = Rc::new(Member::new(path.clone(), self.input.len, file.clone()));
        store.pending.files.insert(path.clone(), member.clone());
        store.modes.insert(path.clone(), 0o555);
        #[cfg(feature = "source-widget")]
        let widget = self.widget.as_ref().map(|input| widget::Module::install(input, store)).transpose()?;
        #[cfg(feature = "source-widget-file")]
        let widget_file = self.widget.as_ref().map(|input| {
            store.pending.files.get(&input.guest).cloned().ok_or(BAD)
        }).transpose()?;
        Ok(Installed {
            file, member,
            #[cfg(feature = "source-widget")]
            widget,
            #[cfg(feature = "source-widget-file")]
            widget_file,
        })
    }
}

impl Plan {
    pub(crate) fn with_tool(
        fs: &mut MemoryVolume, uid: u32, path: &str,
        files: Vec<(String, Arc<dyn FileSource>)>, tool: Box<Queued>,
    ) -> Result<Self> {
        let mut plan = Self::collect(fs, uid, path, files, true)?;
        let child = &tool.input.guest;
        if plan.uid != tool.uid || plan.epoch != tool.epoch
            || parent(child) != parent(plan.path())
            || plan.files.iter().any(|item| {
                item.guest.eq_ignore_ascii_case(child) || parent(&item.guest).eq_ignore_ascii_case(child)
            })
        {
            return Err(DENIED);
        }
        tool.check(fs)?;
        plan.tool = Some(tool);
        Ok(plan)
    }
}

impl Bound {
    pub(crate) fn has_tool(&self) -> bool { self.plan.tool.is_some() }

    pub(crate) fn is_tool(&self, path: &str) -> bool {
        self.plan.tool.as_ref().is_some_and(|tool| tool.input.guest == path)
    }

    // Only the compact launch profile can consume this grant. Authenticate
    // exactly the selected data set before any network callbacks are installed.
    // Only data that fits in the immutable first page can be sealed this way.
    #[cfg(all(feature = "source-tool-network", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn network_grant(
        &self, fs: &MemoryVolume, expected: &[(&str, [u8; 32])],
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        self.grant(fs)?;
        if !self.has_tool() || self.plan.files.len() != expected.len()
            || self.readers.len() != expected.len()
        {
            return Err(DENIED);
        }
        let root = parent(self.plan.path());
        for (input, data) in self.plan.files.iter().zip(&self.readers) {
            let name = input.guest.strip_prefix(root)
                .and_then(|s| s.strip_prefix('/')).ok_or(DENIED)?;
            let (_, digest) = expected.iter().find(|(n, _)| *n == name).ok_or(DENIED)?;
            if !(1..=4096).contains(&input.len) { return Err(DENIED); }
            data.open()?;
            let bytes = data.header.get().ok_or(DENIED)?;
            if bytes.len() != input.len || Sha256::digest(bytes)[..] != digest[..] {
                return Err(DENIED);
            }
        }
        self.grant(fs)
    }

    pub(crate) fn tool_grant(&self, fs: &MemoryVolume) -> Result<()> {
        self.check_main(fs)?;
        if let Some(tool) = self.plan.tool.as_ref() {
            tool.check(fs)?;
        }
        Ok(())
    }

    pub(super) fn tool_open(&self, key: &str, access: &Access<'_>) -> Result<()> {
        #[cfg(feature = "source-widget")]
        if let Some(tool) = self.plan.tool.as_ref().filter(|t| t.widget.as_ref().is_some_and(|w| w.guest == key)) {
            if let Access::Volume(fs) = access { tool.check(fs)?; }
            if !self.tool.as_ref().and_then(|t| t.widget.as_ref()).is_some_and(|m| m.authorized()) {
                return Err(DENIED);
            }
        }
        if let Some(tool) = self.plan.tool.as_ref().filter(|t| t.input.guest == key) {
            if let Access::Volume(fs) = access {
                tool.check(fs)?;
            }
            if !tool.input.current() || !self.tool.as_ref().is_some_and(|t| t.file.authorized()) {
                return Err(DENIED);
            }
        }
        Ok(())
    }

    /// This disk-backed pair also needs its original namespace owner,
    /// active executable mapping and authenticated system. A compact client
    /// keeps its existing independently verified tool policy.
    #[cfg(feature = "source-crashpad")]
    pub(crate) fn authorizes_caller(&self, store: &Store, vm: &crate::memory::Memory) -> bool {
        use orbita_compat::native::image::source::crashpad::{BROWSER_BYTES, OWNER};
        let main = &self.plan.main;
        if main.disk.strip_prefix("/programs/") != Some(OWNER) { return true; }
        let Some(tool) = &self.plan.tool else { return false };
        let parent = main.guest.as_str();
        if main.len != BROWSER_BYTES || !main.current()
            || store.resolve(parent).as_deref() != Ok(parent)
            || store.files.contains_key(parent) || store.links.contains_key(parent)
            || store.dirs.contains(parent) || store.hardlinks.contains_key(parent)
            || store.command_images.contains_key(parent) || store.modes.get(parent) != Some(&0o555)
            || !store.pending.owner.as_ref().is_some_and(|owner| owner.owns_source(&main.source))
            || !store.pending.files.get(parent).is_some_and(|file| file.owns_source(&main.source))
            || !store.pending.system.as_ref().is_some_and(|system| system.authorized())
        {
            return false;
        }
        match store.links.get("/proc/self/exe").map(|s| s.as_str()) {
            Some(active) if active == parent => vm.active_source(&main.source),
            Some(active) if active == tool.input.guest => vm.active_source(&tool.input.source),
            _ => false,
        }
    }

    pub(crate) fn program(
        &self, store: &Store, access: Option<&Access<'_>>, raw: &str, path: &str, key: &str,
    ) -> Result<Option<&SourceMain>> {
        let Some(tool) = self.plan.tool.as_ref().filter(|t| t.input.guest == key) else {
            return Ok(None);
        };
        let name = key.rsplit('/').next().ok_or(DENIED)?;
        if raw != key && raw != "/proc/self/exe" && raw.strip_prefix("./").unwrap_or(raw) != name {
            return Err(DENIED);
        }
        self.open(access, raw, path, key, 0)?;
        let verified = self.tool.as_ref().ok_or(DENIED)?;
        if store.resolve(key)? != key || store.files.contains_key(key)
            || store.links.contains_key(key) || store.hardlinks.contains_key(key)
            || store.command_images.contains_key(key) || store.modes.get(key) != Some(&0o555)
            || !store.pending.files.get(key).is_some_and(|p| Rc::ptr_eq(p, &verified.member))
        {
            return Err(DENIED);
        }
        Ok(Some(&tool.main))
    }
}
