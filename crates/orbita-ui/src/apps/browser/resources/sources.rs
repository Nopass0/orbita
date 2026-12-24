//! Choose the first supported <source> before opening the network ticket.
//! This is a hint. Metadata and received bytes still pass the decoder.
use super::super::{
    css::{self, Viewport},
    dom::Tree,
};
const ACCELERATED: bool = cfg!(any(not(target_os = "uefi"), target_feature = "sse2"));

fn supported(raw: &str) -> bool {
    if raw.is_empty() {
        return true;
    }
    if raw.len() > 256 {
        return false;
    }
    let descriptor = raw.to_ascii_lowercase();
    let mut parts = descriptor.split(';').map(str::trim);
    let codecs: &[&str] = match parts.next().unwrap_or("") {
        "video/avi" | "video/x-msvideo" => &["jpeg", "mjpeg", "mjpg", "pcm"],
        "video/mp4" | "video/quicktime" if ACCELERATED => {
            &["jpeg", "mjpeg", "mjpg", "pcm", "avc1", "mp4a"]
        }
        "video/mp4" | "video/quicktime" => &["jpeg", "mjpeg", "mjpg", "pcm"],
        "video/webm" if ACCELERATED => &["vp8", "vp9", "vp09", "opus"],
        "audio/wav" | "audio/wave" | "audio/x-wav" => &["1", "pcm"],
        "audio/mpeg" | "audio/mp3" if ACCELERATED => &["mp3"],
        "audio/flac" | "audio/x-flac" if ACCELERATED => &["flac"],
        "audio/ogg" | "audio/opus" | "audio/webm" if ACCELERATED => &["opus"],
        "audio/mp4" | "audio/x-m4a" | "audio/aac" | "audio/aacp" if ACCELERATED => &["mp4a", "aac"],
        "application/dash+xml" if ACCELERATED => &["avc1", "avc3", "mp4a"],
        "application/vnd.apple.mpegurl" | "application/x-mpegurl" if ACCELERATED => {
            &["avc1", "mp4a"]
        }
        _ => return false,
    };
    let Some(declared) = parts.find_map(|v| v.strip_prefix("codecs=")) else {
        return true;
    };
    declared
        .trim_matches(['\'', '"'])
        .split(',')
        .all(|v| codecs.contains(&v.trim().split('.').next().unwrap_or("")))
}

pub(super) fn responsive(t: &Tree, i: usize) -> bool {
    let n = &t.nodes[i];
    matches!(n.tag.as_str(), "video" | "audio")
        && !n.has("src")
        && t.children(i)
            .take(16)
            .any(|i| t.nodes[i].tag == "source" && t.nodes[i].has("media"))
}

pub(super) fn url(t: &Tree, i: usize, view: Option<Viewport>) -> Option<&str> {
    if let Some(source) = t.nodes[i].attr("src") {
        return (!source.trim().is_empty()).then_some(source);
    }
    for id in t.children(i).take(16) {
        let source = &t.nodes[id];
        if source.tag != "source" || !supported(source.get("type")) {
            continue;
        }
        let media = source.get("media").trim();
        if !media.is_empty()
            && (media.len() > 512 || !css::media(&media.to_ascii_lowercase(), view?))
        {
            continue;
        }
        if let Some(url) = source.attr("src").filter(|s| !s.trim().is_empty()) {
            return Some(url);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_unsupported_ticket_or_speculative_wide_screen_download() {
        let t = Tree::parse(
            r#"<video>
            <source src="av1.mp4" type='video/mp4; codecs="av01.0.04M.08"'>
            <source src="wide.mov" type="video/quicktime" media="(min-width: 720px)">
            <source src="small.avi" type="video/x-msvideo">
        </video>"#,
        )
        .unwrap();
        let i = t.nodes.iter().position(|n| n.tag == "video").unwrap();
        assert!(responsive(&t, i));
        assert_eq!(url(&t, i, None), None);
        let pick = |width| {
            url(
                &t,
                i,
                Some(Viewport {
                    width,
                    ..Default::default()
                }),
            )
        };
        assert_eq!(pick(390.), Some("small.avi"));
        assert_eq!(pick(900.), Some("wide.mov"));
        assert!(!supported("video/webm; codecs=avc1"));
        assert!(supported("audio/wav; codecs=1"));
        assert_eq!(supported("audio/flac"), ACCELERATED);
        assert_eq!(supported("audio/x-flac; codecs=fLaC"), ACCELERATED);
        assert!(!supported("audio/flac; codecs=opus"));
        assert_eq!(
            supported("application/dash+xml; codecs=\"avc1.640020,mp4a.40.2\""),
            ACCELERATED
        );
        assert_eq!(supported("application/dash+xml; codecs=avc3"), ACCELERATED);
        assert!(!supported("application/dash+xml; codecs=vp09"));
        assert_eq!(
            supported("video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\""),
            ACCELERATED
        );
        assert_eq!(supported("audio/ogg; codecs=\"opus\""), ACCELERATED);
    }
}
