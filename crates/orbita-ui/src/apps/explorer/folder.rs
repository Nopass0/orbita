//! An explicit, one-shot launch from Files. Navigation uses the existing
//! Explorer. The application and directory menus have different owners so a
//! choice from one menu cannot be applied to a different command or row.
use super::*;
use crate::{
    system::source_window::{Failure, Folder, Selection},
    ui::{Id, MenuItem},
};
use orbita_abi::appearance::Language;

pub(super) struct Picker {
    path: String,
    program: Selection,
    confirmation: Option<(usize, Folder)>,
}

impl Picker {
    pub(super) fn hint(&self, lang: Language) -> String {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        format!(
            "{} · {name} · {}",
            lang.text("Нажмите правой кнопкой на папку", "Right-click a folder"),
            lang.text("Esc — отмена", "Esc to cancel")
        )
    }

    fn menu(&mut self, cx: &mut AppCx, path: &str) -> Vec<MenuItem> {
        let lang = cx.settings.language;
        self.confirmation = None;
        let mut items = alloc::vec![
            MenuItem::new(
                lang.text("Открыть папку", "Open folder"),
                Some(Icon::IFolder)
            ),
            MenuItem::new(lang.text("Отменить выбор", "Cancel selection"), None),
            MenuItem::sep(),
        ];
        // Escape control and bidirectional formatting characters in file
        // names. A clipped path is insufficient to authorize a write.
        let program = format!(
            "{}  {}",
            lang.text("Программа", "Application"),
            self.path.escape_debug()
        );
        let folder = format!("{}  {}", lang.text("Папка", "Folder"), path.escape_debug());
        let warning = lang.text(
            "Программа сможет читать, изменять и удалять файлы.",
            "The app can read, change and delete files.",
        );
        let fits = [&*program, &*folder, warning].iter().all(|line| {
            cx.ui.p.measure(&text::BODY_MD, line) + 106. <= cx.ui.monitor_at(cx.ui.mouse).w
        });
        if !fits {
            items.push(MenuItem::caption(
                lang.text(
                    "Путь не помещается на экране.",
                    "The path does not fit on screen.",
                ),
                None,
            ));
        } else if let Some(folder_id) = cx.sys.pick_source_folder(path) {
            items.push(MenuItem::caption(&program, None));
            items.push(MenuItem::caption(&folder, None));
            items.push(MenuItem::caption(warning, None));
            self.confirmation = Some((items.len(), folder_id));
            items.push(MenuItem::new(
                lang.text("Разрешить запись и запустить", "Allow writes and run"),
                Some(Icon::IPlay),
            ));
        } else {
            items.push(MenuItem::caption(
                lang.text(
                    "Выберите свою папку с правом записи.",
                    "Choose a writable folder you own.",
                ),
                None,
            ));
        }
        items
    }
}

impl ExplorerApp {
    pub(super) fn source_menu(
        &mut self,
        cx: &mut AppCx,
        owner: Id,
        mut items: Vec<MenuItem>,
    ) -> (Id, Vec<MenuItem>) {
        if cx.ui.touch || !cx.focused {
            return (owner, items);
        }
        if let Target::Directory(path) = &self.context
            && let Some(picker) = &mut self.folder
        {
            return (cx.id("folder-confirm"), picker.menu(cx, path));
        }
        let lang = cx.settings.language;
        if let Some(source) = &self.source
            && self.context.path().is_some_and(|p| source.matches(p))
            && self.context.choice(0) == Some(Action::Open)
            && let Some(item) = items.first_mut()
        {
            if source.permitted() {
                item.label = lang.text("Запустить в окне", "Run in window").into();
                items.insert(
                    1,
                    MenuItem::new(
                        lang.text("Запустить с папкой…", "Run with folder…"),
                        Some(Icon::IFolder),
                    ),
                );
                #[cfg(feature = "source-desktop-disk")]
                if self.folder.is_none() && source.mounted()
                    && let Some(path) = self.context.path()
                    && let Some(title) = cx.sys.source_tcp_candidate(path)
                {
                    items.insert(2, MenuItem::new(
                        lang.text("Запустить с сетью", "Run with network"),
                        Some(Icon::IGlobe),
                    ).submenu(alloc::vec![
                        MenuItem::caption(lang.text("Проверка файла", "Verify file"), None),
                        MenuItem::caption(title, None),
                        MenuItem::caption("TCP · 80, 443, 5222", None),
                        MenuItem::caption(lang.text("Без доступа к папкам", "No folder access"), None),
                        MenuItem::sep(),
                        MenuItem::new(lang.text("Отмена", "Cancel"), None),
                        MenuItem::new(lang.text("Разрешить один раз", "Allow once"), Some(Icon::IPlay)),
                    ]));
                    return (cx.id("source-tcp-menu"), items);
                }
                return (cx.id("source-menu"), items);
            }
            item.label = lang.text("Открыть", "Open").into();
        }
        (owner, items)
    }

    pub(super) fn source_choice(&mut self, cx: &mut AppCx) -> bool {
        let choice = cx.ui.take_popup_path(cx.id("source-menu"));
        #[cfg(feature = "source-desktop-disk")]
        let choice = if let Some((row, child)) = cx.ui.take_popup_path(cx.id("source-tcp-menu")) {
            // Only the explicit leaf in this exact menu grants consent.
            // Opening the branch and pressing Enter defaults to Cancel.
            if row == 2 {
                if child == Some(6) && cx.focused && !cx.ui.touch && self.folder.is_none()
                    && let Some(path) = self.context.path()
                    && let Some(program) = self.source.take().filter(|s| s.mounted() && s.matches(path))
                    && cx.sys.start_picked_source_tcp(path, &program).is_err()
                {
                    let lang = cx.settings.language;
                    cx.notify(Notice::new(
                        lang.text("Запуск отменён", "Launch cancelled"),
                        lang.text("Проверьте файл и выберите его снова.", "Check the file and select it again."),
                        Status::Danger,
                    ));
                }
                return true;
            }
            Some((row - usize::from(row > 2), child))
        } else { choice };
        if let Some((index, child)) = choice {
            if !cx.focused || cx.ui.touch {
                return true;
            }
            if index == 1 {
                if child.is_none()
                    && let Some(path) = self.context.path()
                    && let Some(program) = self
                        .source
                        .take()
                        .filter(|s| s.permitted() && s.matches(path))
                {
                    self.folder = Some(Picker {
                        path: path.into(),
                        program,
                        confirmation: None,
                    });
                }
            } else {
                self.context_action((index - usize::from(index > 1), child), cx);
            }
            return true;
        }
        let menu = cx.id("folder-confirm");
        let Some(index) = cx.ui.take_popup_result(menu) else {
            if !cx.ui.popup_open_for(menu)
                && self
                    .folder
                    .as_ref()
                    .is_some_and(|p| p.confirmation.is_some())
            {
                self.folder = None;
            }
            return false;
        };
        let Some(mut picker) = self.folder.take() else {
            return true;
        };
        if !cx.focused || cx.ui.touch {
            return true;
        }
        match index {
            0 => {
                if let Target::Directory(path) = self.context.clone() {
                    picker.confirmation = None;
                    self.folder = Some(picker);
                    self.go(&path, cx.sys);
                }
            }
            _ => {
                if let Some((row, folder)) = picker.confirmation
                    && row == index
                    && let Err(reason) =
                        cx.sys
                            .start_picked_source(&picker.path, &picker.program, Some(folder))
                {
                    let lang = cx.settings.language;
                    let message = match reason {
                        Failure::Changed => lang.text(
                            "Выберите программу и папку снова.",
                            "Select the app and folder again.",
                        ),
                        Failure::Access => lang.text(
                            "Проверьте права на программу и папку.",
                            "Check app and folder permissions.",
                        ),
                        Failure::Unavailable => lang.text(
                            "Программа или библиотеки недоступны.",
                            "The app or its libraries are unavailable.",
                        ),
                    };
                    cx.notify(Notice::new(
                        lang.text("Запуск отменён", "Launch cancelled"),
                        message,
                        Status::Danger,
                    ));
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
