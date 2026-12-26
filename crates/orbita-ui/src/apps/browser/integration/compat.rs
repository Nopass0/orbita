//! Offline static replay for scripts/web-compat.py. Only the entry page
//! and stylesheets prevalidated by the collector are visible. There is no
//! live network, JavaScript realm, image, video or audio request.
use super::*;
use orbita_web::{Address, BrowserRequest, CorsOrigin};

pub(super) struct StaticSite {
    pub styles: BTreeMap<String, Vec<u8>>,
    pub denied: usize,
}

impl StaticSite {
    pub fn allowed(&self, url: &str, request: BrowserRequest<'_>) -> bool {
        let Some(dest) = Address::parse(url) else {
            return false;
        };
        let origin_ok = match request {
            BrowserRequest::Asset(page, id) if id != 0 => {
                Address::parse(page).is_some_and(|owner| owner.same_origin(&dest))
            }
            BrowserRequest::Anonymous(page) => Address::parse(page)
                .and_then(|owner| CorsOrigin::between(&owner, &dest))
                .is_some(),
            _ => false,
        };
        origin_ok && self.styles.contains_key(url)
    }
}

const GRID: &str = "https://grid.example/";

fn check_grid(doc: &Document, layout: &Layout, width: f32) {
    let rect = |id: &str| {
        let i = doc
            .boxes
            .iter()
            .position(|b| doc.tree.nodes[b.node].get("id") == id)
            .unwrap();
        layout.boxes[i].bounds
    };
    let title = rect("intro");
    let entries = rect("entries");
    let lunar = rect("lunar");
    for r in [title, entries, lunar] {
        assert!(
            r.w > 0. && r.h > 0. && r.x >= 0. && r.right() <= width + 0.1,
            "{r:?}"
        );
    }
    assert!(title.bottom() < entries.y);
    if width <= 820. {
        assert!(title.bottom() < lunar.y && lunar.bottom() < entries.y);
        assert!((lunar.w - entries.w).abs() < 0.1);
    } else {
        assert!(lunar.x > entries.right() && (lunar.w - 310.).abs() < 0.1);
        assert!((lunar.y - title.y).abs() < 0.1);
        assert!((lunar.bottom() - entries.bottom()).abs() < 0.1);
    }
    assert!(rect("first").bottom() < rect("last").y);
    assert!(
        layout
            .fragments
            .iter()
            .all(|f| f.bounds.x >= -0.5 && f.bounds.right() <= width + 0.5)
    );
}

fn has_body(doc: &Document, layout: &Layout) -> bool {
    // A notice such as "Enable JavaScript" in <noscript> is a real
    // fallback but cannot establish that the requested site rendered.
    layout.fragments.iter().any(|f| {
        let span = &doc.spans[f.span];
        if f.bounds.is_empty() || span.content[f.range.clone()].trim().is_empty() {
            return false;
        }
        let mut node = span.style.target;
        while node != 0 {
            let item = &doc.tree.nodes[node];
            if item.tag == "noscript" {
                return false;
            }
            node = item.parent;
        }
        true
    })
}

#[test]
fn fallback_and_hidden_text_alone_do_not_count_as_a_static_page() {
    let mut fonts = crate::gfx::text::Fonts::new();
    for (body, expected) in [
        ("<noscript><p>Enable JavaScript</p></noscript>", false),
        (
            "<div hidden>Not visible</div><noscript>Try again</noscript>",
            false,
        ),
        ("<noscript>Try again</noscript><p>Visible text</p>", true),
    ] {
        // A leading noscript without an explicit body belongs in head.
        let doc = Document::html(&alloc::format!("<body>{body}</body>"), true).unwrap();
        let mut layout = Layout::default();
        layout.reflow(&doc, &mut fonts, 390., 100).unwrap();
        assert_eq!(has_body(&doc, &layout), expected, "{body}");
    }
}

#[test]
fn responsive_grid_rearranges_the_same_document_on_rotation() {
    let mut sys = Broker {
        site: Some(StaticSite {
            styles: BTreeMap::from([(
                "https://grid.example/grid.css".into(),
                include_bytes!("../../../../../../scripts/fixtures/web/grid.css").to_vec(),
            )]),
            denied: 0,
        }),
        ..Default::default()
    };
    let mut tab = Tab::blank(1);
    tab.history[0] = GRID.into();
    tab.prefs.scripts = false;
    tab.accept(
        include_bytes!("../../../../../../scripts/fixtures/web/grid.html").to_vec(),
        "text/html",
    )
    .unwrap();
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.styles.len(), 1);
    assert_eq!(sys.site.unwrap().denied, 0);
    let mut fonts = crate::gfx::text::Fonts::new();
    let mut layout = Layout::default();
    for width in [1100., 390., 930., 820., 821., 320.] {
        tab.document
            .prepare(css::Viewport {
                width,
                coarse: width < 1000.,
                ..Default::default()
            })
            .unwrap();
        layout
            .reflow(&tab.document, &mut fonts, width, 100)
            .unwrap();
        check_grid(&tab.document, &layout, width);
        assert!(has_body(&tab.document, &layout));
    }
}

fn percentiles(times: &mut [u128]) -> (u128, u128) {
    times.sort_unstable();
    let n = times.len();
    let a = times[(n - 1) / 2];
    let b = times[n / 2];
    (a + (b - a) / 2, times[(95 * n).div_ceil(100) - 1])
}

#[test]
fn stage_statistics_cover_even_median_and_nearest_rank_tail() {
    assert_eq!(percentiles(&mut [25]), (25, 25));
    assert_eq!(percentiles(&mut [14, 4, 11, 8]), (9, 14));
    assert_eq!(
        percentiles(&mut (1..=20).rev().collect::<Vec<_>>()),
        (10, 19)
    );
    assert_eq!(percentiles(&mut [u128::MAX; 3]), (u128::MAX, u128::MAX));
}

fn phase(name: &str, times: &mut [u128]) {
    let (middle, tail) = percentiles(times);
    std::println!(
        "  {name}, {} samples, median {middle} ns, p95 {tail} ns",
        times.len()
    );
}

fn profile_parse(source: &Source, doc: &Document, samples: usize) {
    use std::time::Instant;
    let mut decode = Vec::with_capacity(samples);
    let mut html = Vec::with_capacity(samples);
    let mut styles = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        let text = source.charset.read(&source.bytes, MAX_DOCUMENT).unwrap();
        let decoded = Instant::now();
        let tree = dom::Tree::parse(&text).unwrap();
        let parsed = Instant::now();
        let sheet = css::Sheet::with_imports(
            &tree,
            &doc.styles,
            &doc.imports,
            true,
            doc.user_style.as_deref(),
        );
        let compiled = Instant::now();
        decode.push((decoded - start).as_nanos());
        html.push((parsed - decoded).as_nanos());
        styles.push((compiled - parsed).as_nanos());
        assert_eq!(tree.nodes.len(), doc.tree.nodes.len());
        assert_eq!(tree.title(), doc.title);
        assert_eq!(sheet.dynamic, doc.sheet.dynamic);
    }
    phase("decode document bytes", &mut decode);
    phase("parse HTML into DOM", &mut html);
    phase("compile complete CSS", &mut styles);
}

fn profile_layout(doc: &mut Document, layout: &mut Layout, ui: &mut Ui, samples: usize) {
    use std::time::Instant;
    let view = doc.view;
    let boxes: Vec<_> = layout.boxes.iter().map(|g| g.bounds).collect();
    let fragments: Vec<_> = layout.fragments.iter().map(|f| f.bounds).collect();
    let mut times = Vec::with_capacity(samples);
    let mut cascade = Vec::with_capacity(samples);
    let mut reflow = Vec::with_capacity(samples);
    for _ in 0..samples {
        let started = Instant::now();
        doc.invalidate_media();
        assert!(doc.prepare(view).unwrap());
        let prepared = Instant::now();
        layout.invalidate(doc);
        layout
            .reflow(doc, &mut ui.p.fonts, view.width, 100)
            .unwrap();
        let done = Instant::now();
        times.push((done - started).as_nanos());
        cascade.push((prepared - started).as_nanos());
        reflow.push((done - prepared).as_nanos());
        assert!(
            layout
                .boxes
                .iter()
                .map(|g| g.bounds)
                .eq(boxes.iter().copied())
        );
        assert!(
            layout
                .fragments
                .iter()
                .map(|f| f.bounds)
                .eq(fragments.iter().copied())
        );
    }
    phase("apply CSS and build boxes", &mut cascade);
    phase("measure text and reflow", &mut reflow);
    let (middle, tail) = percentiles(&mut times);
    std::println!(
        "  forced CSS/layout, {samples} samples, median {middle} ns, p95 {tail} ns, identical rectangles"
    );
}

#[test]
#[ignore = "scripts/web-compat.py supplies a temporary bounded text-only fixture"]
fn static_replay() {
    use alloc::string::ToString;
    use std::{env, fs, path::PathBuf, time::Instant};
    let root = PathBuf::from(env::var_os("ORBITA_STATIC_SITE").expect("run scripts/web-compat.py"));
    let urls: Vec<String> =
        serde_json::from_slice(&fs::read(root.join("urls.json")).unwrap()).unwrap();
    assert!((1..=5).contains(&urls.len()));
    let mut site = StaticSite {
        styles: BTreeMap::new(),
        denied: 0,
    };
    let page = Address::parse(&urls[0]).unwrap();
    assert!(page.secure());
    let html = fs::read(root.join("0")).unwrap();
    assert!((1..=2 * 1024 * 1024).contains(&html.len()));
    for (i, url) in urls.iter().enumerate().skip(1) {
        let css = fs::read(root.join(i.to_string())).unwrap();
        assert!((1..=256 * 1024).contains(&css.len()));
        site.styles
            .insert(Address::parse(url).unwrap().into_string(), css);
    }
    let mut sys = Broker {
        site: Some(site),
        ..Default::default()
    };
    let mut tab = Tab::blank(1);
    tab.history[0] = page.into_string();
    tab.prefs.record = false;
    tab.prefs.images = false;
    tab.prefs.scripts = false;
    let bytes = html.len();
    let started = Instant::now();
    tab.accept(html, "text/html")
        .expect("HTML rejected by native parser");
    drain(&mut tab, &mut sys);
    assert!(tab.problem.is_none());
    assert!(sys.routes.is_empty() && sys.posts.is_empty() && sys.ranges.is_empty());
    let doc = &mut tab.document;
    let scripts = doc.tree.nodes.iter().filter(|n| n.tag == "script").count();
    std::println!(
        "HTML {} bytes, {} DOM nodes, {} applied stylesheets, {} requests omitted, {} inert scripts, parse/collect {:.2} ms",
        bytes,
        doc.tree.nodes.len(),
        doc.styles.len(),
        sys.site.as_ref().unwrap().denied,
        scripts,
        started.elapsed().as_secs_f64() * 1e3
    );
    if urls[0] == "https://source.example/" {
        assert_eq!(doc.styles.len(), 1);
    }
    let mut ui = Ui::new();
    let samples: usize = env::var("ORBITA_STATIC_SAMPLES")
        .map(|s| s.parse().expect("expected a repetition count"))
        .unwrap_or(0);
    assert!(samples <= 31);
    if samples != 0 {
        profile_parse(
            tab.source.as_ref().expect("retained HTML source"),
            doc,
            samples,
        );
    }
    for (w, h, coarse) in [(1100, 700, false), (390, 810, true), (930, 390, true)] {
        let started = Instant::now();
        let view = css::Viewport {
            width: w as f32,
            height: h as f32,
            coarse,
            ratio: 1.,
            dark: coarse,
            ..Default::default()
        };
        doc.prepare(view).expect("native CSS rejected");
        let mut layout = Layout::default();
        layout
            .reflow(doc, &mut ui.p.fonts, view.width, 100)
            .expect("native layout rejected");
        assert!(layout.height.is_finite());
        std::println!(
            "{} x {}: {} boxes, {} text fragments, {:.0}px document, CSS/layout {:.2} ms",
            w,
            h,
            layout.boxes.len(),
            layout.fragments.len(),
            layout.height,
            started.elapsed().as_secs_f64() * 1e3
        );
        assert!(
            has_body(doc, &layout),
            "{w} x {h} contains no visible body text outside noscript. The site may require JavaScript."
        );
        if urls[0] == GRID {
            check_grid(doc, &layout, view.width);
        }
        for (i, _) in doc
            .boxes
            .iter()
            .enumerate()
            .filter(|(_, item)| item.layout.display == taffy::prelude::Display::Grid)
            .filter(|(_, item)| {
                item.layout
                    .grid_template_columns
                    .iter()
                    .any(|t| matches!(t, taffy::prelude::GridTemplateComponent::Repeat(_)))
            })
            .take(12)
        {
            if let Some(data) = super::super::inspect::grid::summarize(doc, &layout, i) {
                std::println!(
                    "  adaptive grid at block {i}: {} items, {} x {} occupied starts, {} outside",
                    data.items,
                    data.columns,
                    data.rows,
                    data.overflow
                );
            }
        }
        if samples != 0 {
            profile_layout(doc, &mut layout, &mut ui, samples);
        }
    }
    if env::var_os("ORBITA_STATIC_PAINT").is_some() {
        for (width, height, touch) in [(1100, 700, false), (390, 810, true), (930, 390, true)] {
            ui.touch = touch;
            ui.begin(&FrameInput {
                width,
                height,
                time: 0.1,
                scale: 1.,
                ..Default::default()
            });
            tab.page(
                &mut AppCx {
                    ui: &mut ui,
                    sys: &mut sys,
                    stats: &Stats::default(),
                    settings: &mut Settings::default(),
                    requests: &mut Vec::new(),
                    focused: true,
                    wid: 10,
                },
                Rect::new(0., 0., width as f32, height as f32),
                None,
            );
            ui.end();
            assert!(tab.problem.is_none());
            ui.p.end_frame();
            let (frame, atlas) = ui.p.frame_and_atlas();
            let mut renderer = crate::gfx::soft::SoftRenderer::new(width, height);
            let mut target = vec![0u32; (width * height) as usize];
            renderer.render(frame, atlas, &mut target, width as usize);
            let mut ppm = alloc::format!("P6\n{width} {height}\n255\n").into_bytes();
            for color in target {
                ppm.extend_from_slice(&color.to_be_bytes()[1..]);
            }
            fs::write(root.join(alloc::format!("page-{width}x{height}.ppm")), ppm).unwrap();
            let icons = tab
                .document
                .spans
                .iter()
                .filter(|s| s.style.symbol.is_some())
                .count();
            let unknown = tab
                .document
                .spans
                .iter()
                .filter(|s| {
                    s.style.symbol.is_none()
                        && s.content
                            .chars()
                            .any(|ch| (0xE000..=0xF8FF).contains(&(ch as u32)))
                })
                .count();
            for span in tab
                .document
                .spans
                .iter()
                .filter(|s| {
                    s.style.symbol.is_none()
                        && s.content
                            .chars()
                            .any(|ch| (0xE000..=0xF8FF).contains(&(ch as u32)))
                })
                .take(8)
            {
                std::println!(
                    "Unresolved glyph U+{:04X}, symbol family = {}",
                    span.content.chars().next().unwrap() as u32,
                    span.style.symbol_font
                );
            }
            std::println!(
                "raster {width} x {height}, {icons} icons, {unknown} private characters without a fallback"
            );
        }
    }
    tab.cancel(&mut sys);
}
