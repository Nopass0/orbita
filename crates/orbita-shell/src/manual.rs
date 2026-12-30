//! Bilingual, read-only command reference shared with the windowed terminal.
//! All strings in a result come from the reference. User input stays data.

use alloc::vec::Vec;
type Labels = (&'static str, &'static str);
type Item = (&'static str, &'static str, &'static str);

// The terminal-only section is last. Other sections are also available in
// the serial console and to scripts without pulling in graphics or a locale.
#[rustfmt::skip]
const GROUPS: &[(Labels, &[Item])] = &[
    (("Начать работу", "Getting started"), &[
        ("help 2", "Страница справки", "Open a help page"),
        ("help fetch", "Найти команду", "Look up a command"),
        ("help ? сеть", "Искать по описанию", "Search descriptions"),
        ("help all", "Вся справка", "List all commands"),
        ("history", "История команд", "Command history"),
        ("clear", "Очистить экран", "Clear screen"),
        ("which CMD", "Где команда", "Find a command"),
        ("type CMD", "Проверить команду", "Inspect a command"),
    ]),
    (("Файлы и каталоги", "Files and folders"), &[
        ("pwd", "Текущий каталог", "Current directory"),
        ("ls [DIR]", "Список файлов", "List files"),
        ("lsroot", "Корневой каталог", "List root"),
        ("cd [DIR]", "Сменить каталог", "Change directory"),
        ("mkdir DIR", "Новая папка", "New folder"),
        ("touch FILE", "Новый файл", "Create a file"),
        ("cp SRC DST", "Копировать", "Copy"),
        ("mv SRC DST", "Переместить", "Move"),
    ]),
    (("Содержимое файлов", "File contents"), &[
        ("cat [FILE…]", "Прочитать текст", "Read file contents"),
        ("write FILE TEXT", "Записать заново", "Replace contents"),
        ("append FILE TEXT", "Дописать", "Append text"),
        ("rm FILE", "Удалить файл", "Remove file"),
        ("chmod MODE FILE", "Права файла", "Set file permissions"),
        ("echo TEXT", "Вывести текст", "Print text"),
        ("motd", "Приветствие", "Message of the day"),
        ("df", "Место на диске", "Disk usage"),
    ]),
    (("Фильтры и таблицы", "Filters and tables"), &[
        ("grep TEXT", "Отобрать строки", "Match lines"),
        ("head [N]", "Первые строки", "First lines"),
        ("tail [N]", "Последние строки", "Last lines"),
        ("wc", "Объём текста", "Count text"),
        ("table [FILE]", "Столбцы TSV", "Align TSV columns"),
        ("table -s , FILE", "Разделитель запятая", "Comma delimiter"),
        ("cat FILE | grep OK", "Передать вывод", "Pipe output"),
        ("echo TEXT > FILE", "Сохранить вывод", "Redirect output"),
    ]),
    (("Сеть и загрузки", "Network and downloads"), &[
        ("ifconfig", "Состояние сети", "Network status"),
        ("netcfg", "Параметры сети", "Network settings"),
        ("ping IP", "Проверить связь", "Check reachability"),
        ("fetch start URL", "Начать загрузку", "Start download"),
        ("fetch measure URL", "Измерить скорость", "Measure speed"),
        ("fetch poll", "Получено байт", "Bytes received"),
        ("fetch save FILE", "Сохранить новый файл", "Save as new file"),
        ("fetch cancel", "Отменить загрузку", "Cancel download"),
    ]),
    (("Сервер и VPN", "Server and VPN"), &[
        ("server start [PORT] [lan]", "Запустить сервер", "Start server"),
        ("server publish FILE", "Опубликовать", "Publish file"),
        ("server status", "Состояние", "Server status"),
        ("server stop", "Остановить", "Stop server"),
        ("vpn status", "Состояние VPN", "VPN status"),
        ("vpn ready / list", "Готовность и профили", "Readiness and profiles"),
        ("vpn show / up NAME.conf", "Профиль и подключение", "Show or connect"),
        ("vpn down", "Отключить VPN", "Disconnect VPN"),
    ]),
    (("Пакеты", "Packages"), &[
        ("pkg list", "Все пакеты", "Package list"),
        ("pkg info NAME", "Сведения", "Package details"),
        ("pkg install NAME", "Установить", "Install"),
        ("pkg remove NAME", "Удалить", "Remove"),
        ("apt / apt-get", "Команды пакетов", "Package commands"),
        ("apk / pacman / dnf", "Альтернативный синтаксис", "Alternative syntax"),
        ("apps", "Приложения", "Installed applications"),
        ("launch APP", "Запустить", "Launch application"),
    ]),
    (("Процессы", "Processes"), &[
        ("ps", "Таблица процессов", "Process table"),
        ("jobs", "Фоновые задания", "Background jobs"),
        ("run APP [ARGS]", "Запустить", "Run"),
        ("bg APP [ARGS]", "В фоне", "Run in background"),
        ("services", "Службы", "Services"),
        ("svcrun", "Состояние служб", "Service status"),
        ("events", "Журнал событий", "Event log"),
        ("desktop", "Сеанс оболочки", "Desktop session"),
    ]),
    (("Устройства", "Hardware"), &[
        ("uname", "Сведения об ОС", "System version"),
        ("meminfo", "ОЗУ и процессоры", "Memory and CPUs"),
        ("gpuinfo", "Видеокарта", "Graphics adapter"),
        ("vmgpu", "Тест GPU в ВМ", "Virtual GPU test"),
        ("usb status / devices", "Статус Live USB", "Live USB status"),
        ("usb sync", "Записать изменения", "Flush changes"),
        ("usb eject", "Извлечь носитель", "Eject drive"),
        ("sensors", "Датчики", "Sensors"),
    ]),
    (("Учётные записи", "User accounts"), &[
        ("whoami", "Текущий пользователь", "Signed-in user"),
        ("id", "Учётная запись", "Account identity"),
        ("account list", "Пользователи", "List users"),
        ("account setup / add", "Создать запись", "Create account"),
        ("account switch / root / drop", "Управление доступом", "Access control"),
        ("passwd", "Сменить пароль", "Change password"),
        ("su", "Действия администратора", "Administrator prompt"),
        ("lock", "Заблокировать", "Lock screen"),
    ]),
    (("Интерфейс", "Appearance"), &[
        ("ui SETTING [VALUE]", "Параметры", "Settings"),
        ("ui path / edit / reset NAME", "Разметка и стили", "Layout and style"),
        ("prefs NAME [VALUE]", "Настройки", "Preferences"),
        ("icon / icons", "Значки", "Icons"),
        ("glass", "Стекло", "Glass"),
        ("center", "Центр управления", "Control Center"),
        ("developer", "Режим разработчика", "Developer mode"),
    ]),
    (("Приложения Android", "Android applications"), &[
        ("android list / open ID / remove ID", "Список, запуск и удаление APK", "List, open or remove APKs"),
        ("android manifest / constructors FILE.apk", "Манифест или связи DEX без запуска", "Manifest or DEX links without execution"),
        ("android check-startup FILE.apk", "Подпись и первый DEX без запуска", "Signature and primary DEX without execution"),
        ("android check-modules FILE.apk", "Подпись и связи между DEX без запуска", "Signature and DEX links without execution"),
        ("android inspect FILE.apk [LANG]", "Разобрать APK", "Inspect APK"),
        ("android install FILE.apk", "Установка APK", "Install APK"),
    ]),
    (("Платформы", "Application formats"), &[
        ("compat inspect / open FILE", "Проверить или открыть", "Check or open"),
        ("compat run FILE [ARGS]", "Проверить и запустить", "Check and run"),
        ("java FILE.class [ARGS]", "Выполнить класс", "Run class"),
        ("java -jar FILE.jar [ARGS]", "Выполнить JAR", "Run JAR"),
    ]),
    (("Модули", "Modules"), &[
        ("module list / sample", "Список и пример", "List and sample"),
        ("module new / edit NAME", "Создать или изменить", "Create or edit"),
        ("module build NAME", "Собрать", "Build"),
        ("module reload / load NAME", "Обновить или загрузить", "Reload or load"),
        ("module run / eval NAME [I32]", "Запустить", "Run or evaluate"),
        ("module watch / unwatch NAME", "Следить за изменениями", "Watch or unwatch"),
        ("module stop NAME", "Остановить", "Stop module"),
        ("module cancel", "Отменить сборку", "Cancel build"),
    ]),
    (("Разработка", "Development"), &[
        ("toolchains", "Инструменты", "Toolchains"),
        ("cc FILE.c [-o OUT]", "Собрать программу", "Compile a program"),
        ("js [--node-libs] FILE.js", "JavaScript", "JavaScript"),
    ]),
    (("Порты", "Ports"), &[
        ("ports list / check / get", "Каталог портов", "Ports catalogue"),
        ("ports source NAME [COMMIT]", "Исходный код", "Source code"),
        ("ports verify NAME", "Проверить", "Verify"),
        ("ports build / test NAME", "Собрать или проверить", "Build or test"),
    ]),
    (("Программы Linux", "Linux applications"), &[
        ("./FILE [ARGS]", "Запустить образ x86-64", "Run x86-64 image"),
        ("compat import FILE OUT", "Импорт в ORBIMG", "Import into ORBIMG"),
        ("which NAME", "Путь к команде из /pkg", "Locate a command in /pkg"),
        ("bg --window NAME", "Окно Wayland из ORBIMG", "Open a Wayland image"),
        ("bg telegram", "Открыть Telegram", "Open Telegram Desktop"),
        ("bg telegram --tcp", "С исходящим TCP", "Allow outbound TCP"),
        ("which telegram", "Проверить установку", "Check installation"),
    ]),
    (("Сценарии", "Scripts"), &[
        ("env", "Окружение", "Environment"),
        ("set / export KEY=VALUE", "Переменная", "Set a variable"),
        ("sh / bash FILE", "Выполнить файл", "Run a script"),
        ("source FILE / . FILE", "Выполнить сценарий", "Source a script"),
        ("true / false", "Статус команды", "Exit status"),
        ("test EXPR / [ EXPR ]", "Проверить условие", "Test expression"),
        ("echo $NAME", "Значение переменной", "Variable value"),
        ("cat < IN >> OUT", "Дописать из файла", "Append from input"),
    ]),
    (("Ссылки и проверки", "Links and checks"), &[
        ("ln -s TARGET LINK", "Создать ссылку в домашней папке", "Link inside home"),
        ("readlink [-eq] LINK", "Прочитать ссылку", "Read a link"),
        ("command -v NAME", "Найти команду", "Find a command"),
        ("yad --question --no-markup --default-cancel --text=TEXT",
            "Вопрос в терминале · Enter отменяет", "Terminal question · Enter cancels"),
        (": [ARGS]", "Раскрыть параметры", "Expand parameters"),
        ("test -L PATH", "Проверить ссылку", "Check for a link"),
        ("test -x PATH", "Проверить право запуска", "Check execute permission"),
    ]),
    (("Окно терминала", "Terminal window"), &[
        ("download URL NAME", "Скачать в Загрузки", "Save to Downloads"),
        ("open APP", "Открыть окно", "Open app"),
        ("edit FILE", "Открыть редактор", "Edit file"),
        ("layout help", "Раскладки", "Keyboard layouts"),
        ("locale help", "Языковые пакеты", "Language packs"),
        ("exit", "Закрыть вкладку", "Close tab"),
        ("speedtest URL", "Скорость сети", "Network speed"),
        ("Ctrl+R / Ctrl+F", "Искать в истории / выводе", "Find in history / output"),
    ]),
];

const PER_PAGE: usize = 8;

/// One page of help. Page numbers start at 1.
#[derive(Debug)]
pub struct Page {
    /// Localized topic title.
    pub title: &'static str,
    /// The current page number.
    pub number: usize,
    /// Number of pages in the current selection.
    pub total: usize,
    /// Usage and short description in display order.
    pub rows: Vec<(&'static str, &'static str)>,
}

fn item(row: Item, english: bool) -> (&'static str, &'static str) {
    let usage = if english && row.0 == "help ? сеть" {
        "help ? network"
    } else {
        row.0
    };
    (usage, if english { row.2 } else { row.1 })
}

/// Display a section or search results. Bare command names prefer exact
/// matches. `? text` always looks for substrings in both languages.
/// `number` overrides page selection for interactive forward/back actions.
pub fn page(
    query: &str,
    number: Option<usize>,
    english: bool,
    terminal: bool,
) -> Result<Page, &'static str> {
    let pick = |ru, en| if english { en } else { ru };
    let groups = &GROUPS[..GROUPS.len() - usize::from(!terminal)];
    let bad = pick(
        "Нет такой страницы. Начните с help 1.",
        "Page not found. Try help 1.",
    );
    let raw = query.trim();
    if raw.len() > 256 {
        return Err(pick("Слишком длинный запрос.", "Query is too long."));
    }
    if raw.bytes().all(|b| b.is_ascii_digit()) {
        let index = if raw.is_empty() {
            1
        } else {
            raw.parse().map_err(|_| bad)?
        };
        let n = number.unwrap_or(index);
        let &((ru, en), items) = groups.get(n.checked_sub(1).ok_or(bad)?).ok_or(bad)?;
        return Ok(Page {
            title: pick(ru, en),
            number: n,
            total: groups.len(),
            rows: items.iter().map(|&r| item(r, english)).collect(),
        });
    }
    let filter = raw.strip_prefix('?').map(str::trim_start);
    let needle = filter.unwrap_or(raw).to_lowercase();
    if needle.is_empty() {
        return Err(pick(
            "Введите текст, например help ? сеть.",
            "Type a query, e.g. help ? network.",
        ));
    }
    let exact = |s: &str| {
        let mut command = true;
        s.split_ascii_whitespace().any(|w| {
            let matches = command && w.eq_ignore_ascii_case(&needle);
            command = w == "/";
            matches
        })
    };
    let by_name = filter.is_none()
        && groups
            .iter()
            .any(|(_, rows)| rows.iter().any(|r| exact(r.0)));
    let mut found = Vec::new();
    for &((ru, en), rows) in groups {
        let in_title = !by_name
            && (ru.to_lowercase().contains(&needle) || en.to_lowercase().contains(&needle));
        for &r in rows {
            if in_title
                || if by_name {
                    exact(r.0)
                } else {
                    [r.0, r.1, r.2]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&needle))
                }
            {
                found.push(item(r, english));
            }
        }
    }
    let total = found.len().div_ceil(PER_PAGE);
    if total == 0 {
        return Err(pick(
            "Ничего не найдено. Попробуйте help 1.",
            "No matches. Try help 1.",
        ));
    }
    let n = number.unwrap_or(1);
    if !(1..=total).contains(&n) {
        return Err(bad);
    }
    Ok(Page {
        title: pick("Результаты поиска", "Search results"),
        number: n,
        total,
        rows: found
            .into_iter()
            .skip((n - 1) * PER_PAGE)
            .take(PER_PAGE)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_covers_builtins_only_in_the_appropriate_surface() {
        for name in crate::builtin_command_names() {
            let p = page(name, None, true, false).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(
                p.rows
                    .iter()
                    .any(|r| r.0.split_ascii_whitespace().any(|k| k == *name)),
                "{name}"
            );
        }
        assert!(page("open APP", None, false, false).is_err());
        assert!(page("open APP", None, false, true).is_ok());
        for (_, rows) in GROUPS {
            assert!((1..=PER_PAGE).contains(&rows.len()));
        }
    }
    #[test]
    fn android_startup_check_is_discoverable_in_both_languages() {
        for (english, label) in [(false, "Подпись"), (true, "Signature")] {
            let result = page("android", None, english, false).unwrap();
            assert_eq!(result.total, 1);
            for command in [
                "android check-startup FILE.apk",
                "android check-modules FILE.apk",
            ] {
                assert!(
                    result
                        .rows
                        .iter()
                        .any(|&(usage, help)| { usage == command && help.starts_with(label) })
                );
            }
        }
    }

    #[test]
    fn manual_search_is_bounded_and_reads_both_languages() {
        for arg in ["0", "99999999999999999999999999", "?", "?   ", "неизвестно"] {
            assert!(page(arg, None, false, false).is_err(), "{arg}")
        }
        let r = page("FETCH", None, false, false).unwrap();
        assert!(r.rows.iter().all(|s| s.0.starts_with("fetch ")));
        assert_eq!(r.rows.len(), 5);
        assert!(
            page("? СЕТЬ", None, true, false)
                .unwrap()
                .rows
                .iter()
                .any(|s| s.0 == "ifconfig")
        );
        let p = page("? a", Some(2), true, true).unwrap();
        assert_eq!(p.number, 2);
        assert!(p.total >= 2);
        assert!(page("? a", Some(usize::MAX), true, true).is_err());
    }
}
