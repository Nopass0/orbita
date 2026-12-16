use orbita_sdk::view::{View, preference};

const CHOICES: &[(&str, &str)] = &[
    ("night", "theme dark"),
    ("day", "theme light"),
    ("dock", "panel dock"),
    ("bottom", "panel bottom"),
    ("grid", "launcher grid"),
    ("list", "launcher list"),
    ("white", "cursor white"),
    ("accent", "cursor accent"),
    ("on", "anim on"),
    ("off", "anim off"),
    ("audio", "sound on"),
    ("mute", "sound off"),
    ("wall", "wallpaper"),
];

fn main() {
    let actions: Vec<_> = CHOICES.iter().map(|item| item.0).collect();
    let Some(view) = View::show("Настройки", include_str!("../ui/layout.html"),
        include_str!("../ui/style.css"), &actions, &[]) else { return };
    while let Some(action) = view.next_action() {
        if let Some((_, setting)) = CHOICES.iter().find(|item| item.0 == action) {
            if preference(setting) { view.text("title", "Оформление  ✓"); }
        }
    }
}

#[test]
fn ids_match_the_layout() {
    for (id, _) in CHOICES {
        assert!(include_str!("../ui/layout.html").contains(&format!("id=\"{id}\"")));
    }
}
