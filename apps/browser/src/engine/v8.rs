//! Each document owns one isolated native process. The SDK app retains
//! access to the page's network policy, parser and random provider. V8
//! can only exchange bounded requests and replies with that app.
include!("model.rs");

#[cfg(target_os = "orbita")]
#[path = "guest.rs"]
mod transport;
#[cfg(not(target_os = "orbita"))]
#[path = "host.rs"]
mod transport;

use orbita_sdk::abi::nr;
use transport::Port;

type Loader<'a> = dyn FnMut(Option<&str>, &str) -> Option<String> + 'a;

const BOOTSTRAP: &str = include_str!(concat!(env!("OUT_DIR"), "/browser-init.js"));
const MAX_BODY: usize = 512 << 10;
const MAX_LABEL: usize = 4096;
const MAX_SOURCES: usize = 208;
const MAX_PARSE: usize = 4 * ((4 * 65536usize).div_ceil(3));
const MAX_SERVICES: usize = 256;
const HEADER: usize = 9;
const FAILED: &str = "error  V8 process unavailable or request failed";
const INVALID: &str = "error  JavaScript input or response is invalid or too large";

fn header(seq: u32, kind: u8) -> Vec<u8> {
    let mut packet = Vec::from(*b"OBV1");
    packet.extend_from_slice(&seq.to_le_bytes());
    packet.push(kind);
    packet
}

fn build(seq: u32, scripts: &[Script<'_>], result: &str, web: bool) -> Option<Vec<u8>> {
    if seq == 0 || scripts.len() > if web { MAX_SOURCES } else { 32 } || result.is_empty() {
        return None;
    }
    let mut packet = header(seq, 1);
    packet.push(u8::from(web));
    packet.extend_from_slice(&((scripts.len() + 1) as u16).to_le_bytes());
    let mut budget = if web { 4 << 20 } else { MAX_BODY };
    for script in scripts.iter().copied().chain([Script::strict(result)]) {
        if !web && !matches!(script.mode, Mode::Strict) {
            return None;
        }
        let code = if matches!(script.mode, Mode::BeginPage) {
            BOOTSTRAP
        } else {
            script.code
        };
        budget = budget.checked_sub(code.len())?;
        if script.name.is_empty()
            || script.name.len() > MAX_LABEL
            || script.name.contains('\0')
            || code.contains('\0')
        {
            return None;
        }
        let size = 9 + script.name.len() + code.len();
        if packet.len() + size > nr::SCRIPT_REQUEST_LIMIT {
            return None;
        }
        packet.try_reserve(size).ok()?;
        packet.push(script.mode as u8);
        packet.extend_from_slice(&(script.name.len() as u32).to_le_bytes());
        packet.extend_from_slice(&(code.len() as u32).to_le_bytes());
        packet.extend_from_slice(script.name.as_bytes());
        packet.extend_from_slice(code.as_bytes());
    }
    Some(packet)
}

fn number(input: &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(input.get(..4)?.try_into().ok()?) as usize)
}

fn pair(input: &[u8], max_name: usize, max_data: usize) -> Option<(&str, &str)> {
    let n = number(input)?;
    let (a, b) = input.get(4..)?.split_at_checked(n)?;
    if n > max_name || b.len() > max_data || a.contains(&0) || b.contains(&0) {
        return None;
    }
    Some((std::str::from_utf8(a).ok()?, std::str::from_utf8(b).ok()?))
}

struct Services<'a> {
    source: Option<&'a mut Loader<'a>>,
    pending: Option<String>,
    random: usize,
}

impl Services<'_> {
    fn call(&mut self, kind: u8, data: &[u8]) -> Option<Vec<u8>> {
        let loader = self.source.as_deref_mut()?;
        let previous = self.pending.take();
        match kind {
            16 => {
                let (head, input) = pair(data, MAX_LABEL + 24, MAX_PARSE)?;
                if input.len() > MAX_LABEL && !head.starts_with("canvas\n") {
                    return None;
                }
                crate::scripts::parse_web(head, input).map(String::into_bytes)
            }
            18 if data.len() == 4 => {
                let size = number(data)?;
                if size == 0 || size > 65536 {
                    return None;
                }
                self.random = self.random.checked_sub(size)?;
                let mut bytes = vec![0; size];
                getrandom::fill(&mut bytes).ok()?;
                Some(bytes)
            }
            20 => {
                let (request, base) = pair(data, 2048, 2048)?;
                let address = loader(Some(base), request)?;
                if address.is_empty() || address.len() > 2048 || address.contains('\0') {
                    return None;
                }
                self.pending = Some(address.clone());
                Some(address.into_bytes())
            }
            21 if data.is_empty() => {
                // A module read consumes exactly the most recent URL which
                // the application resolved under its document policy.
                let address = previous?;
                let source = loader(None, &address)?;
                if source.len() > MAX_BODY || source.contains('\0') {
                    return None;
                }
                let mut result = Vec::from((address.len() as u32).to_le_bytes());
                result.extend_from_slice(address.as_bytes());
                result.extend_from_slice(source.as_bytes());
                Some(result)
            }
            _ => None,
        }
    }

    fn reply(&mut self, seq: u32, kind: u8, data: &[u8]) -> Option<Vec<u8>> {
        if !matches!(kind, 16 | 18 | 20 | 21) || self.source.is_none() {
            return None;
        }
        let mut reply = header(seq, kind | 128);
        if let Some(value) = self
            .call(kind, data)
            .filter(|v| v.len() <= nr::SCRIPT_REQUEST_LIMIT - HEADER - 1)
        {
            reply.push(1);
            reply.extend_from_slice(&value);
        } else {
            reply.push(0);
        }
        Some(reply)
    }
}

/// A strict expression with optional trusted setup code, without DOM helpers.
pub fn execute(scripts: &[&str], result: &str) -> Option<String> {
    if scripts.len() > 32 {
        return None;
    }
    let batch = scripts
        .iter()
        .map(|s| Script::strict(s))
        .collect::<Vec<_>>();
    Realm::new(3).ok()?.evaluate(&batch, result, None)
}

pub(crate) struct Realm {
    port: Option<Port>,
    seq: u32,
    failure: &'static str,
}

impl Realm {
    pub(crate) fn new(_mib: usize) -> Result<Self, &'static str> {
        Ok(Self {
            port: Some(Port::new().ok_or(FAILED)?),
            seq: 0,
            failure: "",
        })
    }

    pub(crate) fn failure(&self) -> &'static str {
        self.failure
    }

    pub(crate) fn evaluate<'a>(
        &mut self,
        scripts: &[Script<'_>],
        result: &str,
        loader: Option<&'a mut Loader<'a>>,
    ) -> Option<String> {
        self.failure = INVALID;
        self.seq = self.seq.checked_add(1)?;
        let mut port = self.port.take()?;
        let mut packet = build(self.seq, scripts, result, loader.is_some())?;
        let mut services = Services {
            source: loader,
            pending: None,
            random: 1 << 20,
        };
        self.failure = FAILED;
        for i in 0..=MAX_SERVICES {
            let response = port.exchange(&packet)?;
            if !(HEADER..=nr::SCRIPT_REPLY_LIMIT).contains(&response.len())
                || response[..4] != *b"OBV1"
                || number(&response[4..])? != self.seq as usize
            {
                return None;
            }
            let kind = response[8];
            let data = &response[HEADER..];
            if kind == 0 {
                let value = std::str::from_utf8(data).ok()?.to_string();
                self.port = Some(port);
                self.failure = "";
                return Some(value);
            }
            if i == MAX_SERVICES {
                return None;
            }
            packet = services.reply(self.seq, kind, data)?;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_steps_preserve_document_data_and_never_switch_cli_to_web() {
        let document = Script {
            code: "Привет",
            name: "test",
            mode: Mode::Document,
        };
        let request = build(12, &[document], "42", true).unwrap();
        assert_eq!(&request[..12], b"OBV1\x0c\0\0\0\x01\x01\x02\0");
        assert_eq!(request[12], Mode::Document as u8);
        assert_eq!(number(&request[13..]), Some(4));
        assert_eq!(number(&request[17..]), Some(document.code.len()));
        assert!(build(1, &[document], "42", false).is_none());
        assert!(build(0, &[], "3", true).is_none());
        assert!(build(1, &[Script::strict("a\0b")], "4", false).is_none());
        assert!(build(2, &[], &"x".repeat(MAX_BODY + 1), false).is_none());
        assert!(build(1, &[document; MAX_SOURCES + 1], "42", true).is_none());
    }

    #[test]
    fn no_module_read_before_resolution_or_after_a_second_read() {
        let mut loader = |base: Option<&str>, name: &str| match (base, name) {
            (Some("https://a/"), "./x") => Some("https://a/x".to_string()),
            (None, "https://a/x") => Some("export default 42".to_string()),
            _ => None,
        };
        let mut service = Services {
            source: Some(&mut loader),
            pending: None,
            random: 16,
        };
        assert_eq!(service.call(21, &[]), None);
        let request = b"\x03\0\0\0./xhttps://a/";
        assert_eq!(service.call(20, request).unwrap(), b"https://a/x");
        assert_eq!(
            service.call(21, &[]).unwrap(),
            b"\x0b\0\0\0https://a/xexport default 42"
        );
        assert_eq!(service.call(21, &[]), None);
        assert!(service.call(20, request).is_some());
        assert!(service.call(20, b"\xff\xff\xff\xff").is_none());
        assert!(service.call(21, &[]).is_none());
        assert!(service.call(18, &17u32.to_le_bytes()).is_none());
        assert!(service.reply(1, 22, &[]).is_none());
        let mut cli = Services {
            source: None,
            pending: None,
            random: 16,
        };
        for kind in [16, 18, 20, 21] {
            assert!(cli.reply(1, kind, request).is_none());
        }
    }

    #[test]
    fn worker_keeps_state_for_one_session_and_allows_no_host_bindings_in_cli() {
        let mut realm = Realm::new(6).unwrap();
        let init = [Script::strict(
            "globalThis.value=1; Promise.resolve(6).then(n => { value=n*7 });",
        )];
        assert_eq!(realm.evaluate(&init, "value", None).as_deref(), Some("42"));
        assert_eq!(
            realm.evaluate(&[], "value + 1", None).as_deref(),
            Some("43")
        );
        assert_eq!(
            execute(
                &[],
                "typeof value + '-' + typeof __parseWeb + '-' + typeof process"
            )
            .as_deref(),
            Some("undefined-undefined-undefined")
        );
        assert!(realm.evaluate(&[], "null.method()", None).is_none());
        assert!(realm.evaluate(&[], "value", None).is_none());
    }

    #[test]
    fn isolated_web_turn_handles_data_parse_module_jobs_and_page_errors() {
        let mut realm = Realm::new(6).unwrap();
        let mut loader = |base: Option<&str>, name: &str| match (base, name) {
            (Some("https://a/main.js"), "./m.js") => Some("https://a/m.js".into()),
            (None, "https://a/m.js") => Some("export const n = 6;".into()),
            _ => None,
        };
        let batch = [
            Script::strict("globalThis.errors=0; globalThis.__reportError=()=>errors++;"),
            Script {
                code: "x</script>",
                name: "markup",
                mode: Mode::Document,
            },
            Script {
                code: "null.bad()",
                name: "broken",
                mode: Mode::Classic,
            },
            Script {
                code: "import {n} from './m.js'; globalThis.answer=n*7;",
                name: "https://a/main.js",
                mode: Mode::Module,
            },
            Script::strict(
                "globalThis.__runTask=()=>{Promise.resolve().then(()=>answer++);return false;}",
            ),
            Script::tasks(),
        ];
        let result = realm.evaluate(
            &batch,
            "[answer,errors,__html,typeof __parseWeb].join(':')",
            Some(&mut loader),
        );
        assert_eq!(result.as_deref(), Some("43:1:x</script>:function"));
    }
}
