//! Orbita Paint. All edits, decoding and composition run in the calling application.
mod burst;
mod document;
mod editor;
mod render;
mod storage;

use editor::{Editor, Redraw};
use orbita_sdk::sys::{appearance, time};
use orbita_sdk::view::{CanvasInput, FrameInput, FrameView};
use render::View;
use std::path::PathBuf;

/// Open a blank drawing, a layer project or a PNG in a private application
/// window. The optional argument is a path. All saves use fresh filenames.
pub fn run(mut args: impl Iterator<Item = String>) -> Result<(), &'static str> {
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| s.starts_with('/'))
        .map_or_else(|| PathBuf::from("/home/user"), PathBuf::from);
    let path = args.next();
    if args.next().is_some() {
        return Err("bg paint [drawing.orbpaint | image.png]");
    }
    let doc = if let Some(path) = path {
        storage::load(&PathBuf::from(path))?
    } else {
        Default::default()
    };
    let mut watch = appearance::Watch::new(appearance::Appearance::default());
    watch.poll();
    let mut view = View::new(watch.effective()).ok_or("Недоступен макет")?;
    view.refresh(&home, watch.effective());
    let mut app = Editor::new(doc);
    app.color = view
        .scene
        .get("ink4")
        .and_then(|i| i.style.background)
        .or_else(|| view.swatch("ink0"))
        .ok_or("Нужна палитра")?;
    let title = if view.en {
        "Orbita Paint"
    } else {
        "Рисование"
    };
    let window = FrameView::show(
        title,
        include_str!("../ui/display.html"),
        include_str!("../ui/display.css"),
    )
    .ok_or("Используйте bg paint в графическом терминале")?;
    let _ = window.set_icon(include_bytes!("../ui/icon.png"));
    window
        .enable_input()
        .map_err(|_| "Требуется ввод на холсте")?;
    let _ = window.enable_keyboard();
    // Older desktops keep the regular pointer stream, also understood by wait_sample.
    let _ = window.enable_pressure();
    let _ = window.set_size_limits(500, 330, 0, 0);
    let mut refresh = time::now_ms();
    let mut redraw = Redraw::Full;
    loop {
        if redraw != Redraw::None {
            view.paint(&app, redraw == Redraw::Full);
            let r = view.frame.bounds();
            if !window.present(view.frame.bytes(), u32::from(r.w), u32::from(r.h)) {
                return Err("Не удалось обновить окно");
            }
        }
        let Some(change) = burst::read(
            |ms| window.wait_sample(ms),
            |input| app.event(input, &view, &home),
        ) else {
            return Ok(());
        };
        redraw = change;
        let now = time::now_ms();
        if app.idle() && now.saturating_sub(refresh) >= 2000 {
            refresh = now;
            watch.poll();
            if view.refresh(&home, watch.effective()) {
                redraw = Redraw::Full;
            }
        }
    }
}
