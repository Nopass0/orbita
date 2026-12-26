//! The preferences process owns page navigation, search and control policy.
//! A change authorizes only the exact user gesture sent by the desktop.
use orbita_sdk::view::workspace::{self, split};

const PAGES: [(&str, &str); 8] = [
    ("display", "экран"), ("appearance", "оформление"), ("network", "сеть"),
    ("notifications", "уведомления"), ("security", "безопасность"),
    ("account", "аккаунт"), ("about", "о системе"), ("language", "язык"),
];

// The worker selects the controls for a page. The user's layout still
// determines their order, visibility, size and wording.
const FIELDS: [&str; PAGES.len()] = [
    "frames fps vsync hardware",
    "wallpapers theme icons swatches wallpaper blur noise anim cursor pointer-size panel launcher sounds volume",
    "wired wifi refresh-net",
    "dnd notify",
    "redact camera-requests microphone-requests protection",
    "profile open-home",
    "facts",
    "locale timezone shortcut",
];

fn network(interfaces: impl Iterator<Item = String>) -> String {
    let info = interfaces.filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        .find(|text| !text.starts_with("lo ") && !text.starts_with("lo:"))
        .unwrap_or_else(|| String::from("—"));
    info[..info.floor_char_boundary(512)].to_owned()
}

#[derive(Default)]
struct Preferences {
    page: usize,
}

// Include the settings inside a section in search without parsing HTML
// in the frame loop. Stable IDs still open the same deep links.
fn terms(page: usize, lang: &str) -> &'static str {
    let ru = lang == "ru";
    match page {
        0 => if ru { "экран кадры частота графика разрешение монитор fps" } else { "resolution refresh frames graphics monitor fps" },
        1 => if ru { "обои тема цвет курсор указатель значки иконки звук громкость анимации панель меню док" }
             else { "wallpaper theme color pointer cursor icons sound volume animations panel menu dock" },
        2 => if ru { "интернет подключение адаптер ethernet wi-fi" } else { "internet connection adapter ethernet wi-fi" },
        3 => if ru { "беспокоить уведомления" } else { "disturb notifications" },
        4 => if ru { "конфиденциальность скрывать защита камера микрофон доступ разрешения" } else { "privacy hide protection camera microphone permissions" },
        5 => if ru { "профиль пользователь папка" } else { "profile home folder" },
        6 => if ru { "процессор память система" } else { "processor memory system" },
        7 => if ru { "клавиатура раскладка время пояс часы utc" } else { "keyboard layout time zone clock utc" },
        _ => "",
    }
}

fn matches(query: &str) -> u8 {
    let (lang, text) = split(query);
    let needle = text.trim().to_lowercase();
    let mut mask = 0;
    for (i, (key, title)) in PAGES.iter().enumerate() {
        if key.contains(&needle) || (lang == "ru" && title.contains(&needle))
            || terms(i, lang).split_ascii_whitespace().any(|s| s.contains(&needle))
        {
            mask |= 1 << i;
        }
    }
    mask
}

impl Preferences {
    fn allowed(&self, body: &str) -> bool {
        let Some((key, value)) = body.split_once(' ') else { return false };
        let Ok(value) = value.parse::<u32>() else { return false };
        match (PAGES[self.page].0, key) {
            ("appearance", "mode" | "noise" | "animations" | "accent_cursor" | "bottom" |
                "list_launcher" | "sounds") | ("display", "show_fps" | "vsync") |
            ("language", "language") | ("notifications", "dnd") |
            ("security", "redact" | "camera_requests" | "microphone_requests") => value <= 1,
            ("account", "open_home") | ("notifications", "notify") => value == 1,
            ("appearance", "volume") => (0.0..=1.0).contains(&f32::from_bits(value)),
            ("appearance", "cursor_size") => (16..=64).contains(&value),
            ("appearance", "icon_style") => value < 3,
            ("language", "utc_offset") => value <= 1560 && value.is_multiple_of(15),
            ("appearance", "accent" | "wallpaper") => value <= 255,
            ("appearance", "blur") => (0.0..=1.5).contains(&f32::from_bits(value)),
            ("language", "layout_shortcut") => value < 3,
            _ => false,
        }
    }

    fn handle(&mut self, event: &str, data: &str) -> String {
        let page = match event {
            "page" => PAGES.iter().position(|(key, _)| *key == data),
            "query" => return format!("mask\n{}", matches(data)),
            "find" => {
                let mask = matches(data);
                (mask != 0).then(|| mask.trailing_zeros() as usize)
            }
            "change" if self.allowed(data) => return "apply".into(),
            _ => None,
        };
        if let Some(i) = page {
            self.page = i;
            format!("show\n{}\n{}", PAGES[i].0, FIELDS[i])
        } else {
            "ignored".into()
        }
    }
}

fn main() {
    let mut state = Preferences::default();
    workspace::run(|event, value| {
        let mut answer = state.handle(event, value);
        if answer.starts_with("show\nnetwork\n") {
            let interfaces = orbita_sdk::sys::net::interfaces();
            answer.push('\n');
            answer.push_str(&network(interfaces.into_iter().map(|i| i.summary)));
        }
        answer
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilingual_search_and_navigation() {
        let mut state = Preferences::default();
        assert_eq!(state.handle("find", "ru\nОфор"), format!("show\nappearance\n{}", FIELDS[1]));
        assert_eq!(state.handle("query", "en\nnet"), "mask\n4");
        assert_eq!(state.handle("find", "en\nnetwork"), "show\nnetwork\nwired wifi refresh-net");
        assert_eq!(state.handle("find", "ru\nнеизвестно"), "ignored");
        assert_eq!(state.handle("change", "wifi 0"), "ignored");
        assert_eq!(state.handle("find", "ru\nгромк"), format!("show\nappearance\n{}", FIELDS[1]));
        assert_eq!(state.handle("find", "en\nclock"), format!("show\nlanguage\n{}", FIELDS[7]));
    }

    #[test]
    fn each_widget_is_on_one_page_and_interface_text_is_a_single_bounded_line() {
        let mut widgets = std::collections::BTreeSet::new();
        let html = include_str!("../../../assets/ui/settings/layout.html");
        for name in FIELDS.iter().flat_map(|s| s.split_whitespace()) {
            assert!(widgets.insert(name));
            assert!(html.contains(&format!("<widget id=\"{name}\"")));
        }
        assert_eq!(html.matches("<widget ").count(), widgets.len());
        let input = ["lo: 127.0.0.1", "bad\nline", "e1000: 10.0.2.15"];
        assert_eq!(network(input.into_iter().map(String::from)), input[2]);
        assert!(network(std::iter::once("я".repeat(4096))).len() <= 512);
    }

    #[test]
    fn validates_slider_ranges_and_gates_actions_on_the_current_page() {
        let mut state = Preferences::default();
        state.handle("page", "appearance");
        for cmd in ["icon_style 2", "cursor_size 16", "cursor_size 64"] {
            assert_eq!(state.handle("change", cmd), "apply");
        }
        for cmd in ["icon_style 3", "cursor_size 15", "cursor_size 65", "open_home 1",
                    "utc_offset 0", "redact 1", "volume 4294967295"] {
            assert_eq!(state.handle("change", cmd), "ignored", "{cmd}");
        }
        for (n, expected) in [(0.0f32, true), (1., true), (-0.1, false), (1.1, false), (f32::NAN, false)] {
            assert_eq!(state.allowed(&format!("volume {}", n.to_bits())), expected);
        }
        state.handle("page", "language");
        for n in [0, 45, 720, 1050, 1560] { assert!(state.allowed(&format!("utc_offset {n}"))); }
        for n in [1, 721, 1575] { assert!(!state.allowed(&format!("utc_offset {n}"))); }
        state.handle("page", "account");
        assert!(state.allowed("open_home 1"));
        for cmd in ["open_home 0", "sync 1", "auto_login 1", "remote 1"] {
            assert!(!state.allowed(cmd));
        }
        state.handle("page", "security");
        assert!(state.allowed("redact 1"));
        assert!(!state.allowed("redact 2"));
        assert!(state.allowed("camera_requests 0"));
        assert!(state.allowed("microphone_requests 1"));
        assert!(!state.allowed("camera_requests 2"));
        assert_eq!(matches("ru\nкамера"), 1 << 4);
        assert_eq!(matches("en\nmicrophone"), 1 << 4);
        assert_eq!(network(std::iter::empty()), "—");
    }

    #[test]
    fn changes_are_limited_to_valid_controls_on_the_current_page() {
        let mut state = Preferences::default();
        assert_eq!(state.handle("change", "mode 1"), "ignored");
        state.handle("page", "appearance");
        assert_eq!(state.handle("change", "mode 1"), "apply");
        assert_eq!(state.handle("change", "mode 2"), "ignored");
        assert_eq!(state.handle("change", "blur 4294967295"), "ignored");
        assert_eq!(state.handle("change", "show_fps 0"), "ignored");
    }
}
