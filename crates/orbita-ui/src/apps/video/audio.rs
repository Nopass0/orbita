//! Standalone sound sources use the same worker, mixer and playback
//! clock as movies. They have no display samples or artificial image.
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod ogg;
mod panel;
pub(super) mod tags;
#[cfg(test)]
mod tests;

use super::{Error, Movie, pcm::Sound};
use alloc::{borrow::Cow, sync::Arc};

#[derive(Clone, Copy)]
pub(super) struct Info {
    pub(super) container: &'static str,
    pub(super) duration: f64,
    pub(super) rate: u64,
    pub(super) channels: usize,
}

impl Movie {
    pub(super) fn audio(
        data: impl Into<Arc<Cow<'static, [u8]>>>,
        sound: Sound,
        container: &'static str,
    ) -> Result<Self, Error> {
        let (rate, channels, frames) = sound.format();
        if frames == 0 || frames > rate as usize * 600 {
            return Err(Error::Limit);
        }
        Ok(Self {
            data: data.into(),
            audio: Some(sound),
            audio_only: Some(Info {
                container,
                rate,
                channels,
                duration: frames as f64 / rate as f64,
            }),
            frames: Arc::from([]),
            timeline: None,
            webm: None,
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            avc: None,
            fps: 0.,
            width: 0,
            height: 0,
        })
    }
}

pub(super) fn parse(encoded: Cow<'static, [u8]>) -> Result<Movie, Error> {
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    {
        if encoded.starts_with(b"fLaC") {
            return super::flac::parse(encoded);
        }
        if encoded.starts_with(b"OggS") {
            return ogg::parse(&encoded);
        }
        if encoded.starts_with(b"ID3") || encoded.get(1).is_some_and(|h| h & 0xe6 == 0xe2) {
            return super::mp3::parse(encoded);
        }
        super::ts::adts(&encoded)
    }
    #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
    {
        let _ = encoded;
        Err(Error::RequiresSse2)
    }
}
