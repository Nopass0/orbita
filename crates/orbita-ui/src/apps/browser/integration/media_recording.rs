//! Optional offline capture of the same local MSE test as the headless
//! playback assertion. All pixels come from the production software renderer.
use super::*;
use base64ct::{Base64, Encoding};
use std::{env, fs, io::Write, path::PathBuf, time::Instant};

#[test]
#[ignore = "requires an explicit local Orbita V8 pipe and a new capture directory"]
fn record_local_media_source() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let root = PathBuf::from(env::var_os("ORBITA_V8_MEDIA_DIR").expect("missing output directory"));
    assert!(root.is_absolute());
    fs::create_dir(&root).unwrap();
    let mut events = fs::File::create(root.join("frames.csv")).unwrap();
    writeln!(events, "tick,stored,ui_ms,video_ms,buffer_ms,duration_ms,frame,submit_ms,pts_us,dropped,playing,phase,frame_us,render_us,drain_us,wall_us").unwrap();
    let (width, height) = (960u32, 750u32);
    let mut renderer = crate::gfx::soft::SoftRenderer::new(width, height);
    let mut pixels = vec![0u32; (width * height) as usize];
    let mut previous = Vec::new();
    let mut sys = Broker::default();
    let data = Base64::encode_string(include_bytes!("../../video/fixtures/webm/paired-vp9.webm"));
    let program = include_str!("../script/tests/media_source_live.js");
    let html = alloc::format!(
        r#"<style>video {{ display:block; margin:0 auto }} button {{ margin:8px 52px }}</style>
        <button id="run">Play</button><video width="840" height="560" controls muted id="clip"></video>
        <script>const sample=Uint8Array.from(atob("{data}"),c=>c.charCodeAt(0));
        {program}</script>"#
    );
    let begin = Instant::now();
    let mut tab = start(&html);
    drain(&mut tab, &mut sys);
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.document.title, "sealed");
    assert_eq!(tab.session.errors, 0);
    let mut ui = Ui::new();
    let mut submitted = 0;
    let mut stored = 0;
    let mut saw_playing = false;
    for tick in 0..60 {
        let mouse = matches!(tick, 4 | 5).then(|| button(&tab, &ui, "run").center());
        let frame_begin = Instant::now();
        frame(&mut tab, &mut sys, &mut ui, width, mouse, tick == 4);
        let frame_us = frame_begin.elapsed().as_micros();
        let render_begin = Instant::now();
        ui.p.end_frame();
        let (frame, atlas) = ui.p.frame_and_atlas();
        renderer.render(frame, atlas, &mut pixels, width as usize);
        let render_us = render_begin.elapsed().as_micros();
        let drain_begin = Instant::now();
        drain(&mut tab, &mut sys);
        let drain_us = drain_begin.elapsed().as_micros();
        let (_, _, clip) = tab.resources.loaded_movie().unwrap();
        let (n, at, pts) = clip.presented_frame().unwrap_or_default();
        let (_, dropped) = clip.playback_quality();
        let phase = match tab.document.title.as_str() {
            "sealed" => "paused",
            "started" => "playing",
            "complete" => "ended",
            unexpected => panic!("unexpected local fixture state {unexpected}"),
        };
        if tick < 5 {
            assert!(!clip.playing());
        }
        saw_playing |= clip.playing() && phase == "playing";
        let changed = previous != pixels;
        writeln!(
            events,
            "{tick},{},{:.0},{:.0},{:.0},{:.0},{n},{at},{pts},{dropped},{},{phase},{frame_us},{render_us},{drain_us},{}",
            u8::from(changed), ui.now * 1000., clip.position() * 1000.,
            clip.buffered() * 1000., clip.duration() * 1000., u8::from(clip.playing()),
            begin.elapsed().as_micros()
        ).unwrap();
        if changed {
            let mut ppm = alloc::format!("P6\n{width} {height}\n255\n").into_bytes();
            ppm.reserve_exact(pixels.len() * 3);
            for pixel in &pixels {
                ppm.extend_from_slice(&pixel.to_be_bytes()[1..]);
            }
            fs::write(root.join(alloc::format!("frame-{tick:03}.ppm")), ppm).unwrap();
            previous.clone_from(&pixels);
            stored += 1;
        }
        submitted = n;
        if phase == "ended" {
            break;
        }
    }
    let (_, _, clip) = tab.resources.loaded_movie().unwrap();
    assert!(saw_playing && !clip.playing() && !clip.loading() && !clip.has_audio());
    assert_eq!(tab.document.title, "complete");
    assert_eq!(tab.session.fault, None);
    assert_eq!(tab.session.errors, 0);
    assert!(sys.requests.is_empty() && sys.routes.is_empty() && sys.posts.is_empty());
    assert!((clip.position() - clip.duration()).abs() < 0.001);
    assert_eq!(clip.playback_quality(), (12, 0));
    assert_eq!(submitted, 12);
    assert!(stored >= 12);
}
