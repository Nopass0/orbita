//! A real D8-built, locally authored fixture. The third-party examples are
//! never executed by host tests.
use super::*;

fn picker() -> Activity {
    let p = crate::Package::inspect(include_bytes!("../../tests/picker/Picker.apk").to_vec())
        .unwrap()
        .with_language("ru");
    assert_eq!(p.compatible(), Ok(()));
    assert_eq!(p.info().label, "Места");
    p.launch().unwrap()
}

#[test]
fn text_watcher_filters_the_local_array_and_replaces_only_after_a_tap() {
    let mut app = picker();
    assert_eq!(app.views()[0].text, "Sofia");
    assert_eq!(
        app.views()[1].input.as_ref().unwrap().hint,
        "Введите название"
    );
    app.replace_text(1, "s").unwrap();
    assert_eq!(app.views()[0].text, "s");
    assert!(!app.picker_open());
    app.replace_text(1, "sO").unwrap();
    assert_eq!(app.views()[0].text, "sO");
    assert!(app.picker_open());
    assert_eq!(
        app.views()[2..5]
            .iter()
            .map(|v| v.text.as_str())
            .collect::<Vec<_>>(),
        ["Sofia", "South Pier", "South Park"]
    );
    app.click(4).unwrap();
    assert_eq!(app.views()[0].text, "South Park");
    assert_eq!(app.views()[1].text, "South Park");
    assert!(!app.picker_open());
    app.replace_text(1, "pI").unwrap();
    assert_eq!(app.views()[2].text, "South Pier");
    assert!(app.dismiss_picker().unwrap());
    assert!(!app.dismiss_picker().unwrap());
    assert_eq!(app.views()[0].text, "pI");
    for i in 0..400 {
        app.replace_text(1, &alloc::format!("Route {i}")).unwrap();
    }
    assert_eq!(app.views()[0].text, "Route 399");
    assert_eq!(app.replace_text(1, &"🛳".repeat(13)), Err(Bad));
    assert_eq!(app.replace_text(1, "\u{202e}"), Err(Bad));
    assert_eq!(app.views()[0].text, "Route 399");
}

#[test]
fn text_watcher_keeps_both_label_and_input_unchanged_on_failure() {
    let mut app = picker();
    app.replace_text(1, "North").unwrap();
    let before = app.views().to_vec();
    let callback = app.state.screen.watcher.unwrap()[2];
    let handler = app.program.methods[callback].as_mut().unwrap();
    handler.ops = vec![Op::Move(0, 2)];
    assert_eq!(app.replace_text(1, "South"), Err(Bad));
    assert_eq!(app.views(), before);
}

#[test]
fn spinner_callback_grid_fit_and_ids_survive_layout_changes() {
    let mut app = picker();
    assert_eq!(app.views()[2].kind, Widget::Spinner);
    assert_eq!(app.views()[2].text, "Sofia");
    app.click(2).unwrap();
    assert!(app.picker_open());
    assert!(app.views()[3].checked);
    assert_eq!(app.views()[8].text, "Rose Hill");
    app.click(8).unwrap();
    assert!(!app.picker_open());
    assert_eq!(app.views()[0].text, "Rose Hill");
    assert_eq!(app.views()[2].text, "Rose Hill");
    let identity = app.views()[12].identity();
    for (width, cols) in [(340, 3), (40, 1), (480, 4), (65535, 6)] {
        assert_eq!(app.arrange_grid(width), Some((cols, 8)));
        assert_eq!(app.rows().map(|r| r.len()).sum::<usize>(), 13);
        assert_eq!(app.rows().nth(3).unwrap().len(), cols);
        assert_eq!(app.views()[12].identity(), identity);
    }
    app.click(12).unwrap();
    assert_eq!(app.views()[0].text, "Hillside");
    assert_eq!(app.views()[2].text, "Rose Hill");
    assert!(app.views()[12].checked);
}

#[test]
fn list_choice_is_independent_from_optional_item_callback() {
    use crate::resources::Choice;
    let mut app =
        crate::Package::inspect(include_bytes!("../../tests/transit/Transit.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap();
    let child = app.views()[1].identity();
    let list = app.state.objects[child].list_item.unwrap().0;
    app.state.screen.list_click = None;
    app.state.objects[list].picker.choice = Choice::Multiple;
    app.publish(app.state.clone()).unwrap();
    assert!(app.views()[1].interactive);
    assert_eq!(app.views()[1].kind, Widget::ChoiceRow);
    app.click(1).unwrap();
    app.click(10).unwrap();
    assert!(app.views()[1].checked && app.views()[10].checked);
    app.click(10).unwrap();
    assert!(app.views()[1].checked && !app.views()[10].checked);
    app.state.objects[list].picker.choice = Choice::Single;
    app.click(4).unwrap();
    assert!(!app.views()[1].checked && app.views()[4].checked);
}
