//! Orbita image viewer. Keep the decoded source in this process. The
//! compositor receives only an opaque RGB preview after explicit actions.

use super::photo::{Photo, Transform};
use orbita_sdk::{
    sys::appearance::{Appearance, Theme, Watch},
    view::{View, WaitEvent},
};

const LAYOUT: &str = include_str!("../ui/compact.html");
const ERROR: &str = include_str!("../ui/compact-error.html");
const ACTIONS: &[&str] = &[
    "close",
    "photo.less",
    "photo.more",
    "photo.fit",
    "photo.rotate",
    "photo.toggle",
];

fn publish(
    file: &str,
    image: Option<(&Photo, &[u8])>,
    transform: Transform,
    appearance: Appearance,
) -> Option<View<'static>> {
    let lang = appearance.language;
    let light = appearance.theme == Theme::Light;
    let mut css = String::from(include_str!("../ui/compact.css"));
    if light {
        css.push_str(include_str!("../ui/surface-light.css"));
    }
    let title = lang.text("Изображения", "Photos");
    let view = if let Some((source, png)) = image {
        css.push_str(include_str!("../ui/controls.css"));
        if light {
            css.push_str(include_str!("../ui/light.css"));
        }
        let view = View::show(title, LAYOUT, &css, ACTIONS, &[("photo", png)])?;
        let hint = if transform.zoom() == 4 {
            lang.text("Двойной клик для сброса", "Double-click to fit")
        } else {
            lang.text("Двойной клик для 4×", "Double-click for 4×")
        };
        view.text(
            "size",
            &format!(
                "{} × {}   ·   {}×   ·   {hint}",
                source.width,
                source.height,
                transform.zoom()
            ),
        );
        view.text("fit", lang.text("Целиком", "Fit"));
        view
    } else {
        let view = View::show(title, ERROR, &css, &["close"], &[])?;
        view.text(
            "photo",
            lang.text("Нет доступного предпросмотра", "No preview available"),
        );
        view.text(
            "size",
            lang.text(
                "Проверьте формат и размер файла",
                "Check the file format and size",
            ),
        );
        view
    };
    view.text("close", lang.text("Закрыть", "Close"));
    view.text("name", file);
    Some(view)
}

pub(super) fn open(path: &str) {
    let file: String = path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .chars()
        .take(48)
        .collect();
    let mut watch = Watch::new(Appearance::default());
    watch.poll();
    let source = Photo::open(path);
    let mut state = Transform::default();
    let mut preview = source.as_ref().and_then(|src| src.preview(state));
    let mut appearance = watch.effective();
    let image = source.as_ref().zip(preview.as_deref());
    let Some(mut view) = publish(&file, image, state, appearance) else {
        return;
    };
    loop {
        let next = match view.wait(750) {
            WaitEvent::Closed | WaitEvent::Action("close") => return,
            WaitEvent::Action(action) => state.changed(action),
            WaitEvent::Idle => state,
        };
        watch.poll();
        if next == state && watch.effective() == appearance {
            continue;
        }
        // Never decode the source twice. Keep the last good state and view
        // if a replacement preview or SDK submission fails.
        let update = if next != state {
            let Some(png) = source.as_ref().and_then(|src| src.preview(next)) else {
                continue;
            };
            Some(png)
        } else {
            None
        };
        let image = source
            .as_ref()
            .zip(update.as_deref().or(preview.as_deref()));
        if let Some(replacement) = publish(&file, image, next, watch.effective()) {
            if update.is_some() {
                preview = update;
            }
            view = replacement;
            state = next;
            appearance = watch.effective();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_registered_actions_have_controls_and_the_error_view_can_only_close() {
        for name in ACTIONS {
            assert!(
                LAYOUT.contains(&format!("data-action=\"{name}\""))
                    || LAYOUT.contains(&format!("ondblclick=\"{name}()\""))
            );
        }
        assert_eq!(ERROR.matches("data-action=").count(), 1);
        assert!(ERROR.contains(r#"data-action="close""#));
    }
}
