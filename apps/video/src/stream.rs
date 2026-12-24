//! Offset-only video indexes. File payloads are read lazily and each decoder
//! reuses one RGB surface, even when seeking across a long source.
use orbita_sdk::view::media::{MAX_HEIGHT, MAX_PICTURE_WIDTH as MAX_WIDTH};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;

mod avi;
mod avc;
mod mp4;
mod audio;
mod y4m;
#[cfg(test)]
mod tests;

// Samples use 32-bit file offsets. Leave room for padding and a complete
// frame beyond the last offset before checking an input against its extent.
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const MAX_FRAMES: usize = 131_072;
const MAX_JPEG: u32 = 768 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Read,
    Invalid,
    Codec,
    Limit,
    Display,
}

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self { Self::Read }
}

type Result<T> = std::result::Result<T, Error>;

pub trait Input: Read + Seek {}
impl<T: Read + Seek> Input for T {}
type Reader = BufReader<Box<dyn Input>>;

const PAGE: usize = 64 * 1024;

#[derive(Default)]
struct Page {
    start: u64,
    data: Vec<u8>,
}

// AAC runs slightly ahead of the video. A single read buffer would be
// discarded at each boundary, then refetched to finish the preceding frame.
// Keep two aligned pages, using the least recently visited one on a miss.
struct Packets {
    reader: Reader,
    next: Option<u64>,
    len: u64,
    recent: usize,
    pages: [Page; 2],
}

impl Packets {
    fn new(reader: Reader, len: u64, planar: bool) -> Self {
        // Raw YUV uses the sequential reader directly, one row at a time.
        // Packet formats read full pages and need no third read buffer.
        let reader = if planar { reader } else { BufReader::with_capacity(0, reader.into_inner()) };
        Self { reader, len, next: None, recent: 0, pages: Default::default() }
    }

    fn at(&mut self, sample: Sample) -> Result<&mut Reader> {
        let start = u64::from(sample.start);
        if let Some(next) = self.next.take() {
            if start != next { self.reader.seek_relative(start as i64 - next as i64)?; }
        } else {
            self.reader.seek(SeekFrom::Start(start))?;
        }
        Ok(&mut self.reader)
    }

    fn page(&mut self, start: u64) -> Result<&[u8]> {
        if let Some(i) = self.pages.iter().position(|p| p.start == start && !p.data.is_empty()) {
            self.recent = i;
        } else {
            let index = 1 - self.recent;
            let len = (self.len - start).min(PAGE as u64) as usize;
            let slot = &mut self.pages[index];
            slot.data.clear();
            slot.data.try_reserve_exact(len).map_err(|_| Error::Limit)?;
            slot.data.resize(len, 0);
            if self.next.take() != Some(start) {
                if let Err(err) = self.reader.seek(SeekFrom::Start(start)) {
                    slot.data.clear();
                    return Err(err.into());
                }
            }
            if let Err(err) = self.reader.read_exact(&mut slot.data) {
                // A failed read must never leave a partially valid page.
                slot.data.clear();
                return Err(err.into());
            }
            self.next = Some(start + len as u64);
            slot.start = start;
            self.recent = index;
        }
        Ok(&self.pages[self.recent].data)
    }

    fn read(&mut self, sample: Sample, mut bytes: &mut [u8]) -> Result<()> {
        let mut pos = u64::from(sample.start);
        if bytes.len() != sample.len as usize || pos + u64::from(sample.len) > self.len {
            return Err(Error::Invalid);
        }
        while !bytes.is_empty() {
            let offset = pos as usize % PAGE;
            let data = &self.page(pos - offset as u64)?[offset..];
            let n = data.len().min(bytes.len());
            bytes[..n].copy_from_slice(&data[..n]);
            bytes = &mut bytes[n..];
            pos += n as u64;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Sample {
    start: u32,
    len: u32,
}

#[derive(Clone, Copy)]
pub struct Rate {
    num: u64,
    den: u64,
}

impl Rate {
    fn new(num: u32, den: u32) -> Result<Self> {
        let (num, den) = (u64::from(num), u64::from(den));
        if den == 0 || num == 0 || num > den * 240 || den > num * 60 {
            return Err(Error::Invalid);
        }
        Ok(Self { num, den })
    }

    pub fn time(self, frame: usize) -> u64 {
        (frame as u64 * self.den * 1000).div_ceil(self.num)
    }

    pub fn index(self, ms: u64) -> usize {
        (ms.saturating_mul(self.num) / (1000 * self.den)) as usize
    }

    pub fn fps(self) -> f32 { self.num as f32 / self.den as f32 }
}

enum Codec {
    Jpeg,
    Yuv(y4m::Format),
    Avc(Box<avc::Video>),
}

struct Index {
    frames: Vec<Sample>,
    rate: Rate,
    codec: Codec,
}

impl Index {
    fn push(&mut self, start: u32, len: u32) -> Result<()> {
        if self.frames.len() >= MAX_FRAMES || (matches!(self.codec, Codec::Jpeg) && len > MAX_JPEG) {
            return Err(Error::Limit);
        }
        if len == 0 { return Err(Error::Invalid); }
        self.frames.push(Sample { start, len });
        Ok(())
    }
}

pub struct Movie {
    reader: Packets,
    index: Index,
    encoded: Vec<u8>,
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub current: Option<usize>,
}

impl Movie {
    pub fn open(input: impl Input + 'static) -> Result<Self> {
        let mut reader: Reader = BufReader::with_capacity(PAGE, Box::new(input));
        let len = reader.seek(SeekFrom::End(0))?;
        if len > MAX_FILE { return Err(Error::Limit); }
        reader.rewind()?;
        let mut magic = [0; 8];
        reader.read_exact(&mut magic)?;
        reader.seek_relative(-8)?;
        let index = match &magic[..4] {
            b"RIFF" => avi::index(&mut reader, len as u32)?,
            b"YUV4" => y4m::index(&mut reader, len as u32)?,
            [0xff, 0xd8, ..] => raw_index(&mut reader)?,
            _ if matches!(&magic[4..], b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide") =>
                mp4::index(&mut reader, len as u32)?,
            [0, 0, 0, 1] | [0, 0, 1, _] => avc::raw(&mut reader, len as u32)?,
            _ => return Err(Error::Codec),
        };
        if index.frames.is_empty() { return Err(Error::Invalid); }
        let largest = match index.codec {
            Codec::Yuv(_) => 0,
            Codec::Jpeg | Codec::Avc(_) => index.frames.iter().map(|f| f.len as usize).max().unwrap(),
        };
        let mut encoded = Vec::new();
        encoded.try_reserve_exact(largest).map_err(|_| Error::Limit)?;
        encoded.resize(largest, 0);
        let reader = Packets::new(reader, len, matches!(index.codec, Codec::Yuv(_)));
        Ok(Self {
            reader, index, encoded, pixels: Vec::new(),
            width: 0, height: 0, current: None,
        })
    }

    pub fn rate(&self) -> Rate { self.index.rate }

    pub fn duration(&self) -> u64 {
        match &self.index.codec {
            Codec::Avc(v) => v.duration as u64,
            _ => self.rate().time(self.index.frames.len()),
        }
    }

    pub fn frame_at(&self, ms: u64) -> usize {
        if let Codec::Avc(v) = &self.index.codec {
            return v.order.partition_point(|&(t, _)| t as u64 <= ms).saturating_sub(1);
        }
        self.rate().index(ms).min(self.index.frames.len() - 1)
    }

    pub fn deadline(&self, index: usize) -> u64 {
        match &self.index.codec {
            Codec::Avc(v) => v.order.get(index + 1).map_or(v.duration as u64, |&(t, _)| t as u64),
            _ => self.rate().time(index + 1),
        }
    }

    /// Presentation time of a zero-based frame. Clamp at both ends of the
    /// timeline and follow presentation order even for reordered AVC frames.
    pub fn frame_start(&self, index: usize) -> u64 {
        let i = index.min(self.index.frames.len() - 1);
        match &self.index.codec {
            Codec::Avc(v) => u64::from(v.order[i].0),
            _ => self.rate().time(i),
        }
    }

    pub fn sound(&self) -> bool {
        matches!(&self.index.codec, Codec::Avc(v) if v.audio.is_some())
    }

    pub fn reset_audio(&mut self) {
        if let Codec::Avc(v) = &mut self.index.codec
            && let Some(audio) = &mut v.audio { audio.reset(); }
    }

    pub fn audio(&mut self, ms: u64, volume: u16, speed: crate::player::Speed,
                 submit: impl FnMut(&[i16], u32) -> bool) {
        if let Codec::Avc(v) = &mut self.index.codec
            && let Some(audio) = &mut v.audio
            && audio.pump(&mut self.reader, ms, v.duration as u64, volume, speed, submit).is_err() {
            v.audio = None;
        }
    }

    pub fn codec(&self) -> &'static str {
        match self.index.codec {
            Codec::Jpeg => "MJPEG",
            Codec::Yuv(_) => "Y4M",
            Codec::Avc(_) if self.sound() => "H.264 + AAC",
            Codec::Avc(_) => "H.264",
        }
    }

    pub fn decode(&mut self, index: usize) -> Result<bool> {
        self.decode_step(index, MAX_FRAMES)
    }

    pub fn decode_step(&mut self, index: usize, budget: usize) -> Result<bool> {
        if self.current == Some(index) { return Ok(false); }
        let sample = *self.index.frames.get(index).ok_or(Error::Invalid)?;
        self.current = None;
        let (w, h) = match &mut self.index.codec {
            Codec::Avc(video) => {
                let Some(size) = video.decode(&mut self.reader, &self.index.frames, &mut self.encoded,
                    &mut self.pixels, index, budget)? else { return Ok(false) };
                size
            }
            Codec::Jpeg => {
                let jpeg = &mut self.encoded[..sample.len as usize];
                self.reader.read(sample, jpeg)?;
                decode_jpeg(jpeg, &mut self.pixels)?
            }
            Codec::Yuv(format) => {
                let dims = format.decode(self.reader.at(sample)?, &mut self.pixels)?;
                self.reader.next = Some(u64::from(sample.start) + u64::from(sample.len));
                dims
            }
        };
        self.width = w;
        self.height = h;
        self.current = Some(index);
        Ok(true)
    }
}

fn allocate(rgb: &mut Vec<u8>, width: u32, height: u32) -> Result<()> {
    if !(1..=MAX_WIDTH).contains(&width) || !(1..=MAX_HEIGHT).contains(&height) {
        return Err(Error::Limit);
    }
    let len = (width * height * 3) as usize;
    if len > rgb.capacity() {
        *rgb = Vec::new();
        rgb.try_reserve_exact(len).map_err(|_| Error::Limit)?;
    }
    rgb.resize(len, 0);
    Ok(())
}

fn decode_jpeg(jpeg: &[u8], rgb: &mut Vec<u8>) -> Result<(u32, u32)> {
    let options = DecoderOptions::default()
        .set_max_width(MAX_WIDTH as usize)
        .set_max_height(MAX_HEIGHT as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    decoder.decode_headers().map_err(|_| Error::Invalid)?;
    let info = decoder.info().ok_or(Error::Invalid)?;
    // Progressive scans retain full coefficient planes and exceed the guest heap.
    if info.sof.is_progressive() || !matches!(info.components, 1 | 3) {
        return Err(Error::Codec);
    }
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    allocate(rgb, w, h)?;
    let gray = decoder.output_buffer_size() == Some((w * h) as usize);
    decoder.decode_into(rgb).map_err(|_| Error::Invalid)?;
    if gray {
        for i in (0..(w * h) as usize).rev() {
            let value = rgb[i];
            rgb[i * 3..i * 3 + 3].fill(value);
        }
    }
    Ok((w, h))
}

// Raw MJPEG has no timing metadata. Scan actual JPEG markers, skipping
// length-prefixed application segments (which may contain thumbnails).
fn raw_index(reader: &mut Reader) -> Result<Index> {
    let mut index = Index { frames: Vec::new(), codec: Codec::Jpeg, rate: Rate::new(25, 1)? };
    let mut pos = 0u32;
    let mut start = None;
    let mut marker = false;
    let mut byte = [0];
    loop {
        if !marker {
            let block = reader.fill_buf()?;
            if block.is_empty() { break; }
            let count = match block.iter().position(|&b| b == 0xff) {
                Some(i) => { marker = true; i + 1 }
                None => block.len(),
            };
            reader.consume(count);
            pos += count as u32;
            continue;
        }
        if reader.read(&mut byte)? == 0 { break; }
        pos += 1;
        marker = false;
        match byte[0] {
            0xff => marker = true,
            0xd8 if start.is_none() => start = Some(pos - 2),
            0xd9 if start.is_some() => {
                let begin = start.take().unwrap();
                index.push(begin, pos - begin)?;
            }
            0x00 | 0x01 | 0xd0..=0xd7 => {}
            _ if start.is_some() => {
                let mut len = [0; 2];
                reader.read_exact(&mut len)?;
                let len = u16::from_be_bytes(len);
                if len < 2 { return Err(Error::Invalid); }
                reader.seek_relative(i64::from(len) - 2)?;
                pos += u32::from(len);
            }
            _ => {}
        }
    }
    if start.is_some() { return Err(Error::Invalid); }
    Ok(index)
}
