//! Decode a single picture in its own process. The desktop owns resizing,
//! aspect ratio and the title bar. No second PNG copy is encoded or sent.
mod compact;
mod photo;
mod formats;
mod scale;
mod viewer;
use orbita_sdk::sys::os::{self, Ram};
use orbita_sdk::view::{Event, ViewError, Window, media};
use std::io::BufReader;
use std::process::ExitCode;
use viewer::{Launch, Photo};

// Keep the legacy 8 MiB limit when firmware memory information is absent.
// This is a policy ceiling; current allocations can still fail below it.
fn budget(ram: Option<Ram>) -> u64 {
    let mib = ram.map_or(0, |r| r.mib() / 16);
    (mib.min(32) << 20).max(formats::PREVIEW_BYTES)
}

fn load(launch: &Launch) -> Option<Photo> {
    let bytes = budget(Ram::from_info(&os::info()));
    let file = std::fs::File::open(&launch.path).ok()?;
    if file.metadata().ok()?.len() > bytes.min(16 << 20) { return None; }
    let original = formats::decode(BufReader::new(file), &launch.path,
        (media::MAX_PICTURE_WIDTH, media::MAX_HEIGHT), bytes)?;
    Photo::new(original, launch)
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
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--help") {
        println!("{}", viewer::USAGE);
        return ExitCode::SUCCESS;
    }
    if args.peek().is_some_and(|s| s == "--compact") {
        args.next();
        let file = args.next().unwrap_or_else(|| "/home/user/Alpine.png".into());
        if args.next().is_some() { return ExitCode::FAILURE; }
        compact::open(&file);
        return ExitCode::SUCCESS;
    }
    let Some(launch) = Launch::parse(args) else {
        println!("{}", viewer::USAGE);
        return ExitCode::FAILURE;
    };
    let path = &launch.path;
    let folder = || {
        let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
        containing_folder(path, cwd.to_str().unwrap_or("/"))
            .is_some_and(|dir| orbita_sdk::view::open("explorer", &dir))
    };
    if let Some(mut photo) = load(&launch) {
        let mut failed = false;
        let result = orbita_sdk::window!(title(path)).actions(viewer::ACTIONS).run(|event, ui| {
            match event {
                Event::Mount => {
                    if !photo.update(None, media::present) {
                        failed = true;
                        ui.close();
                    }
                }
                Event::Action("images.folder") => { folder(); }
                Event::Action(action) => { photo.update(Some(action), media::present); }
                Event::Timer => {}
            }
        });
        match result {
            Ok(()) if !failed => return ExitCode::SUCCESS,
            Err(ViewError::Unavailable) => {
                let (width,height) = photo.dimensions();
                let view = photo.view;
                if photo.update(None, |_, w,h| {
                    println!("images: {width}x{height} zoom={} origin={},{} rgb={w}x{h}",
                        view.zoom, view.source.x, view.source.y);
                    true
                }) { return ExitCode::SUCCESS; }
            }
            Err(_) => return ExitCode::FAILURE,
            _ => {}
        }
    }
    let result = Window::new(title(path), include_str!("../ui/error.html"), include_str!("../ui/error.css"))
            .actions(&["images.folder", "close"])
            .run(|event, ui| match event {
                Event::Action("close") => ui.close(),
                Event::Action("images.folder") => {
                    if !folder() {
                        ui.text("photo", "Не удалось открыть папку");
                    }
                }
                _ => {}
            });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(ViewError::Unavailable) => {
            println!("images: cannot open {}", path);
            ExitCode::FAILURE
        }
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::DynamicImage;
    use std::io::Cursor;

    struct Picture { width:u32, height:u32, rgb:Vec<u8> }

    fn render(image: DynamicImage) -> Option<Picture> {
        let mut photo = Photo::new(image, &Launch::parse(std::iter::empty())?)?;
        let mut picture = None;
        photo.update(None, |rgb,width,height| {
            picture = Some(Picture {width, height, rgb:rgb.to_vec()});
            true
        });
        picture
    }

    fn preview(input: impl std::io::BufRead + std::io::Seek, name:&str) -> Option<Picture> {
        render(formats::decode(input, name, (1280,720), formats::PREVIEW_BYTES)?)
    }

    #[test]
    fn raster_budget_is_conservative_on_old_kernels_and_capped_even_with_large_ram() {
        assert_eq!(budget(None), 8<<20);
        assert_eq!(budget(Some(Ram::BootUsable(64<<10))), 8<<20);
        assert_eq!(budget(Some(Ram::Installed(256<<10))), 16<<20);
        assert_eq!(budget(Some(Ram::Installed(512<<10))), 32<<20);
        assert_eq!(budget(Some(Ram::Installed(u64::MAX))), 32<<20);
    }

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
