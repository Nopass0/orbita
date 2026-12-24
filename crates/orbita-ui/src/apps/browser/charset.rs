//! Document decoding is separate from transport decompression and SRI.
//! Downloaded bytes always remain unchanged. Only a bounded UTF-8 view
//! reaches the parser, regardless of the size a legacy label implies.
use super::Problem;
use alloc::{borrow::Cow, string::String, vec::Vec};
use encoding_rs::{
    DecoderResult, Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252, X_USER_DEFINED,
};

const SNIFF: usize = 1024;
#[derive(Clone, Copy)]
pub(super) struct Charset(&'static Encoding);

impl Default for Charset {
    fn default() -> Self {
        Self(UTF_8)
    }
}

fn label(s: &str) -> Option<&'static Encoding> {
    let s = s.trim_ascii();
    let s = if let Some(quote @ (b'\'' | b'"')) = s.as_bytes().first() {
        if s.len() < 2 || s.as_bytes().last() != Some(quote) {
            return None;
        }
        &s[1..s.len() - 1]
    } else {
        s
    };
    Encoding::for_label_no_replacement(s.as_bytes())
}

fn header(value: &str) -> Option<&'static Encoding> {
    // Only real MIME parameters may select a charset. Quoted parameter
    // values can contain semicolons and escaped double quotes.
    let mut quote = false;
    let mut escape = false;
    let mut start = 0;
    for (i, byte) in value.bytes().chain(core::iter::once(b';')).enumerate() {
        if escape {
            escape = false;
            continue;
        }
        if quote && byte == b'\\' {
            escape = true;
            continue;
        }
        if byte == b'"' {
            quote = !quote;
            continue;
        }
        if byte == b';' && !quote {
            if start > 0
                && let Some((key, raw)) = value[start..i].split_once('=')
                && key.trim_ascii().eq_ignore_ascii_case("charset")
            {
                return label(raw);
            }
            start = i + 1;
        }
    }
    None
}

fn meta(mut attrs: &str) -> Option<&'static Encoding> {
    let mut pragma = false;
    let mut content = None;
    loop {
        attrs = attrs.trim_ascii_start().trim_start_matches('/');
        if attrs.is_empty() {
            break;
        }
        let n = attrs
            .find(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/')
            .unwrap_or(attrs.len());
        if n == 0 {
            attrs = &attrs[1..];
            continue;
        }
        let key = &attrs[..n];
        attrs = attrs[n..].trim_ascii_start();
        let Some(rest) = attrs.strip_prefix('=') else {
            continue;
        };
        attrs = rest.trim_ascii_start();
        let value = if attrs.starts_with(['"', '\'']) {
            let q = attrs.as_bytes()[0] as char;
            let (value, next) = attrs[1..].split_once(q)?;
            attrs = next;
            value
        } else {
            let end = attrs
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(attrs.len());
            let value = &attrs[..end];
            attrs = &attrs[end..];
            value
        };
        match key {
            "charset" => return label(value),
            "http-equiv" => pragma = value == "content-type",
            "content" => content = header(value),
            _ => {}
        }
    }
    if pragma { content } else { None }
}

fn sniff_html(bytes: &[u8]) -> Option<&'static Encoding> {
    let mut ascii = [0; SNIFF];
    let n = bytes.len().min(SNIFF);
    for (a, b) in ascii[..n].iter_mut().zip(bytes) {
        *a = if b.is_ascii() {
            b.to_ascii_lowercase()
        } else {
            b'?'
        };
    }
    let mut source = core::str::from_utf8(&ascii[..n]).ok()?;
    while let Some((_, rest)) = source.split_once('<') {
        if let Some(comment) = rest.strip_prefix("!--") {
            source = comment.split_once("-->")?.1;
            continue;
        }
        let mut quote = None;
        let end = rest.bytes().position(|b| {
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
                return false;
            }
            if matches!(b, b'\'' | b'"') {
                quote = Some(b);
            }
            b == b'>'
        })?;
        source = &rest[end + 1..];
        let token = &rest[..end];
        let name = token.split([' ', '\t', '\r', '\n', '\x0C', '/']).next()?;
        match name {
            "meta" => {
                if let Some(enc) = meta(&token[name.len()..]) {
                    return Some(enc);
                }
            }
            "script" | "style" | "title" | "textarea" | "iframe" | "noembed" | "template" => {
                // Keep content inside raw and inert elements out of the
                // metadata scan. Ignore declarations after an open body.
                let closing = match name {
                    "script" => "</script>",
                    "style" => "</style>",
                    "title" => "</title>",
                    "textarea" => "</textarea>",
                    "iframe" => "</iframe>",
                    "noembed" => "</noembed>",
                    _ => "</template>",
                };
                source = source.split_once(closing)?.1;
            }
            "body" => return None,
            _ => {}
        }
    }
    None
}

fn declared(enc: &'static Encoding) -> &'static Encoding {
    if enc == UTF_16LE || enc == UTF_16BE {
        UTF_8
    } else if enc == X_USER_DEFINED {
        WINDOWS_1252
    } else {
        enc
    }
}

impl Charset {
    pub fn name(self) -> &'static str {
        self.0.name()
    }
    fn transport(input: &[u8], ty: &str) -> Option<Self> {
        Encoding::for_bom(input)
            .map(|(enc, _)| Self(enc))
            .or_else(|| header(ty).map(Self))
    }
    pub fn document(input: &[u8], ty: &str, html: bool) -> Self {
        Self::transport(input, ty)
            .or_else(|| {
                html.then(|| sniff_html(input))
                    .flatten()
                    .map(declared)
                    .map(Self)
            })
            .unwrap_or_default()
    }
    pub fn sheet(input: &[u8], ty: &str, parent: Self) -> Self {
        Self::transport(input, ty)
            .or_else(|| {
                let value = input[..input.len().min(SNIFF)].strip_prefix(b"@charset \"")?;
                let end = value.windows(2).position(|s| s == b"\";")?;
                Encoding::for_label_no_replacement(&value[..end])
                    .map(declared)
                    .map(Self)
            })
            .unwrap_or(parent)
    }
    pub fn classic(input: &[u8], ty: &str, attr: &str, parent: Self) -> Self {
        Self::transport(input, ty)
            .or_else(|| label(attr).map(Self))
            .unwrap_or(parent)
    }

    pub fn read<'a>(self, original: &'a [u8], limit: usize) -> Result<Cow<'a, str>, Problem> {
        if original.len() > limit {
            return Err(Problem::Limit);
        }
        let src = if let Some((enc, n)) = Encoding::for_bom(original)
            && enc == self.0
        {
            &original[n..]
        } else {
            original
        };
        let text = if self.0 == UTF_8 || self.0.is_ascii_compatible() && src.is_ascii() {
            Cow::Borrowed(core::str::from_utf8(src).map_err(|_| Problem::Binary)?)
        } else {
            // Three bytes per source byte cover single-byte legacy sets
            // and all supported multi-byte encodings. Reserve a short
            // sentinel so a decoder may report exact-limit success.
            let capacity = src.len().saturating_mul(3).min(limit).saturating_add(16);
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(capacity)
                .map_err(|_| Problem::Limit)?;
            bytes.resize(capacity, 0);
            let mut decoder = self.0.new_decoder_without_bom_handling();
            let (status, read, written) =
                decoder.decode_to_utf8_without_replacement(src, &mut bytes, true);
            match status {
                DecoderResult::OutputFull => return Err(Problem::Limit),
                DecoderResult::InputEmpty if written > limit => return Err(Problem::Limit),
                DecoderResult::InputEmpty if read == src.len() => {}
                _ => return Err(Problem::Binary),
            }
            bytes.truncate(written);
            Cow::Owned(String::from_utf8(bytes).map_err(|_| Problem::Binary)?)
        };
        if text.as_bytes().contains(&0) {
            return Err(Problem::Binary);
        }
        Ok(text)
    }

    pub fn owned(self, bytes: Vec<u8>, limit: usize) -> Result<String, Problem> {
        if self.0 == UTF_8 {
            if bytes.len() > limit {
                return Err(Problem::Limit);
            }
            if bytes.contains(&0) {
                return Err(Problem::Binary);
            }
            let mut text = String::from_utf8(bytes).map_err(|_| Problem::Binary)?;
            if text.starts_with('\u{feff}') {
                text.drain(..3);
            }
            return Ok(text);
        }
        let mut text = self.read(&bytes, limit)?.into_owned();
        text.shrink_to_fit();
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, vec};
    #[test]
    fn bom_transport_meta_and_pragma_have_separate_precedence() {
        let data=b"<!-- <meta charset=gbk> --><script>var a='<meta charset=latin1>'</script><META data-k='>' CHARSET = 'windows-1251'>\xcf\xf0\xe8\xe2\xe5\xf2";
        let enc = Charset::document(data, "text/html; x=\"a;charset=greek\"", true);
        assert_eq!(enc.name(), "windows-1251");
        assert!(enc.read(data, 1024).unwrap().ends_with("Привет"));
        assert_eq!(
            Charset::document(data, "text/html; Charset = \"latin1\"", true).name(),
            "windows-1252"
        );
        assert_eq!(Charset::document(data, "text/plain", false).name(), "UTF-8");
        let pragma = br#"<meta content="text/html; charset=KOI8-R" http-equiv="content-type">"#;
        assert_eq!(Charset::document(pragma, "", true).name(), "KOI8-R");
        assert_eq!(
            Charset::document(br#"<meta content="text/html; charset=KOI8-R">"#, "", true).name(),
            "UTF-8"
        );
        assert_eq!(
            Charset::document(b"<meta charset=utf-16>", "", true).name(),
            "UTF-8"
        );
        let late = format!("{}<meta charset=gbk>", " ".repeat(1024));
        assert_eq!(Charset::document(late.as_bytes(), "", true).name(), "UTF-8");
        let utf16 = [0xff, 0xfe, 0x1f, 0x04, 0x3e, 0x04, 0x40, 0x04, 0x42, 0x04];
        let enc = Charset::document(&utf16, "text/plain; charset=latin1", false);
        assert_eq!(enc.name(), "UTF-16LE");
        assert_eq!(enc.read(&utf16, 16).unwrap(), "Порт");
        assert_eq!(enc.read(&utf16[..9], 16), Err(Problem::Binary));
    }
    #[test]
    fn stylesheet_and_classic_script_encoding_never_expand_beyond_budget() {
        let inherit = Charset::document(b"", "text/html; charset=windows-1251", true);
        assert_eq!(
            Charset::sheet(b"body{}", "", inherit).name(),
            "windows-1251"
        );
        let sheet = br#"@charset "Shift_JIS";"#;
        assert_eq!(Charset::sheet(sheet, "", inherit).name(), "Shift_JIS");
        assert_eq!(
            Charset::sheet(sheet, "text/css;charset=gbk", inherit).name(),
            "GBK"
        );
        assert_eq!(
            Charset::classic(b"a", "text/javascript", "cp866", inherit).name(),
            "IBM866"
        );
        assert_eq!(
            Charset::classic(b"a", "text/javascript;charset=koi8-u", "cp866", inherit).name(),
            "KOI8-U"
        );
        let jis = Charset::classic(b"", "", "shift_jis", inherit);
        assert_eq!(jis.read(&[0x93, 0xfa, 0x96, 0x7b], 8).unwrap(), "日本");
        assert_eq!(jis.read(&[0x93], 8), Err(Problem::Binary));
        assert_eq!(inherit.owned(vec![0xff; 1024], 2047), Err(Problem::Limit));
        assert_eq!(
            inherit.owned(vec![0xff; 1024], 2048).unwrap(),
            "я".repeat(1024)
        );
        assert_eq!(inherit.owned(vec![0; 16], 64), Err(Problem::Binary));
        assert_eq!(
            Charset::default()
                .owned(vec![0xef, 0xbb, 0xbf, 65], 4)
                .unwrap(),
            "A"
        );
    }
}
