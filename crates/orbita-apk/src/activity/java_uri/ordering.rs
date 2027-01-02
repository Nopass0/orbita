//! java.net.URI value ordering and its public 32-bit Java hash contract.
//! Neither comparison nor hashing resolves, contacts, or canonicalizes a host.
use super::{Component::*, parser::Uri};

#[derive(Clone, Copy)]
enum Case {
    Identifier,
    Escapes,
}

fn units(text: &str, case: Case, hashing: bool) -> impl Iterator<Item = u16> + '_ {
    let mut escape = 0;
    text.encode_utf16().map(move |unit| {
        if unit > 127 {
            return unit;
        }
        let c = unit as u8;
        let value = match case {
            Case::Identifier => c.to_ascii_lowercase(),
            Case::Escapes if escape > 0 => {
                escape -= 1;
                // Java orders hex digits in lowercase but hashes the
                // uppercase spelling. Preserve the exact compareTo delta.
                if hashing {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            }
            Case::Escapes => {
                if c == b'%' {
                    escape = 2;
                }
                c
            }
        };
        u16::from(value)
    })
}

fn difference(left: Option<&str>, right: Option<&str>, case: Case) -> i32 {
    let (Some(a), Some(b)) = (left, right) else {
        return i32::from(left.is_some()) - i32::from(right.is_some());
    };
    if a == b {
        return 0;
    }
    for (x, y) in units(a, case, false).zip(units(b, case, false)) {
        if x != y {
            return i32::from(x) - i32::from(y);
        }
    }
    a.encode_utf16().count() as i32 - b.encode_utf16().count() as i32
}

pub(super) fn same_authority(a: Option<&str>, b: Option<&str>) -> bool {
    difference(a, b, Case::Escapes) == 0
}

fn hash_part(seed: i32, text: Option<&str>, case: Case) -> i32 {
    let Some(text) = text else { return seed };
    let (prefix, start) = match case {
        Case::Identifier => (0, seed),
        Case::Escapes => (seed.wrapping_mul(127), 0),
    };
    let hash = units(text, case, true).fold(start, |h, unit| {
        h.wrapping_mul(31).wrapping_add(i32::from(unit))
    });
    prefix.wrapping_add(hash)
}

impl Uri {
    pub(super) fn compare(&self, other: &Uri) -> i32 {
        use Case::*;
        let part = |key, rule| difference(self.raw(key), other.raw(key), rule);
        let scheme = part(Scheme, Identifier);
        if scheme != 0 {
            return scheme;
        }
        let opaque = i32::from(self.opaque()) - i32::from(other.opaque());
        if opaque != 0 {
            return opaque;
        }
        if self.opaque() {
            let specific = part(SchemeSpecific, Escapes);
            if specific != 0 {
                return specific;
            }
        } else {
            let authority = if self.raw(Host).is_some() && other.raw(Host).is_some() {
                let user = part(UserInfo, Escapes);
                if user != 0 {
                    return user;
                }
                let host = part(Host, Identifier);
                if host != 0 {
                    return host;
                }
                self.port().wrapping_sub(other.port())
            } else {
                part(Authority, Escapes)
            };
            if authority != 0 {
                return authority;
            }
            let path = part(Path, Escapes);
            if path != 0 {
                return path;
            }
            let query = part(Query, Escapes);
            if query != 0 {
                return query;
            }
        }
        part(Fragment, Escapes)
    }

    pub(super) fn java_hash(&self) -> i32 {
        use Case::*;
        let mut hash = hash_part(0, self.raw(Scheme), Identifier);
        hash = hash_part(hash, self.raw(Fragment), Escapes);
        if self.opaque() {
            return hash_part(hash, self.raw(SchemeSpecific), Escapes);
        }
        hash = hash_part(hash, self.raw(Path), Escapes);
        hash = hash_part(hash, self.raw(Query), Escapes);
        if self.raw(Host).is_some() {
            hash = hash_part(hash, self.raw(UserInfo), Escapes);
            hash = hash_part(hash, self.raw(Host), Identifier);
            hash.wrapping_add(self.port().wrapping_mul(1949))
        } else {
            hash_part(hash, self.raw(Authority), Escapes)
        }
    }
}
