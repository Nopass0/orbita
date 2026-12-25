//! Unfragmented MP4 sample entries carrying low-overhead AV1 or VP9.
//! These share the fixed-size decoding path used by WebM. The MP4 sample
//! table, auxiliary boxes and color description remain specific to ISOBMFF.
use super::{Atom, Error, R, next, u16_at, u32_at};
use crate::apps::video::webm::Config;
use core::ops::Range;

type Colors = Option<(bool, bool)>;

fn matrix(id: u16, full: Option<bool>, transfer: u16) -> R<Colors> {
    if matches!(transfer, 16 | 18) {
        return Err(Error::Codec);
    }
    match id {
        2 => Ok(None),
        1 | 5 | 6 => Ok(Some((full.unwrap_or(false), id == 1))),
        _ => Err(Error::Codec),
    }
}

fn colr(data: &[u8]) -> R<Colors> {
    let full = match data.get(..4) {
        Some(b"nclx") if data.len() == 11 && data[10] & 0x7f == 0 => Some(data[10] & 128 != 0),
        Some(b"nclc") if data.len() == 10 => None,
        _ => return Err(Error::Codec),
    };
    matrix(u16_at(data, 8)?, full, u16_at(data, 6)?)
}

fn vpcc(data: &[u8]) -> R<Colors> {
    // FullBox v1. Profile 0, 8-bit 4:2:0, no VP9 initialization bytes.
    if data.len() != 12
        || data[..5] != [1, 0, 0, 0, 0]
        || !matches!(
            data[5],
            10 | 11 | 20 | 21 | 30 | 31 | 40 | 41 | 50 | 51 | 52 | 60 | 61 | 62
        )
        || data[6] & 0xfc != 0x80
        || data[10..] != [0, 0]
    {
        return Err(Error::Codec);
    }
    matrix(
        u16::from(data[9]),
        Some(data[6] & 1 != 0),
        u16::from(data[8]),
    )
}

pub(super) fn index(
    entry: &Atom,
    data: &[u8],
    frames: &[Range<usize>],
    size: (usize, usize),
) -> R<Config> {
    let kind = match &entry.kind {
        b"av01" => b"av1C",
        b"vp09" => b"vpcC",
        _ => return Err(Error::Codec),
    };
    let mut input = entry.body.get(78..).ok_or(Error::Format)?;
    let (mut init, mut colors) = (None, None);
    let mut atoms = 0;
    while !input.is_empty() {
        atoms += 1;
        if atoms > 64 {
            return Err(Error::Limit);
        }
        let ext = next(&mut input)?;
        match &ext.kind {
            k if k == kind && init.is_none() => init = Some(ext.body),
            b"colr" if colors.is_none() => colors = Some(colr(ext.body)?),
            b"fiel" if ext.body == [1, 0] => {}
            b"pasp"
                if ext.body.len() == 8
                    && u32_at(ext.body, 0)? != 0
                    && ext.body[..4] == ext.body[4..] => {}
            b"btrt" if ext.body.len() == 12 => {}
            b"free" | b"skip" => {}
            // Reject alternate/encrypted descriptions, HDR metadata,
            // cropping, alpha and external setup instead of guessing.
            _ => return Err(Error::Codec),
        }
    }
    let init = init.ok_or(Error::Format)?;
    let mut color = colors.flatten();
    let av1c = if kind == b"vpcC" {
        color = color.or(vpcc(init)?);
        None
    } else {
        if !(4..=4096).contains(&init.len()) {
            return Err(Error::Format);
        }
        Some(init)
    };
    Config::mp4(data, frames, size, av1c, color)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_false_colors_and_unsupported_vp9_profiles() {
        let valid = [1, 0, 0, 0, 0, 10, 0x81, 1, 1, 1, 0, 0];
        assert_eq!(vpcc(&valid).unwrap(), Some((true, true)));
        for (i, x) in [
            (0, 0),
            (1, 1),
            (4, 2),
            (5, 23),
            (6, 0xa1),
            (6, 0x85),
            (8, 16),
            (8, 18),
            (9, 9),
            (11, 1),
        ] {
            let mut invalid = valid;
            invalid[i] = x;
            assert!(vpcc(&invalid).is_err());
        }
        assert_eq!(
            colr(b"nclx\0\x01\0\x01\0\x06\x80").unwrap(),
            Some((true, false))
        );
        assert!(colr(b"nclx\0\x01\0\x10\0\x06\x80").is_err());
        assert!(colr(b"nclx\0\x01\0\x01\0\x06\x81").is_err());
    }
}
