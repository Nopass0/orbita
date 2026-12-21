//! Decode image files in the application address space. The compositor sees
//! only the bounded RGB canvas.
use image::{ImageReader, ImageFormat, RgbImage};
use orbita_sdk::view::{Event, ViewError, Window};
use std::io::Cursor;

fn preview(bytes: &[u8], path: &str) -> Option<(Vec<u8>, String)> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    if reader.format().is_none() { reader.set_format(ImageFormat::from_path(path).ok()?); }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let caption = format!("{} × {}", img.width(), img.height());
    let thumb = img.thumbnail(320, 208).to_rgba8();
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

fn main() -> std::process::ExitCode {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/home/user/Alpine.png".into());
    let file = std::fs::metadata(&path).ok().filter(|m| m.len() <= 8 * 1024 * 1024)
        .and_then(|_| std::fs::read(&path).ok());
    let result = file.as_deref().and_then(|bytes| preview(bytes, &path));
    let (layout, assets, caption) = match &result {
        Some((png, text)) => (include_str!("../ui/layout.html"), vec![("photo", &png[..])], text.as_str()),
        None => (include_str!("../ui/error.html"), vec![], "Не удалось открыть изображение"),
    };
    let result = Window::new("Изображения", layout, include_str!("../ui/style.css"))
        .images(&assets)
        .actions(&["close"])
        .run(|event, ui| match event {
            Event::Mount => {
                ui.text("name", path.rsplit('/').next().unwrap_or("").chars().take(48).collect::<String>());
                ui.text("size", caption);
            }
            Event::Action("close") => ui.close(),
            _ => {}
        });
    match result {
        Ok(()) | Err(ViewError::Unavailable) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn opaque_rgb_canvas_and_invalid_input() {
        let (bytes, size) = super::preview(include_bytes!("../../../assets/wallpapers/previews/alpine.png"), "x.png").unwrap();
        assert_eq!(size, "96 × 60");
        assert_eq!(bytes[25], 2);
        assert!(super::preview(b"not png", "x.png").is_none());
    }
}
