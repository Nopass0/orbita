use orbita_sdk::view::Component;

fn main() {
    let mounted = Component::new(0u32)
        .on_click("climb", |height| *height = height.saturating_add(100))
        .on_click("reset", |height| *height = 0)
        .run("Summit", include_str!("../ui/layout.html"), include_str!("../ui/style.css"),
            &[("alpine", include_bytes!("../assets/alpine.png"))],
            |height| vec![("altitude", format!("{height} m"))]);
    if !mounted { eprintln!("Launch with bg on the Orbita desktop"); }
}
