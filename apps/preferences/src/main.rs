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
    "wallpapers theme swatches wallpaper blur noise anim cursor panel launcher sounds",
    "wifi wired",
    "dnd notify",
    "protection",
    "profile",
    "facts",
    "locale shortcut",
];

fn network(interfaces: impl Iterator<Item = String>) -> String {
    let info = interfaces.filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        .find(|text| !text.starts_with("lo ") && !text.starts_with("lo:"))
        .unwrap_or_else(|| String::from("e1000 · —"));
    info[..info.floor_char_boundary(512)].to_owned()
}

#[derive(Default)]
struct Preferences {
    page: usize,
}

fn matches(query: &str) -> u8 {
    let (lang, text) = split(query);
    let needle = text.to_lowercase();
    let mut mask = 0;
    for (i, (key, title)) in PAGES.iter().enumerate() {
        if key.contains(&needle) || (lang == "ru" && title.contains(&needle)) {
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
            ("language", "language") | ("notifications", "dnd" | "notify") |
            ("network", "wifi") | ("account", "auto_login" | "sync" | "remote") => value <= 1,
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
        assert_eq!(state.handle("find", "en\nnetwork"), "show\nnetwork\nwifi wired");
        assert_eq!(state.handle("find", "ru\nнеизвестно"), "ignored");
        assert_eq!(state.handle("change", "wifi 0"), "apply");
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
