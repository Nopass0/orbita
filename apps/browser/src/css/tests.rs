use super::*;
use crate::{html, net};
use orbita_sdk::{sys::appearance::Language, view::workspace::document::Role};
use url::Url;

fn document(markup: &str) -> html::Document {
    html::render(
        net::Response {
            meta: Default::default(),
            url: Url::parse("https://example.org/").unwrap(),
            status: 200,
            content_type: "text/html".into(),
            body: markup.as_bytes().to_vec(),
        },
        Language::English,
    )
}

fn words(markup: &str) -> String {
    document(markup)
        .page
        .runs
        .iter()
        .map(|r| r.text.trim())
        .collect()
}

#[test]
fn inline_tokens_are_not_substrings() {
    assert_eq!(
        words(
            r#"
            <p style="DISPLAY:/**/n\6f ne ! IMPORTANT;display:block">0</p>
            <p style="content:';display:none'; --display:none; width:calc(10px);">1</p>
            <p style="display:none;display:garbage;visibility:visible">2</p>
            <p style="display:none; display:block;visibility:hidden trailing">3</p>
            <p style="ViSiBiLiTy : collapse">4</p>
            <p style="visibility:hidden; visibility:initial">5</p>
            <p style="display:none;display:inline!important">6</p>
        "#
        ),
        "1356"
    );
}

#[test]
fn later_sheet_handles_selector_collisions_importance_order_and_case() {
    assert_eq!(
        words(
            r#"
            <p class="ad">0</p><p class="ads">1</p><p id="ad" class="ad">2</p>
            <p class="ad reveal">3</p><p class="AD">4</p><span class="ad">5</span>
            <p class="ad" style="display:block">6</p>
            <p id="gone" style="display:block">7</p>
            <p class="reveal ad">8</p><p id="gone" style="display:block !important">9</p>
            <style>
                #ad {display:block}
                .ad, #other {display:none}
                .reveal {display:block}
                span.ad { display:contents }
                p#gone { display:none !important }
            </style>
        "#
        ),
        "12345689"
    );
}

#[test]
fn hidden_parent_visible_child_void_elements_and_get_forms() {
    let doc = document(
        r#"
            <style>img,input,button {display:none} .off {visibility:hidden}</style>
            <section class="off">x<span>y</span><b style="visibility:visible">ok</b></section>
            <main style="display:none"><p style="visibility:visible">x</p><a href="/x">x</a></main>
            <img src="/tracking" alt="x"><br hidden><p hidden>x<p>next</p>
            <form action="/search">
                <input type="hidden" name="fixed" value="1">
                <input name="omit"><input name="q" style="display:inline">
                <button>x</button>
            </form><p>end</p>"#,
    );
    assert!(
        doc.page
            .runs
            .iter()
            .all(|r| !matches!(r.role, Role::Image | Role::Submit | Role::Link))
    );
    assert_eq!(
        doc.page
            .runs
            .iter()
            .map(|r| r.text.trim())
            .collect::<String>(),
        "oknextqend"
    );
    assert_eq!(
        doc.forms[0].submit("0\ttest").unwrap().query(),
        Some("fixed=1&q=test")
    );
}

#[test]
fn unsupported_selectors_print_and_inert_documents_do_not_hide_content() {
    assert_eq!(
        words(
            r#"
            <style media="print">p {display:none}</style>
            <style type="text/plain">p {display:none}</style>
            <template><style>p {display:none}</style></template>
            <!-- <style>p {display:none}</style> -->
            <style>
              @media (max-width:20em) {p {display:none}}
              p .visible {display:none} .visible:hover {display:none}
              .hidden {display:none}
            </style>
            <p class="visible">visible</p><p class="hidden">hidden</p>
        "#
        ),
        "visible"
    );
}

#[test]
fn quickjs_keeps_style_text_and_mutations_for_the_same_cascade() {
    assert_eq!(
        words(
            r#"
            <style>.hidden { display:none } #show { display:block !important }</style>
            <p id="show" style="display:none">good</p><p id="hide">bad</p>
            <script>
                document.getElementById('hide').className='hidden';
                document.getElementById('show').textContent='changed';
            </script>
        "#
        ),
        "changed"
    );
}

#[test]
fn stylesheet_limits_reject_whole_rules_without_partial_identifiers() {
    let group = vec![".unused"; MAX_GROUP + 1].join(",");
    let excess = "x".repeat(MAX_NAME + 1);
    let markup = format!(
        "<style>{group}{{display:none}} .{excess}{{display:none}} \
            {} .tail{{display:none}}</style>",
        ".a{display:none}".repeat(MAX_SELECTORS.into())
    );
    let tree = Html::parse_document(&format!("{markup}<p class=a>test</p>"));
    let base = Url::parse("https://example.org/").unwrap();
    let sheet = Sheet::with_links(&tree, &base, Viewport::default(), true, |_, _, _, _| {
        Loaded::One(None)
    });
    let p = tree
        .select(&scraper::Selector::parse("p").unwrap())
        .next()
        .unwrap();
    assert_eq!(sheet.count, MAX_SELECTORS);
    assert_eq!(sheet.rules.len(), 1);
    assert_eq!(
        sheet
            .resolve(&Computed::default(), p, &mut SelectorCaches::default())
            .visibility,
        Visibility::Suppressed
    );
    let huge = format!(
        "<style>p{{display:none}}{}</style><p>ok</p>",
        " ".repeat(MAX_CSS)
    );
    assert_eq!(words(&huge), "ok");
}

#[test]
fn servo_tree_matching_and_specificity_control_nested_content() {
    let page = document(
        r#"
    <style>
      article.cards > ul[data-kind^="list"] li:nth-child(even) + li { display:none }
      article:has(h2) > h2 + p:not(.lead) { display:none }
      #first { color: #112233 }
      :where(article, aside) :is(li, b) { color: white; font-weight: 700 }
      article > ul li:nth-child(2) { color: hsl(120 100% 50%); }
    </style>
    <article class=cards><h2>News</h2><p>hidden</p>
    <ul data-kind="list-1"><li id=first>one<li>two<li>three</ul></article>"#,
    )
    .page;
    let find = |s: &str| page.runs.iter().position(|r| r.text.trim() == s);
    assert!(find("hidden").is_none());
    assert!(find("three").is_none());
    let first = page.appearance.text(find("one").unwrap());
    assert_eq!((first.ink, first.weight), (0x112233ff, 2));
    assert_eq!(page.appearance.text(find("two").unwrap()).ink, 0x00ff00ff);
    assert!(page.encode().is_some());
}

#[test]
fn inherited_custom_properties_and_screen_media_generate_valid_flow_boxes() {
    let page = document(r#"
    <style>
       :root { --paper: #123456; --ink: #fcf; font-size:20px }
       @media only screen and (min-width: 40em) {
          body { background:var(--paper) }
          main { color: var(--ink); padding: .5rem 1rem; margin: 0 auto; max-width: 50%;
                 display:grid; grid-template-columns: repeat(2, 1fr); gap: 12px; }
          main > div { background-color: rgb(32 48 64 / .5); border:2px solid #abc; border-radius: 8px }
       }
       @media (prefers-color-scheme: dark) { main {display:none} }
       @supports (display:grid) { .notice { text-transform:uppercase; font-size:1.5em; line-height:1.5 } }
    </style>
    <main><div class=notice>first</div><div style="color:var(--missing, navy)">second</div></main>
    "#).page;
    let a = &page.appearance;
    assert_eq!(a.canvas, 0x123456ff);
    assert_eq!(a.blocks.len(), 3);
    let b = &a.blocks[0];
    assert_eq!(b.padding, [10, 20, 10, 20]);
    assert!(b.center);
    assert_eq!((b.max_width, b.columns, b.gap), (-50, 2, 12));
    let c = &a.blocks[1];
    assert_eq!(
        (c.background, c.stroke, c.border, c.radius),
        (0x20304080, 2, 0xaabbccff, 8)
    );
    let i = page.runs.iter().position(|r| r.text == "FIRST").unwrap();
    let t = a.text(i);
    assert_eq!((t.ink, t.size, t.line), (0xffccffff, 30, 45));
    assert_eq!(
        a.text(page.runs.iter().position(|r| r.text == "second").unwrap())
            .ink,
        0x000080ff
    );
    assert_eq!(
        orbita_sdk::view::workspace::document::Page::decode(&page.encode().unwrap()),
        Some(page)
    );
}

#[test]
fn linked_styles_and_imports_obey_base_url_media_and_budget() {
    let tree = Html::parse_document(
        r#"<base href="/static/">
        <link rel=stylesheet media=print href="ignored.css">
        <link rel=stylesheet disabled href="disabled.css">
        <link rel=stylesheet href="theme/site.css">
        <p>article</p>"#,
    );
    let url = Url::parse("https://example.org/news/").unwrap();
    let mut requested = Vec::new();
    let sheet = Sheet::with_links(&tree, &url, Viewport::default(), true, |u, budget, _, _| {
        requested.push((u.path().to_owned(), budget));
        Loaded::One(Some(match u.path() {
            "/static/theme/site.css" => {
                Rc::from("@import url('../colors.css') screen; p { font-weight:bold }")
            }
            "/static/colors.css" => Rc::from("p { color:#abc }"),
            _ => panic!("unexpected URL {u}"),
        }))
    });
    assert_eq!(requested.len(), 2);
    assert!(requested[1].1 < requested[0].1);
    let p = tree
        .select(&scraper::Selector::parse("p").unwrap())
        .next()
        .unwrap();
    let text = sheet
        .resolve(&Computed::default(), p, &mut SelectorCaches::default())
        .text;
    assert_eq!((text.ink, text.weight), (0xaabbccff, 2));
}

#[test]
fn linked_pair_reserves_both_responses_before_nested_imports() {
    let tree = Html::parse_document(
        r#"<base href="/cdn/"><link rel=stylesheet href="theme/first.css">
        <link rel=stylesheet href="last.css"><link rel=stylesheet media=print href="print.css">
        <p>article</p>"#,
    );
    let base = Url::parse("https://example.org/news/").unwrap();
    let first = "@import 'nested.css'; p {color:#abc}";
    let second = "p {color:#123}";
    let mut calls = Vec::new();
    let sheet = Sheet::with_links(
        &tree,
        &base,
        Viewport::default(),
        true,
        |url, budget, sri, next| {
            assert!(sri.is_none());
            calls.push(url.path().to_owned());
            match url.path() {
                "/cdn/theme/first.css" => {
                    assert_eq!(next.unwrap().path(), "/cdn/last.css");
                    assert_eq!(budget, MAX_CSS);
                    Loaded::Pair(Some(Rc::from(first)), Some(Rc::from(second)))
                }
                "/cdn/theme/nested.css" => {
                    assert!(next.is_none());
                    assert_eq!(budget, MAX_CSS - first.len() - second.len());
                    Loaded::One(Some(Rc::from("p {font-weight:bold}")))
                }
                _ => panic!("unexpected URL {url}"),
            }
        },
    );
    assert_eq!(calls, ["/cdn/theme/first.css", "/cdn/theme/nested.css"]);
    let p = tree
        .select(&scraper::Selector::parse("p").unwrap())
        .next()
        .unwrap();
    let text = sheet
        .resolve(&Computed::default(), p, &mut SelectorCaches::default())
        .text;
    assert_eq!((text.ink, text.weight), (0x112233ff, 2));
}

#[test]
fn following_link_still_obeys_sri_type_media_and_inert_ancestors() {
    for attr in [
        "disabled",
        "media=print",
        "type=text/plain",
        "integrity=malformed",
    ] {
        let tree = Html::parse_document(&format!(
            "<link rel=stylesheet href=/a><link rel=stylesheet {attr} href=/hidden>
             <template><link rel=stylesheet href=/inert></template>
             <link rel='alternate stylesheet' href=/off><link rel=stylesheet href=/b>"
        ));
        let base = Url::parse("https://example.org/").unwrap();
        let mut calls = Vec::new();
        Sheet::with_links(
            &tree,
            &base,
            Viewport::default(),
            true,
            |url, _, _, next| {
                assert!(next.is_none(), "improper prefetch of {next:?}");
                calls.push(url.path().to_owned());
                Loaded::One(None)
            },
        );
        assert_eq!(calls, ["/a", "/b"]);
    }
}

#[test]
fn unavailable_parallel_loader_keeps_the_next_stylesheet() {
    let tree =
        Html::parse_document(r#"<link rel=stylesheet href=/a><link rel=stylesheet href=/b>"#);
    let base = Url::parse("https://example.org/").unwrap();
    let mut calls = Vec::new();
    Sheet::with_links(
        &tree,
        &base,
        Viewport::default(),
        true,
        |url, _, _, next| {
            assert_eq!(
                next.map(Url::path),
                if url.path() == "/a" { Some("/b") } else { None }
            );
            calls.push(url.path().to_owned());
            Loaded::One(None)
        },
    );
    assert_eq!(calls, ["/a", "/b"]);
}

#[test]
fn cyclic_variables_invalid_units_and_deep_selectors_do_not_replace_valid_values() {
    let deep = format!("{}p{}", ":is(".repeat(100), ")".repeat(100));
    let page=document(&format!("<style>{deep} {{display:none}} p {{ color:red; --a:var(--a); color:var(--a); font-size:20px; font-size:bad; padding:50px -1px }}</style><p>keep</p>")).page;
    assert_eq!(page.runs[0].text, "keep");
    let text = page.appearance.text(0);
    assert_eq!((text.ink, text.size), (0xff0000ff, 20));
    assert!(page.appearance.blocks.is_empty());
}

#[test]
fn viewport_comparisons_ratio_and_pixel_density_handle_minified_queries() {
    let view = Viewport {
        width: 960,
        height: 540,
        dark: true,
        reduced_motion: true,
    };
    for query in [
        "(width>=60rem)",
        "(59em < width <= 60em)",
        "(1200px>width>=960px)",
        "screen and (aspect-ratio:16/9)",
        "(max-aspect-ratio:2/1)",
        "(min-resolution:96dpi)",
        "(resolution:1dppx)",
        "(color)",
        "(height:540px) and (width:960px)",
        "(prefers-reduced-motion)",
    ] {
        assert!(view.media(query), "{query}");
    }
    for query in [
        "(width<960px)",
        "(1px<width>2px)",
        "(width<height)",
        "(width==960px)",
        "(min-resolution: 2x)",
        "(aspect-ratio:1/0)",
        "(device-width:960px)",
        "(orientation: portrait)",
        "(min-aspect-ratio:2/1)",
    ] {
        assert!(!view.media(query), "{query}");
    }
}

#[test]
fn large_repeated_blocks_keep_a_decodable_document() {
    let unit = "<div style='padding:1em;color:#abc;background:#123'>text</div>";
    let page = document(&unit.repeat(3000)).page;
    assert!(page.runs.len() <= orbita_sdk::view::workspace::document::MAX_RUNS);
    assert_eq!(
        orbita_sdk::view::workspace::document::Page::decode(&page.encode().unwrap()),
        Some(page)
    );
}
