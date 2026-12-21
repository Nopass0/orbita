use orbita_sdk::view::Event;

#[derive(Clone, Copy)]
enum Action {
    Climb,
    Reset,
}

fn main() {
    let mut height = 0u32;
    let result = orbita_sdk::window!("Summit")
        .images(&[("alpine", include_bytes!("../assets/alpine.png"))])
        .bindings(&[("climb", Action::Climb), ("reset", Action::Reset)])
        .run(|event, ui| {
            match event {
                Event::Action(Action::Climb) => height = height.saturating_add(100),
                Event::Action(Action::Reset) => height = 0,
                Event::Mount | Event::Timer => {}
            }
            ui.text("altitude", format!("{height} m"));
        });
    if let Err(error) = result {
        eprintln!("Summit: {error:?} (launch with bg on the Orbita desktop)");
    }
}
