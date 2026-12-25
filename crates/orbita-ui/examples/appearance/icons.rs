//! Replay an actual pointer path over the dock and record the image geometry.
//! Separate runs can use different shell scales, themes and artwork.
use super::*;
use std::io::Write;

pub(super) fn sweep(desktop: &mut Desktop, input: &mut FrameInput, folder: &str, page: &str) {
    if page.ends_with("-clear") {
        desktop.settings.look.icon_style = 5;
    }
    let w = input.width;
    let h = input.height;
    for _ in 0..3 {
        input.time += 0.4;
        desktop.frame_without_cursor(input);
    }
    let [x, y, size, _] = desktop
        .ui
        .p
        .frame()
        .previews
        .iter()
        .filter(|p| p.card[1] > (3 * h / 4) as i32 && p.radius > 0)
        .min_by_key(|p| ((p.card[0] + p.card[2] / 2) - (w as i32 / 2 - p.card[2] * 2)).abs())
        .expect("the preview requires a dock with visible application icons")
        .card;
    let cx = x + size / 2;
    let cy = y + size / 2;
    let left = (cx - size * 3).max(0) as usize;
    let right = (cx + size * 3).min(w as i32) as usize;
    let top = (cy - size * 2).max(0) as usize;
    let mut renderer = SoftRenderer::new(w, h);
    let mut pixels = vec![0; (w * h) as usize];
    let dir = Path::new(folder);
    let mut log = BufWriter::new(fs::File::create(dir.join(format!("{page}.csv"))).unwrap());
    writeln!(&mut log, "tick,x,y,width,height,source_px").unwrap();
    for tick in 0..=39 {
        let mouse_y = if (1..=19).contains(&tick) {
            cy
        } else {
            top as i32
        };
        input.mouse = Some(orbita_ui::Vec2::new(cx as f32, mouse_y as f32));
        input.time += 1. / 60.;
        desktop.frame_without_cursor(input);
        let p = &desktop.ui.p;
        let frame = p.frame();
        // The pointer may sit over a neighbour while that neighbour expands.
        // Track the original dock cell by its horizontal centre.
        let layer = frame
            .previews
            .iter()
            .find(|p| {
                p.card[1] >= top as i32
                    && p.radius > 0
                    && (p.card[0] + p.card[2] / 2 - cx).abs() <= 2
            })
            .expect("the hovered symbol should stay over its cell");
        let [x, y, width, height] = layer.card;
        writeln!(
            &mut log,
            "{tick},{x},{y},{width},{height},{}",
            layer.image.dimensions().0
        )
        .unwrap();
        if !matches!(tick, 0 | 2 | 4 | 7 | 12 | 19 | 21 | 23 | 27 | 39) {
            continue;
        }
        renderer.render(frame, &p.fonts.atlas, &mut pixels, w as usize);
        let file = fs::File::create(dir.join(format!("{page}-{tick:02}.png"))).unwrap();
        let mut encoder =
            png::Encoder::new(BufWriter::new(file), (right - left) as u32, h - top as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let rgb = pixels
            .chunks_exact(w as usize)
            .skip(top)
            .flat_map(|row| &row[left..right])
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
            .collect::<Vec<_>>();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgb).unwrap();
        writer.finish().unwrap();
    }
}
