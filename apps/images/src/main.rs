//! Decode a single picture in its own process. The desktop owns resizing,
//! aspect ratio and the title bar. No second PNG copy is encoded or sent.
mod formats;
use image::{DynamicImage, GenericImageView};
use orbita_sdk::view::{Event, ViewError, Window, media};
use std::io::{BufRead, BufReader, Seek};
use std::process::ExitCode;

struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

fn preview(input: impl BufRead + Seek, path: &str) -> Option<Picture> {
    render(formats::decode(input, path, (media::MAX_PICTURE_WIDTH, media::MAX_HEIGHT))?)
}

fn opaque(px: [u8; 4]) -> [u8; 3] {
    std::array::from_fn(|c| ((u16::from(px[c]) * u16::from(px[3]) + 127) / 255) as u8)
}

fn render(image: DynamicImage) -> Option<Picture> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 { return None; }
    if w <= media::MAX_PICTURE_WIDTH && h <= media::MAX_HEIGHT {
        match image {
            DynamicImage::ImageRgb8(rgb) => {
                return Some(Picture { width: w, height: h, rgb: rgb.into_raw() });
            }
            DynamicImage::ImageRgba8(rgba) => {
                // Compact onto black in place, avoiding a second full image.
                let mut rgb = rgba.into_raw();
                for i in 0..(w * h) as usize {
                    let pixel = opaque(rgb[4 * i..4 * i + 4].try_into().ok()?);
                    rgb[3 * i..3 * i + 3].copy_from_slice(&pixel);
                }
                rgb.truncate((3 * w * h) as usize);
                return Some(Picture { width: w, height: h, rgb });
            }
            _ => {}
        }
    }
    // Keep the source and the final RGB buffer inside the 12 MiB guest heap.
    // Do not allocate an intermediate full-size RGBA conversion.
    let scale = (media::MAX_PICTURE_WIDTH as f32 / w as f32)
        .min(media::MAX_HEIGHT as f32 / h as f32).min(1.);
    let mut width = ((w as f32 * scale) as u32).max(1);
    let mut height = ((h as f32 * scale) as u32).max(1);
    let budget = (11 * 1024 * 1024usize).checked_sub(image.as_bytes().len())?;
    while (3 * width * height) as usize > budget {
        if width == 1 && height == 1 { return None; }
        width = width.div_ceil(2);
        height = height.div_ceil(2);
    }
    let mut rgb = Vec::new();
    rgb.try_reserve_exact((3 * width * height) as usize).ok()?;
    for y in 0..height {
        for x in 0..width {
            let src_x = (2 * x + 1) * w / (2 * width);
            let src_y = (2 * y + 1) * h / (2 * height);
            rgb.extend(opaque(image.get_pixel(src_x, src_y).0));
        }
    }
    Some(Picture { width, height, rgb })
}

fn title(path: &str) -> &str {
    let name = path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("Изображения");
    &name[..name.floor_char_boundary(96)]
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

fn main() -> ExitCode {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/home/user/Alpine.png".into());
    let picture = std::fs::File::open(&path).ok()
        .filter(|f| f.metadata().is_ok_and(|m| m.len() <= 8 * 1024 * 1024))
        .and_then(|file| preview(BufReader::new(file), &path));
    let result = if let Some(picture) = picture {
        let mut pending = Some(picture);
        orbita_sdk::window!(title(&path)).run(|event, ui| {
            if let Event::Mount = event {
                if let Some(picture) = pending.take() {
                    if !media::present(&picture.rgb, picture.width, picture.height) {
                        ui.close();
                    }
                }
            }
        })
    } else {
        let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
        Window::new(title(&path), include_str!("../ui/error.html"), include_str!("../ui/error.css"))
            .actions(&["images.folder", "close"])
            .run(|event, ui| match event {
                Event::Action("close") => ui.close(),
                Event::Action("images.folder") => {
                    if !containing_folder(&path, cwd.to_str().unwrap_or("/"))
                        .is_some_and(|dir| orbita_sdk::view::open("explorer", &dir)) {
                        ui.text("photo", "Не удалось открыть папку");
                    }
                }
                _ => {}
            })
    };
    match result {
        Ok(()) | Err(ViewError::Unavailable) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn returns_raw_pixels_with_no_letterboxing_or_upsampling() {
        let bytes = include_bytes!("../../../assets/wallpapers/previews/alpine.png");
        let image = preview(Cursor::new(bytes), "x.png").unwrap();
        assert_eq!((image.width, image.height, image.rgb.len()), (96, 60, 96 * 60 * 3));
        assert!(preview(Cursor::new(b"not png"), "x.png").is_none());
    }

    #[test]
    fn rgb_alpha_and_resampling_stay_inside_the_frame_contract() {
        let src = image::RgbaImage::from_raw(2, 1, vec![10, 20, 30, 255, 20, 0, 255, 128]).unwrap();
        assert_eq!(render(src.into()).unwrap().rgb, [10, 20, 30, 10, 0, 128]);
        let large = render(DynamicImage::new_luma8(1920, 1080)).unwrap();
        assert_eq!((large.width, large.height), (1280, 720));
        assert_eq!(large.rgb.len(), 1280 * 720 * 3);
        assert!(render(DynamicImage::new_rgb8(0, 1)).is_none());
    }

    #[test]
    fn bundled_alpine_passes_full_resolution_pixels_to_the_window() {
        let bytes = include_bytes!("../../../assets/wallpapers/alpine.png");
        let picture = preview(Cursor::new(bytes), "Alpine.png").unwrap();
        assert_eq!((picture.width, picture.height), (1280, 720));
        assert_eq!(picture.rgb, image::load_from_memory(bytes).unwrap().into_rgb8().into_raw());
    }

    #[test]
    fn title_uses_only_the_file_name_and_a_valid_utf8_boundary() {
        assert_eq!(title("/home/user/Фото 1.png"), "Фото 1.png");
        assert_eq!(title(&"я".repeat(90)), "я".repeat(48));
        assert_eq!(title("/"), "Изображения");
    }

    #[test]
    fn folder_keeps_the_absolute_parent_of_the_original_file() {
        let cwd = "/home/user";
        assert_eq!(containing_folder("photo.png", cwd).as_deref(), Some("/home/user"));
        assert_eq!(containing_folder("/Фото 1/f.png", cwd).as_deref(), Some("/Фото 1"));
        assert_eq!(containing_folder("/f.png", cwd).as_deref(), Some("/"));
    }
}
