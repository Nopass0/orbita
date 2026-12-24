//! Restricted, fixed-geometry decoding for independently seekable WebM
//! packets in the Orbita player. Check inputs before decoding any OBUs.
use crate::{Av1Error, Decoder, Picture, obu, sequence::SequenceHeader};

type Result<T> = core::result::Result<T, Av1Error>;

/// A playback configuration. Can be copied when seeking to a keyframe.
/// The exact validated sequence header is kept separately by the caller.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    width: u32,
    height: u32,
    has_sequence: bool,
}

impl Limits {
    /// Validate a track's dimensions and optional av1C record before indexing.
    pub fn new(width: u32, height: u32, config: &[u8]) -> Result<Self> {
        if width == 0 || height == 0 || width > 1280 || height > 1280 || width * height > 1280 * 720
        {
            return Err(Av1Error::TooLarge { width, height });
        }
        let mut limits = Self {
            width,
            height,
            has_sequence: false,
        };
        if config.len() > 4096 {
            return Err(Av1Error::Unsupported("oversized av1C"));
        }
        if !config.is_empty() {
            let c = obu::read_av1c(config)?;
            if c.profile != 0
                || c.tier != 0
                || c.level_idx > 23
                || c.bit_depth != 8
                || c.monochrome
                || !(c.subsampling_x && c.subsampling_y)
                || config[3] & 0xe0 != 0
            {
                return Err(Av1Error::Unsupported("expected AV1 Main 8-bit 4:2:0"));
            }
            limits.has_sequence = limits.scan(c.config_obus, true)?.0;
        }
        Ok(limits)
    }

    fn sequence(&self, bytes: &[u8]) -> Result<()> {
        let seq = SequenceHeader::parse(bytes)?;
        if (seq.max_frame_width, seq.max_frame_height) != (self.width, self.height) {
            return Err(Av1Error::Unsupported("AV1 track geometry changed"));
        }
        if seq.profile != 0
            || seq.level_idx > 23
            || seq.still_picture
            || seq.reduced_still_picture_header
            || seq.color.bit_depth != 8
            || seq.color.mono_chrome
            || !seq.color.subsampling_x
            || !seq.color.subsampling_y
            || !matches!(seq.color.matrix_coefficients, 1 | 2 | 5 | 6)
            || matches!(seq.color.transfer_characteristics, 16 | 18)
        {
            return Err(Av1Error::Unsupported("expected AV1 Main SDR video"));
        }
        Ok(())
    }

    /// A complete packet has at most one displayed frame. Hidden references
    /// may precede it. A key must be independent of every preceding packet.
    pub fn inspect(&self, packet: &[u8]) -> Result<(bool, bool)> {
        self.scan(packet, false)
    }

    // The two values for a configuration are (has_sequence, false).
    fn scan(&self, mut packet: &[u8], config: bool) -> Result<(bool, bool)> {
        if packet.len() > 1024 * 1024 {
            return Err(Av1Error::Unsupported("oversized AV1 packet"));
        }
        let (mut key, mut visible, mut sequence) = (false, false, false);
        let (mut units, mut frames, mut tile_groups) = (0, 0, false);
        while !packet.is_empty() {
            units += 1;
            if units > 96 || packet[0] & 1 != 0 {
                return Err(Av1Error::Corrupt("unexpected AV1 OBU header"));
            }
            let (unit, len) = obu::read(packet)?;
            if unit.has_extension && packet[1] != 0 {
                return Err(Av1Error::Unsupported("multiple AV1 layers"));
            }
            packet = &packet[len..];
            match unit.kind {
                obu::OBU_SEQUENCE_HEADER if !sequence && frames == 0 => {
                    self.sequence(unit.payload)?;
                    sequence = true;
                }
                obu::OBU_METADATA | obu::OBU_PADDING => {}
                obu::OBU_TEMPORAL_DELIMITER if !config && units == 1 && unit.payload.is_empty() => {
                }
                obu::OBU_FRAME | obu::OBU_FRAME_HEADER if !config => {
                    if frames >= 4 || visible {
                        return Err(Av1Error::Unsupported("too many AV1 frames per packet"));
                    }
                    let byte = *unit.payload.first().ok_or(Av1Error::Truncated)?;
                    let repeat = byte & 0x80 != 0;
                    if repeat && unit.kind == obu::OBU_FRAME {
                        return Err(Av1Error::Corrupt("invalid AV1 repeat"));
                    }
                    visible = repeat || byte & 0x10 != 0;
                    tile_groups = unit.kind == obu::OBU_FRAME_HEADER && !repeat;
                    key |= frames == 0 && byte & 0xf0 == 0x10;
                    frames += 1;
                }
                obu::OBU_TILE_GROUP if !config && tile_groups && !unit.payload.is_empty() => {}
                _ => return Err(Av1Error::Unsupported("invalid or unsupported AV1 unit")),
            }
        }
        if config {
            return Ok((sequence, false));
        }
        if frames == 0 {
            return Err(Av1Error::Truncated);
        }
        if key && !(sequence || self.has_sequence) {
            return Err(Av1Error::NoSequenceHeader);
        }
        Ok((key, visible))
    }
}

/// Single-track decoder that discards its state when a packet is malformed.
/// Application code must recreate it at a checked keyframe to resume.
pub struct Fixed {
    limits: Limits,
    inner: Option<Decoder>,
}

impl Fixed {
    /// Revalidate private bytes even if a demuxer already checked a track.
    pub fn new(width: u32, height: u32, config: &[u8]) -> Result<Self> {
        let limits = Limits::new(width, height, config)?;
        let mut inner = Decoder::new();
        inner.expected = Some((width, height));
        if !config.is_empty() {
            inner.decode(obu::read_av1c(config)?.config_obus)?;
        }
        Ok(Self {
            limits,
            inner: Some(inner),
        })
    }

    /// A decoding failure or incomplete tile invalidates the entire context.
    /// No partial picture can escape.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<Picture>> {
        let mut inner = self.inner.take().ok_or(Av1Error::NoKeyFrame)?;
        let (_, shown) = self.limits.inspect(packet)?;
        let mut pictures = inner.decode(packet)?;
        if inner.frame.is_some() || pictures.len() != usize::from(shown) {
            return Err(Av1Error::Corrupt("incomplete AV1 packet"));
        }
        self.inner = Some(inner);
        Ok(pictures.pop())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    // av1C for the 96x64 Main 8-bit test chart. No frame data is needed
    // to validate the negotiation and packet envelope.
    const INIT: &[u8] = &[
        0x81, 0x00, 0x0c, 0x00, 0x0a, 0x0a, 0x00, 0x00, 0x00, 0x03, 0x2d, 0xff, 0xcd, 0xaf, 0x98,
        0x04,
    ];

    #[test]
    fn reject_bad_descriptions_before_any_plane_is_allocated() {
        for (w, h) in [
            (0, 1),
            (1, 0),
            (1281, 4),
            (4, 1281),
            (1280, 721),
            (u32::MAX, u32::MAX),
        ] {
            assert!(Limits::new(w, h, &[]).is_err());
        }
        assert!(Limits::new(1280, 720, &[]).is_ok());
        assert!(Limits::new(720, 1280, &[]).is_ok());
        assert!(Limits::new(96, 64, INIT).is_ok());
        assert!(Limits::new(96, 65, INIT).is_err());
        assert!(Limits::new(97, 64, INIT).is_err());
        assert!(Limits::new(96, 64, &[0; 4097]).is_err());
        for n in 1..INIT.len() {
            // 4 bytes is a valid av1C without a sequence header.
            if n != 4 {
                assert!(Limits::new(96, 64, &INIT[..n]).is_err(), "prefix {n}");
            }
        }
        for i in [0x4c, 0x2c, 0x1c, 0x08, 0x04] {
            let mut config = INIT.to_vec();
            config[2] = i;
            assert!(Limits::new(96, 64, &config).is_err());
        }
        let mut config = INIT.to_vec();
        config.extend_from_slice(&[0x32, 1, 0x10]);
        assert!(Limits::new(96, 64, &config).is_err());
    }

    #[test]
    fn frame_limit_applies_even_to_hidden_references_and_repeat_headers() {
        let limits = Limits::new(96, 64, INIT).unwrap();
        let no_init = Limits::new(96, 64, &[]).unwrap();
        let key = [0x32, 1, 0x10];
        let hidden = [0x32, 1, 0x20];
        let show = [0x1a, 1, 0x80];
        assert_eq!(limits.inspect(&key), Ok((true, true)));
        assert_eq!(no_init.inspect(&key), Err(Av1Error::NoSequenceHeader));
        assert_eq!(limits.inspect(&hidden), Ok((false, false)));
        assert_eq!(limits.inspect(&show), Ok((false, true)));
        assert!(limits.inspect(&[show, show].concat()).is_err());
        assert!(limits.inspect(&[key, hidden].concat()).is_err());
        assert!(limits.inspect(&[hidden, show].concat()).is_ok());
        assert!(limits.inspect(&hidden.repeat(5)).is_err());
        assert!(limits.inspect(&[0x7a, 0].repeat(97)).is_err());
        assert!(limits.inspect(&[0x36, 8, 1, 0x10]).is_err());
        assert!(
            limits
                .inspect(&[0x32, 0x80, 0x80, 0x80, 0x80, 0x04])
                .is_err()
        );
        assert!(limits.inspect(&vec![0; 1024 * 1024 + 1]).is_err());
    }

    #[test]
    fn a_malformed_tile_or_truncated_packet_closes_the_decoder() {
        for input in [
            &[0x32, 1, 0x10][..],
            &[0x32, 4, 0x10],
            &[0x1a, 1, 0x80],
            &[0x22, 1, 0],
            &[0x1a, 1, 0x10],
        ] {
            let mut decoder = Fixed::new(96, 64, INIT).unwrap();
            assert!(decoder.decode(input).is_err());
            assert_eq!(decoder.decode(&[]), Err(Av1Error::NoKeyFrame));
        }
    }
}
