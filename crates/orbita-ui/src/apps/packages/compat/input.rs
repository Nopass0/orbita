//! A foreground stdin transfer or a single read-only window document.
//! The picker and drag target retain only names and immutable identities.
//! The program never receives a filesystem handle or a parent directory.
mod view;

use super::*;
use crate::system::FileSnapshot;
use alloc::boxed::Box;
use orbita_compat::{Error, MAX_INPUT, Task};

const LIMIT: usize = 64;
const FOLDERS: [&str; 5] = [
    "/home/user",
    "/home/user/Документы",
    "/home/user/Загрузки",
    "/home/user/Documents",
    "/home/user/Downloads",
];

#[derive(Clone)]
struct File {
    path: String,
    stamp: FileSnapshot,
}

impl File {
    fn current(&self, sys: &dyn SystemPort) -> bool {
        sys.share_snapshot(&self.path) == Some(self.stamp)
    }

    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
}

#[derive(Clone)]
enum Choice {
    Empty,
    File(File),
    Revoked,
}

#[derive(Clone)]
pub(in crate::apps::packages) struct Binding {
    source: File,
    choice: Choice,
    document: bool,
}

impl Binding {
    pub(super) fn capture(
        sys: &dyn SystemPort,
        path: &str,
        initial: Option<FileSnapshot>,
        document: bool,
    ) -> Option<Box<Self>> {
        let stamp = initial?;
        if !orbita_compat::user_path(path) || sys.share_snapshot(path) != Some(stamp) {
            return None;
        }
        Some(Box::new(Self {
            source: File {
                path: String::from(path),
                stamp,
            },
            choice: Choice::Empty,
            document,
        }))
    }

    pub(super) fn ready(&self, sys: &dyn SystemPort) -> bool {
        match &self.choice {
            Choice::Empty => true,
            Choice::Revoked => false,
            Choice::File(file) => file.current(sys) && self.source.current(sys),
        }
    }

    pub(super) fn attach(&self, task: Task, sys: &dyn SystemPort) -> Result<Task, Error> {
        if self.document {
            return Err(Error::Changed);
        }
        match self.read(sys)? {
            Some(data) => task.with_stdin(data),
            None => Ok(task),
        }
    }

    pub(super) fn attach_window(
        &self,
        task: Task,
        sys: &mut dyn SystemPort,
    ) -> Result<Task, Error> {
        if !self.document || !self.ready(sys) {
            return Err(Error::Changed);
        }
        match &self.choice {
            Choice::Empty => task.with_window(),
            Choice::Revoked => Err(Error::Changed),
            Choice::File(file) => {
                // Revalidate the reader as well as the document at the
                // explicit Run decision. No executable path is resolved by
                // the worker and it cannot substitute another file later.
                let source = sys
                    .pin_shared_file(&self.source.path, self.source.stamp)
                    .ok_or(Error::Changed)?;
                if !task.same_source(&source) {
                    return Err(Error::Changed);
                }
                let bytes = sys
                    .pin_shared_file(&file.path, file.stamp)
                    .ok_or(Error::Changed)?;
                if bytes.len() as u64 != file.stamp.size() || !self.ready(sys) {
                    return Err(Error::Changed);
                }
                task.with_window_document(file.name(), bytes)
            }
        }
    }

    fn read(&self, sys: &dyn SystemPort) -> Result<Option<Vec<u8>>, Error> {
        match &self.choice {
            Choice::Empty => Ok(None),
            Choice::Revoked => Err(Error::Changed),
            Choice::File(file) => {
                if file.stamp.size() > MAX_INPUT as u64 || !self.ready(sys) {
                    return Err(Error::Changed);
                }
                let mut data = Vec::new();
                if !matches!(
                    file.stamp
                        .read_step_bounded(sys, &file.path, &mut data, MAX_INPUT),
                    Ok(true)
                ) || !self.ready(sys)
                {
                    return Err(Error::Changed);
                }
                Ok(Some(data))
            }
        }
    }
}

impl Reviewed {
    pub(super) fn input(&self) -> Option<&Binding> {
        match self {
            Self::Binary { input, .. } => input.as_deref(),
            Self::Java { .. } => None,
        }
    }

    fn input_mut(&mut self) -> Option<&mut Binding> {
        match self {
            Self::Binary { input, .. } => input.as_deref_mut(),
            Self::Java { .. } => None,
        }
    }

    // Running once grants no permission to read the same file after Edit,
    // Cancel in the installer, or a later window operation.
    pub(in crate::apps::packages) fn without_input(&self) -> Self {
        let mut next = self.clone();
        if let Some(binding) = next.input_mut() {
            binding.choice = Choice::Empty;
        }
        next
    }
}

pub(in crate::apps::packages) enum InputAction {
    Open,
    Use(usize),
    Clear,
}

pub(in crate::apps::packages) struct Picker {
    program: Reviewed,
    next: usize,
    files: Vec<File>,
}

impl Picker {
    pub(in crate::apps::packages) fn cancel(&self) -> Panel {
        Panel::Review(self.program.clone())
    }

    pub(super) fn program(&self) -> &Reviewed {
        &self.program
    }

    // At most one personal directory per frame. Append only, so a pointer
    // press never moves to another item when later folders finish loading.
    fn advance(&mut self, cx: &mut AppCx) {
        let Some(&dir) = FOLDERS.get(self.next) else {
            return;
        };
        let Some(binding) = self.program.input() else {
            return;
        };
        if self.files.len() == LIMIT || !binding.source.current(cx.sys) {
            return;
        }
        self.next += 1;
        cx.ui.anims.mark_active();
        let mut entries = cx.sys.list_dir(dir).unwrap_or_default();
        entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            if self.files.len() == LIMIT {
                break;
            }
            if entry.is_dir
                || (!binding.document && entry.size > MAX_INPUT as u64)
                || entry.name.starts_with(['.', ' '])
                || entry.name.ends_with(' ')
                || entry.name.contains('/')
                || entry.name.is_empty()
            {
                continue;
            }
            let path = format!("{dir}/{}", entry.name);
            if !orbita_compat::user_path(&path)
                || (binding.document && !Packages::can_offer_path(&path))
                || path == binding.source.path
                || candidate(&path)
                || installer(&path)
                || path.to_ascii_lowercase().ends_with(".apk")
            {
                continue;
            }
            if let Some(stamp) = cx
                .sys
                .share_snapshot(&path)
                .filter(|s| s.size() == entry.size)
            {
                self.files.push(File { path, stamp });
            }
        }
    }
}

impl Panel {
    pub(in crate::apps::packages) fn accepts_document(&self) -> bool {
        matches!(self, Self::Review(p) if p.input().is_some_and(|b| b.document))
    }

    pub(super) fn has_document(&self) -> bool {
        matches!(self, Self::Review(p) if p.input().is_some_and(|b| {
            b.document && matches!(b.choice, Choice::File(_))
        }))
    }

    /// Stage only the identity. Dropping never runs or approves a program.
    pub(in crate::apps::packages) fn with_document(
        &self,
        path: &str,
        sys: &dyn SystemPort,
    ) -> Option<Self> {
        let Self::Review(program) = self else {
            return None;
        };
        let mut program = program.clone();
        let binding = program.input_mut()?;
        if !binding.document
            || !binding.source.current(sys)
            || path == binding.source.path
            || !Packages::can_offer_path(path)
            || !orbita_compat::user_path(path)
        {
            return None;
        }
        binding.choice = Choice::File(File {
            path: String::from(path),
            stamp: sys.share_snapshot(path)?,
        });
        Some(Self::Review(program))
    }

    pub(in crate::apps::packages) fn input_action(
        &self,
        cx: &AppCx,
        action: InputAction,
    ) -> Option<Self> {
        if !cx.focused {
            return None;
        }
        match (self, action) {
            (Self::Review(program), InputAction::Open)
                if program.input().is_some_and(|b| {
                    !matches!(b.choice, Choice::Empty)
                        || cx.ui.views.packages.compat_input.contains(0)
                }) =>
            {
                Some(Self::Input(Box::new(Picker {
                    program: program.clone(),
                    next: 0,
                    files: Vec::new(),
                })))
            }
            (Self::Input(picker), InputAction::Clear) => {
                Some(Self::Review(picker.program.without_input()))
            }
            (Self::Input(picker), InputAction::Use(index))
                if cx.ui.views.packages.compat_input.contains(0) =>
            {
                let file = picker.files.get(index)?;
                let mut program = picker.program.clone();
                let binding = program.input_mut()?;
                if !file.current(cx.sys) || !binding.source.current(cx.sys) {
                    return Some(Self::unavailable(Error::Changed));
                }
                binding.choice = Choice::File(file.clone());
                Some(Self::Review(program))
            }
            _ => None,
        }
    }

    pub(in crate::apps::packages) fn revoke_input(&self) -> Option<Self> {
        let mut program = match self {
            Self::Input(picker) => picker.program.clone(),
            Self::Review(program) if matches!(program.input()?.choice, Choice::File(_)) => {
                program.clone()
            }
            _ => return None,
        };
        let binding = program.input_mut()?;
        if !matches!(binding.choice, Choice::Empty) {
            binding.choice = Choice::Revoked;
        }
        Some(Self::Review(program))
    }
}

#[cfg(all(test, feature = "system"))]
#[test]
fn file_input_delivers_only_the_chosen_bytes_and_checks_both_versions() {
    use crate::system::DemoSystem;
    let mut sys = DemoSystem::boxed();
    let source = "/home/user/selected.orbimg";
    let path = "/home/user/test.bin";
    sys.write_file(source, b"original").unwrap();
    let stamp = sys.share_snapshot(source);
    assert!(Binding::capture(sys.as_ref(), "/home/user/../etc/file", stamp, false).is_none());
    let mut binding = Binding::capture(sys.as_ref(), source, stamp, false).unwrap();
    assert_eq!(binding.read(sys.as_ref()), Ok(None));
    for length in [0, 13, MAX_INPUT, MAX_INPUT + 1] {
        let bytes: Vec<u8> = (0..length).map(|i| i as u8).collect();
        sys.write_file(path, &bytes).unwrap();
        binding.choice = Choice::File(File {
            path: path.into(),
            stamp: sys.share_snapshot(path).unwrap(),
        });
        if length <= MAX_INPUT {
            assert_eq!(binding.read(sys.as_ref()), Ok(Some(bytes)));
        } else {
            assert_eq!(binding.read(sys.as_ref()), Err(Error::Changed));
        }
        sys.write_file(path, b"other data").unwrap();
        assert_eq!(binding.read(sys.as_ref()), Err(Error::Changed));
    }
    binding.choice = Choice::File(File {
        path: path.into(),
        stamp: sys.share_snapshot(path).unwrap(),
    });
    sys.write_file(source, b"replaced").unwrap();
    assert_eq!(binding.read(sys.as_ref()), Err(Error::Changed));
    assert!(Binding::capture(sys.as_ref(), source, stamp, false).is_none());
}
