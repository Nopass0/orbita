//! Small host-controller framing helpers. An H4 stream adds a packet tag;
//! USB HCI uses separate endpoints and omits this tag. Both transports must
//! validate event and ACL lengths before dispatch. The ATT bearer uses the
//! default MTU and requires a controller that can carry it without splitting.
use alloc::vec::Vec;

/// One controller-to-host packet. Neither variant includes the H4 tag.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Frame<'a> {
    Event(&'a [u8]),
    Acl(&'a [u8]),
}

/// Invalid controller framing, handle, or advertising fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Header,
    Length,
    Link,
    Channel,
    Advertising,
}

type Result<T> = core::result::Result<T, Error>;

fn word(data: &[u8]) -> u16 {
    u16::from_le_bytes([data[0], data[1]])
}

/// Maximal HCI event plus its tag. ACL is limited to an ATT packet + headers.
pub struct H4Rx {
    buffer: [u8; 258],
    used: usize,
}

impl Default for H4Rx {
    fn default() -> Self {
        Self {
            buffer: [0; 258],
            used: 0,
        }
    }
}

impl H4Rx {
    /// Feed an arbitrary fragment one byte at a time. A malformed frame
    /// closes the stream; the caller must discard it on the first error.
    pub fn push(&mut self, byte: u8) -> Result<Option<Frame<'_>>> {
        *self.buffer.get_mut(self.used).ok_or(Error::Length)? = byte;
        self.used += 1;
        let event = match self.buffer[0] {
            4 => true,
            2 => false,
            _ => return Err(Error::Header),
        };
        let required = if event {
            if self.used < 3 {
                return Ok(None);
            }
            usize::from(self.buffer[2]) + 3
        } else {
            if self.used < 5 {
                return Ok(None);
            }
            let n = word(&self.buffer[3..]);
            if !(5..=27).contains(&n) {
                return Err(Error::Length);
            }
            usize::from(n) + 5
        };
        if self.used < required {
            return Ok(None);
        }
        let data = &self.buffer[1..required];
        self.used = 0;
        Ok(Some(if event {
            Frame::Event(data)
        } else {
            Frame::Acl(data)
        }))
    }

    /// A partial header or payload remains in this stream.
    pub fn pending(&self) -> bool {
        self.used != 0
    }
}

/// Validate the payload length of an event on H4 or an interrupt-in pipe.
pub fn event(bytes: &[u8]) -> Result<(u8, &[u8])> {
    match bytes {
        [code, n, payload @ ..] if payload.len() == usize::from(*n) => Ok((*code, payload)),
        _ => Err(Error::Length),
    }
}

const ATT: u16 = 4;

/// Parse a complete, non-broadcast controller-to-host ACL packet on the
/// fixed ATT channel. Fragmented or misdirected data is never interpreted.
pub fn att(handle: u16, bytes: &[u8]) -> Result<&[u8]> {
    if !(9..=31).contains(&bytes.len())
        || usize::from(word(&bytes[2..])) + 4 != bytes.len()
        || usize::from(word(&bytes[4..])) + 8 != bytes.len()
    {
        return Err(Error::Length);
    }
    if handle > 0x0eff || word(bytes) != (0x2000 | handle) {
        return Err(Error::Link);
    }
    if word(&bytes[6..]) != ATT {
        return Err(Error::Channel);
    }
    Ok(&bytes[8..])
}

/// Construct host-to-controller ACL using a non-flushable start packet
/// (PB=0), fixed ATT CID 4. The transport prepends an H4 tag if needed.
pub fn acl(handle: u16, attribute: &[u8]) -> Result<Vec<u8>> {
    if handle > 0x0eff {
        return Err(Error::Link);
    }
    if !(1..=23).contains(&attribute.len()) {
        return Err(Error::Length);
    }
    let size = attribute.len() as u16;
    let mut packet = Vec::with_capacity(8 + attribute.len());
    for word in [handle, size + 4, size, ATT] {
        packet.extend_from_slice(&word.to_le_bytes());
    }
    packet.extend_from_slice(attribute);
    Ok(packet)
}

/// Address on the controller wire, least significant octet first; the
/// address type is kept separate to distinguish public and random identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub random: bool,
    pub address: [u8; 6],
}

fn mouse_fields(mut data: &[u8]) -> Result<bool> {
    let mut service = false;
    let mut appearance = None;
    while let Some((&n, rest)) = data.split_first() {
        if n == 0 {
            if rest.iter().any(|&byte| byte != 0) {
                return Err(Error::Advertising);
            }
            break;
        }
        let (field, remaining) = rest
            .split_at_checked(usize::from(n))
            .ok_or(Error::Advertising)?;
        data = remaining;
        match field {
            [2 | 3, list @ ..] => {
                if !list.len().is_multiple_of(2) {
                    return Err(Error::Advertising);
                }
                service |= list.as_chunks::<2>().0.contains(&[0x12, 0x18]);
            }
            [0x19, lo, hi] if appearance.is_none() => {
                appearance = Some(u16::from_le_bytes([*lo, *hi]))
            }
            [0x19, ..] => return Err(Error::Advertising),
            _ => {}
        }
    }
    Ok(service && appearance == Some(0x03c2))
}

/// Check a full legacy LE Advertising Report subevent, including all
/// records after the match. Visibility is not authentication or permission.
/// This profile accepts only connectable undirected mouse advertisements.
pub fn advertises_mouse(peer: Peer, payload: &[u8]) -> Result<bool> {
    let [2, count @ 1..=25, rest @ ..] = payload else {
        return Err(Error::Advertising);
    };
    let mut rest = rest;
    let mut found = false;
    for _ in 0..*count {
        let (header, remaining) = rest.split_at_checked(9).ok_or(Error::Advertising)?;
        let n = usize::from(header[8]);
        if n > 31 || header[0] > 4 || header[1] > 1 {
            return Err(Error::Advertising);
        }
        let (data, tail) = remaining.split_at_checked(n).ok_or(Error::Advertising)?;
        rest = tail.get(1..).ok_or(Error::Advertising)?; // RSSI
        if header[0] == 0 && header[1] == u8::from(peer.random) && header[2..8] == peer.address {
            found |= mouse_fields(data)?;
        }
    }
    if !rest.is_empty() {
        return Err(Error::Advertising);
    }
    Ok(found)
}
