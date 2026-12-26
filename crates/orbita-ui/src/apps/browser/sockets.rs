//! The JS handle is only meaningful in this document. Native tickets, network
//! failures, credentials and system DNS configuration never enter the realm.
use super::SystemPort;
use alloc::{collections::VecDeque, format, string::String, vec::Vec};
use base64ct::{Base64, Encoding};
use orbita_web::{
    Address, BrowserClient, CorsOrigin, URL_LIMIT,
    socket::{DOCUMENT_LIMIT, Event, MESSAGE_LIMIT, Send},
};
use serde_json::Value;

pub(super) struct Command {
    key: u32,
    operation: Operation,
}

enum Operation {
    Open(String, Vec<String>),
    Text(String),
    Binary(Vec<u8>),
    Close(Option<u16>, String),
    Abort,
}

impl Command {
    pub(super) fn parse(key: u32, op: u32, payload: &Value) -> Option<Self> {
        if key == 0 || key > i32::MAX as u32 {
            return None;
        }
        let operation = match op {
            0 => {
                let [url, protocols] = payload.as_array()?.as_slice() else {
                    return None;
                };
                let url = url.as_str()?;
                let protocols = protocols.as_array()?;
                if url.len() > URL_LIMIT || protocols.len() > 16 {
                    return None;
                }
                let mut names = Vec::new();
                for name in protocols {
                    let text = name.as_str()?;
                    if text.len() > 128 {
                        return None;
                    }
                    names.push(String::from(text));
                }
                Operation::Open(String::from(url), names)
            }
            1 | 2 => {
                let b64 = payload.as_str()?;
                if b64.len() > MESSAGE_LIMIT.div_ceil(3) * 4 {
                    return None;
                }
                let bytes = Base64::decode_vec(b64).ok()?;
                if bytes.len() > MESSAGE_LIMIT {
                    return None;
                }
                if op == 1 {
                    Operation::Text(String::from_utf8(bytes).ok()?)
                } else {
                    Operation::Binary(bytes)
                }
            }
            3 => {
                let [code, reason] = payload.as_array()?.as_slice() else {
                    return None;
                };
                let code = if code.is_null() {
                    None
                } else {
                    Some(u16::try_from(code.as_u64()?).ok()?)
                };
                let reason = reason.as_str()?;
                if reason.len() > 123
                    || code.is_none() && !reason.is_empty()
                    || code.is_some_and(|v| !matches!(v, 1000 | 3000..=4999))
                {
                    return None;
                }
                Operation::Close(code, String::from(reason))
            }
            4 if payload.is_null() => Operation::Abort,
            _ => return None,
        };
        Some(Self { key, operation })
    }
}

#[derive(Default)]
pub(super) struct Pool {
    live: VecDeque<Channel>,
    replies: VecDeque<String>,
}

struct Channel {
    key: u32,
    ticket: u64,
    foreign: bool,
}

fn permitted(url: &str, page: &str, external: bool) -> Option<bool> {
    let origin = Address::parse(page).filter(Address::secure)?;
    let raw = url.strip_prefix("wss://")?;
    if raw.contains('#') || raw.contains(char::is_whitespace) {
        return None;
    }
    let destination = Address::parse(&format!("https://{raw}"))?;
    if origin.same_origin(&destination) {
        return Some(false);
    }
    if external && CorsOrigin::between(&origin, &destination).is_some() {
        Some(true)
    } else {
        None
    }
}

impl Pool {
    pub(super) fn next(&mut self) -> Option<String> {
        self.replies.pop_front()
    }
    fn error(&mut self, key: u32) {
        self.replies.push_back(format!("[12,{key},4]"));
    }

    pub(super) fn apply(
        &mut self,
        sys: &mut dyn SystemPort,
        page: &str,
        client: BrowserClient,
        external: bool,
        command: Command,
    ) {
        let key = command.key;
        let slot = self.live.iter().position(|c| c.key == key);
        if let Operation::Open(url, names) = &command.operation {
            if slot.is_some() {
                return;
            }
            if self.live.len() < DOCUMENT_LIMIT
                && let Some(foreign) = permitted(url, page, external)
                && let Ok(ticket) = sys.wss_open(url, page, client, names)
            {
                self.live.push_back(Channel {
                    key,
                    ticket,
                    foreign,
                });
            } else {
                self.error(key);
            }
            return;
        }
        let Some(index) = slot else {
            return;
        };
        let ticket = self.live[index].ticket;
        let message = match &command.operation {
            Operation::Text(t) => Some((Send::Text(t), t.len())),
            Operation::Binary(data) => Some((Send::Binary(data), data.len())),
            Operation::Close(code, reason) => Some((Send::Close(*code, reason), 0)),
            Operation::Open(..) | Operation::Abort => None,
        };
        if let Some((send, bytes)) = message
            && sys.wss_send(ticket, send).is_ok()
        {
            if bytes != 0 {
                self.replies.push_back(format!("[12,{key},5,{bytes}]"));
            }
        } else {
            self.live.remove(index);
            sys.wss_cancel(ticket);
            self.error(key);
        }
    }

    pub(super) fn restrict(&mut self, sys: &mut dyn SystemPort, external: bool, scripts: bool) {
        if !scripts {
            self.replies.clear();
            for c in self.live.drain(..) {
                sys.wss_cancel(c.ticket);
            }
        } else if !external {
            for index in (0..self.live.len()).rev() {
                if self.live[index].foreign {
                    let c = self.live.remove(index).unwrap();
                    sys.wss_cancel(c.ticket);
                    self.error(c.key);
                }
            }
        }
    }

    pub(super) fn poll(&mut self, sys: &mut dyn SystemPort) {
        // Keep at most one inbound message waiting for the VM. Outbound
        // acknowledgments are tiny, and drained before the next receive.
        if !self.replies.is_empty() {
            return;
        }
        for _ in 0..self.live.len() {
            let Some(channel) = self.live.pop_front() else {
                break;
            };
            let key = channel.key;
            let reply = match sys.wss_poll(channel.ticket) {
                Ok(None) => {
                    self.live.push_back(channel);
                    continue;
                }
                Err(_) => {
                    self.error(key);
                    return;
                }
                Ok(Some(Event::Closed(code, reason))) => {
                    if let Ok(data) = serde_json::to_string(&(12, key, 3, code, reason)) {
                        self.replies.push_back(data);
                    } else {
                        self.error(key);
                    }
                    return;
                }
                Ok(Some(Event::Open(protocol))) => serde_json::to_string(&(12, key, 0, protocol)),
                Ok(Some(Event::Text(text))) => serde_json::to_string(&(12, key, 1, text)),
                Ok(Some(Event::Binary(data))) => {
                    serde_json::to_string(&(12, key, 2, Base64::encode_string(&data)))
                }
            };
            if let Ok(message) = reply {
                self.replies.push_back(message);
                self.live.push_back(channel);
            } else {
                sys.wss_cancel(channel.ticket);
                self.error(key);
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_commands_and_ineligible_origins() {
        use serde_json::json;
        let same = "https://chat.example.org/main";
        let remote = "wss://events.example.org/push";
        assert_eq!(
            permitted("wss://chat.example.org/x", same, false),
            Some(false)
        );
        assert_eq!(permitted(remote, same, true), Some(true));
        assert_eq!(permitted(remote, same, false), None);
        for url in [
            "ws://chat.example.org/",
            "wss://localhost/",
            "wss://127.0.0.1/",
            "wss://a@chat.example.org/",
            "wss://chat.example.org/#x",
            "wss://chat.example.org:8443/",
        ] {
            assert!(permitted(url, same, true).is_none(), "{url}");
        }
        assert!(Command::parse(1, 0, &json!([remote, ["chat"]])).is_some());
        assert!(Command::parse(1, 1, &json!("/w==")).is_none());
        assert!(Command::parse(1, 2, &json!("/w==")).is_some());
        assert!(Command::parse(1, 3, &json!([1006, ""])).is_none());
        assert!(Command::parse(1, 3, &json!([3001, "hello"])).is_some());
        assert!(Command::parse(0, 4, &Value::Null).is_none());
    }
}
