//! Render named shell states with the production CPU rasterizer for layout review.
//!
//! `cargo run --release -p orbita-ui --example appearance -- target/review dark 1440x900 desktop launcher settings-appearance phone phone-browser`
//! writes PNGs. Set `ORBITA_PREVIEW_WALLPAPER` to a preset key (for example
//! `rainforest` or `flat`) to compare contrast on the same scene.
//! A phone uses a 480 × 1040 logical viewport by default. Append
//! `@125` to a desktop resolution to inspect the scale override. Passing a
//! portrait resolution uses that size for the phone as well, e.g. `360x800`.
//! `ORBITA_PREVIEW_LANDSCAPE=1` also accepts a wide logical phone viewport,
//! e.g. `1040x480 phone-center`. The QEMU rotation test additionally checks
//! the actual transformation to and from physical tablet coordinates.
#[path = "appearance/icons.rs"]
mod icons;
#[path = "../../../scripts/fixtures/large_media.rs"]
mod large_media;
#[path = "../../../scripts/fixtures/recording.rs"]
mod recording;

use orbita_ui::{
    Desktop, FrameInput, Key, KeyEvent, Modifiers, apps::AppKind, gfx::soft::SoftRenderer,
    system::ShellPort, tokens::ThemeMode,
};
use std::{fs, io::BufWriter, path::Path};

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("output directory");
    let mode = match args.next().as_deref() {
        Some("light") => ThemeMode::Light,
        Some("dark") => ThemeMode::Dark,
        _ => panic!("choose light or dark"),
    };
    let size = args.next().expect("resolution e.g. 1440x900");
    let (size, scale) = size.split_once('@').unwrap_or((&size, "0"));
    let (w, h) = size.split_once('x').expect("width x height");
    let dimensions = (w.parse::<u32>().unwrap(), h.parse::<u32>().unwrap());
    assert!((1..=3840).contains(&dimensions.0) && (1..=2160).contains(&dimensions.1));
    fs::create_dir_all(&folder).unwrap();
    for state in args {
        let mut system = ShellPort::demo("Orbita", "Software");
        // Deterministic RTC for the clock, calendar and status bar.
        system.set_clock(|| Some(orbita_ui::system::WallClock {
            year: 2026, month: 12, day: 24, weekday: 3, hour: 9, minute: 41, second: 22
        }));
        // Opt-in simulated capabilities, never shown on an empty device.
        if std::env::var_os("ORBITA_PREVIEW_MODEM").is_some() {
            use orbita_mobile::{Access, Radio, Registration, Sim, Battery, Direction, Source};
            let mut devices = orbita_mobile::Devices::default();
            devices.battery = Some(Battery {
                percent: 87, direction: Direction::Discharging, millivolts: None,
                capacity_mah: None, source: Source::Simulated,
            });
            devices.radio = Some(Radio {
                simulated: true, sim: Sim::Ready, registration: Registration::Home,
                access: Access::Lte, dbm: Some(-80), ..Default::default()
            });
            system.set_devices(devices);
        }
        if state.starts_with("phone-terminal") || matches!(state.as_str(), "phone-settings-developer-on" | "phone-editor-module") {
            use orbita_ui::system::SystemPort;
            system.write_file("/home/user/.orbita-developer", b"developer-v1 on\n").unwrap();
        }
        if matches!(state.strip_prefix("phone-").unwrap_or(&state), "camera" | "camera-grid" | "camera-shot" | "camera-portrait" | "camera-video" | "camera-record") {
            let photo = include_bytes!("../../../assets/wallpapers/tide-day.jpg");
            assert!(system.set_camera_input(Some(photo.to_vec())));
        }
        let mut desktop = Desktop::new(Box::new(system));
        desktop.settings.mode = mode;
        if let Ok(value) = std::env::var("ORBITA_PREVIEW_ICON_SIZE") {
            let pct: u8 = value.parse().expect("numeric icon size");
            assert!((75..=115).contains(&pct), "icon size must be 75 to 115");
            desktop.settings.look.icon_size = pct;
        }
        if let Ok(key) = std::env::var("ORBITA_PREVIEW_WALLPAPER") {
            let preset = orbita_ui::shell::Wallpaper::from_key(&key).expect("wallpaper key");
            desktop.restore_wallpaper(preset);
        }
        let phone = state == "phone" || state.starts_with("phone-");
        let (width, height) = if phone {
            desktop.enable_phone();
            if dimensions.0 < dimensions.1 || std::env::var_os("ORBITA_PREVIEW_LANDSCAPE").is_some() {
                dimensions
            } else {
                (480, 1040)
            }
        } else {
            desktop.settings.ui_percent = scale.parse().expect("numeric scale");
            dimensions
        };
        if state=="settings-monitors" && !phone {
            use orbita_video::outputs::{Layout,Sink};
            let monitors=vec![Sink::virtio(0,width,height,None).unwrap(),Sink::virtio(1,1024,768,None).unwrap()];
            let layout=Layout::initial(&monitors).unwrap();
            desktop.attach_displays(monitors,layout);
        }
        desktop.prepare_initial_background();
        let mut input = FrameInput {
            width,
            height,
            scale: 1.,
            ..Default::default()
        };
        desktop.frame_without_cursor(&input);
        input.time = 9.;
        desktop.frame_without_cursor(&input);
        let page = state.strip_prefix("phone-").unwrap_or(&state);
        match page {
            "desktop" => {}
            "dock-icons" | "dock-icons-clear" if !phone => {
                icons::sweep(&mut desktop, &mut input, &folder, page);
                continue;
            }
            "find" | "find-open" | "find-result" | "find-none" | "find-closing" if phone => {}
            "desktop-selected" => {
                desktop.icons.first_mut().expect("the demo desktop has files").selected = true;
            }
            "files-types" | "files-custom" => {
                // Only filenames are used in this grid-review fixture. No
                // media decoder or application is invoked for the entries.
                let directory = "/home/user/Студия";
                desktop.sys.mkdir(directory).unwrap();
                for folder in ["Проекты", "Музыка", "Загрузки"] {
                    desktop.sys.mkdir(&format!("{directory}/{folder}")).unwrap();
                }
                for name in ["Афиша.pdf", "Бюджет.ods", "Версия.wat", "Город.jpg",
                    "Дубль.mov", "Закат.flac", "Идеи.txt", "Копия.zip", "Лист.sh",
                    "Макет.html", "Обзор.orbpkg", "Шрифт.ttf"] {
                    desktop.sys.write_file(&format!("{directory}/{name}"), &[]).unwrap();
                }
                if page == "files-custom" {
                    let source = "/home/user/Reef.png";
                    desktop.sys.write_file(source,
                        include_bytes!("../../../assets/icons/tide/files/ui/image.png")).unwrap();
                    let result = desktop.sys.exec("icon add /home/user/Reef.png && icon file folder @Reef");
                    assert_eq!(result.status, 0);
                }
                desktop.open(AppKind::Files, Some(directory));
            }
            "clear" => { desktop.settings.look.icon_style=5; }
            "tinted" => {
                desktop.settings.look.icon_style=1;
                desktop.settings.accent=orbita_ui::tokens::AccentChoice::Spectrum { hue: 216, saturation: 81 };
            }
            "customize" | "customize-tint" | "pick" if phone => {
                if page != "customize" {
                    desktop.settings.look.icon_style=1;
                    desktop.settings.accent=orbita_ui::tokens::AccentChoice::Spectrum { hue: 216, saturation: 81 };
                }
                input.mouse = Some(orbita_ui::Vec2::new(width as f32 * 0.5,height as f32 * 0.675));
                for (dt,down) in [(0.3,false),(0.1,true),(0.6,true),(0.02,false),(0.4,false)] {
                    input.buttons = orbita_ui::input::MouseButtons(if down{1}else{0});
                    input.time += dt;
                    desktop.frame_without_cursor(&input);
                }
            }
            "phone" if state == "phone" => {}
            "phone" | "dialer" => { desktop.open(AppKind::Phone, None); }
            "settings-developer-on" => { desktop.open(AppKind::Settings, Some("developer")); }
            "settings-monitors" => {desktop.open(AppKind::Settings,Some("display"));}
            "photo" | "photo-info" | "photo-pinch" | "photo-zoom" | "photo-full" | "photo-rotate" => {
                desktop.open(AppKind::Photos, Some("orbita:photos/tide.jpg"));
            }
            "camera" | "camera-grid" | "camera-shot" | "camera-portrait" | "camera-video" | "camera-record" | "camera-offline" => {
                desktop.open(AppKind::Photos, Some("camera"));
            }
            "photo-grid" => {
                desktop.open(AppKind::Photos, None);
            }
            "photo-stack" | "photo-media" | "photo-videos" | "photo-starred" | "video-avc" | "photo-press"
            | "photo-drag" | "photo-release" | "photo-tabs" | "photo-inline" => {
                if page != "video-avc" {
                    desktop.sys.write_file("/home/user/Проверка стерео.mp3", &recording::chart()).unwrap();
                }
                let clip = "/home/user/Палитра.mp4";
                desktop.sys.write_file(clip, include_bytes!("../src/apps/video/fixtures/chart.mp4")).unwrap();
                desktop.sys.write_file("/home/user/Спираль.mov", include_bytes!("../src/apps/video/fixtures/spiral.mov")).unwrap();
                desktop.sys.write_file(
                    "/home/user/.orbita-media-albums",
                    "media-albums-v1\n+Путешествия\norbita:photos/tide.jpg\norbita:photos/alpine.png\n+Фильмы\n/home/user/Спираль.mov\n/home/user/Палитра.mp4\n".as_bytes(),
                ).unwrap();
                desktop.sys.write_file(
                    "/home/user/.orbita-photo-stars",
                    "photos-v1\n/home/user/Спираль.mov\norbita:photos/tide.jpg\norbita:photos/alpine.png\n".as_bytes(),
                ).unwrap();
                match page {
                    "photo-videos" | "photo-inline" => { desktop.open(AppKind::Photos, Some("orbita:photos/videos")); }
                    "photo-starred" => { desktop.open(AppKind::Photos, Some("orbita:photos/starred")); }
                    "video-avc" => { desktop.open(AppKind::Video, Some(clip)); }
                    _ => { desktop.open(AppKind::Photos, None); }
                }
            }
            "audio" | "audio-plain" | "photo-audio" | "photo-playing" | "audio-center"
            | "audio-queue" | "audio-queue-menu" | "audio-queue-edit" | "settings-mixer" => {
                let tagged = recording::chart();
                let source = if page == "audio-plain" {
                    &include_bytes!("../src/apps/video/fixtures/chart.mp3")[..]
                } else {
                    tagged.as_slice()
                };
                let recording = "/home/user/Проверка стерео.mp3";
                desktop.settings.mixer.pcm = true;
                for (path, bytes) in [
                    (recording, source),
                    ("/home/user/Спираль.flac", &include_bytes!("../src/apps/video/fixtures/spiral.flac")[..]),
                    ("/home/user/Импульс.opus", &include_bytes!("../src/apps/video/fixtures/chart.opus")[..]),
                    ("/home/user/Сигнал.m4a", &include_bytes!("../src/apps/video/fixtures/chart.m4a")[..]),
                    ("/home/user/Проба.wav", &include_bytes!("../src/apps/video/fixtures/spiral.wav")[..]),
                    ("/home/user/Каналы.aac", &include_bytes!("../src/apps/video/fixtures/chart.aac")[..]),
                    ("/home/user/Образец.weba", &include_bytes!("../src/apps/video/fixtures/chart.weba")[..]),
                ] {
                    desktop.sys.write_file(path, bytes).unwrap();
                }
                if matches!(page, "photo-audio" | "photo-playing" | "audio-queue" | "audio-queue-menu" | "audio-queue-edit") {
                    if page == "photo-playing" {
                        let active = desktop.open(AppKind::Video, Some(recording));
                        desktop.set_minimized(active, true);
                    }
                    desktop.open(AppKind::Photos, Some("orbita:photos/audio"));
                } else {
                    desktop.open(AppKind::Video, Some(recording));
                    if page == "audio-center" {
                        desktop.show_center(true);
                    } else if page == "settings-mixer" {
                        desktop.settings.sounds = false;
                        desktop.open(AppKind::Settings, Some("sound"));
                    }
                }
            }
            "video-opening" | "video-opening-paused" => {
                let path = "/home/user/Вечерний маршрут.avi";
                desktop.sys.write_file(path, &large_media::avi()).unwrap();
                desktop.open(AppKind::Video, Some(path));
            }
            "video" | "video-paused" | "video-info" | "video-fit" | "video-full"
            | "video-captions" | "video-vtt" | "video-vtt-menu"
            | "video-cinema" | "video-black" | "video-still" => {
                if page == "video-still" {
                    desktop.settings.look.animations = false;
                }
                if matches!(page, "video-captions" | "video-vtt" | "video-vtt-menu"
                    | "video-cinema" | "video-black" | "video-still") {
                    let path = "/home/user/Spiral.avi";
                    desktop
                        .sys
                        .write_file(path, include_bytes!("../src/apps/video/spiral.avi"))
                        .unwrap();
                    desktop
                        .sys
                        .write_file(
                            "/home/user/Spiral.srt",
                            "1\n00:00:00,000 --> 00:00:04,000\nЦвет и движение\n".as_bytes(),
                        )
                        .unwrap();
                    if page.starts_with("video-vtt") {
                        desktop.sys.write_file("/home/user/Spiral.ru.vtt", "WEBVTT\n\npassage-1\n00:00.000 --> 00:04.000\n<i>Медленно</i> меняется свет.\nЦвета становятся ярче.\n".as_bytes()).unwrap();
                        desktop.sys.write_file("/home/user/Spiral.en.vtt", b"WEBVTT\n\n00:00.000 --> 00:04.000\nThe light changes gradually.\nThe colours brighten.\n").unwrap();
                    }
                    desktop.open(AppKind::Video, Some(path));
                } else {
                    desktop.open(AppKind::Video, None);
                }
            }
            "terminal-tabs" | "terminal-find" => {
                desktop.open(AppKind::Terminal, None);
            }
            "browser-pip" | "browser-clip" | "browser-floating" | "browser-floating-drag" => {
                let path="/home/user/Spiral.mov";
                desktop.sys.write_file(path, include_bytes!("../src/apps/video/fixtures/spiral.mov")).unwrap();
                desktop.open(AppKind::Browser, Some(path));
            }
            "browser-tabs" | "browser-settings" | "browser-history" | "browser-downloads"
            | "browser-overview" | "browser-help" | "browser-recent" => {
                desktop.open(AppKind::Browser, Some("orbita:help"));
            }
            "bottom" => desktop.settings.bottom = true,
            "launcher" | "list" => {
                desktop.settings.list_launcher = page == "list";
                desktop.toggle_launcher();
            }
            "center" => desktop.show_center(true),
            "center-edit" | "center-alerts" => {
                assert!(desktop.customize_center(page=="center-alerts"));
            }
            "notifications" => {
                use orbita_ui::shell::{Notice,Status};
                desktop.notify(Notice::new("Браузер", "Загрузка Alpine.png завершена", Status::Success)
                    .with_file("/home/user/Alpine.png"));
                desktop.notify(Notice::new("Файл сохранён", "readme.md", Status::Success)
                    .with_file("/home/user/readme.md"));
                desktop.show_center(false);
            }
            "notifications-empty" => desktop.show_center(false),
            "editor-module" => {
                let _ = desktop.sys.mkdir("/home/user/Modules");
                let path = "/home/user/Modules/thermo.wat";
                let text = include_bytes!("../src/shell/modules/sample.wat");
                desktop.sys.write_file(path, text).unwrap();
                desktop.open(AppKind::Editor, Some(path));
            }
            "editor-text" | "editor-find" | "editor-replace" | "editor-code" => {
                desktop.open(AppKind::Editor, Some("/home/user/readme.md"));
                let path = "/home/user/Заметки.txt";
                let text = "Вечерняя прогулка\n\nВыйти к реке до заката. Взять с собой фотоаппарат и дождаться, когда зажгутся фонари на другом берегу.\n\nМаршрут\n\n  1. Старая площадь\n  2. Набережная\n  3. Смотровая площадка\n\nСнять отражение фонарей в воде.\n";
                desktop.sys.write_file(path, text.as_bytes()).unwrap();
                desktop.open(AppKind::Editor, Some(path));
                if page == "editor-code" {
                    let _ = desktop.sys.mkdir("/home/user/Interface");
                    let path = "/home/user/Interface/editor.css";
                    desktop
                        .sys
                        .write_file(
                            path,
                            include_bytes!("../../../assets/apps/editor/v1/style.css"),
                        )
                        .unwrap();
                    desktop.open(AppKind::Editor, Some(path));
                }
            }
            _ => {
                let (app, arg) = page
                    .split_once('-')
                    .map_or((page, None), |(k, s)| (k, Some(s)));
                desktop.open(AppKind::from_key(app).expect("unknown application"), arg);
            }
        }
        let settled = input.time;
        for i in 0..12 {
            input.time = settled + i as f64 / 12.;
            desktop.frame_without_cursor(&input);
            if page == "settings-mixer" && desktop.audio.prepare(&mut desktop.settings) {
                desktop.audio.render(&mut desktop.settings, &mut [0; 8000]);
            }
        }
        if matches!(
            page,
            "calculator-science" | "calculator-history" | "calculator-result"
        ) {
            for (key, typed) in [
                (None, "1250*1.08="),
                (None, "12.5/4="),
                (Some('m'), ""),
                (None, "sin(30)+sqrt(9)="),
                (Some('h'), ""),
            ] {
                if key == Some('m') && page == "calculator-result" {
                    break;
                }
                if key == Some('h') && page != "calculator-history" {
                    break;
                }
                input.time += 0.1;
                input.text = typed.into();
                if let Some(c) = key {
                    input.mods = Modifiers {
                        ctrl: true,
                        ..Default::default()
                    };
                    input.keys.push(KeyEvent {
                        key: Key::Char(c),
                        down: true,
                        mods: input.mods,
                    });
                }
                desktop.frame_without_cursor(&input);
                input.text.clear();
                input.mods = Modifiers::default();
                input.keys.clear();
                input.time += 0.5;
                desktop.frame_without_cursor(&input);
            }
        }
        if matches!(
            page,
            "browser-tabs"
                | "browser-settings"
                | "browser-history"
                | "browser-downloads"
                | "browser-overview"
                | "browser-recent"
        ) {
            let mut events = vec![
                (Key::Char('t'), false, ""),
                (Key::Enter, false, "/home/user/readme.md"),
            ];
            match page {
                "browser-settings" => events.push((Key::Char(','), false, "")),
                "browser-history" => events.push((Key::Char('h'), false, "")),
                "browser-downloads" => {
                    events.extend([(Key::Char('s'), false, ""), (Key::Char('j'), false, "")])
                }
                "browser-overview" => {
                    events.extend([(Key::Char('t'), false, ""), (Key::Char('a'), true, "")])
                }
                "browser-recent" => {
                    events.extend([(Key::Char('t'), false, ""), (Key::Escape, false, "")])
                }
                _ => {}
            }
            for (key, shift, typed) in events {
                input.time += 0.1;
                input.text = typed.into();
                input.mods = Modifiers {
                    ctrl: matches!(key, Key::Char(_)),
                    shift,
                    ..Default::default()
                };
                input.keys.push(KeyEvent {
                    key,
                    down: true,
                    mods: input.mods,
                });
                desktop.frame_without_cursor(&input);
                input.text.clear();
                input.keys.clear();
                input.mods = Modifiers::default();
                input.time += 0.5;
                desktop.frame_without_cursor(&input);
            }
        }
        if matches!(page, "terminal-tabs" | "terminal-find") {
            for (key, typed, ctrl) in [
                (Some(Key::Enter), "echo Hello from Orbita", false),
                (Some(Key::Char('t')), "", true),
                (Some(Key::Enter), "cd /home/user/Документы", false),
                (Some(Key::Enter), "pwd", false),
                (Some(Key::Enter), "echo Список каталогов Orbita", false),
                (Some(Key::Enter), "ls /home/user", false),
                (None, "echo ", false),
                (Some(Key::Char('f')), "", true),
                (None, "Orbita", false),
            ] {
                if key == Some(Key::Char('f')) && page != "terminal-find" {
                    break;
                }
                input.time += 0.1;
                input.text = typed.into();
                input.mods = Modifiers {
                    ctrl,
                    ..Default::default()
                };
                if let Some(key) = key {
                    input.keys.push(KeyEvent {
                        key,
                        down: true,
                        mods: input.mods,
                    });
                }
                desktop.frame_without_cursor(&input);
                input.text.clear();
                input.mods = Modifiers::default();
                input.keys.clear();
                input.time += 0.5;
                desktop.frame_without_cursor(&input);
            }
        }
        if matches!(page, "editor-text" | "editor-find" | "editor-replace") {
            for (key, typed, ctrl, alt) in [
                (Some(Key::Char('z')), "", false, true),
                (
                    Some(Key::Char(if page == "editor-replace" { 'h' } else { 'f' })),
                    "",
                    true,
                    false,
                ),
                (None, "площад", false, false),
                (Some(Key::Tab), "", false, false),
                (None, "Площад", false, false),
            ] {
                if phone && alt {
                    continue;
                }
                if !alt && !matches!(page, "editor-find" | "editor-replace") {
                    break;
                }
                if page == "editor-find" && key == Some(Key::Tab) {
                    break;
                }
                input.time += 0.1;
                input.text = typed.into();
                input.mods = Modifiers {
                    ctrl,
                    alt,
                    ..Default::default()
                };
                if let Some(key) = key {
                    input.keys.push(KeyEvent {
                        key,
                        down: true,
                        mods: input.mods,
                    });
                }
                desktop.frame_without_cursor(&input);
                input.text.clear();
                input.mods = Modifiers::default();
                input.keys.clear();
                input.time += 0.5;
                desktop.frame_without_cursor(&input);
            }
        }
        if page.starts_with("photo") || page.starts_with("camera") {
            let shortcut = match page {
                "camera-grid" => Some(Key::Char('g')),
                "camera-shot" => Some(Key::Space),
                "camera-portrait" => Some(Key::Char('3')),
                "camera-video" | "camera-record" => Some(Key::Char('v')),
                "photo-info" => Some(Key::Char('i')),
                "photo-zoom" => Some(Key::Char('=')),
                "photo-full" => Some(Key::F(11)),
                "photo-rotate" => Some(Key::Char('r')),
                _ => None,
            };
            for i in 0..20 {
                // The test recording is two seconds long. Let thumbnail
                // requests finish without advancing beyond its end.
                input.time += if page == "photo-playing" { 0.025 } else { 0.1 };
                if page == "camera-record" && i == 5 {
                    input.keys.push(KeyEvent { key: Key::Space, down:true, mods:input.mods });
                }
                if let (0, Some(key)) = (i, shortcut) {
                    input.keys.push(KeyEvent { key, down: true, mods: input.mods });
                }
                desktop.frame_without_cursor(&input);
                input.keys.clear();
            }
        }
        // Simulate a real contact, retaining actual focus and animation
        // timing between the rest, drag and release captures.
        if phone && matches!(page, "photo-press" | "photo-drag" | "photo-release" | "photo-tabs") {
            let portrait = height > width;
            let y = if portrait { height as f32 - 92. } else { 90. };
            let center = width as f32 * 0.5;
            let pitch = if portrait { (width as f32 - 36.).min(564.) / 6. } else { 94. };
            let steps = match page {
                "photo-press" => 8,
                "photo-drag" => 13,
                "photo-release" => 19,
                _ => 38,
            };
            for frame in 0..steps {
                let shift = ((frame as f32 - 7.) / 9.).clamp(0., 1.);
                input.time += 1. / 60.;
                input.mouse = Some(orbita_ui::geom::Vec2::new(center + (-2.5 + shift * 2.) * pitch, y));
                input.buttons = orbita_ui::MouseButtons(u8::from(frame < 16));
                desktop.frame_without_cursor(&input);
            }
        }
        // Hold the first tile and use two independent taps while it is lifted.
        if page == "photo-stack" {
            use orbita_ui::{Touch, TouchPhase::*, Vec2};
            for frame in 0..29 {
                input.time += if frame == 1 { 0.55 } else { 1. / 40. };
                let progress = ((frame as f32 - 2.) / 10.).clamp(0., 1.);
                let primary = Vec2::new(
                    width as f32 * (0.16 + progress * 0.40),
                    218. + (height as f32 * 0.59 - 218.) * progress,
                );
                input.mouse = Some(primary);
                input.buttons = orbita_ui::MouseButtons(1);
                input.touches.clear();
                input.touches.push(Touch {
                    id: 4,
                    phase: match frame { 0 => Start, 3..=12 => Move, _ => Stationary },
                    position: primary,
                });
                for (id, left, start) in [(7, 0.50, 10), (8, 0.82, 18)] {
                    if (start..=start + 1).contains(&frame) {
                        input.touches.push(Touch {
                            id, phase: if frame == start { Start } else { End },
                            position: Vec2::new(width as f32 * left, 218.),
                        });
                    }
                }
                desktop.frame_without_cursor(&input);
            }
        }
        if page == "photo-pinch" {
            use orbita_ui::{Touch, TouchPhase, Vec2};
            let center = Vec2::new(width as f32 * 0.5, height as f32 * 0.51);
            for frame in 0..17 {
                let progress = (frame as f32 / 14.).min(1.);
                let radius = width.min(height) as f32 * (0.068 + 0.158 * progress);
                let origin = center.add(Vec2::new(22. * progress, -12. * progress));
                let phase = match frame {
                    0 => TouchPhase::Start,
                    15 => TouchPhase::End,
                    _ => TouchPhase::Move,
                };
                input.time += 1. / 60.;
                let finger = |id, offset| Touch {
                    id, phase,
                    position: origin.add(Vec2::new(offset, 0.)),
                };
                input.mouse = Some(finger(1, -radius).position);
                input.buttons = orbita_ui::MouseButtons(u8::from(frame < 15));
                input.touches.clear();
                if frame <= 15 {
                    input.touches.extend([finger(1, -radius), finger(2, radius)]);
                }
                desktop.frame_without_cursor(&input);
            }
        }
        if page == "photo-inline" {
            for frame in 0..18 {
                input.time += 1. / 60.;
                if frame <= 1 {
                    input.keys.push(KeyEvent { key: Key::Enter, down: frame == 0, mods: input.mods });
                }
                desktop.frame_without_cursor(&input);
                input.keys.clear();
            }
        }
        if matches!(page, "audio-queue" | "audio-queue-menu" | "audio-queue-edit") {
            // Open the tagged file through Photos so the displayed queue
            // follows actual selection and filtering in the library.
            for key in [Key::Home, Key::Right, Key::Right, Key::Right, Key::Right, Key::Enter] {
                for down in [true, false] {
                    input.time += 0.025;
                    input.keys.push(KeyEvent { key, down, mods: input.mods });
                    desktop.frame_without_cursor(&input);
                    input.keys.clear();
                }
            }
            for frame in 0..20 {
                input.time += 0.05;
                if frame == 12 && page != "audio-queue" {
                    input.keys.push(KeyEvent { key: Key::Char('q'), down: true, mods: input.mods });
                }
                if frame == 15 && page == "audio-queue-edit" && phone {
                    input.keys.push(KeyEvent { key: Key::Char('e'), down: true, mods: input.mods });
                }
                desktop.frame_without_cursor(&input);
                input.keys.clear();
            }
        }
        if page.starts_with("video-") && page != "video-opening" {
            let key = match page {
                "video-info" => Key::Char('i'),
                "video-fit" => Key::Char('z'),
                "video-full" => Key::F(11),
                _ => Key::Space,
            };
            input.keys.push(KeyEvent {
                key,
                down: true,
                mods: input.mods,
            });
            desktop.frame_without_cursor(&input);
            input.keys.clear();
            input.time += 0.5;
            desktop.frame_without_cursor(&input);
        }
        if matches!(page, "video-cinema" | "video-black" | "video-still") {
            // Compare one paused frame, changing only the outer mattes.
            for key in [Key::Home, Key::Right, Key::Char('a')] {
                if key == Key::Char('a') && page != "video-black" { break; }
                input.time += 0.05;
                input.keys.push(KeyEvent { key, down: true, mods: input.mods });
                desktop.frame_without_cursor(&input);
                input.keys.clear();
            }
            for _ in 0..2 {
                input.time += 0.6;
                desktop.frame_without_cursor(&input);
            }
        }
        if page == "video-vtt-menu" {
            input.mods.shift = true;
            input.keys.push(KeyEvent { key: Key::Char('c'), down: true, mods: input.mods });
            input.time += 0.05;
            desktop.frame_without_cursor(&input);
            input.keys.clear();
            input.mods.shift = false;
            input.time += 0.4;
            desktop.frame_without_cursor(&input);
        }
        if phone && matches!(page, "find" | "find-open" | "find-result" | "find-none" | "find-closing") {
            desktop.toggle_launcher();
            input.time += 0.15;
            desktop.frame_without_cursor(&input);
            input.time += if page == "find-open" { 0.163 } else { 0.58 };
            desktop.frame_without_cursor(&input);
            if matches!(page, "find-result" | "find-none") {
                input.time += 0.06;
                input.text = if page == "find-result" { "бра" } else { "кьюб" }.into();
                desktop.frame_without_cursor(&input);
                input.text.clear();
                input.time += 0.25;
                desktop.frame_without_cursor(&input);
            }
            if page == "find-closing" {
                input.time += 0.2;
                input.keys.push(KeyEvent { key: Key::Escape, down: true, mods: input.mods });
                desktop.frame_without_cursor(&input);
                input.keys.clear();
                input.time += 0.235;
                desktop.frame_without_cursor(&input);
            }
        }
        if phone && page == "pick" {
            let margin = (width as f32 * 0.027).clamp(9., 18.);
            let w = (width as f32 - margin * 2.).min(540.);
            let row = (w * 0.22).clamp(82., 106.);
            let h = (462. + row).min(height as f32 - margin - 164.);
            let x = (width as f32 - w)*0.5 + 38.;
            let y = height as f32 - margin - h + 41.;
            for (x, y,dt,down) in [(x,y,0.2,false),(x,y,0.1,true),(x,y,0.1,false),
                (x,y,0.02,false),(x,y,0.5,false),
                (width as f32 * 0.38, height as f32 * 0.73,0.1,true)] {
                input.time += dt;
                input.mouse = Some(orbita_ui::Vec2::new(x,y));
                input.buttons = orbita_ui::input::MouseButtons(if down { 1 } else { 0 });
                desktop.frame_without_cursor(&input);
            }
        }
        if matches!(page,"browser-pip"|"browser-floating"|"browser-floating-drag"){
            for frame in 0..18 {
                input.time+=0.025;
                if frame==1 {
                    input.mods=Modifiers {ctrl:true,shift:true,..Default::default()};
                    input.keys.push(KeyEvent {key:Key::Char('p'),down:true,mods:input.mods});
                }
                desktop.frame_without_cursor(&input);
                input.mods=Modifiers::default();
                input.keys.clear();
            }
        }
        if page.starts_with("browser-floating") {
            // A native pin is a second real action, after entering local PiP.
            let video=|d:&Desktop|d.windows.iter().find_map(|w|match &w.app{
                orbita_ui::apps::App::Browser(browser)=>browser.picture_bounds(),
                _=>None
            }).expect("a decoded video must be attached before the pin click");
            let area=video(&desktop);
            for down in [false,true,false] {
                input.time+=0.05;
                input.buttons=orbita_ui::input::MouseButtons(u8::from(down));
                input.mouse=Some(orbita_ui::Vec2::new(area.center().x,area.y+24.));
                desktop.frame_without_cursor(&input);
            }
            input.mouse=None;
            desktop.open(AppKind::Calculator,None);
            for _ in 0..25 {
                input.time+=0.04;
                desktop.frame_without_cursor(&input);
            }
            if page.ends_with("-drag") {
                let area=video(&desktop);
                let target=orbita_ui::Vec2::new(width as f32*0.42,height as f32*0.31);
                for i in 0u32..=18 {
                    input.time+=1./60.;
                    input.buttons=orbita_ui::input::MouseButtons(u8::from(i>0));
                    input.mouse=Some(area.center().lerp(target,i.saturating_sub(1) as f32/17.));
                    desktop.frame_without_cursor(&input);
                }
            }
        }
        if page.starts_with("browser-") {
            // A keyboard hide request is queued by the app, after the phone
            // viewport has been drawn. Capture the settled next layout.
            for _ in 0..3 {
                input.time += 0.3;
                desktop.frame_without_cursor(&input);
            }
        }
        let mut renderer = SoftRenderer::new(width, height);
        let mut pixels = vec![0; (width * height) as usize];
        let painter = &desktop.ui.p;
        renderer.render(
            painter.frame(),
            &painter.fonts.atlas,
            &mut pixels,
            width as usize,
        );
        let path = Path::new(&folder).join(format!("{state}.png"));
        let mut enc = png::Encoder::new(
            BufWriter::new(fs::File::create(path).unwrap()),
            width,
            height,
        );
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let rgb = pixels
            .into_iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        writer.write_image_data(&rgb.collect::<Vec<_>>()).unwrap();
        writer.finish().unwrap();
    }
}
