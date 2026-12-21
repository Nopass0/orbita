//! Decode image files in the application address space. The compositor sees
//! only the bounded RGB canvas.
use image::{ImageReader, ImageFormat, RgbImage};
use orbita_sdk::view::{Event, ViewError, Window};
use std::io::{BufRead, BufReader, Cursor, Seek};

fn preview(input: impl BufRead + Seek, path: &str) -> Option<(Vec<u8>, String)> {
    let mut reader = ImageReader::new(input).with_guessed_format().ok()?;
    if reader.format().is_none() { reader.set_format(ImageFormat::from_path(path).ok()?); }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    // The std app has a 4 MiB heap. Stream the source and reserve space for
    // the thumbnail, encoder and window packet even for compressed images.
    limits.max_alloc = Some(3 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let caption = format!("{} × {}", img.width(), img.height());
    let thumb = img.thumbnail(320, 208).to_rgba8();
    drop(img);
    let mut canvas = RgbImage::from_pixel(320, 208, image::Rgb([26, 30, 37]));
    for (x, y, px) in thumb.enumerate_pixels() {
        let dst = canvas.get_pixel_mut(x + (320 - thumb.width()) / 2, y + (208 - thumb.height()) / 2);
        let alpha = u32::from(px[3]);
        for c in 0..3 {
            dst[c] = ((u32::from(px[c]) * alpha + u32::from(dst[c]) * (255 - alpha)) / 255) as u8;
        }
    }
    let mut out = Cursor::new(Vec::new());
    canvas.write_to(&mut out, ImageFormat::Png).ok()?;
    Some((out.into_inner(), caption))
}

fn containing_folder(path: &str, cwd: &str) -> Option<String> {
    let full = if path.starts_with('/') {
        String::from(path)
    } else if cwd.starts_with('/') {
        format!("{}/{path}", cwd.trim_end_matches('/'))
    } else {
        return None;
    };
    let (dir, _) = full.rsplit_once('/')?;
    Some(String::from(if dir.is_empty() { "/" } else { dir }))
}

fn main() -> std::process::ExitCode {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/home/user/Alpine.png".into());
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let result = std::fs::File::open(&path).ok()
        .filter(|f| f.metadata().is_ok_and(|m| m.len() <= 8 * 1024 * 1024))
        .and_then(|file| preview(BufReader::new(file), &path));
    let (layout, assets, caption) = match &result {
        Some((png, text)) => (include_str!("../ui/layout.html"), vec![("photo", &png[..])], text.as_str()),
        None => (include_str!("../ui/error.html"), vec![], "Не удалось открыть изображение"),
    };
    let result = Window::new("Изображения", layout, include_str!("../ui/style.css"))
        .images(&assets)
        .actions(&["close", "images.folder"])
        .run(|event, ui| match event {
            Event::Mount => {
                ui.text("name", path.rsplit('/').next().unwrap_or("").chars().take(48).collect::<String>());
                ui.text("size", caption);
            }
            Event::Action("close") => ui.close(),
            Event::Action("images.folder") => {
                if !containing_folder(&path, cwd.to_str().unwrap_or("/"))
                    .is_some_and(|dir| orbita_sdk::view::open("explorer", &dir)) {
                    ui.text("size", "Не удалось открыть папку");
                }
            }
            _ => {}
        });
    match result {
        Ok(()) | Err(ViewError::Unavailable) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_rgb_canvas_and_invalid_input() {
        let (bytes, size) = preview(Cursor::new(include_bytes!("../../../assets/wallpapers/previews/alpine.png")), "x.png").unwrap();
        assert_eq!(size, "96 × 60");
        assert_eq!(bytes[25], 2);
        assert!(preview(Cursor::new(b"not png"), "x.png").is_none());
    }

    #[test]
    fn folder_keeps_the_absolute_parent_of_the_original_file() {
        let cwd = "/home/user";
        assert_eq!(containing_folder("photo.png", cwd).as_deref(), Some("/home/user"));
        assert_eq!(containing_folder("/Фото 1/f.png", cwd).as_deref(), Some("/Фото 1"));
        assert_eq!(containing_folder("/f.png", cwd).as_deref(), Some("/"));
    }
}
