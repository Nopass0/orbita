//! Inbound messages are assembled only after validating the frame header.
//! Keep a read cursor across partial receives. Server frames must be unmasked.
use alloc::{string::String, vec::Vec};
use orbita_web::socket::{Event, MESSAGE_LIMIT, Send};

const INVALID: &str = "Некорректный кадр WebSocket";
const LIMIT: &str = "Превышен лимит данных WebSocket";
const ENCODING: &str = "Некорректный текст UTF-8 в WebSocket";
const CLOSED: &str = "Соединение WebSocket закрывается";
const MAX_QUEUE: usize = 2 * MESSAGE_LIMIT + 28;
const RESERVE: usize = 2 * (125 + 6);

pub(super) fn random<const N: usize>() -> Result<[u8; N], &'static str> {
    let mut result = [0u8; N];
    getrandom::getrandom(&mut result)
        .map_err(|_| "Не удалось получить случайные данные для WebSocket")?;
    Ok(result)
}

pub(super) struct Frames {
    out: Vec<u8>,
    offset: usize,
    text: Option<bool>,
    data: Vec<u8>,
    pub(super) closing: bool,
    pub(super) end: Option<Event>,
}

impl Frames {
    pub(super) fn new(header: Vec<u8>) -> Self {
        Self {
            out: header,
            offset: 0,
            text: None,
            data: Vec::new(),
            closing: false,
            end: None,
        }
    }

    pub(super) fn pending(&self) -> &[u8] {
        &self.out[self.offset..]
    }

    pub(super) fn sent(&mut self, n: usize) {
        self.offset += n;
        if self.offset == self.out.len() {
            self.out.clear();
            self.offset = 0;
        }
    }

    fn push(&mut self, op: u8, payload: &[u8]) -> Result<(), &'static str> {
        let len = payload.len();
        let extra = if op >= 8 { RESERVE } else { 0 };
        if len > MESSAGE_LIMIT || self.pending().len() + len + 14 > MAX_QUEUE + extra {
            return Err(LIMIT);
        }
        let mask = random::<4>()?;
        if self.offset > 0 && self.out.len() + len + 14 > MAX_QUEUE + extra {
            self.out.drain(..self.offset);
            self.offset = 0;
        }
        self.out.try_reserve(len + 14).map_err(|_| LIMIT)?;
        self.out.push(0x80 | op);
        match len {
            0..=125 => self.out.push(0x80 | len as u8),
            126..=65535 => {
                self.out.push(0xfe);
                self.out.extend_from_slice(&(len as u16).to_be_bytes());
            }
            _ => {
                self.out.push(0xff);
                self.out.extend_from_slice(&(len as u64).to_be_bytes());
            }
        }
        self.out.extend_from_slice(&mask);
        self.out
            .extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        Ok(())
    }

    pub(super) fn queue(&mut self, command: Send<'_>) -> Result<(), &'static str> {
        if self.closing {
            return Err(CLOSED);
        }
        match command {
            Send::Text(text) => self.push(1, text.as_bytes()),
            Send::Binary(bytes) => self.push(2, bytes),
            Send::Close(code, reason) => {
                if reason.len() > 123 {
                    return Err(LIMIT);
                }
                if let Some(code) = code {
                    if !matches!(code, 1000 | 3000..=4999) {
                        return Err(INVALID);
                    }
                    let mut payload = [0u8; 125];
                    payload[..2].copy_from_slice(&code.to_be_bytes());
                    payload[2..2 + reason.len()].copy_from_slice(reason.as_bytes());
                    self.push(8, &payload[..2 + reason.len()])?;
                } else if reason.is_empty() {
                    self.push(8, &[])?;
                } else {
                    return Err(INVALID);
                }
                self.closing = true;
                Ok(())
            }
        }
    }

    // Return the consumed length even if the frame does not produce a JS
    // event. Control frames may interrupt a fragmented multibyte character.
    pub(super) fn receive(&mut self, bytes: &[u8]) -> Result<(usize, Option<Event>), &'static str> {
        if bytes.len() < 2 {
            return Ok((0, None));
        }
        let fin = bytes[0] & 0x80 != 0;
        let op = bytes[0] & 0xf;
        if bytes[0] & 0x70 != 0
            || bytes[1] & 0x80 != 0
            || !matches!(op,0..=2 | 8..=10)
            || (op >= 8 && (!fin || bytes[1] > 125))
            || (op == 0 && self.text.is_none())
            || (matches!(op, 1 | 2) && self.text.is_some())
        {
            return Err(INVALID);
        }
        let (offset, len) = match bytes[1] {
            126 => {
                if bytes.len() < 4 {
                    return Ok((0, None));
                }
                let n = u16::from_be_bytes([bytes[2], bytes[3]]);
                if n < 126 {
                    return Err(INVALID);
                }
                (4, n as usize)
            }
            127 => {
                if bytes.len() < 10 {
                    return Ok((0, None));
                }
                let n = u64::from_be_bytes(bytes[2..10].try_into().unwrap());
                if n < 65536 || n > i64::MAX as u64 {
                    return Err(INVALID);
                }
                if n > MESSAGE_LIMIT as u64 {
                    return Err(LIMIT);
                }
                (10, n as usize)
            }
            n => (2, n as usize),
        };
        if op < 8 && self.data.len() + len > MESSAGE_LIMIT {
            return Err(LIMIT);
        }
        let used = offset + len;
        let Some(payload) = bytes.get(offset..used) else {
            return Ok((0, None));
        };
        match op {
            8 => {
                let (code, reason) = match payload {
                    [] => (1005, ""),
                    [a, b, rest @ ..] => {
                        let code = u16::from_be_bytes([*a, *b]);
                        if !matches!(code,1000..=1003 | 1007..=1014 | 3000..=4999) {
                            return Err(INVALID);
                        }
                        (code, core::str::from_utf8(rest).map_err(|_| ENCODING)?)
                    }
                    _ => return Err(INVALID),
                };
                if !self.closing {
                    self.push(8, payload)?;
                }
                self.closing = true;
                self.end = Some(Event::Closed(code, String::from(reason)));
            }
            9 => self.push(10, payload)?,
            10 => {}
            _ => {
                let text = self.text.unwrap_or(op == 1);
                self.data.try_reserve(len).map_err(|_| LIMIT)?;
                self.data.extend_from_slice(payload);
                if !fin {
                    self.text = Some(text);
                } else {
                    self.text = None;
                    let data = core::mem::take(&mut self.data);
                    let event = if text {
                        Event::Text(String::from_utf8(data).map_err(|_| ENCODING)?)
                    } else {
                        Event::Binary(data)
                    };
                    if !self.closing {
                        return Ok((used, Some(event)));
                    }
                }
            }
        }
        Ok((used, None))
    }
}
