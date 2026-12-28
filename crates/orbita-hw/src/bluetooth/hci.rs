//! Small host-controller framing helpers. An H4 stream adds a packet tag;
//! USB HCI uses separate endpoints and omits this tag. Both transports must
//! validate event and ACL lengths before dispatch. The ATT bearer uses the
//! default MTU. Incoming LE ACL fragments are reassembled per connection.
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
            let n = usize::from(word(&self.buffer[3..]));
            if !(1..=MAX_FRAGMENT).contains(&n) {
                return Err(Error::Length);
            }
            n + 5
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
const ATT_MTU: usize = 23;
const L2CAP_HEADER: usize = 4;
const MAX_FRAGMENT: usize = L2CAP_HEADER + ATT_MTU;

// Controller-to-host LE ACL (Core, Vol 4, Part E, §5.4.2). Compare all
// flags, including BC=00. PB=10 starts a PDU and PB=01 continues it.
fn fragment(handle: u16, continuing: bool, bytes: &[u8]) -> Result<&[u8]> {
    let (header, part) = bytes.split_at_checked(4).ok_or(Error::Length)?;
    if !(1..=MAX_FRAGMENT).contains(&part.len()) || usize::from(word(&header[2..])) != part.len() {
        return Err(Error::Length);
    }
    let boundary = if continuing { 0x1000 } else { 0x2000 };
    if handle > 0x0eff || word(header) != (boundary | handle) {
        return Err(Error::Link);
    }
    Ok(part)
}

// Validate fields as soon as their bytes arrive. A continuation carries
// raw PDU bytes, never a second L2CAP header.
fn attribute(pdu: &[u8]) -> Result<Option<&[u8]>> {
    if pdu.len() < 2 {
        return Ok(None);
    }
    let n = usize::from(word(pdu));
    if !(1..=ATT_MTU).contains(&n) || pdu.len() > L2CAP_HEADER + n {
        return Err(Error::Length);
    }
    if pdu.len() >= L2CAP_HEADER && word(&pdu[2..]) != ATT {
        return Err(Error::Channel);
    }
    Ok(pdu.get(L2CAP_HEADER..L2CAP_HEADER + n))
}

/// Parse one complete, non-broadcast controller-to-host LE ACL packet on
/// the fixed ATT channel. Use [`AttRx`] for a sequence of fragments.
pub fn att(handle: u16, bytes: &[u8]) -> Result<&[u8]> {
    attribute(fragment(handle, false, bytes)?)?.ok_or(Error::Length)
}

/// Receive fixed-channel ATT on one already authorized LE connection.
/// Never reuse the receiver across disconnects, even for a repeated handle.
/// The caller must bound the wait for continuations and drop it on error.
pub struct AttRx {
    handle: u16,
    data: [u8; MAX_FRAGMENT],
    used: usize,
}

impl AttRx {
    /// Bind an empty receiver to the handle from LE Connection Complete.
    pub fn new(handle: u16) -> Result<Self> {
        if handle > 0x0eff {
            return Err(Error::Link);
        }
        Ok(Self {
            handle,
            data: [0; MAX_FRAGMENT],
            used: 0,
        })
    }

    /// The connection used for all requests, credits and replies.
    pub fn handle(&self) -> u16 {
        self.handle
    }

    /// A partial L2CAP PDU is awaiting its continuation.
    pub fn pending(&self) -> bool {
        self.used != 0
    }

    /// Accept one complete HCI ACL packet without the transport tag.
    /// Return an ATT message only at the exact declared length. Unsplit
    /// packets are borrowed directly, and partial ones use a fixed buffer.
    pub fn push<'a>(&'a mut self, bytes: &'a [u8]) -> Result<Option<&'a [u8]>> {
        let used = core::mem::take(&mut self.used);
        let part = fragment(self.handle, used != 0, bytes)?;
        if used == 0 {
            if let Some(whole) = attribute(part)? {
                return Ok(Some(whole));
            }
            self.data[..part.len()].copy_from_slice(part);
            self.used = part.len();
            return Ok(None);
        }
        let end = used + part.len();
        self.data
            .get_mut(used..end)
            .ok_or(Error::Length)?
            .copy_from_slice(part);
        let result = attribute(&self.data[..end])?;
        if result.is_none() {
            self.used = end;
        }
        Ok(result)
    }
}

/// Construct host-to-controller ACL using a non-flushable start packet
/// (PB=0), fixed ATT CID 4. The transport prepends an H4 tag if needed.
pub fn acl(handle: u16, attribute: &[u8]) -> Result<Vec<u8>> {
    if handle > 0x0eff {
        return Err(Error::Link);
    }
    if !(1..=ATT_MTU).contains(&attribute.len()) {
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

#[cfg(test)]
mod tests;
