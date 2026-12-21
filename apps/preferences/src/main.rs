//! The preferences process owns page navigation, search and control policy.
//! A change authorizes only the exact user gesture sent by the desktop.
use orbita_sdk::view::workspace::{self, split};

const PAGES: [(&str, &str); 8] = [
    ("display", "экран"), ("appearance", "оформление"), ("network", "сеть"),
    ("notifications", "уведомления"), ("security", "безопасность"),
    ("account", "аккаунт"), ("about", "о системе"), ("language", "язык"),
];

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
            format!("show\n{}", PAGES[i].0)
        } else {
            "ignored".into()
        }
    }
}

fn main() {
    let mut state = Preferences::default();
    workspace::run(|event, value| state.handle(event, value));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilingual_search_and_navigation() {
        let mut state = Preferences::default();
        assert_eq!(state.handle("find", "ru\nОфор"), "show\nappearance");
        assert_eq!(state.handle("query", "en\nnet"), "mask\n4");
        assert_eq!(state.handle("find", "en\nnetwork"), "show\nnetwork");
        assert_eq!(state.handle("find", "ru\nнеизвестно"), "ignored");
        assert_eq!(state.handle("change", "wifi 0"), "apply");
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
