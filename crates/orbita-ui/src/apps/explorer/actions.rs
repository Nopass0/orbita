//! Typed context actions and literal script command encoding.

use alloc::{string::String, vec::Vec};
use crate::{icons::Icon, system::DirEntry, ui::MenuItem};
use super::tags::{Tag, Tags};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Background,
    Directory(String),
    File { path: String, script: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Open, Run, Copy, Delete, Tag(Tag), Separator, NewDir, NewFile, Refresh, Terminal,
}

impl Target {
    pub(crate) fn entry(path: String, entry: &DirEntry) -> Self {
        if entry.is_dir { Self::Directory(path) }
        else {
            let script = entry.name.rsplit_once('.').is_some_and(|(stem, ext)|
                !stem.is_empty() && ext.eq_ignore_ascii_case("sh"));
            Self::File { path, script }
        }
    }

    fn actions(&self) -> &[Action] {
        use Action::*;
        use super::tags::Tag::{Work, Archive};
        match self {
            Self::Background => &[NewDir, NewFile, Refresh, Terminal],
            Self::Directory(_) => &[Open, Terminal, Copy, Tag(Work), Tag(Archive), Separator, Delete],
            Self::File { script: true, .. } => &[Open, Run, Copy, Tag(Work), Tag(Archive), Separator, Delete],
            Self::File { script: false, .. } => &[Open, Copy, Tag(Work), Tag(Archive), Separator, Delete],
        }
    }

    pub(crate) fn items(&self, tags: &Tags) -> Vec<MenuItem> {
        use Action::*;
        self.actions().iter().map(|a| match a {
            Open if matches!(self, Self::Directory(_)) => MenuItem::new("Открыть папку", Some(Icon::IFolder)).kbd("Enter"),
            Open if self.path().is_some_and(super::image_path) => MenuItem::new("Открыть в Изображениях", Some(Icon::IImage)),
            Open => MenuItem::new("Открыть в редакторе", Some(Icon::ICode)).kbd("Enter"),
            Run => MenuItem::new("Запустить скрипт", Some(Icon::ITerminal)),
            Copy => MenuItem::new("Копировать путь", Some(Icon::ICopy)),
            Tag(tag) => MenuItem::new(tag.title(), None)
                .checked(self.path().is_some_and(|path| tags.has(*tag, path))),
            Delete => MenuItem::new("Удалить", Some(Icon::ITrash)).kbd("Del").danger(),
            Separator => MenuItem::sep(),
            NewDir => MenuItem::new("Новая папка", Some(Icon::IPlus)),
            NewFile => MenuItem::new("Новый файл", Some(Icon::IFile)),
            Refresh => MenuItem::new("Обновить", Some(Icon::IRestore)),
            Terminal => MenuItem::new("Открыть терминал здесь", Some(Icon::ITerminal)),
        }).collect()
    }

    pub(crate) fn choice(&self, index: usize) -> Option<Action> {
        self.actions().get(index).copied()
    }

    pub(crate) fn path(&self) -> Option<&str> {
        match self {
            Self::Background => None,
            Self::Directory(path) | Self::File { path, .. } => Some(path),
        }
    }
}

/// Encodes an absolute script path as a literal single shell argument.
/// Control characters are not accepted as UI script paths.
pub(crate) fn script_command(path: &str) -> Option<String> {
    if !path.starts_with('/') || path.chars().any(char::is_control) { return None; }
    let mut command = String::from("sh '");
    for ch in path.chars() {
        if ch == '\'' { command.push_str("'\\''"); }
        else { command.push(ch); }
    }
    command.push('\'');
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menus_distinguish_folders_documents_and_scripts() {
        assert_eq!(Target::Directory("/x".into()).choice(1), Some(Action::Terminal));
        assert_eq!(Target::File { path: "/x".into(), script: false }.choice(1), Some(Action::Copy));
        assert_eq!(Target::File { path: "/x.sh".into(), script: true }.choice(1), Some(Action::Run));
        assert_eq!(script_command("relative.sh"), None);
        assert_eq!(script_command("/a\nb.sh"), None);
    }

    #[test]
    #[cfg(feature = "system")]
    fn script_name_is_literal_even_with_spaces_quotes_and_shell_syntax() {
        let mut sys = crate::system::DemoSystem::boxed();
        let path = "/home/user/а'; touch extra; $b.sh";
        sys.write_file(path, b"echo selected > proof.txt\n").unwrap();
        let result = sys.exec_at(&mut String::from("/home/user"), &script_command(path).unwrap());
        assert_eq!(result.status, 0, "{result:?}");
        assert_eq!(sys.read_file("/home/user/proof.txt").unwrap(), b"selected");
        assert!(sys.read_file("/home/user/extra").is_err());
    }
}
