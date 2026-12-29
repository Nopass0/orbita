//! A tool is an independently admitted executable, never a data member.
//! Before scheduling, retain the exact inode and its sealed disk plan.
//! Enter the checked plan only through the ordinary atomic execve switch.
use super::{Access, BAD, Bound, DENIED, DesktopFile, Input, Member, Plan, Reader, Result, Store, parent};
use crate::runtime::console::linked::SourceMain;
use alloc::{boxed::Box, format, rc::Rc, string::String, sync::Arc, vec::Vec};
use orbita_fs::{FileSource, InodeId, MemoryVolume};

pub(crate) struct Queued {
    uid: u32,
    epoch: (usize, u64),
    folder: InodeId,
    input: Input,
    main: SourceMain,
}

pub(super) struct Installed {
    file: Rc<DesktopFile>,
    member: Rc<Member>,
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
        let input = Input::bind(fs, uid, disk, guest, source, true)?;
        let folder = fs.stat_path_nofollow(parent(&input.disk)).map_err(|_| DENIED)?.inode;
        Ok(Self { uid, epoch: fs.desktop_epoch(), folder, input, main })
    }

    fn check(&self, fs: &MemoryVolume) -> Result<()> {
        if fs.desktop_epoch() != self.epoch
            || fs.stat_path_nofollow(parent(&self.input.disk)).map_err(|_| DENIED)?.inode != self.folder
        {
            return Err(DENIED);
        }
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
        Ok(Installed { file, member })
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

    pub(crate) fn tool_grant(&self, fs: &MemoryVolume) -> Result<()> {
        self.check_main(fs)?;
        if let Some(tool) = self.plan.tool.as_ref() {
            tool.check(fs)?;
        }
        Ok(())
    }

    pub(super) fn tool_open(&self, key: &str, access: &Access<'_>) -> Result<()> {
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
