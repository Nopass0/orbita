//! Finite clear MPEG-TS for HLS and inline video. A complete validated
//! program is remultiplexed in memory once. The GUI, AP stream, seeking,
//! AAC ring and revocation on tab switching then use the ordinary Movie.
mod audio;
mod packet;
mod pes;
#[cfg(test)]
mod tests;
mod video;

use super::{Error, Movie};
use alloc::vec::Vec;
use audio::Audio;
use packet::{Payload, Program, SIZE, Section, Streams};
use pes::Stream;
use video::Video;

type Result<T> = core::result::Result<T, Error>;

fn unchanged<T: Eq + Copy>(state: &mut Option<T>, new: T) -> Result<()> {
    if state.replace(new).is_some_and(|old| old != new) {
        return Err(Error::Codec);
    }
    Ok(())
}

pub(super) fn adts(source: &[u8]) -> Result<Movie> {
    let mut audio = Audio::default();
    let mut data = Vec::new();
    data.try_reserve_exact(source.len())
        .map_err(|_| Error::Limit)?;
    audio.sample(
        pes::Sample {
            pts: 0,
            dts: 0,
            body: source,
        },
        &mut data,
    )?;
    Movie::audio(alloc::borrow::Cow::Owned(data), audio.finish(0)?, "ADTS")
}

pub(super) fn parse(source: &[u8]) -> Result<Movie> {
    if source.is_empty() || !source.len().is_multiple_of(SIZE) {
        return Err(Error::Format);
    }
    let (mut pat, mut pmt) = (Section::default(), Section::default());
    let mut program: Option<Program> = None;
    let mut streams: Option<Streams> = None;
    let (mut picture, mut sound) = (Stream::<true>::default(), Stream::<false>::default());
    let (mut video, mut audio) = (Video::default(), Audio::default());
    let mut data = Vec::new();
    data.try_reserve_exact(source.len())
        .map_err(|_| Error::Limit)?;
    for packet in source.chunks_exact(SIZE) {
        let Some(p) = Payload::read(packet)? else {
            continue;
        };
        if p.pid == 0 {
            if let Some(table) = pat.push(&p, 0)? {
                unchanged(&mut program, Program::read(table)?)?;
            }
        } else if let Some(map) = program.filter(|map| p.pid == map.pid) {
            if let Some(table) = pmt.push(&p, 2)? {
                unchanged(&mut streams, Streams::read(table, map)?)?;
            }
        } else if streams.is_some_and(|s| p.pid == s.video) {
            picture.packet(&p, |sample| video.sample(sample, &mut data))?;
        } else if streams.is_some_and(|s| Some(p.pid) == s.audio) {
            sound.packet(&p, |sample| audio.sample(sample, &mut data))?;
        } else if !(p.pid < 0x20 || p.pid == 0x1fff) {
            return Err(Error::Format);
        }
    }
    if !pat.done() || !pmt.done() {
        return Err(Error::Format);
    }
    let present = streams.ok_or(Error::Format)?.audio.is_some();
    video.sample(picture.tail()?, &mut data)?;
    if present {
        audio.sample(sound.tail()?, &mut data)?;
    }
    let (mut movie, start) = video.finish(data)?;
    if present {
        movie.audio = Some(audio.finish(start)?);
    }
    Ok(movie)
}
