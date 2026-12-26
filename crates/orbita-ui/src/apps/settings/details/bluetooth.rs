//! Test kit observations on the existing Network page. Only the inspector
//! can ask for adapter information; the virtual controller has no radio.
use super::*;
use crate::system::bluetooth::{Controller, Mouse};

fn mouse_label(mouse: Mouse, l: Language) -> (&'static str, Status) {
    match mouse {
        Mouse::Starting => (
            l.text("Запуск контроллера H4", "Starting H4 controller"),
            Status::Info,
        ),
        Mouse::Scanning => (
            l.text("Поиск в виртуальной машине", "Searching inside VM"),
            Status::Info,
        ),
        Mouse::Connecting => (
            l.text("Подключение в ВМ", "Connecting inside VM"),
            Status::Info,
        ),
        Mouse::Discovering => (
            l.text("Чтение карты HID", "Reading HID report map"),
            Status::Info,
        ),
        Mouse::Ready => (
            l.text(
                "Подключена в ВМ · HID over GATT",
                "Connected in VM · HID over GATT",
            ),
            Status::Success,
        ),
        Mouse::Closed => (
            l.text("Виртуальный канал закрыт", "Virtual link closed"),
            Status::Warning,
        ),
    }
}

fn adapter_label(adapter: Controller, l: Language) -> (&'static str, Status) {
    match adapter {
        Controller::Available => (
            l.text("Открыть сведения об адаптере", "Inspect adapter"),
            Status::Info,
        ),
        Controller::Reading => (
            l.text("Чтение свойств…", "Reading controller…"),
            Status::Info,
        ),
        Controller::Complete { le: true } => (
            l.text("Заявлен LE · без сопряжения", "LE advertised · no pairing"),
            Status::Success,
        ),
        Controller::Complete { le: false } => (
            l.text(
                "LE не заявлен · без сопряжения",
                "No LE advertised · no pairing",
            ),
            Status::Info,
        ),
        Controller::Failed => (
            l.text("Ошибка запроса · подробнее", "Query failed · details"),
            Status::Warning,
        ),
        Controller::Multiple(_) => (
            l.text(
                "Доступно несколько адаптеров",
                "Multiple adapters available",
            ),
            Status::Info,
        ),
    }
}

fn status_row(cx: &mut AppCx, row: Rect, title: &str, label: (&str, Status), open: bool) {
    let t = cx.ui.theme;
    let (details, status) = label;
    let (label_area, end) = row.split_right(if open { 36. } else { 8. });
    if open {
        let id = cx.id("bluetooth-usb-adapter");
        let response = cx.ui.interact(id, row);
        let hover = cx.ui.hover_t(id, response.hovered);
        if response.clicked && cx.focused && cx.ui.popup.is_none() {
            cx.requests
                .push(Request::Open(AppKind::Hardware, Some("bluetooth".into())));
        }
        cx.ui.p.rect(
            row.inset_xy(5., 2.),
            12.,
            Paint::Solid(t.accent.with_alpha(0.09 * hover)),
        );
        cx.ui.icon(
            Icon::IChevR,
            end.center_box(18., 18.),
            t.ink_muted.mix(t.accent, hover),
        );
    }
    let (dot, area) = label_area.split_left(20.);
    cx.ui.p.rect(
        Rect::new(dot.x + 15., dot.center().y - 4., 8., 8.),
        4.,
        Paint::Solid(status_color(&t, status)),
    );
    row_label(cx.ui, area, row.y, title, Some(details));
}

pub(super) fn rows(cx: &mut AppCx, group: Rect, mut y: f32) -> bool {
    let state = cx.sys.bluetooth();
    let l = cx.settings.language;
    if let Some(adapter) = state.usb {
        status_row(
            cx,
            Rect::new(group.x, y, group.w, 64.),
            "Bluetooth USB",
            adapter_label(adapter, l),
            true,
        );
        y += 64.;
    }
    if let Some(mouse) = state.virtual_mouse {
        if state.both() {
            divider(cx.ui, group, y);
        }
        status_row(
            cx,
            Rect::new(group.x, y, group.w, 64.),
            l.text("Bluetooth LE · мышь в ВМ", "Bluetooth LE · VM mouse"),
            mouse_label(mouse, l),
            false,
        );
    }
    state.usb.is_some() || state.virtual_mouse.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_input_and_controller_capabilities_are_distinguished() {
        for l in [Language::Russian, Language::English] {
            let live = mouse_label(Mouse::Ready, l).0;
            assert!(live.contains("HID over GATT"));
            assert!(live.contains("ВМ") || live.contains("VM"));
            assert_ne!(live, mouse_label(Mouse::Closed, l).0);
            let adapter = adapter_label(Controller::Complete { le: true }, l).0;
            assert!(adapter.contains("без сопряжения") || adapter.contains("no pairing"));
            assert_ne!(
                adapter,
                adapter_label(Controller::Complete { le: false }, l).0
            );
            assert_ne!(adapter, adapter_label(Controller::Available, l).0);
        }
    }
}
