use orbita_sdk::view::View;

fn main() {
    let Some(view) = View::show("Summit", include_str!("../ui/layout.html"),
        include_str!("../ui/style.css"), &["climb", "reset"],
        &[("alpine", include_bytes!("../assets/alpine.png"))]) else {
        eprintln!("Launch with bg on the Orbita desktop");
        return;
    };
    let mut height = 0u32;
    while let Some(action) = view.next_action() {
        match action {
            "climb" => height = height.saturating_add(100),
            "reset" => height = 0,
            _ => continue,
        }
        view.text("altitude", &format!("{height} m"));
    }
}
