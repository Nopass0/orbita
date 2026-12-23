use orbita_sdk::view::{Event, ViewError, preference};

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
    ("all", "appearance"),
    ("language", "language"),
];

fn main() -> std::process::ExitCode {
    let result = orbita_sdk::window!("Настройки")
        .bindings(CHOICES)
        .run(|event, ui| {
            if let Event::Action(setting) = event {
                let ok = match setting {
                    "appearance" | "language" => orbita_sdk::view::open("settings", setting),
                    _ => preference(setting),
                };
                let status = if ok {
                    "Оформление  ✓"
                } else {
                    "Настройка недоступна"
                };
                ui.text("title", status);
            }
        });
    match result {
        Ok(()) | Err(ViewError::Unavailable) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[test]
fn ids_match_the_layout() {
    for (id, _) in CHOICES {
        assert!(include_str!("../ui/layout.html").contains(&format!("id=\"{id}\"")));
    }
}
