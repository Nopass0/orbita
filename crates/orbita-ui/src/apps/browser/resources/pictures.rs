//! Picture art direction and pixel-density selection. Pick one URL before
//! any ticket is issued. Every result goes through the same origin gate and
//! image decode budget, even when it came from a <source> or an inline URL.
use super::super::{
    css::{self, Viewport},
    dom::{Node, Tree},
};

impl super::Resources {
    /// Return only an image that passed the resource policy and decoded.
    /// The selected URL follows picture media queries and srcset density.
    pub(in crate::apps::browser) fn displayed_image_url(&self, key: u32) -> Option<&str> {
        if !matches!(self.surfaces.get(&key), Some(super::Surface::Picture(_))) {
            return None;
        }
        let url = self.seen.get(&(super::Role::Image, key))?;
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return None;
        }
        Some(url)
    }
}

const OPTIONS: usize = 64;
const SOURCES: usize = 16;

fn supported(mime: &str) -> bool {
    let mime = mime.split(';').next().unwrap_or("").trim();
    mime.is_empty()
        || [
            "image/png",
            "image/jpeg",
            "image/gif",
            "image/webp",
            "image/svg+xml",
        ]
        .iter()
        .any(|v| mime.eq_ignore_ascii_case(v))
}

#[derive(Clone, Copy)]
struct Choice<'a> {
    url: &'a str,
    scale: f32,
}

impl<'a> Choice<'a> {
    fn prefer(self, other: Self, ratio: f32) -> Self {
        let swap = if self.scale < ratio {
            other.scale > self.scale
        } else {
            other.scale >= ratio && other.scale < self.scale
        };
        if swap { other } else { self }
    }
}

// Read the full URL up to ASCII whitespace. Commas can also occur within
// URLs, in particular data:image/...;base64,.... Only trailing commas mark a
// descriptor-less candidate. A candidate has either a w or an x descriptor.
fn select<'a>(
    source: &'a Node,
    image: &'a Node,
    view: Viewport,
    src: Option<&'a str>,
) -> Option<&'a str> {
    let mut rest = source.get("srcset");
    if rest.is_empty() {
        return src;
    }
    let mut result: Option<Choice> = None;
    let mut width_set = false;
    let mut explicit_1x = false;
    let ratio = view.ratio.clamp(0.1, 8.);
    let width = css::image_size(
        source.attr("sizes").unwrap_or_else(|| image.get("sizes")),
        view,
        image.get("width"),
    );
    for _ in 0..OPTIONS {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            break;
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (token, tail) = rest.split_at(end);
        let url = token.trim_end_matches(',');
        let descriptor = if token != url {
            rest = tail;
            ""
        } else {
            let (term, next) = tail.split_once(',').unwrap_or((tail, ""));
            rest = next;
            term.trim()
        };
        if url.is_empty() {
            continue;
        }
        let scale = if descriptor.is_empty() {
            1.
        } else if let Some(raw) = descriptor.strip_suffix('w') {
            let Ok(n) = raw.parse::<u32>() else { continue };
            if n == 0 || n > 1_000_000 {
                continue;
            }
            width_set = true;
            n as f32 / width
        } else if let Some(raw) = descriptor.strip_suffix('x') {
            let Ok(n) = raw.parse::<f32>() else { continue };
            if !n.is_finite() || n <= 0. || n > 1024. {
                continue;
            }
            n
        } else {
            continue;
        };
        explicit_1x |= scale == 1.;
        let option = Choice { url, scale };
        result = Some(result.map_or(option, |best| best.prefer(option, ratio)));
    }
    if !width_set
        && !explicit_1x
        && let Some(url) = src
    {
        let option = Choice { url, scale: 1. };
        result = Some(result.map_or(option, |best| best.prefer(option, ratio)));
    }
    result.map(|v| v.url).or(src)
}

pub(super) fn responsive(tree: &Tree, i: usize) -> bool {
    let n = &tree.nodes[i];
    n.tag == "img" && (n.has("srcset") || tree.nodes[n.parent].tag == "picture")
}

pub(super) fn url(tree: &Tree, i: usize, view: Option<Viewport>) -> Option<&str> {
    let image = &tree.nodes[i];
    let src = image.attr("src").filter(|v| !v.is_empty());
    if !responsive(tree, i) {
        return src;
    }
    // A phone document first parsed before its first frame must not
    // speculatively download desktop variants for the default viewport.
    let view = view?;
    if tree.nodes[image.parent].tag == "picture" {
        for index in tree
            .children(image.parent)
            .take_while(|&k| k < i)
            .take(SOURCES)
        {
            let source = &tree.nodes[index];
            if source.tag != "source" || !supported(source.get("type")) {
                continue;
            }
            let media = source.get("media").trim();
            if !media.is_empty()
                && (media.len() > 512 || !css::media(&media.to_ascii_lowercase(), view))
            {
                continue;
            }
            if let Some(url) = select(source, image, view, None) {
                return Some(url);
            }
        }
    }
    select(image, image, view, src)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_order_media_format_width_and_density() {
        let tree = Tree::parse(
            r#"<picture>
            <source type="image/avif" srcset="skip.avif">
            <source media="(max-width: 30em)" type="image/WebP" srcset="phone.webp, phone2.webp 2x">
            <source media="(prefers-color-scheme: dark)" srcset="night.png">
            <img src="plain.jpg" srcset="hero.jpg 1600w, small.jpg 400w, med.jpg 800w"
                 sizes="(min-width: 768px) calc(50vw - 16px), 100vw">
        </picture>"#,
        )
        .unwrap();
        let i = tree.nodes.iter().position(|n| n.tag == "img").unwrap();
        assert_eq!(url(&tree, i, None), None);
        for (width, ratio, dark, expected) in [
            (390., 1., false, "phone.webp"),
            (390., 1.5, true, "phone2.webp"),
            (500., 1., true, "night.png"),
            (500., 1., false, "med.jpg"),
            (800., 1., false, "small.jpg"),
            (800., 2., false, "med.jpg"),
            (900., 2., false, "hero.jpg"),
            (1300., 4., false, "hero.jpg"),
        ] {
            let view = Viewport {
                width,
                ratio,
                dark,
                ..Default::default()
            };
            assert_eq!(url(&tree, i, Some(view)), Some(expected));
        }
    }
    #[test]
    fn explicit_src_and_data_commas_are_preserved() {
        let t=Tree::parse(r#"<img src="base" srcset="bad 0w, inf NaNx, large.jpg 2x"><img srcset="data:image/png;base64,MTIz 1x, large.png 2x">"#).unwrap();
        let mut images = t.nodes.iter().enumerate().filter(|(_, n)| n.tag == "img");
        let i = images.next().unwrap().0;
        let k = images.next().unwrap().0;
        assert_eq!(url(&t, i, Some(Default::default())), Some("base"));
        let v = Viewport {
            ratio: 2.,
            ..Default::default()
        };
        assert_eq!(url(&t, i, Some(v)), Some("large.jpg"));
        assert_eq!(
            url(&t, k, Some(Default::default())),
            Some("data:image/png;base64,MTIz")
        );
    }
}
