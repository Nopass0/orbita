//! Typed context actions and literal script command encoding.

use alloc::{string::String, vec::Vec};
use crate::{icons::Icon, system::DirEntry, ui::MenuItem};
use super::tags::{Tag, Tags};
use super::AppKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Background,
    Directory(String),
    File { path: String, script: bool, nearby: bool, apps: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Open, OpenWith, OpenIn(AppKind), Labels, Run, Wallpaper, InstallIcon, Share, ShareWithApp, Copy, Delete, Tag(Tag), Separator, NewDir, NewFile, Refresh, Terminal,
}

impl Target {
    pub(crate) fn entry(path: String, entry: &DirEntry, connected: bool, apps: bool) -> Self {
        if entry.is_dir { Self::Directory(path) }
        else {
            let script = entry.name.rsplit_once('.').is_some_and(|(stem, ext)|
                !stem.is_empty() && ext.eq_ignore_ascii_case("sh"));
            // Freeze the menu order for this popup. A disconnect or hotplug
            // cannot change the action behind a row while a finger is down.
            let nearby = connected && crate::system::nearby::source(&path).is_some();
            let apps = apps && crate::apps::packages::Packages::can_offer_path(&path);
            Self::File { path, script, nearby, apps }
        }
    }

    fn actions(&self) -> Vec<Action> {
        use Action::*;
        let mut actions = match self {
            Self::Background => return alloc::vec![NewDir, NewFile, Refresh, Terminal],
            Self::Directory(_) => alloc::vec![Open, Terminal, Copy],
            Self::File { script: true, .. } => alloc::vec![Open, Run, Copy],
            Self::File { path, .. } if super::image_path(path) => alloc::vec![Open, Wallpaper, Copy],
            Self::File { .. } => alloc::vec![Open, Copy],
        };
        if self.path().is_some_and(|p| p.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png")))
            && matches!(self, Self::File {..}) {
            actions.push(InstallIcon);
        }
        if matches!(self, Self::File { apps: true, .. }) {
            actions.push(ShareWithApp);
        }
        if matches!(self, Self::File { nearby: true, .. }) {
            actions.push(Share);
        }
        if let Self::File { path, .. } = self {
            if path.rsplit_once('.').is_some_and(|(_, ext)| {
                ["html", "htm", "txt", "md", "js", "mjs", "css", "json", "xml", "svg"]
                    .iter().any(|e| ext.eq_ignore_ascii_case(e))
            }) {
                actions.push(OpenWith);
            }
        }
        actions.extend([Labels, Separator, Delete]);
        actions
    }

    pub(crate) fn items_in(&self, tags: &Tags, lang: orbita_abi::appearance::Language) -> Vec<MenuItem> {
        use Action::*;
        self.actions().iter().map(|a| match a {
            Open if matches!(self, Self::Directory(_)) => MenuItem::new(lang.text("Открыть папку", "Open folder"), Some(Icon::IFolder)).kbd("Enter"),
            Open if self.path().is_some_and(super::wave_path) => MenuItem::new(lang.text("Воспроизвести", "Play"), Some(Icon::IVolume)),
            Open if self.path().is_some_and(super::image_path) => MenuItem::new(lang.text("Открыть в Изображениях", "Open in Photos"), Some(Icon::IImage)),
            Open if self.path().is_some_and(|p| super::AppKind::document(p) != super::AppKind::Editor) =>
                MenuItem::new(lang.text("Открыть","Open"),Some(Icon::IFile)).kbd("Enter"),
            Open => MenuItem::new(lang.text("Открыть в редакторе", "Open in Editor"), Some(Icon::ICode)).kbd("Enter"),
            Wallpaper => MenuItem::new(lang.text("Сделать фоном", "Set as wallpaper"), Some(Icon::IPalette)),
            ShareWithApp => MenuItem::new(lang.text("Передать в приложение…", "Share with app…"), Some(Icon::IArchive)),
            Share => MenuItem::new(lang.text("Передать рядом…", "Share nearby…"), Some(Icon::IShare)),
            InstallIcon => MenuItem::new(lang.text("В коллекцию значков","Add to icon library"),Some(Icon::IPlus)),
            Run => MenuItem::new(lang.text("Запустить скрипт", "Run script"), Some(Icon::ITerminal)),
            Copy => MenuItem::new(lang.text("Копировать путь", "Copy path"), Some(Icon::ICopy)),
            OpenWith => MenuItem::new(lang.text("Открыть с помощью", "Open with"), Some(Icon::IOpenExternal))
                .submenu(alloc::vec![
                    MenuItem::new(lang.text("Редактор", "Editor"), Some(Icon::ICode)),
                    MenuItem::new(lang.text("Браузер", "Browser"), Some(Icon::IGlobe)),
                ]),
            Labels => MenuItem::new(lang.text("Метки", "Tags"), Some(Icon::IBookmark))
                .submenu(super::tags::Tag::ALL.into_iter().map(|tag|
                    MenuItem::new(tag.title(lang), Some(tags.icon(tag))).image(tags.custom(tag))
                        .checked(self.path().is_some_and(|path| tags.has(tag, path)))
                ).collect()),
            OpenIn(_) | Tag(_) => unreachable!("child choices only"),
            Delete => MenuItem::new(lang.text("Удалить", "Delete"), Some(Icon::ITrash)).kbd("Del").danger(),
            Separator => MenuItem::sep(),
            NewDir => MenuItem::new(lang.text("Новая папка", "New folder"), Some(Icon::IPlus)),
            NewFile => MenuItem::new(lang.text("Новый файл", "New file"), Some(Icon::IFile)),
            Refresh => MenuItem::new(lang.text("Обновить", "Refresh"), Some(Icon::IRestore)),
            Terminal => MenuItem::new(lang.text("Открыть терминал здесь", "Open terminal here"), Some(Icon::ITerminal)),
        }).collect()
    }

    pub(crate) fn choice(&self, index: usize) -> Option<Action> {
        self.actions().get(index).copied()
    }

    pub(crate) fn select(&self, index: usize, child: Option<usize>) -> Option<Action> {
        match (self.choice(index)?, child) {
            (Action::Labels, Some(n)) => Tag::ALL.get(n).copied().map(Action::Tag),
            (Action::OpenWith, Some(n)) => [AppKind::Editor, AppKind::Browser]
                .get(n).copied().map(Action::OpenIn),
            (Action::Labels | Action::OpenWith, None) | (_, Some(_)) => None,
            (action, None) => Some(action),
        }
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
    fn submenu_rows_are_scoped_and_never_implicitly_delete_or_execute() {
        let target = Target::File { path: "/style.CSS".into(), script: false, nearby: false, apps: false };
        let rows = target.actions();
        let tags = rows.iter().position(|v| *v == Action::Labels).unwrap();
        let with = rows.iter().position(|v| *v == Action::OpenWith).unwrap();
        assert_eq!(target.select(with, Some(0)), Some(Action::OpenIn(AppKind::Editor)));
        assert_eq!(target.select(with, Some(1)), Some(Action::OpenIn(AppKind::Browser)));
        assert_eq!(target.select(with, None), None);
        assert_eq!(target.select(with, Some(2)), None);
        for (i, tag) in Tag::ALL.into_iter().enumerate() {
            assert_eq!(target.select(tags, Some(i)), Some(Action::Tag(tag)));
        }
        assert_eq!(target.select(tags, None), None);
        assert_eq!(target.select(tags, Some(Tag::ALL.len())), None);
        assert_eq!(target.select(rows.len() - 1, Some(0)), None);
        assert_eq!(target.select(rows.len() - 1, None), Some(Action::Delete));
        assert!(!Target::Directory("/style.CSS".into()).actions().contains(&Action::OpenWith));
    }

    #[test]
    fn menus_distinguish_folders_documents_and_scripts() {
        assert_eq!(Target::Directory("/x".into()).choice(1), Some(Action::Terminal));
        assert_eq!(Target::File { path: "/x".into(), script: false, nearby: false, apps: false }.choice(1), Some(Action::Copy));
        assert_eq!(Target::File { path: "/x.sh".into(), script: true, nearby: false, apps: false }.choice(1), Some(Action::Run));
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
