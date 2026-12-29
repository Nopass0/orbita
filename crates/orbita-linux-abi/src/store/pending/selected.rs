//! A checked window may replace its own image from the original descriptor.
//! The file in the namespace and the current address space must both hold
//! the very same admitted source. No program selection by user-supplied name.
use super::{Bytes, Member, Rc, Store};
use crate::{image::command::INTERPRETER, memory::Memory, runtime::console::linked::SourceMain};
#[cfg(feature = "source-desktop-index")]
use super::Reader;

pub(crate) struct Selected {
    pub(crate) main: SourceMain,
    // One weak identity per address space. No file data or page cache.
    #[cfg(feature = "source-reuse")]
    session: Rc<()>,
    file: Rc<Member>,
    interpreter: Bytes,
    #[cfg(feature = "source-desktop-index")]
    system: Option<Rc<dyn Reader>>,
}

impl Selected {
    pub(crate) fn requested(&self, name: &str) -> bool {
        name == "/proc/self/exe" || name == self.file.name
    }

    #[cfg(feature = "source-reuse")]
    pub(crate) fn owns_mapping(&self, vm: &Memory) -> bool {
        vm.has_selection(&self.session)
    }

    pub(crate) fn active(&self, fs: &Store, vm: &Memory, key: &str) -> bool {
        #[cfg(feature = "source-reuse")]
        if !self.owns_mapping(vm) {
            return false;
        }
        self.matches(fs, vm, key)
    }

    pub(crate) fn activate(&self, fs: &Store, vm: &mut Memory, key: &str) -> bool {
        if !self.matches(fs, vm, key) {
            return false;
        }
        #[cfg(feature = "source-reuse")]
        if !vm.bind_selection(&self.session) {
            return false;
        }
        #[cfg(feature = "source-reuse-stats")]
        vm.observe_selection();
        true
    }

    /// Checked on the old image before the atomic exchange and on the
    /// replacement before start_loaded publishes any new proc records.
    fn matches(&self, fs: &Store, vm: &Memory, key: &str) -> bool {
        let Some(source) = self.main.disk_source() else { return false };
        if key != self.file.name || super::super::is_kernel_tree(key)
            || fs.links.get("/proc/self/exe").map(|s| s.as_str()) != Some(key)
            || fs.resolve(key).as_deref() != Ok(key)
            || fs.command(key).is_some() || fs.links.contains_key(key)
            || fs.dirs.contains(key) || fs.files.contains_key(key) || fs.hardlinks.contains_key(key)
            || fs.modes.get(key) != Some(&0o555)
            || fs.command_images.len() != 1
            || !fs.command_images.get(INTERPRETER).is_some_and(|i| Rc::ptr_eq(i, &self.interpreter))
            || fs.pending.primary.is_some()
            || !fs.pending.files.get(key).is_some_and(|p| Rc::ptr_eq(p, &self.file))
            || !fs.pending.owner.as_ref().is_some_and(|o| Rc::ptr_eq(o, &self.file.reader))
            || self.file.reader.allows_full() || !self.file.owns_source(source)
            || !vm.active_source(source)
        {
            return false;
        }
        #[cfg(feature = "source-desktop-index")]
        match (&self.system, &fs.pending.system) {
            (Some(expected), Some(actual)) if Rc::ptr_eq(expected, actual) && actual.authorized() => {}
            (None, None) => {}
            _ => return false,
        }
        #[cfg(feature = "source-resources")]
        if let Some(data) = &fs.resources {
            return data.owns_main(key, source);
        }
        key.starts_with("/usr/bin/")
    }
}

impl Store {
    /// Initial activation only. Incomplete or resident plans do not create
    /// an exec capability. The retained plan owns offsets, never a file copy.
    pub(crate) fn retain_selected_main(&mut self, path: &str, main: SourceMain, vm: &mut Memory) {
        let Some(file) = self.pending.files.get(path) else { return };
        let Some(interpreter) = self.command_images.get(INTERPRETER) else { return };
        let selected = Selected {
            main, file: file.clone(), interpreter: interpreter.clone(),
            #[cfg(feature = "source-reuse")]
            session: Rc::new(()),
            #[cfg(feature = "source-desktop-index")]
            system: self.pending.system.clone(),
        };
        if self.pending.selected.is_none() && selected.activate(self, vm, path) {
            self.pending.selected = Some(Rc::new(selected));
        }
    }
}
