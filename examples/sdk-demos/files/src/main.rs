//! Нативный «Проводник» Orbita OS.
//!
//! Окно строится через `orbita_sdk::window!` из HTML/CSS-ресурсов
//! `ui/layout.html` и `ui/style.css`, а содержимое каталогов читается через
//! `orbita_sdk::sys::fs`. Вся логика путей, подписей и предпросмотра вынесена
//! в чистые функции и покрыта host-тестами без обращений к ABI.

use orbita_sdk::sys::fs::{self, FsError};
use orbita_sdk::view::{Event, Ui, ViewError};
use std::io::Read;

/// Зарегистрированные действия окна в порядке, объявленном для `View`.
const ACTIONS: [&str; 17] = [
    "files.home",
    "files.up",
    "files.root",
    "files.refresh",
    "files.entry.0",
    "files.entry.1",
    "files.entry.2",
    "files.entry.3",
    "files.entry.4",
    "files.entry.5",
    "files.entry.6",
    "files.entry.7",
    "files.previous",
    "files.next",
    "files.open",
    "files.explorer",
    "files.terminal",
];

/// Идентификаторы динамических подписей строк списка.
const ENTRY_IDS: [&str; 8] = [
    "entry0", "entry1", "entry2", "entry3", "entry4", "entry5", "entry6", "entry7",
];

/// Число элементов на одной странице.
const MAX_ENTRIES: usize = ENTRY_IDS.len();

/// Максимальная длина имени элемента в подписи кнопки (включая `…`).
const MAX_NAME_CHARS: usize = 18;

/// Максимальная длина текста предпросмотра (включая `…`).
const MAX_PREVIEW_CHARS: usize = 120;

/// Предел для любой подписи: не более 200 символов и 200 байт UTF-8.
const MAX_LABEL_BYTES: usize = 200;

/// Подпись предпросмотра по умолчанию.
const DEFAULT_PREVIEW: &str = "Выберите файл для предпросмотра";

/// Состояние окна проводника.
struct State {
    /// Текущий абсолютный путь.
    path: String,
    /// Полный список каталога (каталоги с `/` на конце).
    entries: Vec<String>,
    page: usize,
    selected: Option<String>,
    /// Текст статусной строки.
    status: String,
    /// Текст области предпросмотра.
    preview: String,
}

impl State {
    fn page_count(&self) -> usize {
        self.entries.len().div_ceil(MAX_ENTRIES).max(1)
    }

    fn entry(&self, slot: usize) -> Option<&str> {
        if slot >= MAX_ENTRIES {
            return None;
        }
        self.entries.get(self.page * MAX_ENTRIES + slot).map(String::as_str)
    }

    fn set_page(&mut self, target: usize) -> bool {
        let next = target.min(self.page_count() - 1);
        if self.page == next {
            return false;
        }
        self.page = next;
        self.selected = None;
        self.preview = DEFAULT_PREVIEW.to_string();
        self.status = format!("{} элементов · {}", self.entries.len(), self.path);
        true
    }

    // Keep the full original name. Visible labels can be truncated or contain
    // spaces and are never suitable as launch arguments.
    fn destination(&self, action: &str) -> Option<(&'static str, &str)> {
        match action {
            "files.open" => Some(("file", self.selected.as_deref()?)),
            "files.explorer" => Some(("explorer", &self.path)),
            "files.terminal" => Some(("terminal", &self.path)),
            _ => None,
        }
    }
}

/// Обрезает строку до `max_chars` символов и до `MAX_LABEL_BYTES` байт UTF-8.
///
/// Если строка не помещается, возвращает префикс и символ `…` (многоточие
/// входит в лимит символов и байт). Никогда не разрезает UTF-8 по байтам.
fn truncate_chars(s: &str, max_chars: usize) -> String {
    let exceeds_chars = s.chars().count() > max_chars;
    let exceeds_bytes = s.len() > MAX_LABEL_BYTES;
    if !exceeds_chars && !exceeds_bytes {
        return s.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let char_budget = max_chars - 1;
    let byte_budget = MAX_LABEL_BYTES - '…'.len_utf8();
    let mut out = String::new();
    for ch in s.chars().take(char_budget) {
        if out.len() + ch.len_utf8() > byte_budget {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

/// Ограничивает произвольную подпись пределом `MAX_LABEL_BYTES`.
fn bound_label(s: &str) -> String {
    truncate_chars(s, MAX_LABEL_BYTES)
}

/// Соединяет текущий путь с именем дочернего элемента в абсолютный путь.
///
/// Повторные и хвостовые `/` нормализуются: `("/", "home/") -> "/home"`,
/// `("/home", "user/") -> "/home/user"`.
fn join_path(current: &str, name: &str) -> String {
    let base = current.trim_end_matches('/');
    let child = name.trim_matches('/');
    let mut joined = String::new();
    if !current.starts_with('/') && !base.is_empty() {
        joined.push('/');
    }
    joined.push_str(base);
    if !child.is_empty() || joined.is_empty() {
        joined.push('/');
        joined.push_str(child);
    }
    let trimmed = joined.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Возвращает родительский каталог для абсолютного пути.
///
/// Для корня `/` и пустой строки результатом остаётся `/`.
fn parent_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(index) => {
            let parent = trimmed[..index].trim_end_matches('/');
            if parent.is_empty() {
                "/".to_string()
            } else {
                parent.to_string()
            }
        }
    }
}

/// Форматирует подпись элемента списка: имя (с `/` у каталога) или `—`.
fn format_entry(entry: Option<&str>) -> String {
    match entry {
        Some(name) if !name.is_empty() => truncate_chars(name, MAX_NAME_CHARS),
        _ => "—".to_string(),
    }
}

/// Готовит короткую текстовую порцию для предпросмотра файла.
///
/// Управляющие символы (включая `\n`, `\r`, `\t`) заменяются пробелами,
/// результат ограничивается `MAX_PREVIEW_CHARS` символами и 200 байтами.
fn preview_text(text: &str) -> String {
    let mut cleaned = String::new();
    for ch in text.chars().take(MAX_PREVIEW_CHARS + 1) {
        cleaned.push(if ch.is_control() { ' ' } else { ch });
    }
    truncate_chars(&cleaned, MAX_PREVIEW_CHARS)
}

/// Возвращает индекс элемента списка для действия `files.entry.N`.
fn entry_index(action: &str) -> Option<usize> {
    let index = action.strip_prefix("files.entry.")?.parse::<usize>().ok()?;
    (index < MAX_ENTRIES).then_some(index)
}

/// Читает каталог и создаёт состояние его листинга.
fn load_state(path: &str) -> Result<State, FsError> {
    let entries = fs::list_dir(path)?;
    let total = entries.len();
    Ok(State {
        path: path.to_string(),
        entries,
        page: 0,
        selected: None,
        status: format!("{total} элементов · {path}"),
        preview: DEFAULT_PREVIEW.to_string(),
    })
}

/// Публикует все динамические подписи окна (не длиннее 200 байт UTF-8).
fn publish(ui: &mut Ui, state: &State) {
    ui.text("path", bound_label(&format!("Путь · {}", state.path)));
    ui.text("status", bound_label(&state.status));
    ui.text("preview", bound_label(&state.preview));
    ui.text("page", format!("{} / {}", state.page + 1, state.page_count()));
    for (index, id) in ENTRY_IDS.iter().enumerate() {
        ui.text(id, format_entry(state.entry(index)));
    }
}

/// Достаточно первых символов и ещё одного для определения усечения.
/// В UTF-8 один символ занимает до четырёх байт.
fn read_preview(reader: impl Read) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    reader.take(4 * (MAX_PREVIEW_CHARS as u64 + 1)).read_to_end(&mut bytes)?;
    Ok(preview_text(&String::from_utf8_lossy(&bytes)))
}

fn file_preview(path: &str) -> std::io::Result<(u64, String)> {
    let file = std::fs::File::open(path)?;
    Ok((file.metadata()?.len(), read_preview(file)?))
}

/// Состояние ошибки чтения корня или выбранного каталога.
fn error_state(path: &str, message: String) -> State {
    State {
        path: path.to_string(),
        entries: Vec::new(),
        page: 0,
        selected: None,
        status: message,
        preview: DEFAULT_PREVIEW.to_string(),
    }
}

/// Выбирает домашний каталог из существующих кандидатов.
fn load_home() -> Result<State, FsError> {
    let mut last_error = FsError::NotFound;
    for candidate in ["/home/user", "/home", "/"] {
        match load_state(candidate) {
            Ok(state) => return Ok(state),
            Err(err) => last_error = err,
        }
    }
    Err(last_error)
}

/// Обрабатывает действие окна и обновляет состояние проводника.
fn handle_action(action: &str, state: &mut State) -> bool {
    match action {
        "files.open" | "files.explorer" | "files.terminal" => {
            let Some((target, path)) = state.destination(action) else {
                state.status = "Сначала выберите файл".into();
                return true;
            };
            if orbita_sdk::view::open(target, path) {
                return false;
            }
            state.status = "Не удалось открыть окно".into();
            true
        }
        "files.previous" => state.set_page(state.page.saturating_sub(1)),
        "files.next" => state.set_page(state.page + 1),
        "files.home" => {
            match load_home() {
                Ok(next) => *state = next,
                Err(err) => {
                    *state = error_state("/", format!("Ошибка: {err:?}"));
                }
            }
            true
        }
        "files.up" => {
            let target = parent_path(&state.path);
            match load_state(&target) {
                Ok(next) => *state = next,
                Err(err) => state.status = format!("Ошибка: {err:?}"),
            }
            true
        }
        "files.root" => {
            match load_state("/") {
                Ok(next) => *state = next,
                Err(err) => {
                    *state = error_state("/", format!("Ошибка: {err:?}"));
                }
            }
            true
        }
        "files.refresh" => {
            let current = state.path.clone();
            match load_state(&current) {
                Ok(mut next) => {
                    next.set_page(state.page);
                    next.status = format!("Обновлено · {}", next.status);
                    *state = next;
                }
                Err(err) => {
                    let message = format!("Ошибка: {err:?} · Переход в /");
                    match load_state("/") {
                        Ok(mut root) => {
                            root.status = message;
                            *state = root;
                        }
                        Err(root_err) => {
                            *state = error_state(
                                "/",
                                format!("{message} · Ошибка: {root_err:?}"),
                            );
                        }
                    }
                }
            }
            true
        }
        other => {
            let Some(index) = entry_index(other) else {
                return false;
            };
            let Some(name) = state.entry(index).map(str::to_owned) else {
                return false;
            };
            let target = join_path(&state.path, &name);
            if name.ends_with('/') {
                match load_state(&target) {
                    Ok(next) => *state = next,
                    Err(err) => state.status = format!("Ошибка: {err:?}"),
                }
            } else {
                match file_preview(&target) {
                    Ok((size, preview)) => {
                        state.preview = preview;
                        state.selected = Some(target);
                        state.status = format!("Файл · {name} · {size} байт");
                    }
                    Err(err) => {
                        state.selected = None;
                        state.status = format!("Ошибка чтения: {err:?}");
                        state.preview = "—".to_string();
                    }
                }
            }
            true
        }
    }
}

/// Текстовый fallback для запуска без графического окна (`run files`, CI).
fn fallback(path: &str) -> i32 {
    match fs::list_dir(path) {
        Ok(entries) => {
            if entries.is_empty() {
                println!("files: (пусто)");
            } else {
                for entry in entries {
                    println!("files: {entry}");
                }
            }
        }
        Err(err) => println!("files: ошибка: {err:?}"),
    }
    0
}

/// Путь к каталогу из `bg files [путь]` или `run files [путь]`.
fn initial_path(arg: Option<&str>, cwd: &str) -> String {
    let Some(path) = arg else { return "/".into() };
    let mut parts = Vec::new();
    let base = if path.starts_with('/') { "" } else { cwd };
    for part in base.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => { parts.pop(); }
            name => parts.push(name),
        }
    }
    format!("/{}", parts.join("/"))
}

/// Точка входа: открывает native-окно или печатает листинг каталога.
fn main() -> std::process::ExitCode {
    let cwd = std::env::current_dir().ok();
    let path = initial_path(std::env::args().nth(1).as_deref(),
        cwd.as_deref().and_then(std::path::Path::to_str).unwrap_or("/"));
    let mut state = error_state(&path, String::new());
    let result = orbita_sdk::window!("Проводник")
        .actions(&ACTIONS)
        .run(|event, ui| {
            match event {
                Event::Mount => {
                    state = load_state(&path).unwrap_or_else(|err| error_state(&path, format!("Ошибка: {err:?}")));
                }
                Event::Action(action) if handle_action(action, &mut state) => {}
                _ => return,
            }
            publish(ui, &state);
        });
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(ViewError::Unavailable) => std::process::ExitCode::from(fallback(&path) as u8),
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_register_expected_navigation_and_entry_names() {
        assert_eq!(
            ACTIONS,
            [
                "files.home",
                "files.up",
                "files.root",
                "files.refresh",
                "files.entry.0",
                "files.entry.1",
                "files.entry.2",
                "files.entry.3",
                "files.entry.4",
                "files.entry.5",
                "files.entry.6",
                "files.entry.7",
                "files.previous",
                "files.next",
                "files.open",
                "files.explorer",
                "files.terminal",
            ]
        );
    }

    #[test]
    fn path_argument_resolves_against_process_cwd_without_shell_expansion() {
        assert_eq!(initial_path(None, "/home"), "/");
        assert_eq!(initial_path(Some("/home//user"), "/other"), "/home/user");
        assert_eq!(initial_path(Some("../Мои документы/$a"), "/home/user"), "/home/Мои документы/$a");
        assert_eq!(initial_path(Some("../../tmp"), "/home"), "/tmp");
    }

    #[test]
    fn open_targets_keep_literal_paths_and_never_reuse_an_old_page_selection() {
        let mut state = error_state("/home", String::new());
        state.entries = vec!["test".into(); MAX_ENTRIES + 1];
        let name = "/home/очень длинное имя с ' и пробелом.png";
        state.selected = Some(name.into());
        assert_eq!(state.destination("files.open"), Some(("file", name)));
        assert_eq!(state.destination("files.explorer"), Some(("explorer", "/home")));
        assert_eq!(state.destination("files.terminal"), Some(("terminal", "/home")));
        assert_eq!(state.destination("files.unknown"), None);
        assert!(state.set_page(1));
        assert_eq!(state.destination("files.open"), None);
    }

    #[test]
    fn join_path_joins_root_home_and_nested_directories() {
        assert_eq!(join_path("/", "home/"), "/home");
        assert_eq!(join_path("/home", "user/"), "/home/user");
        assert_eq!(join_path("/home/user/", "notes.txt"), "/home/user/notes.txt");
        assert_eq!(join_path("/", "etc/"), "/etc");
        assert_eq!(join_path("/home/", "user/"), "/home/user");
        assert_eq!(join_path("/home", "/"), "/home");
        assert_eq!(join_path("/", "/"), "/");
        assert_eq!(join_path("/", "a.txt"), "/a.txt");
        assert_eq!(join_path("", "home/"), "/home");
    }

    #[test]
    fn parent_path_handles_root_trailing_slashes_and_files() {
        assert_eq!(parent_path("/"), "/");
        assert_eq!(parent_path(""), "/");
        assert_eq!(parent_path("/home"), "/");
        assert_eq!(parent_path("/home/"), "/");
        assert_eq!(parent_path("/home/user"), "/home");
        assert_eq!(parent_path("/home/user/"), "/home");
        assert_eq!(parent_path("/home/user/notes.txt"), "/home/user");
    }

    #[test]
    fn format_entry_shows_dash_for_missing_and_truncates_long_names() {
        assert_eq!(format_entry(None), "—");
        assert_eq!(format_entry(Some("")), "—");
        assert_eq!(format_entry(Some("home/")), "home/");
        assert_eq!(format_entry(Some("notes.txt")), "notes.txt");

        let long = "abcdefghijklmnopqrstuvwxyz";
        let formatted = format_entry(Some(long));
        assert_eq!(formatted.chars().count(), MAX_NAME_CHARS);
        assert_eq!(formatted, "abcdefghijklmnopq…");
        assert!(formatted.len() <= 200);

        let cyrillic = "очень-длинное-имя-файла.txt";
        let formatted = format_entry(Some(cyrillic));
        assert_eq!(formatted.chars().count(), MAX_NAME_CHARS);
        assert!(formatted.ends_with('…'));
        assert!(formatted.len() <= 200);
    }

    #[test]
    fn preview_text_replaces_control_characters_with_spaces() {
        assert_eq!(preview_text("hello\nworld\t!\r"), "hello world ! ");
        assert_eq!(preview_text("a\u{0}b\u{1f}c"), "a b c");
        assert_eq!(preview_text(""), "");
        assert_eq!(preview_text("обычный текст"), "обычный текст");
    }

    #[test]
    fn preview_text_truncates_by_chars_with_ellipsis() {
        let long = "x".repeat(130);
        let preview = preview_text(&long);
        assert_eq!(preview.chars().count(), MAX_PREVIEW_CHARS);
        assert_eq!(preview, format!("{}…", "x".repeat(MAX_PREVIEW_CHARS - 1)));
    }

    #[test]
    fn preview_text_stays_within_byte_limit_for_wide_text() {
        let long = "Я".repeat(150);
        let preview = preview_text(&long);
        assert!(preview.len() <= MAX_LABEL_BYTES);
        assert!(preview.chars().count() <= MAX_PREVIEW_CHARS);
        assert!(preview.ends_with('…'));
        assert!(std::str::from_utf8(preview.as_bytes()).is_ok());
    }

    #[test]
    fn truncate_chars_respects_chars_bytes_and_empty_budget() {
        assert_eq!(truncate_chars("abc", 3), "abc");
        assert_eq!(truncate_chars("abcd", 3), "ab…");
        assert_eq!(truncate_chars("привет", 4), "при…");
        assert_eq!(truncate_chars("abc", 0), "");
        assert_eq!(truncate_chars("", 5), "");

        let huge = "я".repeat(300);
        let bounded = truncate_chars(&huge, 500);
        assert!(bounded.len() <= MAX_LABEL_BYTES);
        assert!(bounded.ends_with('…'));
        assert!(std::str::from_utf8(bounded.as_bytes()).is_ok());
    }

    #[test]
    fn labels_are_bounded_to_two_hundred_bytes() {
        let long_path = format!("/{}", "каталог/".repeat(50));
        let label = bound_label(&format!("Путь · {long_path}"));
        assert!(label.len() <= MAX_LABEL_BYTES);
        assert!(label.ends_with('…'));

        let status = bound_label(&format!("Файл · {} · 12 байт", "я".repeat(150)));
        assert!(status.len() <= MAX_LABEL_BYTES);
    }

    #[test]
    fn pages_reach_every_entry_and_clear_stale_preview() {
        let mut state = error_state("/", String::new());
        state.entries = (0..14).map(|i| format!("file{i}")).collect();
        state.preview = "old".into();
        assert_eq!(state.page_count(), 2);
        assert!(!handle_action("files.previous", &mut state));
        assert_eq!(state.entry(7), Some("file7"));
        assert_eq!(state.entry(8), None);
        assert!(handle_action("files.next", &mut state));
        assert_eq!(state.preview, DEFAULT_PREVIEW);
        assert_eq!(state.entry(0), Some("file8"));
        assert_eq!(state.entry(5), Some("file13"));
        assert_eq!(state.entry(6), None);
        assert!(!handle_action("files.entry.6", &mut state));
        assert!(!handle_action("files.next", &mut state));
        assert!(handle_action("files.previous", &mut state));
        assert_eq!(state.entry(0), Some("file0"));
    }

    #[test]
    fn pages_clamp_after_refresh_and_keep_an_empty_page() {
        let mut state = error_state("/", String::new());
        assert_eq!(state.page_count(), 1);
        assert!(!state.set_page(9));
        state.entries = vec!["a".to_string(); 16];
        assert!(state.set_page(9));
        assert_eq!(state.page, 1);
        state.entries.truncate(8);
        assert!(state.set_page(1));
        assert_eq!(state.page, 0);
    }

    #[test]
    fn preview_reads_a_bounded_prefix_of_large_files() {
        let text = "🦀x".repeat(10_000);
        let mut reader = std::io::Cursor::new(text.as_bytes());
        assert_eq!(read_preview(&mut reader).unwrap(), preview_text(&text));
        assert_eq!(reader.position(), 4 * (MAX_PREVIEW_CHARS as u64 + 1));
        assert_eq!(read_preview(&b"abc\nxyz"[..]).unwrap(), "abc xyz");
    }

    #[test]
    fn entry_index_accepts_only_known_entry_actions() {
        assert_eq!(entry_index("files.entry.0"), Some(0));
        assert_eq!(entry_index("files.entry.7"), Some(7));
        assert_eq!(entry_index("files.entry.8"), None);
        assert_eq!(entry_index("files.entry.x"), None);
        assert_eq!(entry_index("files.home"), None);
    }
}
