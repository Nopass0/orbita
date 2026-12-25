//! Static style packages. Only one literal HTTPS origin and a small set of
//! declarations can be granted. The installed profile is checked again on
//! every load. Archive members are never written as files.
use super::super::css;
use alloc::{format, string::String, vec::Vec};
use orbita_js::StyleQuery;
use orbita_web::Address;
use orbita_zip::Archive;
use serde_json::Value;

pub(super) const ZIP_LIMIT: usize = 96 * 1024;
const MANIFEST: usize = 8 * 1024;
const CSS: usize = 12 * 1024;
const MAX_BLOCKS: usize = 64;
const MAX_SELECTORS: usize = 128;
const MAX_DECLARATIONS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Addon {
    pub name: String,
    pub version: String,
    pub origin: String,
    pub css: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Error {
    Package,
    Manifest,
    Permission,
    Styles,
    Duplicate,
    Full,
    Storage,
    Changed,
}

type Result<T> = core::result::Result<T, Error>;

fn check_name(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars().count() <= 56
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '+' | '(' | ')'))
}
fn check_version(s: &str) -> bool {
    (1..=4).contains(&s.split('.').count())
        && s.bytes().any(|n| matches!(n, b'1'..=b'9'))
        && s.split('.').all(|part| {
            part.bytes().all(|n| n.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'))
                && part.parse::<u16>().is_ok()
        })
}

fn check_origin(s: &str) -> bool {
    if s.len() > 254 || !s.is_ascii() {
        return false;
    }
    let Some(url) = Address::parse(s) else {
        return false;
    };
    url.secure()
        && url.port() == 443
        && url.host().contains('.')
        && !url.host().ends_with('.')
        && url
            .host()
            .rsplit('.')
            .next()
            .is_some_and(|s| s.bytes().any(|c| c.is_ascii_alphabetic()))
        && !url.host().split('.').any(|label| label.is_empty())
        && s == format!("https://{}/", url.host())
}

fn check_selector(s: &str) -> bool {
    if s.is_empty()
        || s.len() > 180
        || s.contains("::")
        || s.to_ascii_lowercase().contains(":visited")
    {
        return false;
    }
    // No attribute inspection, functional selectors or escapes. The same
    // native parser rejects malformed selectors exposed by CSS.supports.
    s.bytes()
        .all(|n| n.is_ascii_alphanumeric() || b" #.:_*>+-~\n\t\r".contains(&n))
        && css::probe(&format!("selector({s})"), StyleQuery::Supports)
}

fn declaration(text: &str) -> bool {
    let Some((k, v)) = text.split_once(':') else {
        return false;
    };
    let k = k.trim();
    let v = v
        .trim()
        .strip_suffix("!important")
        .unwrap_or(v.trim())
        .trim_end();
    if v.is_empty()
        || v.len() > 96
        || !v
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" #%.-".contains(&c))
    {
        return false;
    }
    match k {
        "color" | "border-color" | "background-color" | "padding" | "margin" | "max-width"
        | "border-radius" | "gap" => css::probe(&format!("({k}: {v})"), StyleQuery::Supports),
        "text-align" => matches!(v, "left" | "center" | "right" | "start" | "end"),
        "font-weight" => matches!(v, "normal" | "bold" | "400" | "500" | "600" | "700"),
        "font-style" => matches!(v, "italic" | "normal"),
        "text-decoration" => matches!(v, "none" | "underline" | "line-through"),
        "font-size" => v
            .strip_suffix("px")
            .and_then(|s| s.parse::<u8>().ok())
            .is_some_and(|n| (9..=56).contains(&n)),
        "line-height" => v.parse::<f32>().is_ok_and(|n| (1.0..=3.0).contains(&n)),
        _ => false,
    }
}

fn styles(mut raw: &str) -> bool {
    if raw.is_empty()
        || raw.len() > CSS
        || !raw.is_ascii()
        || raw
            .bytes()
            .any(|ch| ch.is_ascii_control() && !matches!(ch, b'\n' | b'\t' | b'\r'))
    {
        return false;
    }
    // An allowlist is essential here. No at-rules, nested blocks, paths,
    // escape sequences, functions, custom properties or interpolated values.
    let (mut blocks, mut selectors, mut declarations) = (0, 0, 0);
    loop {
        raw = raw.trim_start();
        if raw.is_empty() {
            break;
        }
        if let Some(comment) = raw.strip_prefix("/*") {
            let Some((_, next)) = comment.split_once("*/") else {
                return false;
            };
            raw = next;
            continue;
        }
        let Some((selector, body)) = raw.split_once('{') else {
            return false;
        };
        let Some((body, next)) = body.split_once('}') else {
            return false;
        };
        raw = next;
        blocks += 1;
        if blocks > MAX_BLOCKS {
            return false;
        }
        for s in selector.split(',') {
            selectors += 1;
            if selectors > MAX_SELECTORS || !check_selector(s.trim()) {
                return false;
            }
        }
        let prior = declarations;
        for item in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            declarations += 1;
            if declarations > MAX_DECLARATIONS || !declaration(item) {
                return false;
            }
        }
        if prior == declarations {
            return false;
        }
    }
    blocks != 0
}

fn fields(value: &Value, keys: &[&str]) -> Result<()> {
    let row = value.as_object().ok_or(Error::Manifest)?;
    if row.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err(Error::Permission);
    }
    Ok(())
}
fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(Error::Manifest)
}
fn single<'a>(value: &'a Value, key: &str) -> Result<&'a Value> {
    let Some([item]) = value.get(key).and_then(Value::as_array).map(Vec::as_slice) else {
        return Err(Error::Permission);
    };
    Ok(item)
}

fn manifest(raw: &[u8]) -> Result<(Addon, Vec<String>)> {
    let source: Value = serde_json::from_slice(raw).map_err(|_| Error::Manifest)?;
    fields(
        &source,
        &[
            "manifest_version",
            "name",
            "version",
            "description",
            "content_scripts",
        ],
    )?;
    if source["manifest_version"].as_u64() != Some(3) {
        return Err(Error::Manifest);
    }
    let name = text(&source, "name")?;
    let version = text(&source, "version")?;
    if !check_name(name) || !check_version(version) {
        return Err(Error::Manifest);
    }
    let entry = single(&source, "content_scripts")?;
    fields(entry, &["css", "matches", "all_frames", "run_at"])?;
    if entry
        .get("all_frames")
        .is_some_and(|v| v.as_bool() != Some(false))
        || entry
            .get("run_at")
            .is_some_and(|v| v.as_str() != Some("document_start"))
    {
        return Err(Error::Permission);
    }
    let origin = single(entry, "matches")?
        .as_str()
        .and_then(|v| v.strip_suffix('*'))
        .filter(|s| check_origin(s))
        .ok_or(Error::Permission)?;
    let files = entry["css"].as_array().ok_or(Error::Manifest)?;
    if !(1..=4).contains(&files.len()) {
        return Err(Error::Manifest);
    }
    let mut names = Vec::new();
    for v in files {
        let file = v.as_str().ok_or(Error::Manifest)?;
        if file.len() > 96
            || !file.ends_with(".css")
            || file.starts_with('.')
            || file.contains("..")
            || !file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || names.iter().any(|n| n == file)
        {
            return Err(Error::Manifest);
        }
        names.push(String::from(file));
    }
    Ok((
        Addon {
            name: name.into(),
            version: version.into(),
            origin: origin.into(),
            css: String::new(),
            enabled: true,
        },
        names,
    ))
}

impl Addon {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > ZIP_LIMIT {
            return Err(Error::Full);
        }
        let zip = Archive::open(bytes).map_err(|_| Error::Package)?;
        let raw = zip
            .extract("manifest.json", MANIFEST)
            .map_err(|_| Error::Package)?
            .ok_or(Error::Manifest)?;
        let (mut addon, files) = manifest(&raw)?;
        if zip.names().count() != files.len() + 1 {
            return Err(Error::Permission);
        }
        for file in files {
            let max = CSS.saturating_sub(addon.css.len() + 1);
            let raw = zip
                .extract(&file, max)
                .map_err(|_| Error::Package)?
                .ok_or(Error::Manifest)?;
            let style = core::str::from_utf8(&raw).map_err(|_| Error::Styles)?;
            if !styles(style) {
                return Err(Error::Styles);
            }
            addon.css.push_str(style);
            addon.css.push('\n');
        }
        if !addon.valid() {
            return Err(Error::Styles);
        }
        Ok(addon)
    }
    pub fn valid(&self) -> bool {
        check_name(&self.name)
            && check_version(&self.version)
            && check_origin(&self.origin)
            && styles(&self.css)
    }
    pub fn applies(&self, page: &Address) -> bool {
        self.enabled && Address::parse(&self.origin).is_some_and(|site| site.same_origin(page))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_grants_do_not_expand_to_ports_addresses_subdomains_or_wildcards() {
        assert!(check_origin("https://example.org/"));
        for invalid in [
            "http://example.org/",
            "https://*/",
            "*://example.org/",
            "https://*.example.org/",
            "https://Example.org/",
            "https://user@example.org/",
            "https://example.org:444/",
            "https://example.org:443/",
            "https://example.org/a/",
            "https://example.org/#",
            "https://example.org./",
            "https://127.0.0.1/",
            "https://localhost/",
            "https://example.org:bad/",
            "https://.org/",
        ] {
            assert!(!check_origin(invalid), "{invalid}");
        }
    }

    #[test]
    fn css_rejects_external_resources_interpolation_and_attribute_queries() {
        for blocked in [
            "@import url(https://site/);",
            "@font-face{src:url(https://site/)}",
            "p{color:var(--x)}",
            "p{--x:url(https://site/)}",
            "p{background:url(https://site/a)}",
            "p{margin:calc(1px + 1rem)}",
            "p{color:u\\72l(https://site/)}",
            "p{background-color:URL(//x)}",
            "p{color:/* test */black}",
            "p{color:rgb(1,2,3)}",
            "p{opacity:0}",
            "[value^=a]{color:red}",
            "p::after{content:something}",
            ":visited{color:red}",
            "a:vIsItEd{color:blue}",
            ".x{display:none}",
            ".menu {position:fixed}",
            "a{color:red}\0",
            "a{color:red}/*",
            "a{font-size:121px}",
        ] {
            assert!(!styles(blocked), "{blocked}");
        }
        assert!(!styles(&"p{color:blue}".repeat(MAX_BLOCKS + 1)));
        assert!(styles(
            "p.lead, article h1 {color: #ffeedd !important; font-weight: 700}"
        ));
    }

    #[test]
    fn manifest_disallows_scripts_traversals_duplicate_parts_and_permission_broadening() {
        let raw = include_str!("../../../../../../scripts/fixtures/web/extension/manifest.json");
        assert!(manifest(raw.as_bytes()).is_ok());
        for (src, value) in [
            ("reader.css", "../reader.css"),
            ("reader.css", "background.js"),
            ("reader.css", "extra/reader.css"),
            ("reader.css", r#"reader.css", "reader.css"#),
            ("document_start", "document_end"),
            ("example.org", "*.example.org"),
            (r#""css""#, r#""js": ["a.js"], "css""#),
            (r#""css""#, r#""all_frames": true, "css""#),
            (r#""name""#, r#""permissions": ["history"], "name""#),
            (r#""name""#, r#""background": {}, "name""#),
            (r#""name""#, r#""web_accessible_resources": [], "name""#),
            ("1.2", "000.12"),
            ("1.2", "65536"),
            ("1.2", "1.2.3.4.5"),
        ] {
            assert!(
                manifest(raw.replace(src, value).as_bytes()).is_err(),
                "{value}"
            );
        }
    }
}
