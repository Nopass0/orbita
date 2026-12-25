//! MPEG-2 transport headers and bounded PSI section reassembly. Each
//! selected PID has a separate 4-bit counter. Only packets carrying
//! payload advance it, even if PCR-only packets are interleaved.
use super::{Error, Result};
use alloc::vec::Vec;

pub(super) const SIZE: usize = 188;

pub(super) struct Payload<'a> {
    pub pid: u16,
    pub start: bool,
    pub bytes: &'a [u8],
    counter: u8,
}

fn pair(b: &[u8], at: usize) -> Result<u16> {
    let raw = b.get(at..at + 2).ok_or(Error::Format)?;
    Ok(u16::from_be_bytes([raw[0], raw[1]]))
}

impl<'a> Payload<'a> {
    pub fn read(packet: &'a [u8]) -> Result<Option<Self>> {
        if packet.len() != SIZE || packet[0] != 0x47 || packet[1] & 0x80 != 0 {
            return Err(Error::Format);
        }
        let flags = packet[3];
        if flags & 0xc0 != 0 {
            return Err(Error::Codec);
        }
        let pid = pair(packet, 1)? & 0x1fff;
        let mut at = 4;
        if flags & 0x20 != 0 {
            at += 1 + packet[4] as usize;
            if at > SIZE || packet[4] != 0 && packet[5] & 0x80 != 0 {
                return Err(Error::Format);
            }
        }
        if flags & 0x10 == 0 {
            return (at == SIZE).then_some(None).ok_or(Error::Format);
        }
        if at == SIZE {
            return Err(Error::Format);
        }
        Ok(Some(Self {
            pid,
            start: packet[1] & 0x40 != 0,
            counter: flags & 15,
            bytes: &packet[at..],
        }))
    }
}

#[derive(Default)]
pub(super) struct Continuity(Option<u8>);

impl Continuity {
    pub fn accept(&mut self, packet: &Payload) -> Result<()> {
        if self.0.is_some_and(|expected| expected != packet.counter) {
            return Err(Error::Format);
        }
        self.0 = Some((packet.counter + 1) & 15);
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Section {
    check: Continuity,
    data: Vec<u8>,
    collecting: bool,
}

impl Section {
    pub fn push(&mut self, packet: &Payload, id: u8) -> Result<Option<&[u8]>> {
        self.check.accept(packet)?;
        let mut bytes = packet.bytes;
        if packet.start {
            if self.collecting {
                return Err(Error::Format);
            }
            let pointer = *bytes.first().ok_or(Error::Format)? as usize;
            let stuffing = bytes.get(1..1 + pointer).ok_or(Error::Format)?;
            if stuffing.iter().any(|&b| b != 0xff) {
                return Err(Error::Format);
            }
            bytes = &bytes[1 + pointer..];
            self.data.clear();
            self.collecting = true;
        } else if !self.collecting {
            return Err(Error::Format);
        }
        if bytes.is_empty() || self.data.len() + bytes.len() > 1024 + SIZE {
            return Err(Error::Limit);
        }
        self.data.extend_from_slice(bytes);
        if self.data.len() < 3 {
            return Ok(None);
        }
        let field = pair(&self.data, 1)?;
        let end = 3 + (field & 0x0fff) as usize;
        if self.data[0] != id || field & 0xf000 != 0xb000 || !(12..=1024).contains(&end) {
            return Err(Error::Format);
        }
        if self.data.len() < end {
            return Ok(None);
        }
        if self.data[end..].iter().any(|&b| b != 0xff)
            || self.data[5] & 0xc1 != 0xc1
            || self.data[6..8] != [0, 0]
            || crc(&self.data[..end]) != 0
        {
            return Err(Error::Format);
        }
        self.collecting = false;
        Ok(Some(&self.data[..end - 4]))
    }

    pub fn done(&self) -> bool {
        self.check.0.is_some() && !self.collecting
    }
}

// Standard non-reflected CRC-32/MPEG-2, computed over the short PAT/PMT
// including its transmitted checksum. It detects damaged bytes.
fn crc(bytes: &[u8]) -> u32 {
    let mut v = u32::MAX;
    for &b in bytes {
        v ^= (b as u32) << 24;
        for _ in 0..8 {
            v = if v & 0x8000_0000 == 0 {
                v << 1
            } else {
                (v << 1) ^ 0x04c1_1db7
            };
        }
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Program {
    pub pid: u16,
    number: u16,
}

fn program_pid(value: u16) -> Result<u16> {
    let pid = value & 0x1fff;
    (value & 0xe000 == 0xe000 && (0x10..0x1fff).contains(&pid))
        .then_some(pid)
        .ok_or(Error::Format)
}

impl Program {
    pub fn read(table: &[u8]) -> Result<Self> {
        let entries = table.get(8..).ok_or(Error::Format)?;
        if !entries.len().is_multiple_of(4) {
            return Err(Error::Format);
        }
        let mut program = None;
        for row in entries.chunks_exact(4) {
            let number = pair(row, 0)?;
            if number == 0 {
                continue;
            }
            let pid = program_pid(pair(row, 2)?)?;
            if program.replace(Self { pid, number }).is_some() {
                return Err(Error::Codec);
            }
        }
        program.ok_or(Error::Format)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Streams {
    pub video: u16,
    pub audio: Option<u16>,
}

fn descriptors(table: &[u8]) -> Result<&[u8]> {
    let length = pair(table, 0)?;
    if length & 0xf000 != 0xf000 {
        return Err(Error::Format);
    }
    let end = 2 + (length & 0xfff) as usize;
    let mut descriptors = table.get(2..end).ok_or(Error::Format)?;
    while !descriptors.is_empty() {
        if descriptors[0] == 0x09 {
            return Err(Error::Codec);
        } // conditional access
        let n = *descriptors.get(1).ok_or(Error::Format)? as usize;
        descriptors = descriptors.get(2 + n..).ok_or(Error::Format)?;
    }
    Ok(&table[end..])
}

impl Streams {
    pub fn read(table: &[u8], program: Program) -> Result<Self> {
        if pair(table, 3)? != program.number {
            return Err(Error::Format);
        }
        let mut rows = descriptors(table.get(10..).ok_or(Error::Format)?)?;
        let (mut video, mut audio) = (None, None);
        while !rows.is_empty() {
            let pid = program_pid(pair(rows, 1)?)?;
            if pid == program.pid || Some(pid) == video || Some(pid) == audio {
                return Err(Error::Format);
            }
            match rows[0] {
                0x1b if video.is_none() => video = Some(pid),
                0x0f if audio.is_none() => audio = Some(pid),
                _ => return Err(Error::Codec),
            }
            rows = descriptors(&rows[3..])?;
        }
        Ok(Self {
            video: video.ok_or(Error::Codec)?,
            audio,
        })
    }
}
