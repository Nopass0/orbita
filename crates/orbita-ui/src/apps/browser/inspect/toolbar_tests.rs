use super::*;
use crate::FrameInput;
use alloc::vec;

// Compare the rasterized controls with direct icon draws. An empty icon or
// a short label in its place fails even when the control is still clickable.
#[test]
fn all_toolbar_glyphs_survive_compact_layouts_and_translated_labels() {
    for lang in [Language::Russian, Language::English] {
        for (touch, width, labels) in [
            (true, 34, false),
            (true, 57, false),
            (false, 42, false),
            (false, 123, true),
        ] {
            let w = width * 7;
            let mut ui = Ui::new();
            ui.touch = touch;
            ui.begin(&FrameInput {
                width: w,
                height: 80,
                scale: 1.,
                time: 1.,
                ..Default::default()
            });
            let ink = ui.theme.ink;
            let mut bounds = Vec::new();
            for (index, (name, glyph)) in captions(lang).into_iter().enumerate() {
                let slot = Rect::new((width * index as u32) as f32, 0., width as f32, 40.);
                tab_face(&mut ui, slot, glyph, name, ink, labels);
                let edge = if touch { 19. } else { 17. };
                let mut reference = slot.center_box(edge, edge);
                if labels {
                    reference.x -= (6. + ui.p.measure(&text::LABEL_SM, name)) / 2.;
                }
                reference.y += 40.;
                ui.icon(glyph, reference, ink);
                bounds.push(reference);
            }
            ui.end();
            ui.p.end_frame();
            let (frame, atlas) = ui.p.frame_and_atlas();
            let mut renderer = crate::gfx::soft::SoftRenderer::new(w, 80);
            let mut target = vec![0u32; (w * 80) as usize];
            renderer.render(frame, atlas, &mut target, w as usize);
            for (index, r) in bounds.iter().enumerate() {
                let mut painted = 0;
                for y in 0..40 {
                    for x in r.x as u32..=(r.x + r.w) as u32 {
                        let p = (y * w + x) as usize;
                        let sample = target[p + (40 * w) as usize];
                        if sample != 0 {
                            painted += 1;
                        }
                        assert_eq!(
                            target[p], sample,
                            "tool {index}, width {width}, label {labels}"
                        );
                    }
                }
                assert!(painted > 18, "tool {index} did not paint its icon");
            }
        }
    }
}
