//! Native document, spreadsheet and presentation editors for Orbita OS.
mod edit;
mod input;
mod storage;
mod view;

use orbita_office::{File, Kind};
use orbita_sdk::sys::{appearance, time};
use orbita_sdk::view::{CanvasInput, FrameInput, FrameView};
use std::path::{Path, PathBuf};
use view::View;

fn open(mut args: impl Iterator<Item = String>) -> Result<edit::Desk, &'static str> {
    let argument = args.next();
    if args.next().is_some() {
        return Err("bg office [text | book | slides | file]");
    }
    let mut name = String::new();
    let file = match argument.as_deref() {
        None | Some("text") => File::new(Kind::Text),
        Some("book") => File::new(Kind::Book),
        Some("slides") => File::new(Kind::Slides),
        Some(path) => {
            let p = Path::new(path);
            name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            storage::load(p)?
        }
    };
    Ok(edit::Desk::new(file, name))
}

/// Start Office on a new document, workbook, presentation or an existing
/// OOXML, UTF-8 text or CSV file. Saving always writes a new verified copy.
pub fn run(args: impl Iterator<Item = String>) -> Result<(), &'static str> {
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| s.starts_with('/'))
        .map_or_else(|| PathBuf::from("/home/user"), PathBuf::from);
    let mut app = input::Editor::new(open(args)?);
    let mut watch = appearance::Watch::new(appearance::Appearance::default());
    watch.poll();
    let mut view = View::new(watch.effective()).ok_or("Недоступен макет Office")?;
    view.refresh(&home, watch.effective());
    let window = FrameView::show(
        "Orbita Office",
        include_str!("../ui/display.html"),
        include_str!("../ui/display.css"),
    )
    .ok_or("Используйте bg office в графическом терминале")?;
    let _ = window.set_icon(include_bytes!("../ui/icon.png"));
    window
        .enable_input()
        .map_err(|_| "Требуется ввод на холсте")?;
    window
        .enable_keyboard()
        .map_err(|_| "Требуется клавиатура Orbita")?;
    let _ = window.set_size_limits(540, 360, 0, 0);
    let mut refresh = time::now_ms();
    let mut redraw = true;
    loop {
        if redraw {
            view.paint(&mut app.desk, &app.notice, app.hover);
            let r = view.frame.bounds();
            if !window.present(view.frame.bytes(), u32::from(r.w), u32::from(r.h)) {
                // A close can arrive during layout. Confirm it through the
                // terminal input event before classifying a rejected frame.
                if window.wait_canvas(1) == CanvasInput::Frame(FrameInput::Closed) {
                    return Ok(());
                }
                return Err("Не удалось обновить окно Office");
            }
        }
        let mut event = window.wait_canvas(300);
        redraw = false;
        for i in 0..32 {
            if event == CanvasInput::Frame(FrameInput::Closed) {
                return Ok(());
            }
            let text = matches!(event, CanvasInput::Text(_));
            redraw |= app.event(event, &view, &home, time::now_ms());
            // Coalesce bursts of typing, never walk past a pointer event
            // that might depend on updated geometry.
            if !text || i == 31 {
                break;
            }
            event = window.wait_canvas(1);
        }
        let now = time::now_ms();
        if app.idle() && now.saturating_sub(refresh) >= 2000 {
            refresh = now;
            watch.poll();
            redraw |= view.refresh(&home, watch.effective());
        }
    }
}

#[cfg(test)]
mod tests;
