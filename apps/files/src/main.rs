//! Нативный «Проводник» Orbita OS.
//!
//! Окно строится через `orbita_sdk::view::View` из HTML/CSS-ресурсов
//! `ui/layout.html` и `ui/style.css`, а содержимое каталогов читается через
//! `orbita_sdk::sys::fs`. Вся логика путей, подписей и предпросмотра вынесена
//! в чистые функции и покрыта host-тестами без обращений к ABI.

use orbita_sdk::sys::fs::{self, FsError};
use orbita_sdk::view::View;

/// Зарегистрированные действия окна в порядке, объявленном для `View`.
const ACTIONS: [&str; 12] = [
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
];

/// Идентификаторы динамических подписей строк списка.
const ENTRY_IDS: [&str; 8] = [
    "entry0", "entry1", "entry2", "entry3", "entry4", "entry5", "entry6", "entry7",
];

/// Максимальное число отображаемых элементов каталога.
const MAX_ENTRIES: usize = 8;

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
    /// Первые `MAX_ENTRIES` элементов листинга (каталоги с `/` на конце).
    entries: Vec<String>,
    /// Текст статусной строки.
    status: String,
    /// Текст области предпросмотра.
    preview: String,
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
    let mut entries = fs::list_dir(path)?;
    let total = entries.len();
    entries.truncate(MAX_ENTRIES);
    Ok(State {
        path: path.to_string(),
        entries,
        status: format!("{total} элементов · {path}"),
        preview: DEFAULT_PREVIEW.to_string(),
    })
}

/// Публикует все динамические подписи окна (не длиннее 200 байт UTF-8).
fn publish(view: &View<'_>, state: &State) {
    view.text("path", &bound_label(&format!("Путь · {}", state.path)));
    view.text("status", &bound_label(&state.status));
    view.text("preview", &bound_label(&state.preview));
    for (index, id) in ENTRY_IDS.iter().enumerate() {
        let label = format_entry(state.entries.get(index).map(String::as_str));
        view.text(id, &label);
    }
}

/// Состояние ошибки чтения корня или выбранного каталога.
fn error_state(path: &str, message: String) -> State {
    State {
        path: path.to_string(),
        entries: Vec::new(),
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
                Ok(next) => *state = next,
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
            let Some(name) = state.entries.get(index).cloned() else {
                return false;
            };
            let target = join_path(&state.path, &name);
            if name.ends_with('/') {
                match load_state(&target) {
                    Ok(next) => *state = next,
                    Err(err) => state.status = format!("Ошибка: {err:?}"),
                }
            } else {
                match fs::read(&target) {
                    Ok(bytes) => {
                        let size = bytes.len();
                        let text = String::from_utf8_lossy(&bytes);
                        state.preview = preview_text(&text);
                        state.status = format!("Файл · {name} · {size} байт");
                    }
                    Err(err) => {
                        state.status = format!("Ошибка чтения: {err:?}");
                        state.preview = "—".to_string();
                    }
                }
            }
            true
        }
    }
}

/// Обслуживает открытое окно до его закрытия.
fn run_view(view: &View<'_>) {
    let mut state = match load_state("/") {
        Ok(state) => state,
        Err(err) => error_state("/", format!("Ошибка: {err:?}")),
    };
    publish(view, &state);
    while let Some(action) = view.next_action() {
        if handle_action(action, &mut state) {
            publish(view, &state);
        }
    }
}

/// Текстовый fallback для запуска без графического окна (`run files`, CI).
fn fallback() -> i32 {
    match fs::list_dir("/") {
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

/// Точка входа: открывает native-окно или печатает листинг `/`.
fn main() -> std::process::ExitCode {
    let Some(view) = View::show(
        "Проводник",
        include_str!("../ui/layout.html"),
        include_str!("../ui/style.css"),
        &ACTIONS,
        &[],
    ) else {
        return std::process::ExitCode::from(fallback() as u8);
    };
    run_view(&view);
    std::process::ExitCode::from(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_register_exactly_twelve_expected_names() {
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
            ]
        );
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
    fn entry_index_accepts_only_known_entry_actions() {
        assert_eq!(entry_index("files.entry.0"), Some(0));
        assert_eq!(entry_index("files.entry.7"), Some(7));
        assert_eq!(entry_index("files.entry.8"), None);
        assert_eq!(entry_index("files.entry.x"), None);
        assert_eq!(entry_index("files.home"), None);
    }
}
