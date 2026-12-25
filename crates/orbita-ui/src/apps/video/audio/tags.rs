//! Embedded recording metadata. Parse only bounded, length-delimited
//! fields of an already accepted local audio stream. Tags never launch
//! another request, resolve a path or change the audio packet cursor.
mod comments;
mod id3;
#[cfg(test)]
mod tests;
mod wav;

use super::super::Movie;
use crate::{color::Color, system::Thumbnail};
use alloc::{borrow::Cow, string::String};

const COVER_BYTES: usize = 512 * 1024;
const TEXT_BYTES: usize = 1024;

#[derive(Default)]
pub(in crate::apps::video) struct Tags {
    pub(in crate::apps::video) title: String,
    pub(in crate::apps::video) artist: String,
    pub(in crate::apps::video) album: String,
    pub(in crate::apps::video) cover: Option<Thumbnail>,
    pub(in crate::apps::video) palette: Option<[Color; 2]>,
}

impl Tags {
    pub(in crate::apps::video) fn read(movie: &Movie, small: bool) -> Self {
        let Some(info) = movie.audio_only else {
            return Self::default();
        };
        let input = &movie.data[..];
        let mut reader = Collector::default();
        match info.container {
            "WAV" => {
                let _ = wav::read(input, &mut reader);
            }
            "MP3" => {
                let _ = id3::read(input, &mut reader);
            }
            "FLAC" => {
                let _ = comments::flac(input, &mut reader);
            }
            "Ogg" => {
                if let Some(packet) = input.strip_prefix(b"OpusTags") {
                    let _ = comments::fields(packet, &mut reader);
                }
            }
            "M4A" => super::super::mp4::tags(input, &mut reader),
            "WebM" => super::super::webm::tags(input, &mut reader),
            _ => {}
        }
        reader.finish(small)
    }

    pub(in crate::apps::video) fn name<'a>(&'a self, default: &'a str) -> &'a str {
        if self.title.is_empty() {
            default
        } else {
            &self.title
        }
    }
}

#[derive(Default)]
pub(in crate::apps::video) struct Collector<'a> {
    tags: Tags,
    art: Option<Cow<'a, [u8]>>,
    front: bool,
}

/// Limit user-visible strings even for files with huge padded tag fields.
/// Avoid multiline text and directional overrides in system controls.
fn label(s: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.chars().take(128) {
        if c == '\0' {
            break;
        }
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if c.is_control()
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        {
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

pub(in crate::apps::video) fn utf16(data: &[u8], le: bool) -> Option<String> {
    if !data.len().is_multiple_of(2) || data.len() > TEXT_BYTES {
        return None;
    }
    let words = data
        .chunks_exact(2)
        .map(|s| {
            let pair = [s[0], s[1]];
            if le {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        })
        .take_while(|&c| c != 0);
    char::decode_utf16(words)
        .collect::<Result<String, _>>()
        .ok()
}

impl<'a> Collector<'a> {
    pub(in crate::apps::video) fn field(&mut self, key: &[u8], value: &[u8]) {
        if value.is_empty() || value.len() > TEXT_BYTES {
            return;
        }
        let Ok(value) = core::str::from_utf8(value) else {
            return;
        };
        self.text(key, value);
    }

    pub(in crate::apps::video) fn text(&mut self, key: &[u8], value: &str) {
        let slot = if key.eq_ignore_ascii_case(b"TITLE") {
            &mut self.tags.title
        } else if key.eq_ignore_ascii_case(b"ARTIST") {
            &mut self.tags.artist
        } else if key.eq_ignore_ascii_case(b"ALBUM") {
            &mut self.tags.album
        } else {
            return;
        };
        if slot.is_empty() {
            *slot = label(value);
        }
    }

    pub(in crate::apps::video) fn art(&mut self, data: Cow<'a, [u8]>, front: bool) {
        if self.front
            || !front && self.art.is_some()
            || data.len() > COVER_BYTES
            || !(data.starts_with(b"\x89PNG\r\n\x1a\n")
                || data.starts_with(&[0xff, 0xd8, 0xff])
                || data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"))
        {
            return;
        }
        self.front = front;
        self.art = Some(data);
    }

    fn finish(mut self, small: bool) -> Tags {
        if let Some(raw) = self.art
            && let Some((picture, palette)) = crate::gfx::bitmap::photos::cover(&raw, small)
        {
            self.tags.cover = Some(picture);
            self.tags.palette = Some(palette);
        }
        self.tags
    }
}
